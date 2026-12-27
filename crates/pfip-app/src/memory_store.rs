use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use jiff::civil::Date;
use pfip_domain::{
    Account, AlertStatus, AllocationClass, Asset, AssetKind, AssetKindClass, Currency, FxRate,
    Goal, GoalStatus, Holding, Holiday, IndexValue, Institution, LedgerEntry, Lot,
    NewWalletReading, PortfolioSnapshot, Position, Price, ReprocessedState, SnapshotPosition,
    Valuation, WalletReading,
};
use pfip_tax::AssessmentRow;
use rust_decimal::Decimal;
use serde_json::{Value, json};

use crate::error::AppError;
use crate::ports::{
    AccountFilter, AlertFilter, AlertRecord, AllocationPolicyRecord, AllocationPolicyStatus,
    ApiToken, AssetFilter, AuditEntry, AuditFilter, BoxedResult, CashflowMonthRecord,
    DashboardLoginCodeRecord, DashboardSessionRecord, DecisionFilter, DecisionRecord,
    DocumentFilter, DocumentRecord, DocumentWithContent, EntryFilter, FxFilter, IdempotencyRecord,
    ImportBatchFilter, ImportBatchRecord, ImportDeclaredPositionRecord, ImportEntryRecord,
    IndexFilter, InsertLedgerEntry, InstitutionFilter, MarketUsageRecord, NewAccount, NewAlert,
    NewAllocationPolicy, NewApiToken, NewAsset, NewAuditEntry, NewDecision, NewDocument, NewGoal,
    NewImportBatch, NewImportDeclaredPosition, NewImportEntry, NewInstitution, NewNotification,
    NewReport, NewScenario, NewStressScenario, NewTaxCarryforward, NewTaxPayment, NewValuation,
    NotificationRecord, NotificationStatus, PolicyTargetRecord, PriceFilter, ReadFn, ReportFilter,
    ReportRecord, RestorePointInfo, RoutineRecord, RoutineRunRecord, ScenarioPort, ScenarioRecord,
    SchemaColumn, SchemaObject, SchemaObjectKind, SearchHit, SearchQuery, SettingRecord,
    SnapshotFilter, SqlQueryResult, Store, StoreRead, StoreWrite, StressScenarioRecord,
    TaxCarryforwardRecord, TaxPaymentRecord, UpdateAccount, UpdateAsset, UpdateInstitution,
    UpdateLedgerEntryFields, UpsertAllocationClass, UpsertCashflowMonth, UpsertFxRate,
    UpsertHoliday, UpsertIndexValue, UpsertPrice, ValuationFilter, WriteFn,
};
use crate::text::{build_search_snippet, normalize_pt_text};

#[derive(Debug, Clone, Default)]
struct InMemoryState {
    next_institution_id: i64,
    next_account_id: i64,
    next_asset_id: i64,
    next_entry_id: i64,
    next_valuation_id: i64,
    next_lot_id: i64,
    next_audit_id: i64,
    next_token_id: i64,
    next_allocation_class_id: i64,
    next_price_id: i64,
    next_routine_run_id: i64,
    next_dashboard_session_id: i64,
    next_document_id: i64,
    next_import_batch_id: i64,
    next_import_entry_id: i64,
    next_import_declared_position_id: i64,
    next_policy_id: i64,
    next_policy_target_id: i64,
    next_report_id: i64,
    next_decision_id: i64,
    next_alert_id: i64,
    next_notification_id: i64,

    institutions: BTreeMap<i64, Institution>,
    accounts: BTreeMap<i64, Account>,
    assets: BTreeMap<i64, Asset>,
    entries: BTreeMap<i64, LedgerEntry>,
    valuations: BTreeMap<i64, Valuation>,
    positions: Vec<Position>,
    holdings: Vec<Holding>,
    lots: Vec<Lot>,
    audit_log: BTreeMap<i64, AuditEntry>,
    idempotency_keys: BTreeMap<(String, String, String), IdempotencyRecord>,
    api_tokens: BTreeMap<i64, ApiToken>,
    settings: BTreeMap<String, SettingRecord>,
    restore_points: Vec<RestorePointInfo>,

    // Phase 1 state
    allocation_classes: BTreeMap<i64, AllocationClass>,
    asset_kind_classes: BTreeMap<AssetKind, i64>,
    asset_allocation_classes: BTreeMap<i64, i64>,
    prices: BTreeMap<(i64, Date), Price>,
    fx_rates: BTreeMap<(Currency, Date), FxRate>,
    index_values: BTreeMap<(String, Date), IndexValue>,
    holidays: BTreeMap<(String, Date), Holiday>,
    market_usage: BTreeMap<(String, String), MarketUsageRecord>,
    portfolio_snapshots: BTreeMap<Date, PortfolioSnapshot>,
    snapshot_positions: BTreeMap<Date, Vec<SnapshotPosition>>,
    routines: BTreeMap<String, RoutineRecord>,
    routine_runs: BTreeMap<i64, RoutineRunRecord>,
    dashboard_sessions: BTreeMap<i64, DashboardSessionRecord>,
    dashboard_login_codes: BTreeMap<String, DashboardLoginCodeRecord>,

    // Phase 2 state
    documents: BTreeMap<i64, DocumentWithContent>,
    import_batches: BTreeMap<i64, ImportBatchRecord>,
    import_entries: BTreeMap<i64, ImportEntryRecord>,
    import_declared_positions: BTreeMap<i64, ImportDeclaredPositionRecord>,
    entry_import_links: BTreeMap<i64, (i64, i64)>,

    // Phase 3 state
    policies: BTreeMap<i64, AllocationPolicyRecord>,
    cashflow_months: BTreeMap<String, CashflowMonthRecord>,
    reports: BTreeMap<i64, ReportRecord>,
    decisions: BTreeMap<i64, DecisionRecord>,

    // Phase 5 state
    alerts: BTreeMap<i64, AlertRecord>,
    notifications: BTreeMap<i64, NotificationRecord>,

    // Phase 6 state
    next_goal_id: i64,
    next_stress_scenario_id: i64,
    next_scenario_id: i64,
    goals: BTreeMap<i64, Goal>,
    stress_scenarios: BTreeMap<i64, StressScenarioRecord>,
    scenarios: BTreeMap<i64, ScenarioRecord>,
    asset_risk: BTreeMap<i64, Value>,

    // Phase 7 state
    next_tax_payment_id: i64,
    next_tax_carryforward_id: i64,
    tax_payments: BTreeMap<i64, TaxPaymentRecord>,
    tax_carryforwards: BTreeMap<i64, TaxCarryforwardRecord>,
    tax_assessments: Vec<AssessmentRow>,

    // Phase 8 state
    next_wallet_reading_id: i64,
    wallet_readings: BTreeMap<i64, WalletReading>,
}

/// Thread-safe, ACID-transactional in-memory [`Store`] for fast unit and integration tests.
///
/// Write transactions clone the inner snapshot, run the closure against the working copy,
/// and commit only when `!dry_run && result.is_ok()`.
#[derive(Debug)]
pub struct InMemoryStore {
    state: Mutex<InMemoryState>,
}

impl Default for InMemoryStore {
    fn default() -> Self {
        Self::new()
    }
}

impl InMemoryStore {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(InMemoryState::seeded()),
        }
    }

    /// An independent copy of the current state (the scenario copies of the tests).
    pub fn snapshot(&self) -> Self {
        Self {
            state: Mutex::new(
                self.state
                    .lock()
                    .expect("in-memory store mutex not poisoned")
                    .clone(),
            ),
        }
    }

    /// Runs a read on the calling thread.
    pub fn read_sync(&self, f: ReadFn) -> BoxedResult {
        let state = self
            .state
            .lock()
            .expect("in-memory store mutex not poisoned")
            .clone();
        f(&InMemoryTx { state })
    }
}

/// [`ScenarioPort`] over in-memory copies, for tests.
#[derive(Debug)]
pub struct InMemoryScenarioPort {
    main: Arc<InMemoryStore>,
    copies: Mutex<BTreeMap<String, Arc<InMemoryStore>>>,
}

impl InMemoryScenarioPort {
    pub fn new(main: Arc<InMemoryStore>) -> Self {
        Self {
            main,
            copies: Mutex::new(BTreeMap::new()),
        }
    }

    fn copy(&self, storage: &str) -> Result<Arc<InMemoryStore>, AppError> {
        self.copies
            .lock()
            .expect("scenario copies mutex not poisoned")
            .get(storage)
            .cloned()
            .ok_or_else(|| {
                AppError::not_found("A cópia deste cenário não existe mais.", Vec::new())
            })
    }
}

impl ScenarioPort for InMemoryScenarioPort {
    fn create_copy(&self, storage: &str) -> Result<(), AppError> {
        let mut copies = self
            .copies
            .lock()
            .expect("scenario copies mutex not poisoned");
        if copies.contains_key(storage) {
            return Err(AppError::internal(
                "scenario-exists",
                "Já existe uma cópia com este nome.",
            ));
        }
        copies.insert(storage.to_string(), Arc::new(self.main.snapshot()));
        Ok(())
    }

    fn open(&self, storage: &str) -> Result<Arc<dyn Store>, AppError> {
        Ok(self.copy(storage)? as Arc<dyn Store>)
    }

    fn read_sync(&self, storage: &str, f: ReadFn) -> BoxedResult {
        self.copy(storage)?.read_sync(f)
    }

    fn close(&self, _storage: &str) {}

    fn exists(&self, storage: &str) -> bool {
        self.copies
            .lock()
            .expect("scenario copies mutex not poisoned")
            .contains_key(storage)
    }

    fn delete(&self, storage: &str) -> Result<(), AppError> {
        self.copies
            .lock()
            .expect("scenario copies mutex not poisoned")
            .remove(storage);
        Ok(())
    }

    fn list(&self) -> Result<Vec<String>, AppError> {
        Ok(self
            .copies
            .lock()
            .expect("scenario copies mutex not poisoned")
            .keys()
            .cloned()
            .collect())
    }
}

struct InMemoryTx {
    state: InMemoryState,
}

impl InMemoryState {
    fn seeded() -> Self {
        let mut s = Self::default();

        // Seed default Phase 1 allocation classes matching migration 0002.
        let default_classes: [(&str, &str, i64, &[AssetKind]); 9] = [
            ("caixa", "Caixa", 1, &[AssetKind::Cash]),
            (
                "renda_fixa",
                "Renda fixa",
                2,
                &[
                    AssetKind::Treasury,
                    AssetKind::BankBond,
                    AssetKind::ExemptBond,
                    AssetKind::CorporateBond,
                    AssetKind::EtfFixedIncomeBr,
                ],
            ),
            (
                "acoes_br",
                "Ações Brasil",
                3,
                &[AssetKind::StockBr, AssetKind::EtfBr],
            ),
            (
                "fiis",
                "FIIs e Fiagros",
                4,
                &[AssetKind::Fii, AssetKind::Fiagro],
            ),
            (
                "exterior",
                "Exterior",
                5,
                &[
                    AssetKind::Bdr,
                    AssetKind::StockForeign,
                    AssetKind::EtfForeign,
                    AssetKind::Reit,
                ],
            ),
            ("cripto", "Criptoativos", 6, &[AssetKind::Crypto]),
            ("caixa_dolar", "Caixa em dólar", 7, &[AssetKind::Stablecoin]),
            ("previdencia", "Previdência", 8, &[AssetKind::Pension]),
            (
                "outros",
                "Outros",
                9,
                &[AssetKind::Fund, AssetKind::TradingBalance],
            ),
        ];

        for (code, name, sort_order, kinds) in default_classes {
            s.next_allocation_class_id += 1;
            let id = s.next_allocation_class_id;
            s.allocation_classes.insert(
                id,
                AllocationClass {
                    id,
                    code: code.to_string(),
                    name: name.to_string(),
                    sort_order,
                    archived: false,
                },
            );
            for &kind in kinds {
                s.asset_kind_classes.insert(kind, id);
            }
        }

        // Seed the 5 deterministic Phase 1 routines matching migration 0002.
        let default_routines = [
            ("price_refresh", "0 19 * * 1-5"),
            ("crypto_price_refresh", "0 21 * * *"),
            ("daily_snapshot", "30 21 * * *"),
            ("integrity_check", "0 3 * * 0"),
            ("backup", "0 2 * * *"),
        ];
        for (name, schedule) in default_routines {
            s.routines.insert(
                name.to_string(),
                RoutineRecord {
                    name: name.to_string(),
                    schedule: schedule.to_string(),
                    enabled: true,
                    config: json!({}),
                    last_run_at: None,
                    next_run_at: None,
                },
            );
        }

        // The 4 deterministic Phase 5 routines, matching migration 0006.
        let phase5_routines = [
            ("stale_data_check", "weekly sun 21:15", json!({})),
            (
                "drift_check",
                "daily 20:20",
                json!({ "depends_on": ["daily_snapshot"], "reopen_step_pp": "2" }),
            ),
            (
                "maturity_check",
                "weekly sun 21:30",
                json!({ "horizon_days": 30 }),
            ),
            ("month_close_ready", "monthly 1 08:00", json!({})),
            // Phase 6, matching migration 0007.
            (
                "risk_check",
                "daily 20:25",
                json!({ "depends_on": ["daily_snapshot"] }),
            ),
            // Phase 7, matching migration 0009.
            ("tax_month_assess", "monthly 5 08:00", json!({})),
            (
                "darf_due_reminder",
                "daily 09:00",
                json!({ "urgent_days": 7 }),
            ),
            // Phase 8, matching migration 0010.
            ("coinbase_sync", "daily 20:05", json!({ "overlap_days": 7 })),
            ("wallet_sync", "daily 20:10", json!({ "tolerance": "0" })),
            // Phase 9, matching migration 0011.
            (
                "pluggy_sync",
                "daily 20:12",
                json!({ "overlap_days": 7, "stale_days": 3, "consent_warning_days": 30 }),
            ),
        ];
        for (name, schedule, config) in phase5_routines {
            s.routines.insert(
                name.to_string(),
                RoutineRecord {
                    name: name.to_string(),
                    schedule: schedule.to_string(),
                    enabled: true,
                    config,
                    last_run_at: None,
                    next_run_at: None,
                },
            );
        }

        // The five stress examples of migration 0007, without percentages (Q-62).
        let examples = [
            (
                "Queda forte de bolsa",
                "Ações e FIIs brasileiros caem; exterior cai menos.",
            ),
            ("Disparada do dólar", "Câmbio sobe; ações brasileiras caem."),
            ("Queda do dólar", "Câmbio cai."),
            ("Alta de juros", "Taxa sobe; FIIs e ações caem."),
            ("Inverno cripto", "Criptoativos caem muito."),
        ];
        for (name, notes) in examples {
            s.next_stress_scenario_id += 1;
            let id = s.next_stress_scenario_id;
            s.stress_scenarios.insert(
                id,
                StressScenarioRecord {
                    id,
                    name: name.to_string(),
                    shocks: json!({}),
                    notes: Some(notes.to_string()),
                    builtin: true,
                    active: true,
                    created_at: "2026-12-08T00:00:00Z".to_string(),
                    updated_at: "2026-12-08T00:00:00Z".to_string(),
                },
            );
        }

        s
    }

    fn slice_page<T: Clone>(mut items: Vec<T>, limit: usize, offset: usize) -> Vec<T> {
        if offset >= items.len() {
            return Vec::new();
        }
        let end = if limit == 0 {
            items.len()
        } else {
            offset.saturating_add(limit).min(items.len())
        };
        items.drain(offset..end).collect()
    }
}

fn default_phase0_schema_metadata() -> Vec<SchemaObject> {
    let col = |name: &str, data_type: &str, nullable: bool, description: &str| SchemaColumn {
        name: name.to_string(),
        data_type: data_type.to_string(),
        nullable,
        description: description.to_string(),
        is_approx: name.ends_with("_approx"),
    };
    vec![
        SchemaObject {
            name: "institution".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Instituições financeiras, corretoras, exchanges e custódia própria."
                .to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único da instituição."),
                col("name", "TEXT", false, "Nome único da instituição."),
                col("kind", "TEXT", false, "Tipo da instituição."),
                col("country", "TEXT", false, "País (ISO 3166-1 alfa-2)."),
                col("created_at", "TEXT", false, "Instante UTC de criação."),
            ],
        },
        SchemaObject {
            name: "account".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Contas dentro de cada instituição.".to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único da conta."),
                col("institution_id", "INTEGER", false, "Instituição à qual pertence."),
                col("name", "TEXT", false, "Nome único da conta."),
                col("kind", "TEXT", false, "Tipo de conta."),
                col("tracking_mode", "TEXT", false, "Modo de acompanhamento: ledger ou balance."),
                col("jurisdiction", "TEXT", false, "Jurisdição fiscal: br ou foreign."),
                col("currency", "TEXT", false, "Moeda principal da conta."),
                col("status", "TEXT", false, "Situação da conta: active ou closed."),
            ],
        },
        SchemaObject {
            name: "asset".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Catálogo de ativos financeiros e bens patrimoniais.".to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único do ativo."),
                col("kind", "TEXT", false, "Tipo de ativo do sistema."),
                col("symbol", "TEXT", true, "Código de negociação, quando houver."),
                col("name", "TEXT", false, "Nome do ativo."),
                col("currency", "TEXT", false, "Moeda do ativo."),
                col("reserved", "BOOLEAN", false, "Marca de reserva fora da carteira investível."),
                col("status", "TEXT", false, "Situação: active ou inactive."),
            ],
        },
        SchemaObject {
            name: "ledger_entry".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Lançamentos (fonte da verdade imutável; nunca apagados, apenas anulados)."
                .to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único do lançamento."),
                col("account_id", "INTEGER", false, "Conta do lançamento."),
                col("date", "TEXT", false, "Data civil (AAAA-MM-DD)."),
                col("type", "TEXT", false, "Tipo do lançamento."),
                col("asset_id", "INTEGER", true, "Ativo movimentado."),
                col("quantity", "TEXT", true, "Quantidade em texto decimal exato."),
                col("quantity_approx", "REAL", true, "Aproximação REAL para ordenação/filtro."),
                col("net_amount", "TEXT", false, "Valor líquido em texto decimal exato."),
                col("net_amount_approx", "REAL", true, "Aproximação REAL para ordenação/filtro."),
                col("currency", "TEXT", false, "Moeda do valor."),
                col("voided_at", "TEXT", true, "Instante UTC da anulação, se anulado."),
            ],
        },
        SchemaObject {
            name: "valuation".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Valores declarados de posições numa data.".to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único."),
                col("account_id", "INTEGER", false, "Conta."),
                col("asset_id", "INTEGER", false, "Ativo."),
                col("date", "TEXT", false, "Data civil do valor declarado."),
                col("amount", "TEXT", false, "Valor em texto decimal exato."),
                col("amount_approx", "REAL", true, "Aproximação REAL para ordenação/filtro."),
                col("currency", "TEXT", false, "Moeda do valor."),
                col("source", "TEXT", false, "Origem do valor declarado."),
            ],
        },
        SchemaObject {
            name: "position".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Tabela derivada: quantidade atual por conta e ativo.".to_string(),
            columns: vec![
                col("account_id", "INTEGER", false, "Conta."),
                col("asset_id", "INTEGER", false, "Ativo."),
                col("quantity", "TEXT", false, "Quantidade exata em texto decimal."),
                col("quantity_approx", "REAL", true, "Aproximação REAL para ordenação/filtro."),
            ],
        },
        SchemaObject {
            name: "holding".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Tabela derivada: custo total e preço médio por ativo e jurisdição."
                .to_string(),
            columns: vec![
                col("asset_id", "INTEGER", false, "Ativo."),
                col("jurisdiction", "TEXT", false, "Jurisdição fiscal."),
                col("quantity", "TEXT", false, "Quantidade consolidada."),
                col("total_cost", "TEXT", false, "Custo total na moeda do ativo."),
                col("avg_price", "TEXT", false, "Preço médio na moeda do ativo."),
                col("total_cost_brl", "TEXT", false, "Custo total em reais."),
                col("avg_price_brl", "TEXT", false, "Preço médio em reais."),
            ],
        },
        SchemaObject {
            name: "lot".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Tabela derivada: lotes individuais de renda fixa.".to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador do lote."),
                col("account_id", "INTEGER", false, "Conta."),
                col("asset_id", "INTEGER", false, "Ativo."),
                col("origin_entry_id", "INTEGER", false, "Lançamento de origem."),
                col("date", "TEXT", false, "Data de aquisição."),
                col("initial_quantity", "TEXT", false, "Quantidade inicial."),
                col("remaining_quantity", "TEXT", false, "Quantidade remanescente."),
            ],
        },
        SchemaObject {
            name: "audit_log".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Trilha de auditoria imutável de todas as escritas.".to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador do registro de auditoria."),
                col("at", "TEXT", false, "Instante UTC da execução."),
                col("actor", "TEXT", false, "Autor da chamada."),
                col("capability", "TEXT", false, "Capacidade executada."),
                col("level", "TEXT", false, "Nível de escrita."),
            ],
        },
        SchemaObject {
            name: "v_entry".to_string(),
            kind: SchemaObjectKind::View,
            description: "Visão estável de lançamentos válidos (não anulados) com conta, instituição e ativo."
                .to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador do lançamento."),
                col("date", "TEXT", false, "Data civil."),
                col("type", "TEXT", false, "Tipo de lançamento."),
                col("account_name", "TEXT", false, "Nome da conta."),
                col("institution_name", "TEXT", false, "Nome da instituição."),
                col("asset_symbol", "TEXT", true, "Código do ativo."),
                col("net_amount", "TEXT", false, "Valor líquido exato."),
                col("net_amount_approx", "REAL", true, "Aproximação REAL para ordenação/filtro."),
            ],
        },
        SchemaObject {
            name: "v_position".to_string(),
            kind: SchemaObjectKind::View,
            description: "Visão estável de posições atuais com ativo, conta, instituição e preço médio."
                .to_string(),
            columns: vec![
                col("account_id", "INTEGER", false, "Conta."),
                col("account_name", "TEXT", false, "Nome da conta."),
                col("asset_id", "INTEGER", false, "Ativo."),
                col("asset_symbol", "TEXT", true, "Código do ativo."),
                col("quantity", "TEXT", false, "Quantidade exata."),
                col("quantity_approx", "REAL", true, "Aproximação REAL para ordenação/filtro."),
                col("avg_price_brl", "TEXT", true, "Preço médio em BRL."),
            ],
        },
        SchemaObject {
            name: "allocation_class".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Classes de alocação configuráveis do patrimônio.".to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único da classe."),
                col("code", "TEXT", false, "Código único da classe."),
                col("name", "TEXT", false, "Nome da classe."),
                col("sort_order", "INTEGER", false, "Ordem de exibição."),
                col("archived", "BOOLEAN", false, "Indica se está arquivada."),
            ],
        },
        SchemaObject {
            name: "price".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Cotações de fechamento e cotas de fundos por ativo e data.".to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único."),
                col("asset_id", "INTEGER", false, "Ativo."),
                col("date", "TEXT", false, "Data civil da cotação."),
                col("close", "TEXT", false, "Preço de fechamento exato."),
                col("close_approx", "REAL", true, "Aproximação REAL para ordenação/filtro."),
                col("currency", "TEXT", false, "Moeda da cotação."),
                col("source", "TEXT", false, "Fonte da cotação (manual ou fonte externa)."),
                col("suspect", "BOOLEAN", false, "Marca de cotação suspeita."),
            ],
        },
        SchemaObject {
            name: "fx_rate".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Taxas PTAX de compra e venda frente ao BRL.".to_string(),
            columns: vec![
                col("currency", "TEXT", false, "Moeda estrangeira."),
                col("date", "TEXT", false, "Data civil."),
                col("buy", "TEXT", false, "PTAX de compra exata."),
                col("sell", "TEXT", false, "PTAX de venda exata."),
                col("source", "TEXT", false, "Fonte."),
            ],
        },
        SchemaObject {
            name: "index_value".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Observações de índices de mercado (CDI, SELIC, IPCA, IGP-M, IBOV).".to_string(),
            columns: vec![
                col("index_code", "TEXT", false, "Código do índice."),
                col("date", "TEXT", false, "Data civil."),
                col("value", "TEXT", false, "Valor exato em texto decimal."),
                col("source", "TEXT", false, "Fonte."),
            ],
        },
        SchemaObject {
            name: "portfolio_snapshot".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Retratos diários consolidados do patrimônio.".to_string(),
            columns: vec![
                col("date", "TEXT", false, "Data civil do retrato."),
                col("net_worth_brl", "TEXT", false, "Patrimônio total exato em BRL."),
                col("net_worth_brl_approx", "REAL", true, "Aproximação REAL para ordenação/filtro."),
                col("investable_brl", "TEXT", false, "Carteira investível exata em BRL."),
                col("investable_brl_approx", "REAL", true, "Aproximação REAL para ordenação/filtro."),
            ],
        },
        SchemaObject {
            name: "v_price_latest".to_string(),
            kind: SchemaObjectKind::View,
            description: "Visão estável com a cotação mais recente de cada ativo.".to_string(),
            columns: vec![
                col("asset_id", "INTEGER", false, "Ativo."),
                col("date", "TEXT", false, "Data da cotação."),
                col("close", "TEXT", false, "Preço exato."),
                col("close_approx", "REAL", true, "Aproximação REAL para ordenação/filtro."),
            ],
        },
        SchemaObject {
            name: "v_networth_daily".to_string(),
            kind: SchemaObjectKind::View,
            description: "Visão estável da evolução diária do patrimônio.".to_string(),
            columns: vec![
                col("date", "TEXT", false, "Data civil."),
                col("net_worth_brl", "TEXT", false, "Patrimônio total exato em BRL."),
                col("net_worth_brl_approx", "REAL", true, "Aproximação REAL para ordenação/filtro."),
                col("investable_brl", "TEXT", false, "Carteira investível exata em BRL."),
            ],
        },
        SchemaObject {
            name: "v_allocation_daily".to_string(),
            kind: SchemaObjectKind::View,
            description: "Visão estável da distribuição diária por classe de alocação.".to_string(),
            columns: vec![
                col("date", "TEXT", false, "Data civil."),
                col("allocation_class_id", "INTEGER", true, "Classe de alocação."),
                col("value_brl", "TEXT", true, "Valor exato em BRL."),
                col("value_brl_approx", "REAL", true, "Aproximação REAL para ordenação/filtro."),
            ],
        },
        SchemaObject {
            name: "v_income".to_string(),
            kind: SchemaObjectKind::View,
            description: "Visão estável dos proventos e juros recebidos.".to_string(),
            columns: vec![
                col("entry_id", "INTEGER", false, "Lançamento."),
                col("date", "TEXT", false, "Data civil."),
                col("type", "TEXT", false, "Tipo do provento."),
                col("asset_id", "INTEGER", true, "Ativo pagador."),
                col("net_amount", "TEXT", false, "Valor líquido exato."),
            ],
        },
        SchemaObject {
            name: "document".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Documentos de origem originais (extratos, planilhas, PDFs) com conteúdo binário e texto extraído."
                .to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único do documento."),
                col("sha256", "TEXT", false, "Resumo SHA-256 único do arquivo."),
                col("filename", "TEXT", false, "Nome original do arquivo."),
                col("mime", "TEXT", false, "Tipo MIME."),
                col("size_bytes", "INTEGER", false, "Tamanho em bytes."),
                col("content", "BLOB", false, "Conteúdo binário original (nunca exposto em texto no sql_query)."),
                col("text", "TEXT", true, "Texto extraído para busca."),
                col("kind", "TEXT", false, "Classificação do documento."),
                col("account_id", "INTEGER", true, "Conta associada, quando única."),
            ],
        },
        SchemaObject {
            name: "import_batch".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Lotes em conferência de importação de documentos.".to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único do lote."),
                col("document_id", "INTEGER", false, "Documento de origem."),
                col("status", "TEXT", false, "Situação: draft, validated, committed, discarded ou reverted."),
                col("importer", "TEXT", true, "Nome do importador determinístico, quando aplicável."),
                col("created_by", "TEXT", false, "Autor que criou o lote."),
                col("period_start", "TEXT", true, "Início do período coberto."),
                col("period_end", "TEXT", true, "Fim do período coberto."),
            ],
        },
        SchemaObject {
            name: "import_entry".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Lançamentos propostos dentro de um lote em conferência.".to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único da linha proposta."),
                col("batch_id", "INTEGER", false, "Lote ao qual pertence."),
                col("line_no", "INTEGER", false, "Número da linha no documento."),
                col("status", "TEXT", false, "Situação: pending, duplicate, excluded ou committed."),
                col("ledger_entry_id", "INTEGER", true, "Lançamento efetivado após confirmação."),
            ],
        },
        SchemaObject {
            name: "import_declared_position".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Posições finais declaradas no documento para conferência do lote.".to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único."),
                col("batch_id", "INTEGER", false, "Lote associado."),
                col("account_id", "INTEGER", false, "Conta."),
                col("asset_ref", "TEXT", false, "Referência do ativo."),
                col("date", "TEXT", false, "Data da posição declarada."),
                col("quantity", "TEXT", false, "Quantidade declarada em texto decimal exato."),
            ],
        },
    ]
}

impl StoreRead for InMemoryTx {
    fn get_institution(&self, id: i64) -> Result<Option<Institution>, AppError> {
        Ok(self.state.institutions.get(&id).cloned())
    }

    fn get_institution_by_name(&self, name: &str) -> Result<Option<Institution>, AppError> {
        Ok(self
            .state
            .institutions
            .values()
            .find(|i| i.name == name)
            .cloned())
    }

    fn list_institutions(&self, filter: &InstitutionFilter) -> Result<Vec<Institution>, AppError> {
        let items: Vec<Institution> = self
            .state
            .institutions
            .values()
            .filter(|i| filter.kind.is_none_or(|k| i.kind == k))
            .filter(|i| {
                filter
                    .country
                    .as_deref()
                    .is_none_or(|c| i.country.eq_ignore_ascii_case(c))
            })
            .cloned()
            .collect();
        Ok(InMemoryState::slice_page(
            items,
            filter.limit,
            filter.offset,
        ))
    }

    fn list_all_institutions(&self) -> Result<Vec<Institution>, AppError> {
        Ok(self.state.institutions.values().cloned().collect())
    }

    fn get_account(&self, id: i64) -> Result<Option<Account>, AppError> {
        Ok(self.state.accounts.get(&id).cloned())
    }

    fn get_account_by_name(&self, name: &str) -> Result<Option<Account>, AppError> {
        Ok(self
            .state
            .accounts
            .values()
            .find(|a| a.name == name)
            .cloned())
    }

    fn list_accounts(&self, filter: &AccountFilter) -> Result<Vec<Account>, AppError> {
        let items: Vec<Account> = self
            .state
            .accounts
            .values()
            .filter(|a| {
                filter
                    .institution_id
                    .is_none_or(|id| a.institution_id == id)
            })
            .filter(|a| filter.status.is_none_or(|s| a.status == s))
            .filter(|a| filter.tracking_mode.is_none_or(|m| a.tracking_mode == m))
            .filter(|a| filter.jurisdiction.is_none_or(|j| a.jurisdiction == j))
            .cloned()
            .collect();
        Ok(InMemoryState::slice_page(
            items,
            filter.limit,
            filter.offset,
        ))
    }

    fn list_all_accounts(&self) -> Result<Vec<Account>, AppError> {
        Ok(self.state.accounts.values().cloned().collect())
    }

    fn account_last_updated_at(&self, account_id: i64) -> Result<Option<String>, AppError> {
        let max_entry = self
            .state
            .entries
            .values()
            .filter(|e| e.account_id == account_id && !e.is_voided())
            .map(|e| e.date.to_string())
            .max();
        let max_val = self
            .state
            .valuations
            .values()
            .filter(|v| v.account_id == account_id && !v.is_voided())
            .map(|v| v.date.to_string())
            .max();
        Ok(match (max_entry, max_val) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        })
    }

    fn get_asset(&self, id: i64) -> Result<Option<Asset>, AppError> {
        Ok(self.state.assets.get(&id).cloned())
    }

    fn get_asset_by_kind_symbol(
        &self,
        kind: AssetKind,
        symbol: &str,
    ) -> Result<Option<Asset>, AppError> {
        Ok(self
            .state
            .assets
            .values()
            .find(|a| a.kind == kind && a.symbol.as_deref() == Some(symbol))
            .cloned())
    }

    fn list_assets(&self, filter: &AssetFilter) -> Result<Vec<Asset>, AppError> {
        let query_lower = filter.query.as_deref().map(str::to_lowercase);
        let items: Vec<Asset> = self
            .state
            .assets
            .values()
            .filter(|a| filter.kind.is_none_or(|k| a.kind == k))
            .filter(|a| filter.status.is_none_or(|s| a.status == s))
            .filter(|a| {
                query_lower.as_deref().is_none_or(|q| {
                    a.name.to_lowercase().contains(q)
                        || a.symbol
                            .as_deref()
                            .is_some_and(|s| s.to_lowercase().contains(q))
                        || a.identifiers.to_string().to_lowercase().contains(q)
                })
            })
            .cloned()
            .collect();
        Ok(InMemoryState::slice_page(
            items,
            filter.limit,
            filter.offset,
        ))
    }

    fn list_all_assets(&self) -> Result<Vec<Asset>, AppError> {
        Ok(self.state.assets.values().cloned().collect())
    }

    fn get_entry(&self, id: i64) -> Result<Option<LedgerEntry>, AppError> {
        Ok(self.state.entries.get(&id).cloned())
    }

    fn list_entries(&self, filter: &EntryFilter) -> Result<Vec<LedgerEntry>, AppError> {
        let mut items: Vec<LedgerEntry> = self
            .state
            .entries
            .values()
            .filter(|e| filter.include_voided || !e.is_voided())
            .filter(|e| filter.account_id.is_none_or(|id| e.account_id == id))
            .filter(|e| filter.asset_id.is_none_or(|id| e.asset_id == Some(id)))
            .filter(|e| filter.entry_type.is_none_or(|t| e.entry_type == t))
            .filter(|e| filter.from.is_none_or(|d| e.date >= d))
            .filter(|e| filter.to.is_none_or(|d| e.date <= d))
            .cloned()
            .collect();
        items.sort_by(|a, b| {
            a.date
                .cmp(&b.date)
                .then(a.sequence.cmp(&b.sequence))
                .then(a.id.cmp(&b.id))
        });
        Ok(InMemoryState::slice_page(
            items,
            filter.limit,
            filter.offset,
        ))
    }

    fn list_all_active_entries(&self) -> Result<Vec<LedgerEntry>, AppError> {
        let mut items: Vec<LedgerEntry> = self
            .state
            .entries
            .values()
            .filter(|e| !e.is_voided())
            .cloned()
            .collect();
        items.sort_by(|a, b| {
            a.date
                .cmp(&b.date)
                .then(a.sequence.cmp(&b.sequence))
                .then(a.id.cmp(&b.id))
        });
        Ok(items)
    }

    fn next_entry_sequence(&self, account_id: i64, date: Date) -> Result<i64, AppError> {
        let max_seq = self
            .state
            .entries
            .values()
            .filter(|e| e.account_id == account_id && e.date == date)
            .map(|e| e.sequence)
            .max()
            .unwrap_or(0);
        Ok(max_seq + 1)
    }

    fn exists_active_external_id(
        &self,
        account_id: i64,
        external_id: &str,
    ) -> Result<bool, AppError> {
        Ok(self.state.entries.values().any(|e| {
            e.account_id == account_id
                && !e.is_voided()
                && e.external_id.as_deref() == Some(external_id)
        }))
    }

    fn get_valuation(&self, id: i64) -> Result<Option<Valuation>, AppError> {
        Ok(self.state.valuations.get(&id).cloned())
    }

    fn find_active_valuation(
        &self,
        account_id: i64,
        asset_id: i64,
        date: Date,
    ) -> Result<Option<Valuation>, AppError> {
        Ok(self
            .state
            .valuations
            .values()
            .find(|v| {
                v.account_id == account_id
                    && v.asset_id == asset_id
                    && v.date == date
                    && !v.is_voided()
            })
            .cloned())
    }

    fn list_valuations(&self, filter: &ValuationFilter) -> Result<Vec<Valuation>, AppError> {
        let mut items: Vec<Valuation> = self
            .state
            .valuations
            .values()
            .filter(|v| filter.include_voided || !v.is_voided())
            .filter(|v| filter.account_id.is_none_or(|id| v.account_id == id))
            .filter(|v| filter.asset_id.is_none_or(|id| v.asset_id == id))
            .filter(|v| filter.from.is_none_or(|d| v.date >= d))
            .filter(|v| filter.to.is_none_or(|d| v.date <= d))
            .cloned()
            .collect();
        items.sort_by(|a, b| a.date.cmp(&b.date).then(a.id.cmp(&b.id)));
        Ok(InMemoryState::slice_page(
            items,
            filter.limit,
            filter.offset,
        ))
    }

    fn list_all_active_valuations(&self) -> Result<Vec<Valuation>, AppError> {
        Ok(self
            .state
            .valuations
            .values()
            .filter(|v| !v.is_voided())
            .cloned()
            .collect())
    }

    fn list_positions(&self) -> Result<Vec<Position>, AppError> {
        Ok(self.state.positions.clone())
    }

    fn list_holdings(&self) -> Result<Vec<Holding>, AppError> {
        Ok(self.state.holdings.clone())
    }

    fn list_lots(&self) -> Result<Vec<Lot>, AppError> {
        Ok(self.state.lots.clone())
    }

    fn get_audit_entry(&self, id: i64) -> Result<Option<AuditEntry>, AppError> {
        Ok(self.state.audit_log.get(&id).cloned())
    }

    fn list_audit_entries(&self, filter: &AuditFilter) -> Result<Vec<AuditEntry>, AppError> {
        let mut items: Vec<AuditEntry> = self
            .state
            .audit_log
            .values()
            .filter(|a| filter.actor.as_deref().is_none_or(|x| a.actor == x))
            .filter(|a| {
                filter
                    .capability
                    .as_deref()
                    .is_none_or(|x| a.capability == x)
            })
            .filter(|a| filter.from.as_deref().is_none_or(|x| a.at.as_str() >= x))
            .filter(|a| filter.to.as_deref().is_none_or(|x| a.at.as_str() <= x))
            .cloned()
            .collect();
        items.sort_by_key(|a| std::cmp::Reverse(a.id));
        Ok(InMemoryState::slice_page(
            items,
            filter.limit,
            filter.offset,
        ))
    }

    fn get_idempotency_key(
        &self,
        key: &str,
        actor: &str,
        capability: &str,
    ) -> Result<Option<IdempotencyRecord>, AppError> {
        Ok(self
            .state
            .idempotency_keys
            .get(&(key.to_string(), actor.to_string(), capability.to_string()))
            .cloned())
    }

    fn get_api_token_by_hash(&self, token_hash: &str) -> Result<Option<ApiToken>, AppError> {
        Ok(self
            .state
            .api_tokens
            .values()
            .find(|t| t.token_hash == token_hash)
            .cloned())
    }

    fn get_api_token_by_name(&self, name: &str) -> Result<Option<ApiToken>, AppError> {
        Ok(self
            .state
            .api_tokens
            .values()
            .find(|t| t.name == name)
            .cloned())
    }

    fn list_api_tokens(&self) -> Result<Vec<ApiToken>, AppError> {
        Ok(self.state.api_tokens.values().cloned().collect())
    }

    fn get_setting(&self, key: &str) -> Result<Option<SettingRecord>, AppError> {
        Ok(self.state.settings.get(key).cloned())
    }

    fn schema_metadata(&self) -> Result<Vec<SchemaObject>, AppError> {
        Ok(default_phase0_schema_metadata())
    }

    fn sql_query(&self, sql: &str, max_rows: usize) -> Result<SqlQueryResult, AppError> {
        let trimmed = sql.trim();
        let upper = trimmed.to_uppercase();
        if !(upper.starts_with("SELECT") || upper.starts_with("WITH")) {
            return Err(AppError::not_supported(
                Some("sql"),
                "A ferramenta sql_query executa apenas consultas de leitura (SELECT ou WITH).",
                "Use as ferramentas específicas da plataforma para registrar ou alterar dados.",
            ));
        }
        if upper.contains("FROM INSTITUTION") {
            let total = self.state.institutions.len();
            let rows: Vec<Vec<Value>> = self
                .state
                .institutions
                .values()
                .take(max_rows)
                .map(|i| vec![json!(i.id), json!(i.name), json!(i.country)])
                .collect();
            let row_count = rows.len();
            return Ok(SqlQueryResult {
                columns: vec!["id".into(), "name".into(), "country".into()],
                rows,
                truncated: total > max_rows,
                row_count,
            });
        }
        Ok(SqlQueryResult {
            columns: vec!["result".into()],
            rows: vec![vec![json!(1)]],
            truncated: false,
            row_count: 1,
        })
    }

    fn list_restore_points(&self) -> Result<Vec<RestorePointInfo>, AppError> {
        Ok(self.state.restore_points.clone())
    }

    // --- Phase 1: Allocation classes ---
    fn list_allocation_classes(
        &self,
        include_archived: bool,
    ) -> Result<Vec<AllocationClass>, AppError> {
        let mut items: Vec<AllocationClass> = self
            .state
            .allocation_classes
            .values()
            .filter(|c| include_archived || !c.archived)
            .cloned()
            .collect();
        items.sort_by_key(|c| (c.sort_order, c.id));
        Ok(items)
    }

    fn get_allocation_class(&self, id: i64) -> Result<Option<AllocationClass>, AppError> {
        Ok(self.state.allocation_classes.get(&id).cloned())
    }

    fn get_allocation_class_by_code(
        &self,
        code: &str,
    ) -> Result<Option<AllocationClass>, AppError> {
        Ok(self
            .state
            .allocation_classes
            .values()
            .find(|c| c.code == code)
            .cloned())
    }

    fn list_asset_kind_classes(&self) -> Result<Vec<AssetKindClass>, AppError> {
        Ok(self
            .state
            .asset_kind_classes
            .iter()
            .map(|(&asset_kind, &allocation_class_id)| AssetKindClass {
                asset_kind,
                allocation_class_id,
            })
            .collect())
    }

    fn get_asset_allocation_class_map(&self) -> Result<BTreeMap<i64, i64>, AppError> {
        Ok(self.state.asset_allocation_classes.clone())
    }

    // --- Phase 1: Prices ---
    fn get_price(&self, asset_id: i64, date: Date) -> Result<Option<Price>, AppError> {
        Ok(self.state.prices.get(&(asset_id, date)).cloned())
    }

    fn list_prices(&self, filter: &PriceFilter) -> Result<Vec<Price>, AppError> {
        let mut items: Vec<Price> = self
            .state
            .prices
            .values()
            .filter(|p| filter.asset_id.is_none_or(|id| p.asset_id == id))
            .filter(|p| filter.from.is_none_or(|d| p.date >= d))
            .filter(|p| filter.to.is_none_or(|d| p.date <= d))
            .filter(|p| filter.source.as_deref().is_none_or(|s| p.source == s))
            .cloned()
            .collect();
        items.sort_by(|a, b| a.date.cmp(&b.date).then(a.asset_id.cmp(&b.asset_id)));
        Ok(InMemoryState::slice_page(
            items,
            filter.limit,
            filter.offset,
        ))
    }

    fn list_all_prices(&self) -> Result<Vec<Price>, AppError> {
        Ok(self.state.prices.values().cloned().collect())
    }

    fn get_latest_price(
        &self,
        asset_id: i64,
        on_or_before: Date,
    ) -> Result<Option<Price>, AppError> {
        Ok(self
            .state
            .prices
            .range((asset_id, Date::MIN)..=(asset_id, on_or_before))
            .next_back()
            .map(|(_, p)| p.clone()))
    }

    // --- Phase 1: FX rates ---
    fn list_fx_rates(&self, filter: &FxFilter) -> Result<Vec<FxRate>, AppError> {
        let mut items: Vec<FxRate> = self
            .state
            .fx_rates
            .values()
            .filter(|r| filter.currency.as_ref().is_none_or(|c| &r.currency == c))
            .filter(|r| filter.from.is_none_or(|d| r.date >= d))
            .filter(|r| filter.to.is_none_or(|d| r.date <= d))
            .cloned()
            .collect();
        items.sort_by(|a, b| a.date.cmp(&b.date).then(a.currency.cmp(&b.currency)));
        Ok(InMemoryState::slice_page(
            items,
            filter.limit,
            filter.offset,
        ))
    }

    fn list_all_fx_rates(&self) -> Result<Vec<FxRate>, AppError> {
        Ok(self.state.fx_rates.values().cloned().collect())
    }

    // --- Phase 1: Index values ---
    fn list_index_values(&self, filter: &IndexFilter) -> Result<Vec<IndexValue>, AppError> {
        let mut items: Vec<IndexValue> = self
            .state
            .index_values
            .values()
            .filter(|v| {
                filter
                    .index_code
                    .as_deref()
                    .is_none_or(|c| v.index_code.eq_ignore_ascii_case(c))
            })
            .filter(|v| filter.from.is_none_or(|d| v.date >= d))
            .filter(|v| filter.to.is_none_or(|d| v.date <= d))
            .cloned()
            .collect();
        items.sort_by(|a, b| a.date.cmp(&b.date).then(a.index_code.cmp(&b.index_code)));
        Ok(InMemoryState::slice_page(
            items,
            filter.limit,
            filter.offset,
        ))
    }

    fn list_all_index_values(&self) -> Result<Vec<IndexValue>, AppError> {
        Ok(self.state.index_values.values().cloned().collect())
    }

    // --- Phase 1: Holidays ---
    fn list_holidays(&self, calendar: Option<&str>) -> Result<Vec<Holiday>, AppError> {
        let mut items: Vec<Holiday> = self
            .state
            .holidays
            .values()
            .filter(|h| calendar.is_none_or(|cal| h.calendar == cal))
            .cloned()
            .collect();
        items.sort_by(|a, b| a.date.cmp(&b.date).then(a.calendar.cmp(&b.calendar)));
        Ok(items)
    }

    // --- Phase 1: Market usage ---
    fn get_market_usage(
        &self,
        source: &str,
        month: &str,
    ) -> Result<Option<MarketUsageRecord>, AppError> {
        Ok(self
            .state
            .market_usage
            .get(&(source.to_string(), month.to_string()))
            .cloned())
    }

    fn list_market_usage(&self, month: Option<&str>) -> Result<Vec<MarketUsageRecord>, AppError> {
        Ok(self
            .state
            .market_usage
            .values()
            .filter(|u| month.is_none_or(|m| u.month == m))
            .cloned()
            .collect())
    }

    // --- Phase 1: Snapshots ---
    fn list_portfolio_snapshots(
        &self,
        filter: &SnapshotFilter,
    ) -> Result<Vec<PortfolioSnapshot>, AppError> {
        Ok(self
            .state
            .portfolio_snapshots
            .values()
            .filter(|s| filter.from.is_none_or(|d| s.date >= d))
            .filter(|s| filter.to.is_none_or(|d| s.date <= d))
            .cloned()
            .collect())
    }

    fn list_snapshot_positions(&self, date: Date) -> Result<Vec<SnapshotPosition>, AppError> {
        Ok(self
            .state
            .snapshot_positions
            .get(&date)
            .cloned()
            .unwrap_or_default())
    }

    fn list_snapshot_positions_range(
        &self,
        from: Date,
        to: Date,
    ) -> Result<Vec<SnapshotPosition>, AppError> {
        if from > to {
            return Ok(Vec::new());
        }
        Ok(self
            .state
            .snapshot_positions
            .range(from..=to)
            .flat_map(|(_, rows)| rows.iter().cloned())
            .collect())
    }

    fn list_income_entries(
        &self,
        from: Option<Date>,
        to: Option<Date>,
    ) -> Result<Vec<LedgerEntry>, AppError> {
        Ok(self
            .list_all_active_entries()?
            .into_iter()
            .filter(|e| pfip_domain::is_income_entry_type(e.entry_type))
            .filter(|e| from.is_none_or(|d| e.date >= d))
            .filter(|e| to.is_none_or(|d| e.date <= d))
            .collect())
    }

    // --- Phase 1: Routines ---
    fn list_routines(&self) -> Result<Vec<RoutineRecord>, AppError> {
        Ok(self.state.routines.values().cloned().collect())
    }

    fn list_routine_runs(
        &self,
        routine: Option<&str>,
        limit: usize,
    ) -> Result<Vec<RoutineRunRecord>, AppError> {
        let mut items: Vec<RoutineRunRecord> = self
            .state
            .routine_runs
            .values()
            .filter(|r| routine.is_none_or(|name| r.routine == name))
            .cloned()
            .collect();
        items.sort_by_key(|r| std::cmp::Reverse(r.id));
        if limit > 0 {
            items.truncate(limit);
        }
        Ok(items)
    }

    // --- Phase 1: Dashboard sessions ---
    fn get_dashboard_session_by_hash(
        &self,
        token_hash: &str,
    ) -> Result<Option<DashboardSessionRecord>, AppError> {
        Ok(self
            .state
            .dashboard_sessions
            .values()
            .find(|s| s.token_hash == token_hash)
            .cloned())
    }

    fn list_active_dashboard_sessions(
        &self,
        now_iso: &str,
    ) -> Result<Vec<DashboardSessionRecord>, AppError> {
        Ok(self
            .state
            .dashboard_sessions
            .values()
            .filter(|s| s.revoked_at.is_none() && s.expires_at.as_str() > now_iso)
            .cloned()
            .collect())
    }

    // --- Phase 2: Documents, import batches, and full-text search ---
    fn get_document(&self, id: i64) -> Result<Option<DocumentRecord>, AppError> {
        Ok(self.state.documents.get(&id).map(|d| d.record.clone()))
    }

    fn get_document_by_sha256(&self, sha256: &str) -> Result<Option<DocumentRecord>, AppError> {
        Ok(self
            .state
            .documents
            .values()
            .find(|d| d.record.sha256 == sha256)
            .map(|d| d.record.clone()))
    }

    fn get_document_with_content(&self, id: i64) -> Result<Option<DocumentWithContent>, AppError> {
        Ok(self.state.documents.get(&id).cloned())
    }

    fn list_documents(&self, filter: &DocumentFilter) -> Result<Vec<DocumentRecord>, AppError> {
        let mut items: Vec<DocumentRecord> = self
            .state
            .documents
            .values()
            .map(|d| &d.record)
            .filter(|d| filter.account_id.is_none_or(|a| d.account_id == Some(a)))
            .filter(|d| filter.kind.is_none_or(|k| d.kind == k))
            .filter(|d| {
                filter.from.is_none_or(|from| {
                    d.period_end
                        .or(d.period_start)
                        .map_or(d.registered_at.as_str() >= from.to_string().as_str(), |p| {
                            p >= from
                        })
                })
            })
            .filter(|d| {
                filter.to.is_none_or(|to| {
                    d.period_start.or(d.period_end).map_or(
                        d.registered_at.as_str() <= format!("{to}T23:59:59Z").as_str(),
                        |p| p <= to,
                    )
                })
            })
            .cloned()
            .collect();
        items.sort_by_key(|d| std::cmp::Reverse(d.id));
        Ok(InMemoryState::slice_page(
            items,
            filter.limit,
            filter.offset,
        ))
    }

    fn get_import_batch(&self, id: i64) -> Result<Option<ImportBatchRecord>, AppError> {
        Ok(self.state.import_batches.get(&id).cloned())
    }

    fn list_import_batches(
        &self,
        filter: &ImportBatchFilter,
    ) -> Result<Vec<ImportBatchRecord>, AppError> {
        let mut items: Vec<ImportBatchRecord> = self
            .state
            .import_batches
            .values()
            .filter(|b| filter.status.is_none_or(|s| b.status == s))
            .filter(|b| filter.document_id.is_none_or(|d| b.document_id == d))
            .filter(|b| {
                filter.account_id.is_none_or(|aid| {
                    let doc_matches = self
                        .state
                        .documents
                        .get(&b.document_id)
                        .is_some_and(|d| d.record.account_id == Some(aid));
                    let entry_matches = self.state.import_entries.values().any(|e| {
                        e.batch_id == b.id
                            && e.payload.get("account_id").and_then(Value::as_i64) == Some(aid)
                    });
                    doc_matches || entry_matches
                })
            })
            .cloned()
            .collect();
        items.sort_by_key(|b| std::cmp::Reverse(b.id));
        Ok(InMemoryState::slice_page(
            items,
            filter.limit,
            filter.offset,
        ))
    }

    fn list_import_entries(&self, batch_id: i64) -> Result<Vec<ImportEntryRecord>, AppError> {
        let mut items: Vec<ImportEntryRecord> = self
            .state
            .import_entries
            .values()
            .filter(|e| e.batch_id == batch_id)
            .cloned()
            .collect();
        items.sort_by_key(|e| (e.line_no, e.id));
        Ok(items)
    }

    fn list_import_declared_positions(
        &self,
        batch_id: i64,
    ) -> Result<Vec<ImportDeclaredPositionRecord>, AppError> {
        let mut items: Vec<ImportDeclaredPositionRecord> = self
            .state
            .import_declared_positions
            .values()
            .filter(|p| p.batch_id == batch_id)
            .cloned()
            .collect();
        items.sort_by_key(|p| (p.account_id, p.date, p.asset_ref.clone(), p.id));
        Ok(items)
    }

    fn search_text(&self, query: &SearchQuery) -> Result<Vec<SearchHit>, AppError> {
        let norm_query = normalize_pt_text(&query.query);
        if norm_query.is_empty() {
            return Ok(Vec::new());
        }
        let terms: Vec<String> = norm_query
            .split_whitespace()
            .map(ToString::to_string)
            .collect();
        let allow_type =
            |t: &str| query.entity_types.is_empty() || query.entity_types.iter().any(|et| et == t);

        let mut hits: Vec<SearchHit> = Vec::new();

        // 1. Documents (filename + extracted text)
        if allow_type("document") {
            for doc_with_bytes in self.state.documents.values() {
                let d = &doc_with_bytes.record;
                let norm_name = normalize_pt_text(&d.filename);
                let norm_text = d.text.as_deref().map(normalize_pt_text).unwrap_or_default();
                let mut score: i64 = 0;
                let mut matched_all = true;
                for term in &terms {
                    let in_name = norm_name.contains(term.as_str());
                    let in_text = norm_text.contains(term.as_str());
                    if !in_name && !in_text {
                        matched_all = false;
                        break;
                    }
                    if in_name {
                        score += 20;
                    }
                    if in_text {
                        score += 10;
                    }
                }
                if matched_all && score > 0 {
                    if norm_name.contains(&norm_query) {
                        score += 15;
                    }
                    let source = d.text.as_deref().unwrap_or(&d.filename);
                    hits.push(SearchHit {
                        entity_type: "document".to_string(),
                        entity_id: d.id,
                        title: d.filename.clone(),
                        snippet: build_search_snippet(source, &terms, 160),
                        score_rank: score,
                    });
                }
            }
        }

        // 2. Active ledger entries (notes)
        if allow_type("ledger_entry") {
            for e in self.state.entries.values() {
                if e.is_voided() {
                    continue;
                }
                let Some(notes) = e.notes.as_deref() else {
                    continue;
                };
                let norm_notes = normalize_pt_text(notes);
                let mut score: i64 = 0;
                let mut matched_all = true;
                for term in &terms {
                    if !norm_notes.contains(term.as_str()) {
                        matched_all = false;
                        break;
                    }
                    score += 10;
                }
                if matched_all && score > 0 {
                    if norm_notes.contains(&norm_query) {
                        score += 10;
                    }
                    hits.push(SearchHit {
                        entity_type: "ledger_entry".to_string(),
                        entity_id: e.id,
                        title: format!("{} em {}", e.entry_type.as_str(), e.date),
                        snippet: build_search_snippet(notes, &terms, 160),
                        score_rank: score,
                    });
                }
            }
        }

        // 3. Assets (symbol + name)
        if allow_type("asset") {
            for a in self.state.assets.values() {
                let norm_sym = a
                    .symbol
                    .as_deref()
                    .map(normalize_pt_text)
                    .unwrap_or_default();
                let norm_name = normalize_pt_text(&a.name);
                let mut score: i64 = 0;
                let mut matched_all = true;
                for term in &terms {
                    let in_sym = norm_sym.contains(term.as_str());
                    let in_name = norm_name.contains(term.as_str());
                    if !in_sym && !in_name {
                        matched_all = false;
                        break;
                    }
                    if in_sym {
                        score += 30;
                    }
                    if in_name {
                        score += 15;
                    }
                }
                if matched_all && score > 0 {
                    if norm_sym == norm_query {
                        score += 25;
                    }
                    let title = match a.symbol.as_deref() {
                        Some(sym) => format!("{sym} — {}", a.name),
                        None => a.name.clone(),
                    };
                    hits.push(SearchHit {
                        entity_type: "asset".to_string(),
                        entity_id: a.id,
                        title: title.clone(),
                        snippet: title,
                        score_rank: score,
                    });
                }
            }
        }

        // 4. Reports (title + body)
        if allow_type("report") {
            for r in self.state.reports.values() {
                let norm_title = normalize_pt_text(&r.title);
                let norm_body = normalize_pt_text(&r.body);
                let mut score: i64 = 0;
                let mut matched_all = true;
                for term in &terms {
                    let in_title = norm_title.contains(term.as_str());
                    let in_body = norm_body.contains(term.as_str());
                    if !in_title && !in_body {
                        matched_all = false;
                        break;
                    }
                    if in_title {
                        score += 20;
                    }
                    if in_body {
                        score += 10;
                    }
                }
                if matched_all && score > 0 {
                    if norm_title.contains(&norm_query) {
                        score += 15;
                    }
                    hits.push(SearchHit {
                        entity_type: "report".to_string(),
                        entity_id: r.id,
                        title: r.title.clone(),
                        snippet: build_search_snippet(&r.body, &terms, 160),
                        score_rank: score,
                    });
                }
            }
        }

        // 5. Decisions (title + body)
        if allow_type("decision") {
            for d in self.state.decisions.values() {
                let norm_title = normalize_pt_text(&d.title);
                let norm_body = normalize_pt_text(&d.body);
                let mut score: i64 = 0;
                let mut matched_all = true;
                for term in &terms {
                    let in_title = norm_title.contains(term.as_str());
                    let in_body = norm_body.contains(term.as_str());
                    if !in_title && !in_body {
                        matched_all = false;
                        break;
                    }
                    if in_title {
                        score += 20;
                    }
                    if in_body {
                        score += 10;
                    }
                }
                if matched_all && score > 0 {
                    if norm_title.contains(&norm_query) {
                        score += 15;
                    }
                    hits.push(SearchHit {
                        entity_type: "decision".to_string(),
                        entity_id: d.id,
                        title: d.title.clone(),
                        snippet: build_search_snippet(&d.body, &terms, 160),
                        score_rank: score,
                    });
                }
            }
        }

        hits.sort_by(|a, b| {
            b.score_rank
                .cmp(&a.score_rank)
                .then(a.entity_type.cmp(&b.entity_type))
                .then(a.entity_id.cmp(&b.entity_id))
        });
        if query.limit > 0 && hits.len() > query.limit {
            hits.truncate(query.limit);
        }
        Ok(hits)
    }

    // --- Phase 3 reads ---
    fn get_active_policy(&self) -> Result<Option<AllocationPolicyRecord>, AppError> {
        Ok(self
            .state
            .policies
            .values()
            .find(|p| p.status == AllocationPolicyStatus::Active)
            .cloned())
    }

    fn get_policy_as_of(&self, as_of: Date) -> Result<Option<AllocationPolicyRecord>, AppError> {
        let mut eligible: Vec<&AllocationPolicyRecord> = self
            .state
            .policies
            .values()
            .filter(|p| p.effective_from <= as_of)
            .collect();
        eligible.sort_by_key(|p| (p.effective_from, p.version, p.id));
        Ok(eligible.last().copied().cloned())
    }

    fn get_policy_by_id(&self, id: i64) -> Result<Option<AllocationPolicyRecord>, AppError> {
        Ok(self.state.policies.get(&id).cloned())
    }

    fn list_policies(&self) -> Result<Vec<AllocationPolicyRecord>, AppError> {
        let mut items: Vec<AllocationPolicyRecord> =
            self.state.policies.values().cloned().collect();
        items.sort_by(|a, b| b.version.cmp(&a.version).then(b.id.cmp(&a.id)));
        Ok(items)
    }

    fn get_cashflow_month(&self, month: &str) -> Result<Option<CashflowMonthRecord>, AppError> {
        Ok(self.state.cashflow_months.get(month).cloned())
    }

    fn list_cashflow_months(
        &self,
        from: Option<&str>,
        to: Option<&str>,
    ) -> Result<Vec<CashflowMonthRecord>, AppError> {
        let mut items: Vec<CashflowMonthRecord> = self
            .state
            .cashflow_months
            .values()
            .filter(|c| from.is_none_or(|f| c.month.as_str() >= f))
            .filter(|c| to.is_none_or(|t| c.month.as_str() <= t))
            .cloned()
            .collect();
        items.sort_by(|a, b| b.month.cmp(&a.month));
        Ok(items)
    }

    fn get_report(&self, id: i64) -> Result<Option<ReportRecord>, AppError> {
        Ok(self.state.reports.get(&id).cloned())
    }

    fn list_reports(&self, filter: &ReportFilter) -> Result<Vec<ReportRecord>, AppError> {
        let mut items: Vec<ReportRecord> = self
            .state
            .reports
            .values()
            .filter(|r| filter.kind.is_none_or(|k| r.kind == k))
            .filter(|r| {
                filter
                    .period
                    .as_deref()
                    .is_none_or(|p| r.period.as_deref() == Some(p))
            })
            .cloned()
            .collect();
        items.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.id.cmp(&a.id)));
        let sliced = items.into_iter().skip(filter.offset);
        if filter.limit > 0 {
            Ok(sliced.take(filter.limit).collect())
        } else {
            Ok(sliced.collect())
        }
    }

    fn list_alerts(&self, filter: &AlertFilter) -> Result<Vec<AlertRecord>, AppError> {
        let mut items: Vec<AlertRecord> = self
            .state
            .alerts
            .values()
            .filter(|a| filter.statuses.is_empty() || filter.statuses.contains(&a.status))
            .filter(|a| filter.severity.is_none_or(|s| a.severity == s))
            .filter(|a| filter.kind.is_none_or(|k| a.kind == k))
            .filter(|a| filter.group_key.as_deref().is_none_or(|k| a.group_key == k))
            .cloned()
            .collect();
        items.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then(b.id.cmp(&a.id)));
        Ok(InMemoryState::slice_page(
            items,
            filter.limit,
            filter.offset,
        ))
    }

    fn get_alert(&self, id: i64) -> Result<Option<AlertRecord>, AppError> {
        Ok(self.state.alerts.get(&id).cloned())
    }

    fn list_notifications(
        &self,
        status: Option<NotificationStatus>,
    ) -> Result<Vec<NotificationRecord>, AppError> {
        Ok(self
            .state
            .notifications
            .values()
            .filter(|n| status.is_none_or(|s| n.status == s))
            .cloned()
            .collect())
    }

    fn get_decision(&self, id: i64) -> Result<Option<DecisionRecord>, AppError> {
        Ok(self.state.decisions.get(&id).cloned())
    }

    fn list_decisions(&self, filter: &DecisionFilter) -> Result<Vec<DecisionRecord>, AppError> {
        let mut items: Vec<DecisionRecord> = self
            .state
            .decisions
            .values()
            .filter(|d| filter.from.is_none_or(|f| d.date >= f))
            .filter(|d| filter.to.is_none_or(|t| d.date <= t))
            .filter(|d| filter.report_id.is_none_or(|rid| d.report_id == Some(rid)))
            .cloned()
            .collect();
        items.sort_by(|a, b| b.date.cmp(&a.date).then(b.id.cmp(&a.id)));
        let sliced = items.into_iter().skip(filter.offset);
        if filter.limit > 0 {
            Ok(sliced.take(filter.limit).collect())
        } else {
            Ok(sliced.collect())
        }
    }

    fn list_goals(&self, status: Option<GoalStatus>) -> Result<Vec<Goal>, AppError> {
        let mut items: Vec<Goal> = self
            .state
            .goals
            .values()
            .filter(|g| status.is_none_or(|s| g.status == s))
            .cloned()
            .collect();
        items.sort_by(|a, b| a.priority.cmp(&b.priority).then(a.id.cmp(&b.id)));
        Ok(items)
    }

    fn get_goal(&self, id: i64) -> Result<Option<Goal>, AppError> {
        Ok(self.state.goals.get(&id).cloned())
    }

    fn list_tax_payments(&self, include_voided: bool) -> Result<Vec<TaxPaymentRecord>, AppError> {
        let mut items: Vec<TaxPaymentRecord> = self
            .state
            .tax_payments
            .values()
            .filter(|p| include_voided || p.voided_at.is_none())
            .cloned()
            .collect();
        items.sort_by(|a, b| (&a.period, a.paid_on, a.id).cmp(&(&b.period, b.paid_on, b.id)));
        Ok(items)
    }

    fn get_tax_payment(&self, id: i64) -> Result<Option<TaxPaymentRecord>, AppError> {
        Ok(self.state.tax_payments.get(&id).cloned())
    }

    fn list_tax_carryforwards(
        &self,
        include_voided: bool,
    ) -> Result<Vec<TaxCarryforwardRecord>, AppError> {
        Ok(self
            .state
            .tax_carryforwards
            .values()
            .filter(|c| include_voided || c.voided_at.is_none())
            .cloned()
            .collect())
    }

    fn get_tax_carryforward(&self, id: i64) -> Result<Option<TaxCarryforwardRecord>, AppError> {
        Ok(self.state.tax_carryforwards.get(&id).cloned())
    }

    fn list_tax_assessments(&self) -> Result<Vec<AssessmentRow>, AppError> {
        Ok(self.state.tax_assessments.clone())
    }

    fn latest_wallet_readings(
        &self,
        account_id: Option<i64>,
    ) -> Result<Vec<WalletReading>, AppError> {
        let mut latest: BTreeMap<(i64, i64, String), &WalletReading> = BTreeMap::new();
        for reading in self.state.wallet_readings.values() {
            if account_id.is_some_and(|a| reading.account_id != a) {
                continue;
            }
            let key = (
                reading.account_id,
                reading.asset_id,
                reading.network.clone(),
            );
            let newer = latest.get(&key).is_none_or(|current| {
                (reading.read_at.as_str(), reading.id) > (current.read_at.as_str(), current.id)
            });
            if newer {
                latest.insert(key, reading);
            }
        }
        Ok(latest.into_values().cloned().collect())
    }

    fn list_stress_scenarios(
        &self,
        include_inactive: bool,
    ) -> Result<Vec<StressScenarioRecord>, AppError> {
        Ok(self
            .state
            .stress_scenarios
            .values()
            .filter(|s| include_inactive || s.active)
            .cloned()
            .collect())
    }

    fn get_stress_scenario(&self, id: i64) -> Result<Option<StressScenarioRecord>, AppError> {
        Ok(self.state.stress_scenarios.get(&id).cloned())
    }

    fn list_scenarios(&self, include_discarded: bool) -> Result<Vec<ScenarioRecord>, AppError> {
        Ok(self
            .state
            .scenarios
            .values()
            .filter(|s| include_discarded || s.discarded_at.is_none())
            .cloned()
            .collect())
    }

    fn get_scenario(&self, id: i64) -> Result<Option<ScenarioRecord>, AppError> {
        Ok(self.state.scenarios.get(&id).cloned())
    }

    fn get_asset_risk_map(&self) -> Result<BTreeMap<i64, Value>, AppError> {
        Ok(self
            .state
            .asset_risk
            .iter()
            .filter(|(_, v)| v.as_object().is_some_and(|o| !o.is_empty()))
            .map(|(k, v)| (*k, v.clone()))
            .collect())
    }
}

impl StoreWrite for InMemoryTx {
    fn insert_institution(&mut self, input: &NewInstitution) -> Result<Institution, AppError> {
        if self
            .state
            .institutions
            .values()
            .any(|i| i.name == input.name)
        {
            return Err(AppError::duplicate(
                "name",
                format!("Já existe uma instituição com o nome '{}'.", input.name),
                "Informe o `id` existente para atualizar ou escolha outro nome.",
            ));
        }
        self.state.next_institution_id += 1;
        let inst = Institution {
            id: self.state.next_institution_id,
            name: input.name.clone(),
            kind: input.kind,
            country: input.country.clone(),
            created_at: input.created_at.clone(),
        };
        self.state.institutions.insert(inst.id, inst.clone());
        Ok(inst)
    }

    fn update_institution(&mut self, input: &UpdateInstitution) -> Result<Institution, AppError> {
        if self
            .state
            .institutions
            .values()
            .any(|i| i.id != input.id && i.name == input.name)
        {
            return Err(AppError::duplicate(
                "name",
                format!("Já existe outra instituição com o nome '{}'.", input.name),
                "Escolha um nome único para a instituição.",
            ));
        }
        let Some(existing) = self.state.institutions.get_mut(&input.id) else {
            return Err(AppError::not_found(
                format!("Instituição {} não encontrada.", input.id),
                Vec::new(),
            ));
        };
        existing.name = input.name.clone();
        existing.kind = input.kind;
        existing.country = input.country.clone();
        Ok(existing.clone())
    }

    fn restore_institution(&mut self, snapshot: &Institution) -> Result<(), AppError> {
        self.state
            .institutions
            .insert(snapshot.id, snapshot.clone());
        Ok(())
    }

    fn delete_institution(&mut self, id: i64) -> Result<(), AppError> {
        if self.state.accounts.values().any(|a| a.institution_id == id) {
            return Err(AppError::conflict(
                format!(
                    "Não é possível remover a instituição {id} porque existem contas vinculadas."
                ),
                "Desfaça primeiro a criação das contas vinculadas a esta instituição.",
            ));
        }
        self.state.institutions.remove(&id);
        Ok(())
    }

    fn insert_account(&mut self, input: &NewAccount) -> Result<Account, AppError> {
        if !self.state.institutions.contains_key(&input.institution_id) {
            return Err(AppError::not_found(
                format!("Instituição {} não encontrada.", input.institution_id),
                Vec::new(),
            ));
        }
        if self.state.accounts.values().any(|a| a.name == input.name) {
            return Err(AppError::duplicate(
                "name",
                format!("Já existe uma conta com o nome '{}'.", input.name),
                "Informe o `id` existente para atualizar ou escolha outro nome.",
            ));
        }
        self.state.next_account_id += 1;
        let account = Account {
            id: self.state.next_account_id,
            institution_id: input.institution_id,
            name: input.name.clone(),
            kind: input.kind,
            tracking_mode: input.tracking_mode,
            jurisdiction: input.jurisdiction,
            currency: input.currency.clone(),
            status: input.status,
            history_complete_since: input.history_complete_since,
            synthetic_asset_id: input.synthetic_asset_id,
            external_refs: input.external_refs.clone(),
            notes: input.notes.clone(),
            created_at: input.created_at.clone(),
            updated_at: input.updated_at.clone(),
        };
        self.state.accounts.insert(account.id, account.clone());
        Ok(account)
    }

    fn update_account(&mut self, input: &UpdateAccount) -> Result<Account, AppError> {
        if !self.state.institutions.contains_key(&input.institution_id) {
            return Err(AppError::not_found(
                format!("Instituição {} não encontrada.", input.institution_id),
                Vec::new(),
            ));
        }
        if self
            .state
            .accounts
            .values()
            .any(|a| a.id != input.id && a.name == input.name)
        {
            return Err(AppError::duplicate(
                "name",
                format!("Já existe outra conta com o nome '{}'.", input.name),
                "Escolha um nome único para a conta.",
            ));
        }
        let Some(existing) = self.state.accounts.get_mut(&input.id) else {
            return Err(AppError::not_found(
                format!("Conta {} não encontrada.", input.id),
                Vec::new(),
            ));
        };
        existing.institution_id = input.institution_id;
        existing.name = input.name.clone();
        existing.kind = input.kind;
        existing.tracking_mode = input.tracking_mode;
        existing.jurisdiction = input.jurisdiction;
        existing.currency = input.currency.clone();
        existing.status = input.status;
        existing.history_complete_since = input.history_complete_since;
        existing.synthetic_asset_id = input.synthetic_asset_id;
        existing.external_refs = input.external_refs.clone();
        existing.notes = input.notes.clone();
        existing.updated_at = input.updated_at.clone();
        Ok(existing.clone())
    }

    fn restore_account(&mut self, snapshot: &Account) -> Result<(), AppError> {
        self.state.accounts.insert(snapshot.id, snapshot.clone());
        Ok(())
    }

    fn delete_account(&mut self, id: i64) -> Result<(), AppError> {
        let has_refs = self.state.entries.values().any(|e| e.account_id == id)
            || self.state.valuations.values().any(|v| v.account_id == id);
        if has_refs {
            return Err(AppError::conflict(
                format!(
                    "Não é possível remover a conta {id} porque existem lançamentos ou valores declarados vinculados."
                ),
                "Desfaça primeiro os registros vinculados a esta conta.",
            ));
        }
        self.state.accounts.remove(&id);
        Ok(())
    }

    fn insert_asset(&mut self, input: &NewAsset) -> Result<Asset, AppError> {
        if let Some(sym) = input.symbol.as_deref()
            && self
                .state
                .assets
                .values()
                .any(|a| a.kind == input.kind && a.symbol.as_deref() == Some(sym))
        {
            return Err(AppError::duplicate(
                "symbol",
                format!("Já existe um ativo do mesmo tipo com o código '{sym}'."),
                "Informe o `id` existente para atualizar o cadastro do ativo.",
            ));
        }
        self.state.next_asset_id += 1;
        let asset = Asset {
            id: self.state.next_asset_id,
            kind: input.kind,
            symbol: input.symbol.clone(),
            name: input.name.clone(),
            currency: input.currency.clone(),
            identifiers: input.identifiers.clone(),
            terms: input.terms.clone(),
            reserved: input.reserved,
            price_source: input.price_source.clone(),
            status: input.status,
            created_at: input.created_at.clone(),
            updated_at: input.updated_at.clone(),
        };
        self.state.assets.insert(asset.id, asset.clone());
        Ok(asset)
    }

    fn update_asset(&mut self, input: &UpdateAsset) -> Result<Asset, AppError> {
        if let Some(sym) = input.symbol.as_deref()
            && self.state.assets.values().any(|a| {
                a.id != input.id && a.kind == input.kind && a.symbol.as_deref() == Some(sym)
            })
        {
            return Err(AppError::duplicate(
                "symbol",
                format!("Já existe outro ativo do mesmo tipo com o código '{sym}'."),
                "Verifique o código e o tipo do ativo.",
            ));
        }
        let Some(existing) = self.state.assets.get_mut(&input.id) else {
            return Err(AppError::not_found(
                format!("Ativo {} não encontrado.", input.id),
                Vec::new(),
            ));
        };
        existing.kind = input.kind;
        existing.symbol = input.symbol.clone();
        existing.name = input.name.clone();
        existing.currency = input.currency.clone();
        existing.identifiers = input.identifiers.clone();
        existing.terms = input.terms.clone();
        existing.reserved = input.reserved;
        existing.price_source = input.price_source.clone();
        existing.status = input.status;
        existing.updated_at = input.updated_at.clone();
        Ok(existing.clone())
    }

    fn restore_asset(&mut self, snapshot: &Asset) -> Result<(), AppError> {
        self.state.assets.insert(snapshot.id, snapshot.clone());
        Ok(())
    }

    fn delete_asset(&mut self, id: i64) -> Result<(), AppError> {
        let has_refs = self.state.entries.values().any(|e| e.asset_id == Some(id))
            || self.state.valuations.values().any(|v| v.asset_id == id)
            || self
                .state
                .accounts
                .values()
                .any(|a| a.synthetic_asset_id == Some(id));
        if has_refs {
            return Err(AppError::conflict(
                format!("Não é possível remover o ativo {id} porque ele está referenciado."),
                "Desfaça primeiro os registros vinculados a este ativo.",
            ));
        }
        self.state.assets.remove(&id);
        Ok(())
    }

    fn insert_entry(&mut self, input: &InsertLedgerEntry) -> Result<LedgerEntry, AppError> {
        if let Some(ext) = input.entry.external_id.as_deref()
            && self.exists_active_external_id(input.entry.account_id, ext)?
        {
            return Err(AppError::duplicate(
                "external_id",
                format!("Já existe um lançamento ativo com external_id '{ext}' nesta conta."),
                "Verifique se o lançamento já foi registrado anteriormente.",
            ));
        }
        self.state.next_entry_id += 1;
        let entry = LedgerEntry {
            id: self.state.next_entry_id,
            account_id: input.entry.account_id,
            date: input.entry.date,
            settlement_date: input.entry.settlement_date,
            sequence: input.sequence,
            entry_type: input.entry.entry_type,
            asset_id: input.entry.asset_id,
            quantity: input.entry.quantity,
            unit_price: input.entry.unit_price,
            gross_amount: input.entry.gross_amount,
            fees: input.entry.fees,
            tax_withheld: input.entry.tax_withheld,
            net_amount: input.entry.net_amount,
            currency: input.entry.currency.clone(),
            fx_rate: input.entry.fx_rate,
            counterpart_account_id: input.entry.counterpart_account_id,
            related_entry_id: input.entry.related_entry_id,
            external_id: input.entry.external_id.clone(),
            fingerprint: input.fingerprint.clone(),
            source: input.entry.source,
            notes: input.entry.notes.clone(),
            created_by: input.created_by.clone(),
            created_at: input.created_at.clone(),
            voided_at: None,
            voided_by: None,
            void_reason: None,
        };
        self.state.entries.insert(entry.id, entry.clone());
        Ok(entry)
    }

    fn update_entry(&mut self, input: &UpdateLedgerEntryFields) -> Result<LedgerEntry, AppError> {
        let Some(existing) = self.state.entries.get_mut(&input.id) else {
            return Err(AppError::not_found(
                format!("Lançamento {} não encontrado.", input.id),
                Vec::new(),
            ));
        };
        existing.date = input.date;
        existing.settlement_date = input.settlement_date;
        existing.quantity = input.quantity;
        existing.unit_price = input.unit_price;
        existing.gross_amount = input.gross_amount;
        existing.fees = input.fees;
        existing.tax_withheld = input.tax_withheld;
        existing.net_amount = input.net_amount;
        existing.fx_rate = input.fx_rate;
        existing.notes = input.notes.clone();
        existing.fingerprint = input.fingerprint.clone();
        Ok(existing.clone())
    }

    fn void_entry(
        &mut self,
        id: i64,
        voided_at: &str,
        voided_by: &str,
        reason: &str,
    ) -> Result<LedgerEntry, AppError> {
        let Some(existing) = self.state.entries.get_mut(&id) else {
            return Err(AppError::not_found(
                format!("Lançamento {id} não encontrado."),
                Vec::new(),
            ));
        };
        existing.voided_at = Some(voided_at.to_string());
        existing.voided_by = Some(voided_by.to_string());
        existing.void_reason = Some(reason.to_string());
        Ok(existing.clone())
    }

    fn unvoid_entry(&mut self, id: i64) -> Result<LedgerEntry, AppError> {
        let Some(existing) = self.state.entries.get_mut(&id) else {
            return Err(AppError::not_found(
                format!("Lançamento {id} não encontrado."),
                Vec::new(),
            ));
        };
        existing.voided_at = None;
        existing.voided_by = None;
        existing.void_reason = None;
        Ok(existing.clone())
    }

    fn restore_entry(&mut self, snapshot: &LedgerEntry) -> Result<(), AppError> {
        self.state.entries.insert(snapshot.id, snapshot.clone());
        Ok(())
    }

    fn insert_valuation(&mut self, input: &NewValuation) -> Result<Valuation, AppError> {
        self.state.next_valuation_id += 1;
        let valuation = Valuation {
            id: self.state.next_valuation_id,
            account_id: input.account_id,
            asset_id: input.asset_id,
            date: input.date,
            amount: input.amount,
            currency: input.currency.clone(),
            fx_rate: input.fx_rate,
            source: input.source,
            notes: input.notes.clone(),
            created_by: input.created_by.clone(),
            created_at: input.created_at.clone(),
            voided_at: None,
        };
        self.state
            .valuations
            .insert(valuation.id, valuation.clone());
        Ok(valuation)
    }

    fn void_valuation(&mut self, id: i64, voided_at: &str) -> Result<(), AppError> {
        if let Some(v) = self.state.valuations.get_mut(&id) {
            v.voided_at = Some(voided_at.to_string());
            Ok(())
        } else {
            Err(AppError::not_found(
                format!("Valor declarado {id} não encontrado."),
                Vec::new(),
            ))
        }
    }

    fn unvoid_valuation(&mut self, id: i64) -> Result<(), AppError> {
        if let Some(v) = self.state.valuations.get_mut(&id) {
            v.voided_at = None;
            Ok(())
        } else {
            Err(AppError::not_found(
                format!("Valor declarado {id} não encontrado."),
                Vec::new(),
            ))
        }
    }

    fn replace_derived_state(&mut self, state: &ReprocessedState) -> Result<(), AppError> {
        self.state.positions = state.positions.clone();
        self.state.holdings = state.holdings.clone();
        self.state.lots = state
            .lots
            .iter()
            .cloned()
            .map(|mut lot| {
                if lot.id.is_none() {
                    self.state.next_lot_id += 1;
                    lot.id = Some(self.state.next_lot_id);
                }
                lot
            })
            .collect();
        Ok(())
    }

    fn insert_audit_entry(&mut self, input: &NewAuditEntry) -> Result<AuditEntry, AppError> {
        self.state.next_audit_id += 1;
        let entry = AuditEntry {
            id: self.state.next_audit_id,
            at: input.at.clone(),
            actor: input.actor.clone(),
            capability: input.capability.clone(),
            level: input.level,
            input: input.input.clone(),
            effect: input.effect.clone(),
            reason: input.reason.clone(),
            undoes_id: input.undoes_id,
            undone_by_id: None,
            restore_point: input.restore_point.clone(),
        };
        self.state.audit_log.insert(entry.id, entry.clone());
        Ok(entry)
    }

    fn mark_audit_undone(&mut self, target_id: i64, undone_by_id: i64) -> Result<(), AppError> {
        let Some(entry) = self.state.audit_log.get_mut(&target_id) else {
            return Err(AppError::not_found(
                format!("Registro de auditoria {target_id} não encontrado."),
                Vec::new(),
            ));
        };
        entry.undone_by_id = Some(undone_by_id);
        Ok(())
    }

    fn put_idempotency_key(&mut self, record: &IdempotencyRecord) -> Result<(), AppError> {
        self.state.idempotency_keys.insert(
            (
                record.key.clone(),
                record.actor.clone(),
                record.capability.clone(),
            ),
            record.clone(),
        );
        Ok(())
    }

    fn insert_api_token(&mut self, input: &NewApiToken) -> Result<ApiToken, AppError> {
        if self.state.api_tokens.values().any(|t| t.name == input.name) {
            return Err(AppError::duplicate(
                "name",
                format!("Já existe um token com o nome '{}'.", input.name),
                "Escolha outro nome ou revogue o token anterior.",
            ));
        }
        self.state.next_token_id += 1;
        let token = ApiToken {
            id: self.state.next_token_id,
            name: input.name.clone(),
            token_hash: input.token_hash.clone(),
            profile: input.profile,
            created_at: input.created_at.clone(),
            last_used_at: None,
            revoked_at: None,
        };
        self.state.api_tokens.insert(token.id, token.clone());
        Ok(token)
    }

    fn touch_api_token_last_used(&mut self, id: i64, at: &str) -> Result<(), AppError> {
        if let Some(t) = self.state.api_tokens.get_mut(&id) {
            t.last_used_at = Some(at.to_string());
        }
        Ok(())
    }

    fn revoke_api_token(&mut self, name: &str, revoked_at: &str) -> Result<ApiToken, AppError> {
        let Some(token) = self.state.api_tokens.values_mut().find(|t| t.name == name) else {
            return Err(AppError::not_found(
                format!("Token '{name}' não encontrado."),
                Vec::new(),
            ));
        };
        token.revoked_at = Some(revoked_at.to_string());
        Ok(token.clone())
    }

    fn upsert_setting(
        &mut self,
        key: &str,
        value: &Value,
        updated_at: &str,
    ) -> Result<(), AppError> {
        self.state.settings.insert(
            key.to_string(),
            SettingRecord {
                key: key.to_string(),
                value: value.clone(),
                updated_at: updated_at.to_string(),
            },
        );
        Ok(())
    }

    fn create_restore_point(
        &mut self,
        name: &str,
        created_at: &str,
    ) -> Result<RestorePointInfo, AppError> {
        if self.state.restore_points.iter().any(|rp| rp.name == name) {
            return Err(AppError::duplicate(
                "name",
                format!("Já existe um ponto de restauração chamado '{name}'."),
                "Escolha um nome único para o ponto de restauração.",
            ));
        }
        let info = RestorePointInfo {
            name: name.to_string(),
            created_at: created_at.to_string(),
            size_bytes: Some(4096),
        };
        self.state.restore_points.push(info.clone());
        Ok(info)
    }

    // --- Phase 1: Allocation classes ---
    fn upsert_allocation_class(
        &mut self,
        input: &UpsertAllocationClass,
    ) -> Result<(AllocationClass, bool), AppError> {
        match input.id {
            Some(id) => {
                if self
                    .state
                    .allocation_classes
                    .values()
                    .any(|c| c.id != id && c.code == input.code)
                {
                    return Err(AppError::duplicate(
                        "code",
                        format!(
                            "Já existe outra classe de alocação com o código '{}'.",
                            input.code
                        ),
                        "Escolha um código único para a classe de alocação.",
                    ));
                }
                let Some(existing) = self.state.allocation_classes.get_mut(&id) else {
                    return Err(AppError::not_found(
                        format!("Classe de alocação {id} não encontrada."),
                        Vec::new(),
                    ));
                };
                existing.code = input.code.clone();
                existing.name = input.name.clone();
                existing.sort_order = input.sort_order;
                existing.archived = input.archived;
                Ok((existing.clone(), false))
            }
            None => {
                if let Some(existing) = self
                    .state
                    .allocation_classes
                    .values_mut()
                    .find(|c| c.code == input.code)
                {
                    existing.name = input.name.clone();
                    existing.sort_order = input.sort_order;
                    existing.archived = input.archived;
                    return Ok((existing.clone(), false));
                }
                self.state.next_allocation_class_id += 1;
                let class = AllocationClass {
                    id: self.state.next_allocation_class_id,
                    code: input.code.clone(),
                    name: input.name.clone(),
                    sort_order: input.sort_order,
                    archived: input.archived,
                };
                self.state
                    .allocation_classes
                    .insert(class.id, class.clone());
                Ok((class, true))
            }
        }
    }

    fn restore_allocation_class(&mut self, snapshot: &AllocationClass) -> Result<(), AppError> {
        self.state
            .allocation_classes
            .insert(snapshot.id, snapshot.clone());
        Ok(())
    }

    fn delete_allocation_class(&mut self, id: i64) -> Result<(), AppError> {
        let referenced_by_kind = self.state.asset_kind_classes.values().any(|&cid| cid == id);
        let referenced_by_asset = self
            .state
            .asset_allocation_classes
            .values()
            .any(|&cid| cid == id);
        if referenced_by_kind || referenced_by_asset {
            return Err(AppError::conflict(
                format!(
                    "Não é possível remover a classe de alocação {id} porque existem tipos de ativo ou ativos vinculados."
                ),
                "Desvincule os ativos ou tipos padrão antes de remover esta classe.",
            ));
        }
        self.state.allocation_classes.remove(&id);
        Ok(())
    }

    fn set_asset_kind_class(
        &mut self,
        kind: AssetKind,
        allocation_class_id: i64,
    ) -> Result<(), AppError> {
        if !self
            .state
            .allocation_classes
            .contains_key(&allocation_class_id)
        {
            return Err(AppError::not_found(
                format!("Classe de alocação {allocation_class_id} não encontrada."),
                Vec::new(),
            ));
        }
        self.state
            .asset_kind_classes
            .insert(kind, allocation_class_id);
        Ok(())
    }

    fn remove_asset_kind_class(&mut self, kind: AssetKind) -> Result<(), AppError> {
        self.state.asset_kind_classes.remove(&kind);
        Ok(())
    }

    fn set_asset_allocation_class(
        &mut self,
        asset_id: i64,
        allocation_class_id: Option<i64>,
    ) -> Result<(), AppError> {
        if !self.state.assets.contains_key(&asset_id) {
            return Err(AppError::not_found(
                format!("Ativo {asset_id} não encontrado."),
                Vec::new(),
            ));
        }
        match allocation_class_id {
            Some(class_id) => {
                if !self.state.allocation_classes.contains_key(&class_id) {
                    return Err(AppError::not_found(
                        format!("Classe de alocação {class_id} não encontrada."),
                        Vec::new(),
                    ));
                }
                self.state
                    .asset_allocation_classes
                    .insert(asset_id, class_id);
            }
            None => {
                self.state.asset_allocation_classes.remove(&asset_id);
            }
        }
        Ok(())
    }

    // --- Phase 1: Prices ---
    fn upsert_price(&mut self, input: &UpsertPrice) -> Result<Price, AppError> {
        if !self.state.assets.contains_key(&input.asset_id) {
            return Err(AppError::not_found(
                format!("Ativo {} não encontrado.", input.asset_id),
                Vec::new(),
            ));
        }
        let key = (input.asset_id, input.date);
        if let Some(existing) = self.state.prices.get_mut(&key) {
            // Manual prices always prevail over external prices on the same (asset_id, date).
            if existing.source == "manual" && input.source != "manual" {
                return Ok(existing.clone());
            }
            existing.close = input.close;
            existing.currency = input.currency.clone();
            existing.source = input.source.clone();
            existing.collected_at = input.collected_at.clone();
            existing.suspect = input.suspect;
            return Ok(existing.clone());
        }
        self.state.next_price_id += 1;
        let price = Price {
            id: self.state.next_price_id,
            asset_id: input.asset_id,
            date: input.date,
            close: input.close,
            currency: input.currency.clone(),
            source: input.source.clone(),
            collected_at: input.collected_at.clone(),
            suspect: input.suspect,
        };
        self.state.prices.insert(key, price.clone());
        Ok(price)
    }

    fn restore_price(&mut self, snapshot: &Price) -> Result<(), AppError> {
        self.state
            .prices
            .insert((snapshot.asset_id, snapshot.date), snapshot.clone());
        Ok(())
    }

    fn delete_price(&mut self, asset_id: i64, date: Date) -> Result<(), AppError> {
        self.state.prices.remove(&(asset_id, date));
        Ok(())
    }

    // --- Phase 1: FX rates ---
    fn upsert_fx_rate(&mut self, input: &UpsertFxRate) -> Result<FxRate, AppError> {
        let rate = FxRate {
            currency: input.currency.clone(),
            date: input.date,
            buy: input.buy,
            sell: input.sell,
            source: input.source.clone(),
            collected_at: input.collected_at.clone(),
        };
        self.state
            .fx_rates
            .insert((rate.currency.clone(), rate.date), rate.clone());
        Ok(rate)
    }

    // --- Phase 1: Index values ---
    fn upsert_index_value(&mut self, input: &UpsertIndexValue) -> Result<IndexValue, AppError> {
        let code = input.index_code.trim().to_ascii_uppercase();
        let val = IndexValue {
            index_code: code.clone(),
            date: input.date,
            value: input.value,
            source: input.source.clone(),
            collected_at: input.collected_at.clone(),
        };
        self.state
            .index_values
            .insert((code, val.date), val.clone());
        Ok(val)
    }

    // --- Phase 1: Holidays ---
    fn upsert_holiday(&mut self, input: &UpsertHoliday) -> Result<Holiday, AppError> {
        let holiday = Holiday {
            calendar: input.calendar.clone(),
            date: input.date,
            name: input.name.clone(),
        };
        self.state
            .holidays
            .insert((holiday.calendar.clone(), holiday.date), holiday.clone());
        Ok(holiday)
    }

    // --- Phase 1: Market usage ---
    fn increment_market_usage(
        &mut self,
        source: &str,
        month: &str,
        delta: i64,
    ) -> Result<MarketUsageRecord, AppError> {
        let key = (source.to_string(), month.to_string());
        let entry = self
            .state
            .market_usage
            .entry(key)
            .or_insert_with(|| MarketUsageRecord {
                source: source.to_string(),
                month: month.to_string(),
                calls: 0,
            });
        entry.calls += delta;
        Ok(entry.clone())
    }

    // --- Phase 1: Snapshots ---
    fn upsert_portfolio_snapshot(
        &mut self,
        snapshot: &PortfolioSnapshot,
        positions: &[SnapshotPosition],
    ) -> Result<(), AppError> {
        self.state
            .portfolio_snapshots
            .insert(snapshot.date, snapshot.clone());
        self.state
            .snapshot_positions
            .insert(snapshot.date, positions.to_vec());
        Ok(())
    }

    // --- Phase 1: Routines ---
    fn update_routine_schedule(
        &mut self,
        name: &str,
        last_run_at: Option<&str>,
        next_run_at: Option<&str>,
    ) -> Result<(), AppError> {
        let Some(routine) = self.state.routines.get_mut(name) else {
            return Err(AppError::not_found(
                format!("Rotina '{name}' não encontrada."),
                Vec::new(),
            ));
        };
        if let Some(last) = last_run_at {
            routine.last_run_at = Some(last.to_string());
        }
        if let Some(next) = next_run_at {
            routine.next_run_at = Some(next.to_string());
        }
        Ok(())
    }

    fn insert_routine_run(
        &mut self,
        routine: &str,
        started_at: &str,
    ) -> Result<RoutineRunRecord, AppError> {
        if !self.state.routines.contains_key(routine) {
            return Err(AppError::not_found(
                format!("Rotina '{routine}' não encontrada."),
                Vec::new(),
            ));
        }
        self.state.next_routine_run_id += 1;
        let rec = RoutineRunRecord {
            id: self.state.next_routine_run_id,
            routine: routine.to_string(),
            started_at: started_at.to_string(),
            finished_at: None,
            status: "running".to_string(),
            summary: json!({}),
            error: None,
        };
        self.state.routine_runs.insert(rec.id, rec.clone());
        Ok(rec)
    }

    fn finish_routine_run(
        &mut self,
        id: i64,
        finished_at: &str,
        status: &str,
        summary: &Value,
        error: Option<&str>,
    ) -> Result<RoutineRunRecord, AppError> {
        let Some(rec) = self.state.routine_runs.get_mut(&id) else {
            return Err(AppError::not_found(
                format!("Execução de rotina {id} não encontrada."),
                Vec::new(),
            ));
        };
        rec.finished_at = Some(finished_at.to_string());
        rec.status = status.to_string();
        rec.summary = summary.clone();
        rec.error = error.map(ToString::to_string);
        Ok(rec.clone())
    }

    // --- Phase 1: Dashboard sessions & login codes ---
    fn insert_login_code(
        &mut self,
        code_hash: &str,
        created_at: &str,
        expires_at: &str,
    ) -> Result<DashboardLoginCodeRecord, AppError> {
        let rec = DashboardLoginCodeRecord {
            code_hash: code_hash.to_string(),
            created_at: created_at.to_string(),
            expires_at: expires_at.to_string(),
            used_at: None,
        };
        self.state
            .dashboard_login_codes
            .insert(code_hash.to_string(), rec.clone());
        Ok(rec)
    }

    fn consume_login_code(
        &mut self,
        code_hash: &str,
        used_at: &str,
    ) -> Result<Option<DashboardLoginCodeRecord>, AppError> {
        let Some(rec) = self.state.dashboard_login_codes.get_mut(code_hash) else {
            return Ok(None);
        };
        if rec.used_at.is_some() || rec.expires_at.as_str() < used_at {
            return Ok(None);
        }
        rec.used_at = Some(used_at.to_string());
        Ok(Some(rec.clone()))
    }

    fn insert_dashboard_session(
        &mut self,
        token_hash: &str,
        created_at: &str,
        expires_at: &str,
    ) -> Result<DashboardSessionRecord, AppError> {
        self.state.next_dashboard_session_id += 1;
        let rec = DashboardSessionRecord {
            id: self.state.next_dashboard_session_id,
            token_hash: token_hash.to_string(),
            created_at: created_at.to_string(),
            last_seen_at: created_at.to_string(),
            expires_at: expires_at.to_string(),
            revoked_at: None,
        };
        self.state.dashboard_sessions.insert(rec.id, rec.clone());
        Ok(rec)
    }

    fn touch_dashboard_session(
        &mut self,
        id: i64,
        last_seen_at: &str,
        expires_at: &str,
    ) -> Result<(), AppError> {
        if let Some(s) = self.state.dashboard_sessions.get_mut(&id) {
            s.last_seen_at = last_seen_at.to_string();
            s.expires_at = expires_at.to_string();
        }
        Ok(())
    }

    fn revoke_all_dashboard_sessions(&mut self, revoked_at: &str) -> Result<usize, AppError> {
        let mut count = 0_usize;
        for session in self.state.dashboard_sessions.values_mut() {
            if session.revoked_at.is_none() {
                session.revoked_at = Some(revoked_at.to_string());
                count += 1;
            }
        }
        Ok(count)
    }

    // --- Phase 2: Documents, import batches, and ledger links ---
    fn insert_document(&mut self, input: &NewDocument) -> Result<DocumentRecord, AppError> {
        if self
            .state
            .documents
            .values()
            .any(|d| d.record.sha256 == input.sha256)
        {
            return Err(AppError::duplicate(
                "sha256",
                format!(
                    "Já existe um documento registrado com SHA-256 '{}'.",
                    input.sha256
                ),
                "Reutilize o documento existente em vez de duplicá-lo.",
            ));
        }
        if let Some(aid) = input.account_id
            && !self.state.accounts.contains_key(&aid)
        {
            return Err(AppError::not_found(
                format!("Conta {aid} não encontrada."),
                Vec::new(),
            ));
        }
        self.state.next_document_id += 1;
        let record = DocumentRecord {
            id: self.state.next_document_id,
            sha256: input.sha256.clone(),
            filename: input.filename.clone(),
            mime: input.mime.clone(),
            size_bytes: input.size_bytes,
            text: input.text.clone(),
            kind: input.kind,
            account_id: input.account_id,
            period_start: input.period_start,
            period_end: input.period_end,
            registered_by: input.registered_by.clone(),
            registered_at: input.registered_at.clone(),
        };
        self.state.documents.insert(
            record.id,
            DocumentWithContent {
                record: record.clone(),
                content: input.content.clone(),
            },
        );
        Ok(record)
    }

    fn insert_import_batch(
        &mut self,
        input: &NewImportBatch,
    ) -> Result<ImportBatchRecord, AppError> {
        if !self.state.documents.contains_key(&input.document_id) {
            return Err(AppError::not_found(
                format!("Documento {} não encontrado.", input.document_id),
                Vec::new(),
            ));
        }
        self.state.next_import_batch_id += 1;
        let batch = ImportBatchRecord {
            id: self.state.next_import_batch_id,
            document_id: input.document_id,
            status: input.status,
            importer: input.importer.clone(),
            created_by: input.created_by.clone(),
            created_at: input.created_at.clone(),
            period_start: input.period_start,
            period_end: input.period_end,
            new_assets: input.new_assets.clone(),
            validation: input.validation.clone(),
            restore_point: None,
            committed_at: None,
            committed_by: None,
            reverted_at: None,
        };
        self.state.import_batches.insert(batch.id, batch.clone());
        Ok(batch)
    }

    fn update_import_batch(
        &mut self,
        batch: &ImportBatchRecord,
    ) -> Result<ImportBatchRecord, AppError> {
        if !self.state.import_batches.contains_key(&batch.id) {
            return Err(AppError::not_found(
                format!("Lote de importação {} não encontrado.", batch.id),
                Vec::new(),
            ));
        }
        self.state.import_batches.insert(batch.id, batch.clone());
        Ok(batch.clone())
    }

    fn insert_import_entries(
        &mut self,
        entries: &[NewImportEntry],
    ) -> Result<Vec<ImportEntryRecord>, AppError> {
        let mut inserted = Vec::with_capacity(entries.len());
        for input in entries {
            if !self.state.import_batches.contains_key(&input.batch_id) {
                return Err(AppError::not_found(
                    format!("Lote de importação {} não encontrado.", input.batch_id),
                    Vec::new(),
                ));
            }
            self.state.next_import_entry_id += 1;
            let rec = ImportEntryRecord {
                id: self.state.next_import_entry_id,
                batch_id: input.batch_id,
                line_no: input.line_no,
                payload: input.payload.clone(),
                source_ref: input.source_ref.clone(),
                status: input.status,
                issues: input.issues.clone(),
                ledger_entry_id: None,
            };
            self.state.import_entries.insert(rec.id, rec.clone());
            inserted.push(rec);
        }
        Ok(inserted)
    }

    fn update_import_entry(
        &mut self,
        entry: &ImportEntryRecord,
    ) -> Result<ImportEntryRecord, AppError> {
        if !self.state.import_entries.contains_key(&entry.id) {
            return Err(AppError::not_found(
                format!("Lançamento proposto {} não encontrado.", entry.id),
                Vec::new(),
            ));
        }
        self.state.import_entries.insert(entry.id, entry.clone());
        Ok(entry.clone())
    }

    fn upsert_import_declared_positions(
        &mut self,
        batch_id: i64,
        positions: &[NewImportDeclaredPosition],
    ) -> Result<Vec<ImportDeclaredPositionRecord>, AppError> {
        if !self.state.import_batches.contains_key(&batch_id) {
            return Err(AppError::not_found(
                format!("Lote de importação {batch_id} não encontrado."),
                Vec::new(),
            ));
        }
        for pos in positions {
            if !self.state.accounts.contains_key(&pos.account_id) {
                return Err(AppError::not_found(
                    format!("Conta {} não encontrada.", pos.account_id),
                    Vec::new(),
                ));
            }
            if let Some(existing) = self.state.import_declared_positions.values_mut().find(|p| {
                p.batch_id == batch_id
                    && p.account_id == pos.account_id
                    && p.asset_ref.eq_ignore_ascii_case(&pos.asset_ref)
                    && p.date == pos.date
            }) {
                existing.quantity = pos.quantity;
            } else {
                self.state.next_import_declared_position_id += 1;
                let rec = ImportDeclaredPositionRecord {
                    id: self.state.next_import_declared_position_id,
                    batch_id,
                    account_id: pos.account_id,
                    asset_ref: pos.asset_ref.clone(),
                    date: pos.date,
                    quantity: pos.quantity,
                };
                self.state.import_declared_positions.insert(rec.id, rec);
            }
        }
        self.list_import_declared_positions(batch_id)
    }

    fn link_ledger_entry_import(
        &mut self,
        entry_id: i64,
        batch_id: i64,
        document_id: i64,
    ) -> Result<(), AppError> {
        if !self.state.entries.contains_key(&entry_id) {
            return Err(AppError::not_found(
                format!("Lançamento {entry_id} não encontrado."),
                Vec::new(),
            ));
        }
        self.state
            .entry_import_links
            .insert(entry_id, (batch_id, document_id));
        Ok(())
    }

    fn update_account_history_complete_since(
        &mut self,
        account_id: i64,
        date: Option<Date>,
        updated_at: &str,
    ) -> Result<Account, AppError> {
        let Some(acct) = self.state.accounts.get_mut(&account_id) else {
            return Err(AppError::not_found(
                format!("Conta {account_id} não encontrada."),
                Vec::new(),
            ));
        };
        acct.history_complete_since = date;
        acct.updated_at = updated_at.to_string();
        Ok(acct.clone())
    }

    // --- Phase 3 writes ---
    fn insert_allocation_policy(
        &mut self,
        input: &NewAllocationPolicy,
    ) -> Result<AllocationPolicyRecord, AppError> {
        if self
            .state
            .policies
            .values()
            .any(|p| p.version == input.version)
        {
            return Err(AppError::duplicate(
                "version",
                format!("Já existe uma política com versão {}.", input.version),
                "Use uma nova versão incremental da política.",
            ));
        }
        if input.status == AllocationPolicyStatus::Active
            && self
                .state
                .policies
                .values()
                .any(|p| p.status == AllocationPolicyStatus::Active)
        {
            return Err(AppError::conflict(
                "Já existe uma política ativa cadastrada.",
                "Arquive a política ativa anterior antes de ativar a nova versão.",
            ));
        }
        for t in &input.targets {
            if !self
                .state
                .allocation_classes
                .contains_key(&t.allocation_class_id)
            {
                return Err(AppError::not_found(
                    format!(
                        "Classe de alocação {} não encontrada.",
                        t.allocation_class_id
                    ),
                    Vec::new(),
                ));
            }
        }
        self.state.next_policy_id += 1;
        let policy_id = self.state.next_policy_id;
        let mut targets = Vec::with_capacity(input.targets.len());
        for t in &input.targets {
            self.state.next_policy_target_id += 1;
            targets.push(PolicyTargetRecord {
                id: self.state.next_policy_target_id,
                policy_id,
                allocation_class_id: t.allocation_class_id,
                target_pct: t.target_pct,
                band_pct: t.band_pct,
            });
        }
        let rec = AllocationPolicyRecord {
            id: policy_id,
            version: input.version,
            status: input.status,
            effective_from: input.effective_from,
            rules: input.rules.clone(),
            text: input.text.clone(),
            reason: input.reason.clone(),
            created_by: input.created_by.clone(),
            created_at: input.created_at.clone(),
            targets,
        };
        self.state.policies.insert(rec.id, rec.clone());
        Ok(rec)
    }

    fn set_allocation_policy_status(
        &mut self,
        id: i64,
        status: AllocationPolicyStatus,
    ) -> Result<AllocationPolicyRecord, AppError> {
        if status == AllocationPolicyStatus::Active
            && self
                .state
                .policies
                .values()
                .any(|p| p.id != id && p.status == AllocationPolicyStatus::Active)
        {
            return Err(AppError::conflict(
                "Já existe outra política ativa cadastrada.",
                "Arquive a política ativa antes de ativar outra versão.",
            ));
        }
        let Some(policy) = self.state.policies.get_mut(&id) else {
            return Err(AppError::not_found(
                format!("Política {id} não encontrada."),
                Vec::new(),
            ));
        };
        policy.status = status;
        Ok(policy.clone())
    }

    fn delete_allocation_policy(&mut self, id: i64) -> Result<(), AppError> {
        self.state.policies.remove(&id);
        Ok(())
    }

    fn upsert_cashflow_month(
        &mut self,
        input: &UpsertCashflowMonth,
    ) -> Result<CashflowMonthRecord, AppError> {
        let (created_by, created_at) = match self.state.cashflow_months.get(&input.month) {
            Some(existing) => (existing.created_by.clone(), existing.created_at.clone()),
            None => (input.actor.clone(), input.now_iso.clone()),
        };
        let rec = CashflowMonthRecord {
            month: input.month.clone(),
            income: input.income,
            expenses: input.expenses,
            extraordinary_income: input.extraordinary_income,
            extraordinary_expenses: input.extraordinary_expenses,
            notes: input.notes.clone(),
            created_by,
            created_at,
            updated_at: input.now_iso.clone(),
        };
        self.state
            .cashflow_months
            .insert(rec.month.clone(), rec.clone());
        Ok(rec)
    }

    fn restore_cashflow_month(&mut self, snapshot: &CashflowMonthRecord) -> Result<(), AppError> {
        self.state
            .cashflow_months
            .insert(snapshot.month.clone(), snapshot.clone());
        Ok(())
    }

    fn delete_cashflow_month(&mut self, month: &str) -> Result<(), AppError> {
        self.state.cashflow_months.remove(month);
        Ok(())
    }

    fn insert_report(&mut self, input: &NewReport) -> Result<ReportRecord, AppError> {
        self.state.next_report_id += 1;
        let rec = ReportRecord {
            id: self.state.next_report_id,
            kind: input.kind,
            title: input.title.clone(),
            period: input.period.clone(),
            body: input.body.clone(),
            data: input.data.clone(),
            created_by: input.created_by.clone(),
            created_at: input.created_at.clone(),
        };
        self.state.reports.insert(rec.id, rec.clone());
        Ok(rec)
    }

    fn delete_report(&mut self, id: i64) -> Result<(), AppError> {
        let has_decisions = self
            .state
            .decisions
            .values()
            .any(|d| d.report_id == Some(id));
        if has_decisions {
            return Err(AppError::conflict(
                format!("Não é possível remover o relatório {id} porque há decisões vinculadas."),
                "Desfaça primeiro as decisões vinculadas a este relatório.",
            ));
        }
        self.state.reports.remove(&id);
        Ok(())
    }

    fn insert_alert(&mut self, input: &NewAlert) -> Result<AlertRecord, AppError> {
        let c = &input.condition;
        if self
            .state
            .alerts
            .values()
            .any(|a| a.group_key == c.group_key && a.status.is_live())
        {
            return Err(AppError::duplicate(
                "group_key",
                "Já existe um registro com essa chave única.",
                "Verifique os dados informados ou atualize o registro existente.",
            ));
        }
        self.state.next_alert_id += 1;
        let rec = AlertRecord {
            id: self.state.next_alert_id,
            kind: c.kind,
            severity: c.severity,
            group_key: c.group_key.clone(),
            subject_kind: c.subject_kind,
            subject_ref: c.subject_ref.clone(),
            subject_label: c.subject_label.clone(),
            title: c.title.clone(),
            body: c.body.clone(),
            data: c.data.clone(),
            status: AlertStatus::Open,
            created_by: input.created_by.clone(),
            created_at: input.created_at.clone(),
            updated_at: input.created_at.clone(),
            seen_at: None,
            dismissed_at: None,
            resolved_at: None,
        };
        self.state.alerts.insert(rec.id, rec.clone());
        Ok(rec)
    }

    fn update_alert(&mut self, alert: &AlertRecord) -> Result<(), AppError> {
        let Some(current) = self.state.alerts.get_mut(&alert.id) else {
            return Err(AppError::not_found(
                format!("Alerta {} não encontrado.", alert.id),
                Vec::new(),
            ));
        };
        let mut next = alert.clone();
        next.created_by = current.created_by.clone();
        next.created_at = current.created_at.clone();
        *current = next;
        Ok(())
    }

    fn insert_notification(
        &mut self,
        input: &NewNotification,
    ) -> Result<NotificationRecord, AppError> {
        self.state.next_notification_id += 1;
        let rec = NotificationRecord {
            id: self.state.next_notification_id,
            channel: input.channel.clone(),
            alert_id: input.alert_id,
            report_id: input.report_id,
            severity: input.severity,
            status: NotificationStatus::Pending,
            attempts: 0,
            created_at: input.created_at.clone(),
            next_attempt_at: input.next_attempt_at.clone(),
            sent_at: None,
            error: None,
        };
        self.state.notifications.insert(rec.id, rec.clone());
        Ok(rec)
    }

    fn update_notification(&mut self, notification: &NotificationRecord) -> Result<(), AppError> {
        let Some(current) = self.state.notifications.get_mut(&notification.id) else {
            return Err(AppError::not_found(
                format!("Notificação {} não encontrada.", notification.id),
                Vec::new(),
            ));
        };
        current.status = notification.status;
        current.attempts = notification.attempts;
        current.next_attempt_at = notification.next_attempt_at.clone();
        current.sent_at = notification.sent_at.clone();
        current.error = notification.error.clone();
        Ok(())
    }

    fn insert_decision(&mut self, input: &NewDecision) -> Result<DecisionRecord, AppError> {
        if let Some(rid) = input.report_id
            && !self.state.reports.contains_key(&rid)
        {
            return Err(AppError::not_found(
                format!("Relatório {rid} não encontrado."),
                Vec::new(),
            ));
        }
        self.state.next_decision_id += 1;
        let rec = DecisionRecord {
            id: self.state.next_decision_id,
            date: input.date,
            title: input.title.clone(),
            body: input.body.clone(),
            context: input.context.clone(),
            report_id: input.report_id,
            review_on: input.review_on,
            created_by: input.created_by.clone(),
            created_at: input.created_at.clone(),
        };
        self.state.decisions.insert(rec.id, rec.clone());
        Ok(rec)
    }

    fn delete_decision(&mut self, id: i64) -> Result<(), AppError> {
        self.state.decisions.remove(&id);
        Ok(())
    }

    fn insert_goal(&mut self, input: &NewGoal) -> Result<Goal, AppError> {
        self.state.next_goal_id += 1;
        let goal = Goal {
            id: self.state.next_goal_id,
            name: input.name.clone(),
            kind: input.kind,
            scope: input.scope.clone(),
            target_amount: input.target_amount,
            currency: input.currency.clone(),
            target_date: input.target_date,
            priority: input.priority,
            params: input.params.clone(),
            notes: input.notes.clone(),
            status: input.status,
            created_by: input.created_by.clone(),
            created_at: input.created_at.clone(),
            updated_at: input.created_at.clone(),
        };
        self.state.goals.insert(goal.id, goal.clone());
        Ok(goal)
    }

    fn update_goal(&mut self, goal: &Goal) -> Result<(), AppError> {
        if let Some(existing) = self.state.goals.get_mut(&goal.id) {
            let (created_by, created_at) =
                (existing.created_by.clone(), existing.created_at.clone());
            *existing = goal.clone();
            existing.created_by = created_by;
            existing.created_at = created_at;
        }
        Ok(())
    }

    fn delete_goal(&mut self, id: i64) -> Result<(), AppError> {
        self.state.goals.remove(&id);
        Ok(())
    }

    fn insert_tax_payment(&mut self, input: &NewTaxPayment) -> Result<TaxPaymentRecord, AppError> {
        self.state.next_tax_payment_id += 1;
        let record = TaxPaymentRecord {
            id: self.state.next_tax_payment_id,
            period: input.period.clone(),
            revenue_code: input.revenue_code.clone(),
            amount: input.amount,
            fine: input.fine,
            interest: input.interest,
            paid_on: input.paid_on,
            document_id: input.document_id,
            notes: input.notes.clone(),
            created_by: input.created_by.clone(),
            created_at: input.created_at.clone(),
            voided_at: None,
            void_reason: None,
        };
        self.state.tax_payments.insert(record.id, record.clone());
        Ok(record)
    }

    fn void_tax_payment(&mut self, id: i64, voided_at: &str, reason: &str) -> Result<(), AppError> {
        if let Some(payment) = self.state.tax_payments.get_mut(&id) {
            payment.voided_at = Some(voided_at.to_string());
            payment.void_reason = Some(reason.to_string());
        }
        Ok(())
    }

    fn unvoid_tax_payment(&mut self, id: i64) -> Result<(), AppError> {
        if let Some(payment) = self.state.tax_payments.get_mut(&id) {
            payment.voided_at = None;
            payment.void_reason = None;
        }
        Ok(())
    }

    fn insert_tax_carryforward(
        &mut self,
        input: &NewTaxCarryforward,
    ) -> Result<TaxCarryforwardRecord, AppError> {
        // Mirrors the partial unique index `idx_tax_carryforward_live`.
        if self
            .state
            .tax_carryforwards
            .values()
            .any(|c| c.category == input.category && c.voided_at.is_none())
        {
            return Err(AppError::duplicate(
                "category",
                "Já existe um saldo de prejuízo vigente para esta categoria.",
                "Anule o saldo vigente antes de informar outro.",
            ));
        }
        self.state.next_tax_carryforward_id += 1;
        let record = TaxCarryforwardRecord {
            id: self.state.next_tax_carryforward_id,
            category: input.category,
            period: input.period.clone(),
            loss: input.loss,
            notes: input.notes.clone(),
            created_by: input.created_by.clone(),
            created_at: input.created_at.clone(),
            voided_at: None,
        };
        self.state
            .tax_carryforwards
            .insert(record.id, record.clone());
        Ok(record)
    }

    fn void_tax_carryforward(&mut self, id: i64, voided_at: &str) -> Result<(), AppError> {
        if let Some(item) = self.state.tax_carryforwards.get_mut(&id) {
            item.voided_at = Some(voided_at.to_string());
        }
        Ok(())
    }

    fn unvoid_tax_carryforward(&mut self, id: i64) -> Result<(), AppError> {
        if let Some(item) = self.state.tax_carryforwards.get_mut(&id) {
            item.voided_at = None;
        }
        Ok(())
    }

    fn replace_tax_assessments(&mut self, rows: &[AssessmentRow]) -> Result<(), AppError> {
        self.state.tax_assessments = rows.to_vec();
        Ok(())
    }

    fn insert_wallet_readings(
        &mut self,
        readings: &[NewWalletReading],
    ) -> Result<Vec<WalletReading>, AppError> {
        let mut out = Vec::with_capacity(readings.len());
        for reading in readings {
            if reading.quantity < Decimal::ZERO {
                return Err(AppError::validation(
                    "quantity",
                    "A quantidade lida não pode ser negativa.",
                    "Grave a quantidade informada pela rede ou pela Coinbase, que é zero ou positiva.",
                ));
            }
            if !self.state.accounts.contains_key(&reading.account_id)
                || !self.state.assets.contains_key(&reading.asset_id)
            {
                return Err(AppError::not_found(
                    "Conta ou ativo da leitura não encontrado.",
                    Vec::new(),
                ));
            }
            self.state.next_wallet_reading_id += 1;
            let stored = WalletReading {
                id: self.state.next_wallet_reading_id,
                account_id: reading.account_id,
                asset_id: reading.asset_id,
                network: reading.network.clone(),
                source: reading.source,
                provider: reading.provider.clone(),
                quantity: reading.quantity,
                block_ref: reading.block_ref.clone(),
                read_at: reading.read_at.clone(),
            };
            self.state.wallet_readings.insert(stored.id, stored.clone());
            out.push(stored);
        }
        Ok(out)
    }

    fn insert_stress_scenario(
        &mut self,
        input: &NewStressScenario,
    ) -> Result<StressScenarioRecord, AppError> {
        if self
            .state
            .stress_scenarios
            .values()
            .any(|s| s.name == input.name)
        {
            return Err(AppError::duplicate(
                "name",
                "Já existe um registro com essa chave única.",
                "Verifique os dados informados ou atualize o registro existente.",
            ));
        }
        self.state.next_stress_scenario_id += 1;
        let rec = StressScenarioRecord {
            id: self.state.next_stress_scenario_id,
            name: input.name.clone(),
            shocks: input.shocks.clone(),
            notes: input.notes.clone(),
            builtin: false,
            active: input.active,
            created_at: input.created_at.clone(),
            updated_at: input.created_at.clone(),
        };
        self.state.stress_scenarios.insert(rec.id, rec.clone());
        Ok(rec)
    }

    fn update_stress_scenario(&mut self, scenario: &StressScenarioRecord) -> Result<(), AppError> {
        if self
            .state
            .stress_scenarios
            .values()
            .any(|s| s.name == scenario.name && s.id != scenario.id)
        {
            return Err(AppError::duplicate(
                "name",
                "Já existe um registro com essa chave única.",
                "Verifique os dados informados ou atualize o registro existente.",
            ));
        }
        if let Some(existing) = self.state.stress_scenarios.get_mut(&scenario.id) {
            existing.name = scenario.name.clone();
            existing.shocks = scenario.shocks.clone();
            existing.notes = scenario.notes.clone();
            existing.active = scenario.active;
            existing.updated_at = scenario.updated_at.clone();
        }
        Ok(())
    }

    fn delete_stress_scenario(&mut self, id: i64) -> Result<(), AppError> {
        self.state.stress_scenarios.remove(&id);
        Ok(())
    }

    fn insert_scenario(&mut self, input: &NewScenario) -> Result<ScenarioRecord, AppError> {
        self.state.next_scenario_id += 1;
        let rec = ScenarioRecord {
            id: self.state.next_scenario_id,
            name: input.name.clone(),
            storage: input.storage.clone(),
            base_at: input.base_at.clone(),
            notes: input.notes.clone(),
            created_by: input.created_by.clone(),
            created_at: input.created_at.clone(),
            discarded_at: None,
            discard_reason: None,
        };
        self.state.scenarios.insert(rec.id, rec.clone());
        Ok(rec)
    }

    fn update_scenario(&mut self, scenario: &ScenarioRecord) -> Result<(), AppError> {
        if let Some(existing) = self.state.scenarios.get_mut(&scenario.id) {
            existing.name = scenario.name.clone();
            existing.notes = scenario.notes.clone();
            existing.discarded_at = scenario.discarded_at.clone();
            existing.discard_reason = scenario.discard_reason.clone();
        }
        Ok(())
    }

    fn set_asset_risk(&mut self, asset_id: i64, risk: &Value) -> Result<(), AppError> {
        if !self.state.assets.contains_key(&asset_id) {
            return Err(AppError::not_found(
                format!("Ativo {asset_id} não encontrado."),
                Vec::new(),
            ));
        }
        self.state.asset_risk.insert(asset_id, risk.clone());
        Ok(())
    }
}

#[async_trait]
impl Store for InMemoryStore {
    async fn with_read_boxed(&self, f: ReadFn) -> BoxedResult {
        let snapshot = self
            .state
            .lock()
            .expect("in-memory store mutex not poisoned")
            .clone();
        let tx = InMemoryTx { state: snapshot };
        f(&tx)
    }

    async fn with_write_boxed(&self, dry_run: bool, f: WriteFn) -> BoxedResult {
        let mut guard = self
            .state
            .lock()
            .expect("in-memory store mutex not poisoned");
        let mut tx = InMemoryTx {
            state: guard.clone(),
        };
        let result = f(&mut tx);
        if result.is_ok() && !dry_run {
            *guard = tx.state;
        }
        result
    }
}
