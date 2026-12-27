use std::any::Any;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::audit::AuditEffect;
use crate::capabilities::{
    account::{AccountList, AccountUpsert},
    allocation::{AllocationGet, ContributionSimulate, PolicyGet, PolicySet, RebalanceSimulate},
    allocation_class::{AllocationClassList, AllocationClassUpsert},
    asset::{AssetGet, AssetSearch, AssetUpsert},
    audit::{AuditList, AuditUndo, RestorePointCreate, RestorePointList},
    cashflow::{CashflowGet, CashflowRecord},
    connections::{ConnectionList, PluggyInvestmentLink, WalletBalanceGet},
    context::{OverviewGet, SchemaGet, SearchText, SqlQuery},
    entry::{EntryList, EntryRecord, EntryUpdate, EntryVoid},
    goals::{GoalList, GoalUpsert, ProjectionRun},
    import::{
        DocumentList, DocumentRegister, ImportBatchAddEntries, ImportBatchCommit,
        ImportBatchCreate, ImportBatchDiscard, ImportBatchGet, ImportBatchList, ImportRun,
    },
    institution::{InstitutionList, InstitutionUpsert},
    market::{FxGet, IndexGet, PriceGet, PriceRecord, PriceRefresh},
    memory::{DecisionList, DecisionRecordCap, ReportCreate, ReportGet, ReportList},
    performance::{IncomeGet, NetworthChangeGet, PerformanceGet},
    portfolio::{NetworthGet, NetworthHistory, PositionList},
    price_history::PriceHistoryImport,
    quality::DataQualityGet,
    risk::{
        ConcentrationGet, ExposureGet, LiquidityGet, RiskHistoryGet, StressScenarioUpsert,
        StressTestRun,
    },
    routines::{AlertAck, AlertList, RoutineList, RoutineRun},
    scenarios::{ScenarioCreate, ScenarioDiff, ScenarioDiscard, ScenarioList},
    tax::{
        TaxCarryforwardSet, TaxDarfList, TaxEstimate, TaxMonthGet, TaxPaymentRecordCap,
        TaxRulesGet, TaxYearGet,
    },
    valuation::{ValuationList, ValuationRecord},
};
use crate::context::{Actor, CallOptions, Ctx, TokenProfile};
use crate::error::AppError;
use crate::executor::AppService;
use crate::ports::{MarketRefreshPort, Store, StoreRead, StoreWrite};

/// Classification of a capability determining transaction, audit, dry-run, and confirmation behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Leitura somente; sem auditoria e permitida em todos os perfis de token.
    Read,
    /// Escrita reversível; auditada, aceita `dry_run` e `idempotency_key`.
    Reversible,
    /// Escrita sensível; exige `confirm: true` e `reason` não vazio, bloqueada em `unattended` e `read_only`.
    Sensitive,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Reversible => "reversible",
            Self::Sensitive => "sensitive",
        }
    }

    pub fn is_write(self) -> bool {
        !matches!(self, Self::Read)
    }
}

/// Toolset grouping exposed to MCP configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Toolset {
    /// Contexto, cadastro, lançamentos, patrimônio e auditoria.
    Core,
    /// Cotações, índices de mercado e câmbio PTAX.
    Market,
    /// Documentos de origem, importadores determinísticos e lotes em conferência.
    Import,
    /// Política de investimentos, alocação, simulações, fluxo de caixa, decisões e relatórios.
    Allocation,
    /// Rotinas determinísticas e alertas.
    Routines,
    /// Exposição, concentração, liquidez, estresse, histórico de risco, metas, projeções e cenários.
    Risk,
    /// Apuração mensal, DARFs, estimativa de imposto e relatório anual.
    Tax,
    /// Conexões só de leitura: saldos das carteiras na rede e da conta da Coinbase.
    Connections,
}

/// MCP protocol annotations derived from each capability's metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityAnnotations {
    pub title: &'static str,
    pub read_only_hint: bool,
    pub destructive_hint: bool,
    pub idempotent_hint: bool,
    pub open_world_hint: bool,
}

/// Complete static + JSON Schema metadata describing a registered capability.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityMeta {
    pub name: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub level: Level,
    pub toolset: Toolset,
    pub phase: u8,
    pub http: bool,
    pub open_world_hint: bool,
    /// Accepts the `scenario` parameter (runs on the scenario copy).
    pub scenario: bool,
    pub input_schema: Value,
    pub output_schema: Value,
    pub annotations: CapabilityAnnotations,
}

/// Output produced by a write capability inside a transaction, paired with its typed [`AuditEffect`].
#[derive(Debug, Clone)]
pub struct WriteOutcome<O> {
    pub output: O,
    pub effect: AuditEffect,
    pub undoes_id: Option<i64>,
    pub restore_point: Option<String>,
}

impl<O> WriteOutcome<O> {
    pub fn new(output: O, effect: AuditEffect) -> Self {
        Self {
            output,
            effect,
            undoes_id: None,
            restore_point: None,
        }
    }

    pub fn with_undoes_id(mut self, undoes_id: i64) -> Self {
        self.undoes_id = Some(undoes_id);
        self
    }

    pub fn with_restore_point(mut self, name: impl Into<String>) -> Self {
        self.restore_point = Some(name.into());
        self
    }
}

/// Boxed asynchronous future returned by [`Capability::prepare_write`].
pub type PreparedFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Box<dyn Any + Send>, AppError>> + Send + 'a>>;

/// Future returned by [`Capability::prepare_read`]: `None` runs the plain [`Capability::run_read`].
pub type PreparedReadFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Option<Box<dyn Any + Send>>, AppError>> + Send + 'a>>;

/// Unified definition of a PFIP platform capability.
///
/// Every MCP tool and HTTP endpoint is generated from this single source of truth.
pub trait Capability: Send + Sync + 'static {
    const NAME: &'static str;
    const TITLE: &'static str;
    const DESCRIPTION: &'static str;
    const LEVEL: Level;
    const TOOLSET: Toolset;
    const PHASE: u8;
    const HTTP: bool = true;
    const IDEMPOTENT_HINT: bool = matches!(Self::LEVEL, Level::Read);
    const OPEN_WORLD_HINT: bool = false;
    /// Accepts the `scenario` parameter (`fase-6-risco-e-projecoes.md`, section 2.10). The
    /// `scenario_*` tools, routines, alerts, the quote collection and restore points do not.
    const SCENARIO: bool = true;

    type Input: Serialize + DeserializeOwned + JsonSchema + Send + Sync + 'static;
    type Output: Serialize + DeserializeOwned + JsonSchema + Send + Sync + 'static;

    /// Extracts common execution options (`dry_run`, `idempotency_key`, `confirm`, `reason`, `as_of`).
    fn call_options(_input: &Self::Input) -> CallOptions {
        CallOptions::default()
    }

    /// Executes a read-only capability inside a consistent snapshot.
    fn run_read(
        _ctx: &Ctx,
        _store: &dyn StoreRead,
        _input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        Err(AppError::internal(
            "cap-read-unimplemented",
            format!(
                "Capacidade '{}' não é uma capacidade de leitura.",
                Self::NAME
            ),
        ))
    }

    /// Optional asynchronous preparation of a read, executed before the read snapshot is
    /// taken: an external read that writes nothing, such as `wallet_balance_get` with
    /// `refresh`. Returning `Some` runs [`Capability::run_read_with_prepared`] with it.
    fn prepare_read<'a>(
        _ctx: &'a Ctx,
        _store: &'a Arc<dyn Store>,
        _input: &'a Self::Input,
    ) -> PreparedReadFuture<'a> {
        Box::pin(async { Ok(None) })
    }

    /// Executes a read capability with the result of [`Capability::prepare_read`].
    fn run_read_with_prepared(
        ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
        _prepared: Box<dyn Any + Send>,
    ) -> Result<Self::Output, AppError> {
        Self::run_read(ctx, store, input)
    }

    /// Optional asynchronous preparation executed OUTSIDE the write transaction
    /// (used by external-call capabilities such as `price_refresh`).
    fn prepare_write<'a>(
        _ctx: &'a Ctx,
        _store: &'a Arc<dyn Store>,
        _market: &'a Arc<dyn MarketRefreshPort>,
        _input: &'a Self::Input,
    ) -> PreparedFuture<'a> {
        Box::pin(async { Ok(Box::new(()) as Box<dyn Any + Send>) })
    }

    /// Executes a write capability inside an atomic transaction.
    fn run_write(
        _ctx: &Ctx,
        _store: &mut dyn StoreWrite,
        _input: Self::Input,
    ) -> Result<WriteOutcome<Self::Output>, AppError> {
        Err(AppError::internal(
            "cap-write-unimplemented",
            format!(
                "Capacidade '{}' não é uma capacidade de escrita.",
                Self::NAME
            ),
        ))
    }

    /// Executes a write capability inside an atomic transaction with the payload
    /// produced by [`Self::prepare_write`]. Defaults to calling [`Self::run_write`].
    fn run_write_with_prepared(
        ctx: &Ctx,
        store: &mut dyn StoreWrite,
        input: Self::Input,
        _prepared: Box<dyn Any + Send>,
    ) -> Result<WriteOutcome<Self::Output>, AppError> {
        Self::run_write(ctx, store, input)
    }

    /// Sets `dry_run` and `audit_id` on the output after audit log insertion (no-op for reads).
    fn set_write_meta(_output: &mut Self::Output, _dry_run: bool, _audit_id: Option<i64>) {}

    /// Builds a human-readable Portuguese preview description of what a `Sensitive` capability
    /// would affect when called without confirmation.
    fn preview_confirmation(
        _ctx: &Ctx,
        _store: &dyn StoreRead,
        _input: &Self::Input,
    ) -> Result<String, AppError> {
        Ok(format!(
            "A execução de '{}' altera dados sensíveis e exige confirmação explícita.",
            Self::NAME
        ))
    }

    /// Generates [`CapabilityMeta`] including JSON Schemas for input and output types.
    fn meta() -> CapabilityMeta {
        let input_schema = serde_json::to_value(schemars::schema_for!(Self::Input))
            .expect("input JSON schema serialization never fails");
        let mut output_schema = serde_json::to_value(schemars::schema_for!(Self::Output))
            .expect("output JSON schema serialization never fails");
        let mut input_schema = input_schema;
        if Self::SCENARIO {
            inject_scenario_schema(&mut input_schema, &mut output_schema);
        }
        CapabilityMeta {
            name: Self::NAME,
            title: Self::TITLE,
            description: Self::DESCRIPTION,
            level: Self::LEVEL,
            toolset: Self::TOOLSET,
            phase: Self::PHASE,
            http: Self::HTTP,
            open_world_hint: Self::OPEN_WORLD_HINT,
            scenario: Self::SCENARIO,
            input_schema,
            output_schema,
            annotations: CapabilityAnnotations {
                title: Self::TITLE,
                read_only_hint: Self::LEVEL == Level::Read,
                destructive_hint: Self::LEVEL == Level::Sensitive,
                idempotent_hint: Self::IDEMPOTENT_HINT,
                open_world_hint: Self::OPEN_WORLD_HINT,
            },
        }
    }
}

/// Adds the optional `scenario` parameter to the input schema and the `scenario` tag to the
/// output schema of a capability that runs on scenario copies.
fn inject_scenario_schema(input: &mut Value, output: &mut Value) {
    if let Some(props) = input.get_mut("properties").and_then(Value::as_object_mut) {
        props.insert(
            "scenario".to_string(),
            serde_json::json!({
                "description": "Cenário \"e se\" (id de `scenario_list`) em que a chamada opera, numa cópia isolada dos dados. Omitido: os dados reais.",
                "type": ["integer", "null"],
                "format": "int64"
            }),
        );
    }
    if let Some(props) = output.get_mut("properties").and_then(Value::as_object_mut) {
        props.insert(
            "scenario".to_string(),
            serde_json::json!({
                "description": "Presente quando a chamada operou num cenário: `{ id, name }`.",
                "type": ["object", "null"],
                "properties": {
                    "id": { "type": "integer", "format": "int64" },
                    "name": { "type": "string" }
                }
            }),
        );
    }
}

/// Removes and parses the `scenario` key of a JSON input.
fn take_scenario(input: &mut Value) -> Result<Option<i64>, AppError> {
    let Some(raw) = input.as_object_mut().and_then(|m| m.remove("scenario")) else {
        return Ok(None);
    };
    match raw {
        Value::Null => Ok(None),
        Value::Number(n) if n.as_i64().is_some() => Ok(n.as_i64()),
        other => Err(AppError::validation(
            "scenario",
            format!("O cenário precisa ser o id inteiro de um cenário; recebido {other}."),
            "Use o `id` devolvido por `scenario_list` ou `scenario_create`.",
        )),
    }
}

pub(crate) type JsonInvokeFn = Box<
    dyn for<'a> Fn(
            &'a AppService,
            Actor,
            TokenProfile,
            Value,
        ) -> Pin<Box<dyn Future<Output = Result<Value, AppError>> + Send + 'a>>
        + Send
        + Sync,
>;

/// Registry of all available PFIP capabilities, preserving canonical catalog order.
pub struct CapabilityRegistry {
    ordered: Vec<CapabilityMeta>,
    by_name: HashMap<&'static str, usize>,
    invokers: HashMap<&'static str, JsonInvokeFn>,
}

impl CapabilityRegistry {
    /// Builds the complete Phase 0 capability registry containing all 22 foundation capabilities.
    pub fn phase0() -> Self {
        let mut reg = Self {
            ordered: Vec::with_capacity(22),
            by_name: HashMap::with_capacity(22),
            invokers: HashMap::with_capacity(22),
        };

        // 1-3: Context
        reg.register::<OverviewGet>();
        reg.register::<SchemaGet>();
        reg.register::<SqlQuery>();
        // 4-5: Institutions
        reg.register::<InstitutionList>();
        reg.register::<InstitutionUpsert>();
        // 6-7: Accounts
        reg.register::<AccountList>();
        reg.register::<AccountUpsert>();
        // 8-10: Assets
        reg.register::<AssetSearch>();
        reg.register::<AssetGet>();
        reg.register::<AssetUpsert>();
        // 11-14: Ledger entries
        reg.register::<EntryList>();
        reg.register::<EntryRecord>();
        reg.register::<EntryUpdate>();
        reg.register::<EntryVoid>();
        // 15-16: Valuations
        reg.register::<ValuationRecord>();
        reg.register::<ValuationList>();
        // 17-18: Portfolio
        reg.register::<NetworthGet>();
        reg.register::<PositionList>();
        // 19-22: Audit & Restore points
        reg.register::<AuditList>();
        reg.register::<AuditUndo>();
        reg.register::<RestorePointCreate>();
        reg.register::<RestorePointList>();

        reg
    }

    /// Builds the complete Phase 0 + Phase 1 capability registry containing all 31 capabilities,
    /// ordered canonically matching `docs/ia/ferramentas.md`.
    pub fn phase1() -> Self {
        let mut reg = Self {
            ordered: Vec::with_capacity(31),
            by_name: HashMap::with_capacity(31),
            invokers: HashMap::with_capacity(31),
        };

        // Context (4)
        reg.register::<OverviewGet>();
        reg.register::<DataQualityGet>();
        reg.register::<SchemaGet>();
        reg.register::<SqlQuery>();
        // Registry / Cadastro (9)
        reg.register::<InstitutionList>();
        reg.register::<InstitutionUpsert>();
        reg.register::<AccountList>();
        reg.register::<AccountUpsert>();
        reg.register::<AssetSearch>();
        reg.register::<AssetGet>();
        reg.register::<AssetUpsert>();
        reg.register::<AllocationClassList>();
        reg.register::<AllocationClassUpsert>();
        // Ledger entries & Valuations (6)
        reg.register::<EntryList>();
        reg.register::<EntryRecord>();
        reg.register::<EntryUpdate>();
        reg.register::<EntryVoid>();
        reg.register::<ValuationRecord>();
        reg.register::<ValuationList>();
        // Portfolio / Patrimônio (3)
        reg.register::<NetworthGet>();
        reg.register::<PositionList>();
        reg.register::<NetworthHistory>();
        // Market data (5)
        reg.register::<PriceGet>();
        reg.register::<PriceRecord>();
        reg.register::<PriceRefresh>();
        reg.register::<IndexGet>();
        reg.register::<FxGet>();
        // Audit & Restore points (4)
        reg.register::<AuditList>();
        reg.register::<AuditUndo>();
        reg.register::<RestorePointCreate>();
        reg.register::<RestorePointList>();

        reg
    }

    /// Builds the complete Phase 0 + Phase 1 + Phase 2 capability registry containing all 41 capabilities,
    /// ordered canonically matching `docs/ia/ferramentas.md`.
    pub fn phase2() -> Self {
        let mut reg = Self {
            ordered: Vec::with_capacity(41),
            by_name: HashMap::with_capacity(41),
            invokers: HashMap::with_capacity(41),
        };

        // Context (5)
        reg.register::<OverviewGet>();
        reg.register::<DataQualityGet>();
        reg.register::<SchemaGet>();
        reg.register::<SqlQuery>();
        reg.register::<SearchText>();
        // Registry / Cadastro (9)
        reg.register::<InstitutionList>();
        reg.register::<InstitutionUpsert>();
        reg.register::<AccountList>();
        reg.register::<AccountUpsert>();
        reg.register::<AssetSearch>();
        reg.register::<AssetGet>();
        reg.register::<AssetUpsert>();
        reg.register::<AllocationClassList>();
        reg.register::<AllocationClassUpsert>();
        // Ledger entries & Valuations (6)
        reg.register::<EntryList>();
        reg.register::<EntryRecord>();
        reg.register::<EntryUpdate>();
        reg.register::<EntryVoid>();
        reg.register::<ValuationRecord>();
        reg.register::<ValuationList>();
        // Portfolio / Patrimônio (3)
        reg.register::<NetworthGet>();
        reg.register::<PositionList>();
        reg.register::<NetworthHistory>();
        // Market data (5)
        reg.register::<PriceGet>();
        reg.register::<PriceRecord>();
        reg.register::<PriceRefresh>();
        reg.register::<IndexGet>();
        reg.register::<FxGet>();
        // Documents & Import (9)
        reg.register::<DocumentRegister>();
        reg.register::<DocumentList>();
        reg.register::<ImportRun>();
        reg.register::<ImportBatchCreate>();
        reg.register::<ImportBatchAddEntries>();
        reg.register::<ImportBatchGet>();
        reg.register::<ImportBatchList>();
        reg.register::<ImportBatchCommit>();
        reg.register::<ImportBatchDiscard>();
        // Audit & Restore points (4)
        reg.register::<AuditList>();
        reg.register::<AuditUndo>();
        reg.register::<RestorePointCreate>();
        reg.register::<RestorePointList>();

        reg
    }

    /// Builds the complete Phase 0 + Phase 1 + Phase 2 + Phase 3 capability registry containing
    /// all 53 capabilities, ordered canonically matching `docs/ia/ferramentas.md`.
    pub fn phase3() -> Self {
        let mut reg = Self {
            ordered: Vec::with_capacity(53),
            by_name: HashMap::with_capacity(53),
            invokers: HashMap::with_capacity(53),
        };

        // Context (5)
        reg.register::<OverviewGet>();
        reg.register::<DataQualityGet>();
        reg.register::<SchemaGet>();
        reg.register::<SqlQuery>();
        reg.register::<SearchText>();
        // Registry / Cadastro (9)
        reg.register::<InstitutionList>();
        reg.register::<InstitutionUpsert>();
        reg.register::<AccountList>();
        reg.register::<AccountUpsert>();
        reg.register::<AssetSearch>();
        reg.register::<AssetGet>();
        reg.register::<AssetUpsert>();
        reg.register::<AllocationClassList>();
        reg.register::<AllocationClassUpsert>();
        // Ledger entries & Valuations (6)
        reg.register::<EntryList>();
        reg.register::<EntryRecord>();
        reg.register::<EntryUpdate>();
        reg.register::<EntryVoid>();
        reg.register::<ValuationRecord>();
        reg.register::<ValuationList>();
        // Portfolio / Patrimônio (3)
        reg.register::<NetworthGet>();
        reg.register::<PositionList>();
        reg.register::<NetworthHistory>();
        // Market data (5)
        reg.register::<PriceGet>();
        reg.register::<PriceRecord>();
        reg.register::<PriceRefresh>();
        reg.register::<IndexGet>();
        reg.register::<FxGet>();
        // Documents & Import (9)
        reg.register::<DocumentRegister>();
        reg.register::<DocumentList>();
        reg.register::<ImportRun>();
        reg.register::<ImportBatchCreate>();
        reg.register::<ImportBatchAddEntries>();
        reg.register::<ImportBatchGet>();
        reg.register::<ImportBatchList>();
        reg.register::<ImportBatchCommit>();
        reg.register::<ImportBatchDiscard>();
        // Allocation, Cashflow, Decisions & Reports (12)
        reg.register::<PolicyGet>();
        reg.register::<PolicySet>();
        reg.register::<AllocationGet>();
        reg.register::<ContributionSimulate>();
        reg.register::<RebalanceSimulate>();
        reg.register::<CashflowRecord>();
        reg.register::<CashflowGet>();
        reg.register::<DecisionRecordCap>();
        reg.register::<DecisionList>();
        reg.register::<ReportCreate>();
        reg.register::<ReportList>();
        reg.register::<ReportGet>();
        // Audit & Restore points (4)
        reg.register::<AuditList>();
        reg.register::<AuditUndo>();
        reg.register::<RestorePointCreate>();
        reg.register::<RestorePointList>();

        reg
    }

    /// Builds the complete Phase 0 to Phase 4 capability registry containing
    /// all 57 capabilities, ordered canonically matching `docs/ia/ferramentas.md`.
    pub fn phase4() -> Self {
        let mut reg = Self {
            ordered: Vec::with_capacity(57),
            by_name: HashMap::with_capacity(57),
            invokers: HashMap::with_capacity(57),
        };

        // Context (5)
        reg.register::<OverviewGet>();
        reg.register::<DataQualityGet>();
        reg.register::<SchemaGet>();
        reg.register::<SqlQuery>();
        reg.register::<SearchText>();
        // Registry / Cadastro (9)
        reg.register::<InstitutionList>();
        reg.register::<InstitutionUpsert>();
        reg.register::<AccountList>();
        reg.register::<AccountUpsert>();
        reg.register::<AssetSearch>();
        reg.register::<AssetGet>();
        reg.register::<AssetUpsert>();
        reg.register::<AllocationClassList>();
        reg.register::<AllocationClassUpsert>();
        // Ledger entries & Valuations (6)
        reg.register::<EntryList>();
        reg.register::<EntryRecord>();
        reg.register::<EntryUpdate>();
        reg.register::<EntryVoid>();
        reg.register::<ValuationRecord>();
        reg.register::<ValuationList>();
        // Portfolio / Patrimônio (6)
        reg.register::<NetworthGet>();
        reg.register::<PositionList>();
        reg.register::<NetworthHistory>();
        reg.register::<NetworthChangeGet>();
        reg.register::<PerformanceGet>();
        reg.register::<IncomeGet>();
        // Market data (6)
        reg.register::<PriceGet>();
        reg.register::<PriceRecord>();
        reg.register::<PriceRefresh>();
        reg.register::<PriceHistoryImport>();
        reg.register::<IndexGet>();
        reg.register::<FxGet>();
        // Documents & Import (9)
        reg.register::<DocumentRegister>();
        reg.register::<DocumentList>();
        reg.register::<ImportRun>();
        reg.register::<ImportBatchCreate>();
        reg.register::<ImportBatchAddEntries>();
        reg.register::<ImportBatchGet>();
        reg.register::<ImportBatchList>();
        reg.register::<ImportBatchCommit>();
        reg.register::<ImportBatchDiscard>();
        // Allocation, Cashflow, Decisions & Reports (12)
        reg.register::<PolicyGet>();
        reg.register::<PolicySet>();
        reg.register::<AllocationGet>();
        reg.register::<ContributionSimulate>();
        reg.register::<RebalanceSimulate>();
        reg.register::<CashflowRecord>();
        reg.register::<CashflowGet>();
        reg.register::<DecisionRecordCap>();
        reg.register::<DecisionList>();
        reg.register::<ReportCreate>();
        reg.register::<ReportList>();
        reg.register::<ReportGet>();
        // Audit & Restore points (4)
        reg.register::<AuditList>();
        reg.register::<AuditUndo>();
        reg.register::<RestorePointCreate>();
        reg.register::<RestorePointList>();

        reg
    }

    /// Phase 5 registry: Phase 4 plus alerts and routines (61 capabilities).
    pub fn phase5() -> Self {
        let mut reg = Self {
            ordered: Vec::with_capacity(61),
            by_name: HashMap::with_capacity(61),
            invokers: HashMap::with_capacity(61),
        };

        // Context (5)
        reg.register::<OverviewGet>();
        reg.register::<DataQualityGet>();
        reg.register::<SchemaGet>();
        reg.register::<SqlQuery>();
        reg.register::<SearchText>();
        // Registry / Cadastro (9)
        reg.register::<InstitutionList>();
        reg.register::<InstitutionUpsert>();
        reg.register::<AccountList>();
        reg.register::<AccountUpsert>();
        reg.register::<AssetSearch>();
        reg.register::<AssetGet>();
        reg.register::<AssetUpsert>();
        reg.register::<AllocationClassList>();
        reg.register::<AllocationClassUpsert>();
        // Ledger entries & Valuations (6)
        reg.register::<EntryList>();
        reg.register::<EntryRecord>();
        reg.register::<EntryUpdate>();
        reg.register::<EntryVoid>();
        reg.register::<ValuationRecord>();
        reg.register::<ValuationList>();
        // Portfolio / Patrimônio (6)
        reg.register::<NetworthGet>();
        reg.register::<PositionList>();
        reg.register::<NetworthHistory>();
        reg.register::<NetworthChangeGet>();
        reg.register::<PerformanceGet>();
        reg.register::<IncomeGet>();
        // Market data (6)
        reg.register::<PriceGet>();
        reg.register::<PriceRecord>();
        reg.register::<PriceRefresh>();
        reg.register::<PriceHistoryImport>();
        reg.register::<IndexGet>();
        reg.register::<FxGet>();
        // Documents & Import (9)
        reg.register::<DocumentRegister>();
        reg.register::<DocumentList>();
        reg.register::<ImportRun>();
        reg.register::<ImportBatchCreate>();
        reg.register::<ImportBatchAddEntries>();
        reg.register::<ImportBatchGet>();
        reg.register::<ImportBatchList>();
        reg.register::<ImportBatchCommit>();
        reg.register::<ImportBatchDiscard>();
        // Allocation, Cashflow, Decisions & Reports (12)
        reg.register::<PolicyGet>();
        reg.register::<PolicySet>();
        reg.register::<AllocationGet>();
        reg.register::<ContributionSimulate>();
        reg.register::<RebalanceSimulate>();
        reg.register::<CashflowRecord>();
        reg.register::<CashflowGet>();
        reg.register::<DecisionRecordCap>();
        reg.register::<DecisionList>();
        reg.register::<ReportCreate>();
        reg.register::<ReportList>();
        reg.register::<ReportGet>();
        // Audit & Restore points (4)
        reg.register::<AuditList>();
        reg.register::<AuditUndo>();
        reg.register::<RestorePointCreate>();
        reg.register::<RestorePointList>();
        // Routines & alerts (4)
        reg.register::<AlertList>();
        reg.register::<AlertAck>();
        reg.register::<RoutineList>();
        reg.register::<RoutineRun>();

        reg
    }

    /// Phase 6 registry: Phase 5 plus risk, goals, projections and scenarios (74 capabilities).
    pub fn phase6() -> Self {
        let mut reg = Self {
            ordered: Vec::with_capacity(74),
            by_name: HashMap::with_capacity(74),
            invokers: HashMap::with_capacity(74),
        };

        // Context (5)
        reg.register::<OverviewGet>();
        reg.register::<DataQualityGet>();
        reg.register::<SchemaGet>();
        reg.register::<SqlQuery>();
        reg.register::<SearchText>();
        // Registry / Cadastro (9)
        reg.register::<InstitutionList>();
        reg.register::<InstitutionUpsert>();
        reg.register::<AccountList>();
        reg.register::<AccountUpsert>();
        reg.register::<AssetSearch>();
        reg.register::<AssetGet>();
        reg.register::<AssetUpsert>();
        reg.register::<AllocationClassList>();
        reg.register::<AllocationClassUpsert>();
        // Ledger entries & Valuations (6)
        reg.register::<EntryList>();
        reg.register::<EntryRecord>();
        reg.register::<EntryUpdate>();
        reg.register::<EntryVoid>();
        reg.register::<ValuationRecord>();
        reg.register::<ValuationList>();
        // Portfolio / Patrimônio (6)
        reg.register::<NetworthGet>();
        reg.register::<PositionList>();
        reg.register::<NetworthHistory>();
        reg.register::<NetworthChangeGet>();
        reg.register::<PerformanceGet>();
        reg.register::<IncomeGet>();
        // Market data (6)
        reg.register::<PriceGet>();
        reg.register::<PriceRecord>();
        reg.register::<PriceRefresh>();
        reg.register::<PriceHistoryImport>();
        reg.register::<IndexGet>();
        reg.register::<FxGet>();
        // Documents & Import (9)
        reg.register::<DocumentRegister>();
        reg.register::<DocumentList>();
        reg.register::<ImportRun>();
        reg.register::<ImportBatchCreate>();
        reg.register::<ImportBatchAddEntries>();
        reg.register::<ImportBatchGet>();
        reg.register::<ImportBatchList>();
        reg.register::<ImportBatchCommit>();
        reg.register::<ImportBatchDiscard>();
        // Allocation, Cashflow, Decisions & Reports (12)
        reg.register::<PolicyGet>();
        reg.register::<PolicySet>();
        reg.register::<AllocationGet>();
        reg.register::<ContributionSimulate>();
        reg.register::<RebalanceSimulate>();
        reg.register::<CashflowRecord>();
        reg.register::<CashflowGet>();
        reg.register::<DecisionRecordCap>();
        reg.register::<DecisionList>();
        reg.register::<ReportCreate>();
        reg.register::<ReportList>();
        reg.register::<ReportGet>();
        // Audit & Restore points (4)
        reg.register::<AuditList>();
        reg.register::<AuditUndo>();
        reg.register::<RestorePointCreate>();
        reg.register::<RestorePointList>();
        // Routines & alerts (4)
        reg.register::<AlertList>();
        reg.register::<AlertAck>();
        reg.register::<RoutineList>();
        reg.register::<RoutineRun>();
        // Risk, goals, projections and scenarios (13)
        reg.register::<ExposureGet>();
        reg.register::<ConcentrationGet>();
        reg.register::<LiquidityGet>();
        reg.register::<StressTestRun>();
        reg.register::<StressScenarioUpsert>();
        reg.register::<RiskHistoryGet>();
        reg.register::<GoalList>();
        reg.register::<GoalUpsert>();
        reg.register::<ProjectionRun>();
        reg.register::<ScenarioCreate>();
        reg.register::<ScenarioList>();
        reg.register::<ScenarioDiff>();
        reg.register::<ScenarioDiscard>();

        reg
    }

    /// Registers the Phase 7 catalog: the 74 capabilities of Phase 6 plus the 7 of taxes.
    pub fn phase7() -> Self {
        let mut reg = Self::phase6();
        // Taxes (7)
        reg.register::<TaxMonthGet>();
        reg.register::<TaxDarfList>();
        reg.register::<TaxPaymentRecordCap>();
        reg.register::<TaxCarryforwardSet>();
        reg.register::<TaxEstimate>();
        reg.register::<TaxYearGet>();
        reg.register::<TaxRulesGet>();
        reg
    }

    pub fn phase8() -> Self {
        let mut reg = Self::phase7();
        // Connections (2)
        reg.register::<WalletBalanceGet>();
        reg.register::<ConnectionList>();
        reg
    }

    pub fn phase9() -> Self {
        let mut reg = Self::phase8();
        // Open Finance (1), from the correction of section 2.12.
        reg.register::<PluggyInvestmentLink>();
        reg
    }

    /// Returns the active capability registry for the current implementation phase (Phase 9: 84 capabilities).
    pub fn current() -> Self {
        Self::phase9()
    }

    fn register<C: Capability>(&mut self) {
        let meta = C::meta();
        // A tool without the routing may still have its own `scenario` field (`scenario_diff`).
        let own_scenario_field = !C::SCENARIO
            && meta
                .input_schema
                .get("properties")
                .and_then(|p| p.get("scenario"))
                .is_some();
        let idx = self.ordered.len();
        self.by_name.insert(C::NAME, idx);
        self.ordered.push(meta);
        self.invokers.insert(
            C::NAME,
            Box::new(move |service, actor, profile, mut raw_input| {
                Box::pin(async move {
                    let scenario_id = if C::SCENARIO {
                        take_scenario(&mut raw_input)?
                    } else {
                        if !own_scenario_field
                            && raw_input.get("scenario").is_some_and(|v| !v.is_null())
                        {
                            return Err(AppError::not_supported(
                                Some("scenario"),
                                format!(
                                    "'{}' não opera em cenários: rotinas, alertas, coleta de cotações, pontos de restauração e as ferramentas scenario_* usam só os dados reais.",
                                    C::NAME
                                ),
                                "Repita a chamada sem `scenario`.",
                            ));
                        }
                        None
                    };
                    let parsed: C::Input = serde_json::from_value(raw_input).map_err(|err| {
                        AppError::validation(
                            "input",
                            format!("Entrada inválida para '{}': {err}", C::NAME),
                            "Verifique os tipos, campos obrigatórios e formatos esperados no esquema da ferramenta.",
                        )
                    })?;
                    let serialize = |out: &C::Output| {
                        serde_json::to_value(out).map_err(|err| {
                            AppError::internal(
                                "serialize-output",
                                format!("Falha ao serializar saída de '{}': {err}", C::NAME),
                            )
                        })
                    };
                    match scenario_id {
                        None => {
                            let out = service.execute::<C>(actor, profile, parsed).await?;
                            serialize(&out)
                        }
                        Some(id) => {
                            let (record, out) = service
                                .execute_in_scenario::<C>(id, actor, profile, parsed)
                                .await?;
                            let mut value = serialize(&out)?;
                            if let Value::Object(map) = &mut value {
                                map.insert(
                                    "scenario".to_string(),
                                    serde_json::json!({ "id": record.id, "name": record.name }),
                                );
                            }
                            Ok(value)
                        }
                    }
                })
            }),
        );
    }

    /// Returns all registered capabilities in canonical order.
    pub fn list(&self) -> &[CapabilityMeta] {
        &self.ordered
    }

    /// Looks up capability metadata by exact snake_case name.
    pub fn get(&self, name: &str) -> Option<&CapabilityMeta> {
        self.by_name.get(name).map(|&idx| &self.ordered[idx])
    }

    /// Number of registered capabilities.
    pub fn len(&self) -> usize {
        self.ordered.len()
    }

    /// Returns `true` if no capabilities are registered.
    pub fn is_empty(&self) -> bool {
        self.ordered.is_empty()
    }

    pub(crate) fn invoker(&self, name: &str) -> Option<&JsonInvokeFn> {
        self.invokers.get(name)
    }
}

impl Default for CapabilityRegistry {
    fn default() -> Self {
        Self::current()
    }
}
