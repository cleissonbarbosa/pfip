//! Phase 6 "what if" scenarios (`fase-6-risco-e-projecoes.md`, section 2.10):
//! `scenario_create`, `scenario_list`, `scenario_diff` and `scenario_discard`.
//!
//! A scenario is an isolated copy of the database (`ScenarioPort`). The `scenario` parameter
//! of the other tools runs them on the copy (`AppService::execute_in_scenario`); these four
//! tools always run on the main database.

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use jiff::civil::Date;
use pfip_domain::{AllocationStatus, ClassAllocationRow, LedgerEntry, Scope};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::audit::AuditEffect;
use crate::capabilities::allocation::compute_allocation_for_evaluated;
use crate::capabilities::goals::goal_base_dates;
use crate::capabilities::risk::{load_risk_base, money2};
use crate::capability::{Capability, Level, PreparedFuture, Toolset, WriteOutcome};
use crate::context::{CallOptions, Ctx};
use crate::error::AppError;
use crate::ports::{
    EntryFilter, MarketRefreshPort, NewScenario, ScenarioRecord, Store, StoreExt, StoreRead,
    StoreWrite,
};

/// Most scenarios open at once.
pub const MAX_OPEN_SCENARIOS: usize = 5;
/// Days a discarded copy is kept before the `backup` routine removes it.
pub const DISCARDED_COPY_DAYS: i64 = 30;
/// Most entries listed by `scenario_diff`.
pub const MAX_DIFF_ENTRIES: usize = 50;
/// Storage name used inside a `dry_run` of `scenario_create` (no copy is made).
const DRY_RUN_STORAGE: &str = "dry-run.ferrous";

fn validate_name(raw: &str) -> Result<String, AppError> {
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > 120 {
        return Err(AppError::validation(
            "name",
            "O nome do cenário precisa ter de 1 a 120 caracteres.",
            "Use um nome curto que diga a hipótese, como \"Vender o apartamento\".",
        ));
    }
    Ok(name.to_string())
}

fn too_many(open: usize) -> AppError {
    AppError::limit_exceeded(
        "scenario",
        format!("Já há {open} cenários abertos; o máximo é {MAX_OPEN_SCENARIOS}."),
        "Descarte um cenário com `scenario_discard` antes de criar outro.",
    )
}

fn scenario_not_found(id: i64) -> AppError {
    AppError::not_found(
        format!("Cenário {id} não encontrado."),
        vec!["Use `scenario_list` para ver os cenários.".to_string()],
    )
}

// ============================================================================
// scenario_create
// ============================================================================

/// Entrada de `scenario_create`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScenarioCreateInput {
    /// Nome do cenário.
    pub name: String,
    /// A hipótese, em palavras.
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Saída de `scenario_create` e `scenario_discard`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScenarioOutput {
    pub scenario: ScenarioRecord,
    pub dry_run: bool,
    #[serde(default)]
    pub audit_id: Option<i64>,
}

pub struct ScenarioCreate;

impl Capability for ScenarioCreate {
    const NAME: &'static str = "scenario_create";
    const TITLE: &'static str = "Criar cenário \"e se\"";
    const DESCRIPTION: &'static str = "Cria um cenário \"e se\": uma cópia isolada de todos os dados, para testar uma hipótese (vender um ativo, mudar a política, um aporte grande) sem tocar nos dados reais. Depois, passe o `id` no parâmetro `scenario` das outras ferramentas para ler e escrever na cópia, e use `scenario_diff` para comparar com o real. No máximo 5 cenários ficam abertos. Um cenário nunca é incorporado aos dados reais. Desfazer a criação descarta o cenário.";
    const LEVEL: Level = Level::Reversible;
    const TOOLSET: Toolset = Toolset::Risk;
    const PHASE: u8 = 6;
    const HTTP: bool = false;
    const SCENARIO: bool = false;

    type Input = ScenarioCreateInput;
    type Output = ScenarioOutput;

    fn call_options(input: &Self::Input) -> CallOptions {
        CallOptions {
            dry_run: input.dry_run,
            idempotency_key: input.idempotency_key.clone(),
            ..CallOptions::default()
        }
    }

    fn set_write_meta(output: &mut Self::Output, dry_run: bool, audit_id: Option<i64>) {
        output.dry_run = dry_run;
        output.audit_id = audit_id;
    }

    /// Makes the copy outside the write transaction. A `dry_run` makes none.
    fn prepare_write<'a>(
        ctx: &'a Ctx,
        store: &'a Arc<dyn Store>,
        _market: &'a Arc<dyn MarketRefreshPort>,
        input: &'a Self::Input,
    ) -> PreparedFuture<'a> {
        Box::pin(async move {
            validate_name(&input.name)?;
            if ctx.options.dry_run {
                return Ok(Box::new(None::<String>) as Box<dyn Any + Send>);
            }
            let all = store.with_read(|r| r.list_scenarios(true)).await?;
            let open = all.iter().filter(|s| s.discarded_at.is_none()).count();
            if open >= MAX_OPEN_SCENARIOS {
                return Err(too_many(open));
            }
            let mut used: BTreeSet<String> = all.into_iter().map(|s| s.storage).collect();
            used.extend(ctx.scenarios.list()?);
            let storage = (1..)
                .map(|n: u32| format!("scenario-{n:04}.ferrous"))
                .find(|name| !used.contains(name))
                .unwrap_or_else(|| "scenario-overflow.ferrous".to_string());
            ctx.scenarios.create_copy(&storage)?;
            Ok(Box::new(Some(storage)) as Box<dyn Any + Send>)
        })
    }

    fn run_write_with_prepared(
        ctx: &Ctx,
        store: &mut dyn StoreWrite,
        input: Self::Input,
        prepared: Box<dyn Any + Send>,
    ) -> Result<WriteOutcome<Self::Output>, AppError> {
        let storage = prepared
            .downcast::<Option<String>>()
            .ok()
            .and_then(|s| *s)
            .unwrap_or_else(|| DRY_RUN_STORAGE.to_string());
        let name = validate_name(&input.name)?;
        let open = store.list_scenarios(false)?.len();
        if open >= MAX_OPEN_SCENARIOS {
            return Err(too_many(open));
        }
        let now = ctx.clock.now_utc_iso();
        let scenario = store.insert_scenario(&NewScenario {
            name,
            storage,
            base_at: now.clone(),
            notes: input
                .notes
                .map(|n| n.trim().to_string())
                .filter(|n| !n.is_empty()),
            created_by: ctx.actor.as_str().to_string(),
            created_at: now,
        })?;
        Ok(WriteOutcome::new(
            ScenarioOutput {
                scenario: scenario.clone(),
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            AuditEffect::ScenarioCreate { scenario },
        ))
    }
}

// ============================================================================
// scenario_list
// ============================================================================

/// Entrada de `scenario_list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScenarioListInput {
    /// Inclui os cenários descartados.
    #[serde(default)]
    pub include_discarded: bool,
}

/// Um cenário na lista.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScenarioItem {
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub notes: Option<String>,
    /// Instante em que a cópia foi feita.
    pub base_at: String,
    pub created_by: String,
    pub created_at: String,
    #[serde(default)]
    pub discarded_at: Option<String>,
    #[serde(default)]
    pub discard_reason: Option<String>,
    /// A cópia ainda existe (descartada há menos de 30 dias, ou aberta).
    pub copy_available: bool,
}

/// Saída de `scenario_list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScenarioListOutput {
    pub items: Vec<ScenarioItem>,
    /// Máximo de cenários abertos ao mesmo tempo.
    pub max_open: usize,
}

pub struct ScenarioList;

impl Capability for ScenarioList {
    const NAME: &'static str = "scenario_list";
    const TITLE: &'static str = "Listar cenários \"e se\"";
    const DESCRIPTION: &'static str = "Lista os cenários \"e se\" abertos (com `include_discarded`, também os descartados), com nome, hipótese, quando a cópia foi feita e se ela ainda existe. Use o `id` no parâmetro `scenario` das outras ferramentas. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Risk;
    const PHASE: u8 = 6;
    const HTTP: bool = false;
    const SCENARIO: bool = false;

    type Input = ScenarioListInput;
    type Output = ScenarioListOutput;

    fn run_read(
        ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let items = store
            .list_scenarios(input.include_discarded)?
            .into_iter()
            .map(|s| ScenarioItem {
                copy_available: ctx.scenarios.exists(&s.storage),
                id: s.id,
                name: s.name,
                notes: s.notes,
                base_at: s.base_at,
                created_by: s.created_by,
                created_at: s.created_at,
                discarded_at: s.discarded_at,
                discard_reason: s.discard_reason,
            })
            .collect();
        Ok(ScenarioListOutput {
            items,
            max_open: MAX_OPEN_SCENARIOS,
        })
    }
}

// ============================================================================
// scenario_discard
// ============================================================================

/// Entrada de `scenario_discard`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScenarioDiscardInput {
    /// Identificador do cenário.
    pub scenario: i64,
    /// Confirmação explícita, depois de mostrar ao usuário o que será descartado.
    #[serde(default)]
    pub confirm: bool,
    /// Motivo do descarte.
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

pub struct ScenarioDiscard;

impl Capability for ScenarioDiscard {
    const NAME: &'static str = "scenario_discard";
    const TITLE: &'static str = "Descartar cenário \"e se\"";
    const DESCRIPTION: &'static str = "Descarta um cenário \"e se\": ele sai de uso e nenhuma ferramenta opera mais nele. A cópia fica guardada por 30 dias, e nesse prazo `audit_undo` reabre o cenário; depois a rotina de backup a apaga. Pede `confirm: true` e `reason`. Nada passa para os dados reais.";
    const LEVEL: Level = Level::Sensitive;
    const TOOLSET: Toolset = Toolset::Risk;
    const PHASE: u8 = 6;
    const HTTP: bool = false;
    const SCENARIO: bool = false;

    type Input = ScenarioDiscardInput;
    type Output = ScenarioOutput;

    fn call_options(input: &Self::Input) -> CallOptions {
        CallOptions {
            dry_run: input.dry_run,
            idempotency_key: input.idempotency_key.clone(),
            confirm: input.confirm,
            reason: input.reason.clone(),
            ..CallOptions::default()
        }
    }

    fn set_write_meta(output: &mut Self::Output, dry_run: bool, audit_id: Option<i64>) {
        output.dry_run = dry_run;
        output.audit_id = audit_id;
    }

    fn preview_confirmation(
        _ctx: &Ctx,
        store: &dyn StoreRead,
        input: &Self::Input,
    ) -> Result<String, AppError> {
        let scenario = store
            .get_scenario(input.scenario)?
            .ok_or_else(|| scenario_not_found(input.scenario))?;
        Ok(format!(
            "Descartar o cenário #{} ('{}'): ele sai de uso e a cópia fica guardada por {DISCARDED_COPY_DAYS} dias. Nada passa para os dados reais.",
            scenario.id, scenario.name
        ))
    }

    fn run_write(
        ctx: &Ctx,
        store: &mut dyn StoreWrite,
        input: Self::Input,
    ) -> Result<WriteOutcome<Self::Output>, AppError> {
        let before = store
            .get_scenario(input.scenario)?
            .ok_or_else(|| scenario_not_found(input.scenario))?;
        if before.discarded_at.is_some() {
            return Err(AppError::conflict(
                format!("O cenário #{} já foi descartado.", before.id),
                "Nada a fazer.",
            ));
        }
        let after = ScenarioRecord {
            discarded_at: Some(ctx.clock.now_utc_iso()),
            discard_reason: input
                .reason
                .map(|r| r.trim().to_string())
                .filter(|r| !r.is_empty()),
            ..before.clone()
        };
        store.update_scenario(&after)?;
        if !ctx.options.dry_run {
            ctx.scenarios.close(&after.storage);
        }
        Ok(WriteOutcome::new(
            ScenarioOutput {
                scenario: after.clone(),
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            AuditEffect::ScenarioDiscard { before, after },
        ))
    }
}

// ============================================================================
// scenario_diff
// ============================================================================

/// Entrada de `scenario_diff`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScenarioDiffInput {
    /// Identificador do cenário.
    pub scenario: i64,
    /// Data de referência (`AAAA-MM-DD`); padrão: hoje em `America/Sao_Paulo`.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub as_of: Option<Date>,
}

/// Um valor no principal e no cenário.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ValuePair {
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub main_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub scenario_brl: Decimal,
    /// Cenário menos principal.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub difference_brl: Decimal,
}

impl ValuePair {
    fn new(main: Decimal, scenario: Decimal) -> Self {
        Self {
            main_brl: money2(main),
            scenario_brl: money2(scenario),
            difference_brl: money2(scenario - main),
        }
    }
}

/// Uma classe de alocação no principal e no cenário.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClassDiff {
    pub class_code: String,
    pub class_name: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub main_value_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub scenario_value_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub main_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub scenario_pct: Decimal,
    #[serde(default)]
    pub main_status: Option<AllocationStatus>,
    #[serde(default)]
    pub scenario_status: Option<AllocationStatus>,
}

/// Uma posição que mudou.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PositionDiff {
    pub account_id: i64,
    pub account_name: String,
    pub asset_id: i64,
    pub asset_name: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub main_quantity: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub scenario_quantity: Decimal,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub main_value_brl: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub scenario_value_brl: Option<Decimal>,
}

/// Um lançamento criado ou anulado no cenário.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EntryChange {
    /// `created` ou `voided`.
    pub change: String,
    pub entry: LedgerEntry,
}

/// Lançamentos criados ou anulados no cenário.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EntriesDiff {
    /// Total de mudanças, mesmo além das listadas.
    pub total: usize,
    /// No máximo 50.
    pub items: Vec<EntryChange>,
}

/// Uma versão da política.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PolicyRef {
    pub id: i64,
    pub version: i64,
    #[schemars(with = "String")]
    pub effective_from: Date,
}

/// A política vigente no principal e no cenário, quando diferem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PolicyDiff {
    #[serde(default)]
    pub main: Option<PolicyRef>,
    #[serde(default)]
    pub scenario: Option<PolicyRef>,
}

/// A data projetada de uma meta no cenário base das premissas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoalDateDiff {
    pub goal_id: i64,
    pub name: String,
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub main_date: Option<Date>,
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub scenario_date: Option<Date>,
}

/// Saída de `scenario_diff`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScenarioDiffOutput {
    pub scenario: ScenarioRecord,
    #[schemars(with = "String")]
    pub as_of: Date,
    pub net_worth: ValuePair,
    pub investable: ValuePair,
    /// Alocação por classe, com a situação diante da banda em cada lado.
    pub allocation: Vec<ClassDiff>,
    /// Posições com quantidade ou valor diferente.
    pub positions: Vec<PositionDiff>,
    pub entries: EntriesDiff,
    /// Presente quando a versão da política difere.
    #[serde(default)]
    pub policy: Option<PolicyDiff>,
    /// Data projetada de cada meta, quando há premissas.
    pub goals: Vec<GoalDateDiff>,
}

struct PositionSnap {
    account_name: String,
    asset_name: String,
    quantity: Decimal,
    value: Option<Decimal>,
}

/// One side of the comparison, computed inside its own store.
struct DiffSide {
    net_worth: Decimal,
    investable: Decimal,
    classes: Vec<ClassAllocationRow>,
    positions: BTreeMap<(i64, i64), PositionSnap>,
    entries: Vec<LedgerEntry>,
    policy: Option<PolicyRef>,
    goals: BTreeMap<i64, (String, Option<Date>)>,
}

fn diff_side(store: &dyn StoreRead, as_of: Date) -> Result<DiffSide, AppError> {
    let base = load_risk_base(store, as_of)?;
    let classes = base
        .policy
        .as_ref()
        .map(|p| compute_allocation_for_evaluated(&base.evaluated, p, as_of).classes)
        .unwrap_or_default();
    let maps = &base.evaluated.maps;
    let positions = base
        .evaluated
        .evaluations
        .iter()
        .filter(|e| !e.quantity.is_zero() || e.value_brl.is_some_and(|v| !v.is_zero()))
        .map(|e| {
            (
                (e.account_id, e.asset_id),
                PositionSnap {
                    account_name: maps
                        .accounts
                        .get(&e.account_id)
                        .map(|a| a.name.clone())
                        .unwrap_or_default(),
                    asset_name: maps
                        .assets
                        .get(&e.asset_id)
                        .map(|a| a.name.clone())
                        .unwrap_or_default(),
                    quantity: e.quantity.0,
                    value: e.value_brl,
                },
            )
        })
        .collect();
    let entries = store.list_entries(&EntryFilter {
        include_voided: true,
        limit: 1_000_000,
        ..EntryFilter::default()
    })?;
    let policy = base.policy.as_ref().map(|p| PolicyRef {
        id: p.id,
        version: p.version,
        effective_from: p.effective_from,
    });
    Ok(DiffSide {
        net_worth: base.total(Scope::Total),
        investable: base.total(Scope::Investable),
        classes,
        positions,
        entries,
        policy,
        goals: goal_base_dates(store, as_of)?,
    })
}

pub struct ScenarioDiff;

impl Capability for ScenarioDiff {
    const NAME: &'static str = "scenario_diff";
    const TITLE: &'static str = "Comparar cenário com o real";
    const DESCRIPTION: &'static str = "Compara um cenário \"e se\" com os dados reais, em termos de domínio: patrimônio total e investível, alocação por classe com a situação diante da banda, posições que mudaram (quantidade e valor), lançamentos criados ou anulados no cenário (até 50, com o total), a política quando a versão difere e a data projetada de cada meta quando há premissas. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Risk;
    const PHASE: u8 = 6;
    const HTTP: bool = false;
    const SCENARIO: bool = false;

    type Input = ScenarioDiffInput;
    type Output = ScenarioDiffOutput;

    fn call_options(input: &Self::Input) -> CallOptions {
        CallOptions {
            as_of: input.as_of,
            ..CallOptions::default()
        }
    }

    fn run_read(
        ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let scenario = store
            .get_scenario(input.scenario)?
            .ok_or_else(|| scenario_not_found(input.scenario))?;
        if scenario.discarded_at.is_some() {
            return Err(AppError::conflict(
                format!("O cenário #{} foi descartado.", scenario.id),
                "Reabra com `audit_undo` em até 30 dias, ou crie outro cenário.",
            ));
        }
        let as_of = ctx.effective_as_of();
        let main = diff_side(store, as_of)?;
        let copy = ctx
            .scenarios
            .read_sync(
                &scenario.storage,
                Box::new(move |reader| {
                    diff_side(reader, as_of).map(|side| Box::new(side) as Box<dyn Any + Send>)
                }),
            )?
            .downcast::<DiffSide>()
            .map_err(|_| AppError::internal("scenario-diff", "Falha ao ler a cópia do cenário."))?;
        Ok(compare(scenario, as_of, &main, &copy))
    }
}

fn compare(
    scenario: ScenarioRecord,
    as_of: Date,
    main: &DiffSide,
    copy: &DiffSide,
) -> ScenarioDiffOutput {
    // Allocation, by class code, in the order of the main side and then the new ones.
    let mut codes: Vec<&str> = main.classes.iter().map(|c| c.class_code.as_str()).collect();
    for c in &copy.classes {
        if !codes.contains(&c.class_code.as_str()) {
            codes.push(&c.class_code);
        }
    }
    let allocation = codes
        .into_iter()
        .map(|code| {
            let m = main.classes.iter().find(|c| c.class_code == code);
            let s = copy.classes.iter().find(|c| c.class_code == code);
            ClassDiff {
                class_code: code.to_string(),
                class_name: m.or(s).map(|c| c.class_name.clone()).unwrap_or_default(),
                main_value_brl: money2(m.map(|c| c.value_brl).unwrap_or_default()),
                scenario_value_brl: money2(s.map(|c| c.value_brl).unwrap_or_default()),
                main_pct: money2(m.map(|c| c.actual_pct).unwrap_or_default()),
                scenario_pct: money2(s.map(|c| c.actual_pct).unwrap_or_default()),
                main_status: m.map(|c| c.status),
                scenario_status: s.map(|c| c.status),
            }
        })
        .collect();

    let keys: BTreeSet<(i64, i64)> = main
        .positions
        .keys()
        .chain(copy.positions.keys())
        .copied()
        .collect();
    let positions = keys
        .into_iter()
        .filter_map(|key| {
            let m = main.positions.get(&key);
            let s = copy.positions.get(&key);
            let quantity = |p: Option<&PositionSnap>| p.map(|p| p.quantity).unwrap_or_default();
            let value = |p: Option<&PositionSnap>| p.and_then(|p| p.value);
            let changed = quantity(m) != quantity(s) || value(m) != value(s);
            changed.then(|| {
                let names = m.or(s).expect("one side has the position");
                PositionDiff {
                    account_id: key.0,
                    account_name: names.account_name.clone(),
                    asset_id: key.1,
                    asset_name: names.asset_name.clone(),
                    main_quantity: quantity(m),
                    scenario_quantity: quantity(s),
                    main_value_brl: value(m).map(money2),
                    scenario_value_brl: value(s).map(money2),
                }
            })
        })
        .collect();

    // An entry of the copy is the scenario's when the main database has no entry with the same
    // id and fingerprint; it was voided in the scenario when its main twin is still active.
    let main_entries: BTreeMap<i64, &LedgerEntry> =
        main.entries.iter().map(|e| (e.id, e)).collect();
    let mut changes: Vec<EntryChange> = Vec::new();
    for entry in &copy.entries {
        match main_entries.get(&entry.id) {
            Some(twin) if twin.fingerprint == entry.fingerprint => {
                if entry.is_voided() && !twin.is_voided() {
                    changes.push(EntryChange {
                        change: "voided".into(),
                        entry: entry.clone(),
                    });
                }
            }
            _ => changes.push(EntryChange {
                change: "created".into(),
                entry: entry.clone(),
            }),
        }
    }
    let total = changes.len();
    changes.truncate(MAX_DIFF_ENTRIES);

    let policy = (main.policy != copy.policy).then(|| PolicyDiff {
        main: main.policy.clone(),
        scenario: copy.policy.clone(),
    });

    let goal_ids: BTreeSet<i64> = main
        .goals
        .keys()
        .chain(copy.goals.keys())
        .copied()
        .collect();
    let goals = goal_ids
        .into_iter()
        .map(|id| {
            let m = main.goals.get(&id);
            let s = copy.goals.get(&id);
            GoalDateDiff {
                goal_id: id,
                name: m.or(s).map(|g| g.0.clone()).unwrap_or_default(),
                main_date: m.and_then(|g| g.1),
                scenario_date: s.and_then(|g| g.1),
            }
        })
        .collect();

    ScenarioDiffOutput {
        scenario,
        as_of,
        net_worth: ValuePair::new(main.net_worth, copy.net_worth),
        investable: ValuePair::new(main.investable, copy.investable),
        allocation,
        positions,
        entries: EntriesDiff {
            total,
            items: changes,
        },
        policy,
        goals,
    }
}

// ============================================================================
// Pruning (`backup` routine)
// ============================================================================

/// Whether a scenario discarded at `discarded_at` has passed the [`DISCARDED_COPY_DAYS`] keep.
fn copy_expired(discarded_at: &str, now: jiff::Timestamp) -> bool {
    let keep = jiff::SignedDuration::from_hours(DISCARDED_COPY_DAYS * 24);
    discarded_at
        .parse::<jiff::Timestamp>()
        .ok()
        .and_then(|at| at.checked_add(keep).ok())
        .is_some_and(|until| until <= now)
}

/// Removes the copies of the scenarios discarded more than [`DISCARDED_COPY_DAYS`] days ago,
/// in the same step in which `backup` prunes old backups. The rows stay. Returns how many
/// copies were removed.
pub async fn prune_discarded_scenarios(
    service: &crate::executor::AppService,
) -> Result<usize, AppError> {
    let now = service.clock().now_utc();
    let scenarios = service
        .store()
        .with_read(|r| r.list_scenarios(true))
        .await?;
    let port = service.scenarios();
    let mut removed = 0;
    for scenario in scenarios {
        let Some(discarded_at) = scenario.discarded_at.as_deref() else {
            continue;
        };
        if copy_expired(discarded_at, now) && port.exists(&scenario.storage) {
            port.delete(&scenario.storage)?;
            removed += 1;
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::copy_expired;

    #[test]
    fn a_discarded_copy_is_kept_for_thirty_days() {
        let now: jiff::Timestamp = "2026-12-31T12:00:00Z".parse().unwrap();
        assert!(!copy_expired("2026-12-01T12:00:01Z", now));
        assert!(copy_expired("2026-12-01T12:00:00Z", now));
        assert!(copy_expired("2026-11-01T00:00:00Z", now));
        assert!(!copy_expired("not a date", now));
    }
}
