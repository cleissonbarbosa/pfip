//! Phase 6 risk capabilities (`fase-6-risco-e-projecoes.md`, sections 2.1 to 2.7):
//! `exposure_get`, `concentration_get`, `liquidity_get`, `stress_test_run`,
//! `stress_scenario_upsert` and `risk_history_get`, plus the risk view of the portfolio that
//! the goals, the overview and the `risk_check` routine share.

use std::collections::BTreeMap;

use jiff::civil::Date;
use pfip_domain::risk::{
    ExposureDimension, ExposureItem, GroupShare, IncompleteItem, LimitBreach, Liquidity,
    LiquidityBucket, MaturityItem, MaturityMonth, ReserveCheck, RiskLimits, RiskOverrides,
    RiskPosition, compute_concentration, compute_exposure, compute_fgc, compute_liquidity,
    derive_risk_attributes, parse_risk_overrides,
};
use pfip_domain::risk_history::{Drawdown, MonthReturn, compute_risk_history};
use pfip_domain::rules::fgc::{FgcRuleSet, fgc_rules_for};
use pfip_domain::stress::{
    ClassLoss, Contributor, NotShocked, Shocks, StressInput, StressTotals, run_stress,
};
use pfip_domain::{
    BandType, ClassAllocationRow, FreshnessStatus, PerformancePeriod, PolicyTargetInput,
    QualityBlock, QualityIssue, Scope, resolve_period_from, round_half_to_even, round_output_2,
};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::audit::AuditEffect;
use crate::capabilities::allocation::{
    is_asset_investable, policy_to_domain_targets, resolve_class_identity,
};
use crate::capabilities::common::{EvaluatedPortfolio, evaluate_as_of, load_br_calendar};
use crate::capabilities::performance::portfolio_twr;
use crate::capability::{Capability, Level, Toolset, WriteOutcome};
use crate::context::{CallOptions, Ctx};
use crate::error::AppError;
use crate::ports::{
    AllocationPolicyRecord, NewStressScenario, StoreRead, StoreWrite, StressScenarioRecord,
};

/// Default number of largest positions in `concentration_get`.
pub const DEFAULT_TOP: usize = 10;
/// Maximum number of largest positions in `concentration_get`.
pub const MAX_TOP: usize = 50;
/// Default maturity horizon of `liquidity_get`, in months.
pub const DEFAULT_HORIZON_MONTHS: u32 = 24;
/// Maximum maturity horizon of `liquidity_get`, in months.
pub const MAX_HORIZON_MONTHS: u32 = 120;
/// Months of cash flow averaged for the reserve in months of expenses.
const EXPENSE_MONTHS: usize = 12;

// ============================================================================
// Rounding at the output
// ============================================================================

/// Two decimals, half to even, always written with two places.
pub(crate) fn money2(value: Decimal) -> Decimal {
    let mut out = round_output_2(value);
    out.rescale(2);
    out
}

fn fraction4(value: Decimal) -> Decimal {
    let mut out = round_half_to_even(value, 4);
    out.rescale(4);
    out
}

fn round_exposure_item(mut item: ExposureItem) -> ExposureItem {
    item.value_brl = money2(item.value_brl);
    item.share_pct = money2(item.share_pct);
    item
}

fn round_group(mut group: GroupShare) -> GroupShare {
    group.value_brl = money2(group.value_brl);
    group.share_pct = money2(group.share_pct);
    group
}

fn round_breach(mut breach: LimitBreach) -> LimitBreach {
    breach.value_brl = money2(breach.value_brl);
    breach.share_pct = money2(breach.share_pct);
    breach.excess_brl = money2(breach.excess_brl);
    breach
}

pub(crate) fn round_maturity_item(mut item: MaturityItem) -> MaturityItem {
    item.value_brl = money2(item.value_brl);
    item
}

fn round_reserve(mut reserve: ReserveCheck) -> ReserveCheck {
    reserve.monthly_expense = reserve.monthly_expense.map(money2);
    reserve.required = reserve.required.map(money2);
    reserve.available = money2(reserve.available);
    reserve.shortfall = reserve.shortfall.map(money2);
    reserve
}

fn round_totals(mut totals: StressTotals) -> StressTotals {
    totals.before = money2(totals.before);
    totals.after = money2(totals.after);
    totals.loss = money2(totals.loss);
    totals.loss_pct = money2(totals.loss_pct);
    totals
}

// ============================================================================
// The risk view of the portfolio
// ============================================================================

/// One quality issue of a position, with the scope it belongs to.
struct ScopedIssue {
    investable: bool,
    stale: bool,
    issue: QualityIssue,
}

/// Valued positions with their risk attributes, the active policy and its limits.
pub(crate) struct RiskBase {
    pub as_of: Date,
    pub evaluated: EvaluatedPortfolio,
    pub positions: Vec<RiskPosition>,
    pub policy: Option<AllocationPolicyRecord>,
    pub targets: Vec<PolicyTargetInput>,
    pub limits: RiskLimits,
    issues: Vec<ScopedIssue>,
    oldest: Vec<(bool, Date)>,
}

impl RiskBase {
    /// The quality block of the positions in `scope`.
    pub fn quality(&self, scope: Scope) -> QualityBlock {
        let in_scope = |investable: bool| scope == Scope::Total || investable;
        let mut quality = QualityBlock::empty(self.as_of);
        for (investable, date) in &self.oldest {
            if in_scope(*investable) {
                quality.record_data_date(*date);
            }
        }
        for item in self.issues.iter().filter(|i| in_scope(i.investable)) {
            if item.stale {
                quality.stale.push(item.issue.clone());
            } else {
                quality.missing.push(item.issue.clone());
            }
        }
        quality
    }

    /// Valued positions in `scope`, summed.
    pub fn total(&self, scope: Scope) -> Decimal {
        self.positions
            .iter()
            .filter(|p| scope == Scope::Total || p.investable)
            .filter_map(|p| p.value_brl)
            .sum()
    }

    pub fn band_type(&self) -> BandType {
        self.policy
            .as_ref()
            .map(|p| p.rules.band_type)
            .unwrap_or_default()
    }
}

/// Maturity date of an asset (`terms.maturity_date`).
pub(crate) fn maturity_date(terms: &Value) -> Option<Date> {
    terms
        .get("maturity_date")
        .and_then(Value::as_str)
        .and_then(|raw| raw.trim().parse::<Date>().ok())
}

/// Builds the risk view of the portfolio on `as_of` (`fase-6-risco-e-projecoes.md`, 2.1).
pub(crate) fn load_risk_base(store: &dyn StoreRead, as_of: Date) -> Result<RiskBase, AppError> {
    risk_base_from(store, evaluate_as_of(store, as_of)?, as_of)
}

/// [`load_risk_base`] over a portfolio already evaluated at `as_of`.
pub(crate) fn risk_base_from(
    store: &dyn StoreRead,
    evaluated: EvaluatedPortfolio,
    as_of: Date,
) -> Result<RiskBase, AppError> {
    let policy = store.get_active_policy()?;
    let rules = policy.as_ref().map(|p| &p.rules);
    let limits = match rules {
        Some(rules) => RiskLimits::parse(&rules.risk_limits)?,
        None => RiskLimits::default(),
    };
    let targets = policy
        .as_ref()
        .map(|p| policy_to_domain_targets(p, &evaluated.allocation_classes))
        .unwrap_or_default();
    let risk_map = store.get_asset_risk_map()?;

    let maps = &evaluated.maps;
    let mut positions = Vec::new();
    let mut issues = Vec::new();
    let mut oldest = Vec::new();
    for ev in &evaluated.evaluations {
        let (Some(account), Some(asset)) = (
            maps.accounts.get(&ev.account_id),
            maps.assets.get(&ev.asset_id),
        ) else {
            continue;
        };
        if ev.quantity.is_zero() && ev.value_brl.is_none_or(|v| v.is_zero()) {
            continue;
        }
        let institution = maps.institutions.get(&account.institution_id);
        let overrides = risk_map
            .get(&asset.id)
            .and_then(|raw| parse_risk_overrides(raw).ok())
            .unwrap_or_else(RiskOverrides::default);
        let attrs = derive_risk_attributes(asset, account, institution, &overrides);
        let (class_id, class_code, class_name) = resolve_class_identity(asset, &evaluated);
        let investable = is_asset_investable(asset, rules);

        let value_brl = match (ev.freshness, ev.value_brl) {
            (FreshnessStatus::Missing, _) | (_, None) => {
                issues.push(ScopedIssue {
                    investable,
                    stale: false,
                    issue: QualityIssue {
                        account_id: account.id,
                        account_name: account.name.clone(),
                        asset_id: Some(asset.id),
                        asset_name: Some(asset.name.clone()),
                        last_date: ev.data_date,
                        age_days: ev.age_days,
                        threshold_days: Some(ev.threshold_days),
                        reason: ev
                            .missing_reason
                            .clone()
                            .unwrap_or_else(|| "Posição sem valor na data de referência.".into()),
                    },
                });
                None
            }
            (freshness, Some(value)) => {
                if let Some(date) = ev.data_date {
                    oldest.push((investable, date));
                }
                if freshness == FreshnessStatus::Stale {
                    issues.push(ScopedIssue {
                        investable,
                        stale: true,
                        issue: QualityIssue {
                            account_id: account.id,
                            account_name: account.name.clone(),
                            asset_id: Some(asset.id),
                            asset_name: Some(asset.name.clone()),
                            last_date: ev.data_date,
                            age_days: ev.age_days,
                            threshold_days: Some(ev.threshold_days),
                            reason: "Valor declarado ultrapassou o prazo de atualização do tipo de ativo.".into(),
                        },
                    });
                }
                Some(value)
            }
        };

        positions.push(RiskPosition {
            account_id: account.id,
            asset_id: asset.id,
            asset_name: asset.name.clone(),
            asset_kind: asset.kind,
            institution_id: institution.map(|i| i.id),
            institution_name: institution.map(|i| i.name.clone()),
            class_id,
            class_code,
            class_name,
            investable,
            value_brl,
            method: ev.method,
            maturity_date: maturity_date(&asset.terms),
            attrs,
        });
    }

    Ok(RiskBase {
        as_of,
        evaluated,
        positions,
        policy,
        targets,
        limits,
        issues,
        oldest,
    })
}

/// Positions in `scope` with terms missing for a rule.
fn incomplete_items(positions: &[RiskPosition], scope: Scope) -> Vec<IncompleteItem> {
    positions
        .iter()
        .filter(|p| scope == Scope::Total || p.investable)
        .flat_map(|p| {
            p.attrs.incomplete.iter().map(|missing| IncompleteItem {
                account_id: p.account_id,
                asset_id: p.asset_id,
                asset_name: p.asset_name.clone(),
                missing: missing.clone(),
            })
        })
        .collect()
}

/// Recurring expense (`expenses − extraordinary_expenses`) of each recorded cash-flow month,
/// oldest first.
pub(crate) fn recurring_expenses(store: &dyn StoreRead) -> Result<Vec<Decimal>, AppError> {
    let mut months = store.list_cashflow_months(None, None)?;
    months.sort_by(|a, b| a.month.cmp(&b.month));
    Ok(months
        .iter()
        .map(|m| m.expenses - m.extraordinary_expenses)
        .collect())
}

/// Average of the last [`EXPENSE_MONTHS`] recurring expenses; `None` without cash flow.
pub(crate) fn average_monthly_expense(expenses: &[Decimal]) -> Option<Decimal> {
    if expenses.is_empty() {
        return None;
    }
    let start = expenses.len().saturating_sub(EXPENSE_MONTHS);
    let used = &expenses[start..];
    Some(used.iter().copied().sum::<Decimal>() / Decimal::from(used.len()))
}

/// Liquidity of the whole portfolio on the base date (shared with `overview_get` and
/// `risk_check`).
pub(crate) fn liquidity_of(
    store: &dyn StoreRead,
    base: &RiskBase,
    horizon_months: u32,
) -> Result<Liquidity, AppError> {
    let monthly_expense = average_monthly_expense(&recurring_expenses(store)?);
    Ok(compute_liquidity(
        &base.positions,
        base.as_of,
        horizon_months,
        base.limits.reserve.as_ref(),
        monthly_expense,
    ))
}

/// Most maturities in `overview_get`.
pub(crate) const OVERVIEW_MATURITIES: usize = 5;
/// Months ahead of `overview_get.next_maturities`.
pub(crate) const OVERVIEW_MATURITY_MONTHS: u32 = 6;

/// Up to five maturities in the next six months, earliest first (`overview_get`).
pub(crate) fn next_maturities(
    store: &dyn StoreRead,
    base: &RiskBase,
) -> Result<Vec<MaturityItem>, AppError> {
    let liquidity = liquidity_of(store, base, OVERVIEW_MATURITY_MONTHS)?;
    let mut items: Vec<MaturityItem> = liquidity
        .maturities
        .into_iter()
        .flat_map(|m| m.items)
        .map(round_maturity_item)
        .collect();
    items.sort_by(|a, b| {
        a.maturity_date
            .cmp(&b.maturity_date)
            .then(b.value_brl.cmp(&a.value_brl))
            .then(a.asset_id.cmp(&b.asset_id))
    });
    items.truncate(OVERVIEW_MATURITIES);
    Ok(items)
}

// ============================================================================
// exposure_get
// ============================================================================

/// Entrada de `exposure_get`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ExposureGetInput {
    /// Dimensão: `class`, `asset_kind`, `currency`, `country`, `institution`, `issuer`,
    /// `indexer` ou `liquidity`.
    pub dimension: ExposureDimension,
    /// Recorte: `total` (padrão, o patrimônio todo) ou `investable` (a carteira investível).
    #[serde(default)]
    pub scope: Option<Scope>,
    /// Data de referência (`AAAA-MM-DD`); padrão: hoje em `America/Sao_Paulo`.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub as_of: Option<Date>,
}

/// Saída de `exposure_get`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ExposureGetOutput {
    pub dimension: ExposureDimension,
    pub scope: Scope,
    #[schemars(with = "String")]
    pub as_of: Date,
    /// Soma dos valores das posições com valor no recorte, em reais.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub total_brl: Decimal,
    /// Categorias em ordem decrescente de valor. `adjusted` diz que algum ativo da categoria
    /// tem o atributo vindo de ajuste (`asset.risk`).
    pub items: Vec<ExposureItem>,
    /// Ativos com cadastro que falta para alguma regra (emissor, produto).
    pub incomplete: Vec<IncompleteItem>,
    pub quality: QualityBlock,
}

pub struct ExposureGet;

impl Capability for ExposureGet {
    const NAME: &'static str = "exposure_get";
    const TITLE: &'static str = "Exposição do patrimônio";
    const DESCRIPTION: &'static str = "Distribui o patrimônio total (padrão) ou a carteira investível por uma dimensão: classe, tipo de ativo, moeda de exposição, país, instituição, emissor, indexador ou faixa de liquidez. Devolve o valor e a participação de cada categoria, em ordem decrescente, e marca as que têm atributo vindo de ajuste do ativo. Posições sem valor ficam fora do total e aparecem em `quality`; ativos com cadastro que falta aparecem em `incomplete`. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Risk;
    const PHASE: u8 = 6;

    type Input = ExposureGetInput;
    type Output = ExposureGetOutput;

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
        let base = load_risk_base(store, ctx.effective_as_of())?;
        let scope = input.scope.unwrap_or_default();
        let exposure = compute_exposure(&base.positions, input.dimension, scope);
        Ok(ExposureGetOutput {
            dimension: input.dimension,
            scope,
            as_of: base.as_of,
            total_brl: money2(exposure.total),
            items: exposure
                .items
                .into_iter()
                .map(round_exposure_item)
                .collect(),
            incomplete: exposure.incomplete,
            quality: base.quality(scope),
        })
    }
}

// ============================================================================
// concentration_get
// ============================================================================

/// Entrada de `concentration_get`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConcentrationGetInput {
    /// Quantas das maiores posições listar (padrão 10, máximo 50).
    #[serde(default)]
    pub top: Option<usize>,
    /// Data de referência (`AAAA-MM-DD`); padrão: hoje em `America/Sao_Paulo`.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub as_of: Option<Date>,
}

/// Uma posição entre as maiores, somando o ativo em todas as contas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TopPosition {
    pub asset_id: i64,
    pub asset_name: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub value_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub share_pct: Decimal,
}

/// Cobertura do FGC por grupo de emissor (sobre o patrimônio total).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FgcBlock {
    /// Conjunto de regras vigente na data, com a fonte e a data de verificação.
    pub rule_set: FgcRuleSet,
    /// Por grupo de emissor: coberto, dentro do limite e acima dele.
    pub groups: Vec<FgcGroupOut>,
    /// Soma do que fica dentro do limite em todos os grupos.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub within_limit_total_brl: Decimal,
    /// Teto global por pessoa, para garantias pagas num período de quatro anos.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub global_cap_brl: Decimal,
    /// Quanto da soma dentro dos limites passa do teto global (só informativo).
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub above_global_cap_brl: Decimal,
}

/// Um grupo de emissor no FGC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FgcGroupOut {
    /// Chave normalizada do grupo (sem acentos, minúsculas).
    pub key: String,
    pub issuer_group: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub covered_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub within_limit_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub above_limit_brl: Decimal,
}

/// Saída de `concentration_get`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConcentrationGetOutput {
    #[schemars(with = "String")]
    pub as_of: Date,
    /// Carteira investível com valor, em reais.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub investable_total_brl: Decimal,
    pub top_positions: Vec<TopPosition>,
    /// Soma das participações das cinco maiores posições.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub top5_share_pct: Decimal,
    /// Soma dos quadrados das participações, como fração de 0 a 1.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub concentration_index: Decimal,
    #[serde(default)]
    pub largest_issuer: Option<GroupShare>,
    #[serde(default)]
    pub largest_institution: Option<GroupShare>,
    /// Tetos de `risk_limits` da política vigente.
    pub limits: RiskLimits,
    /// Ativos, emissores e instituições acima de um teto da política.
    pub limit_breaches: Vec<LimitBreach>,
    /// Cobertura do FGC; nula antes da vigência das regras conhecidas.
    #[serde(default)]
    pub fgc: Option<FgcBlock>,
    pub incomplete: Vec<IncompleteItem>,
    pub quality: QualityBlock,
}

pub struct ConcentrationGet;

impl Capability for ConcentrationGet {
    const NAME: &'static str = "concentration_get";
    const TITLE: &'static str = "Concentração e FGC";
    const DESCRIPTION: &'static str = "Mede a concentração da carteira investível: as maiores posições (padrão 10, máximo 50), a soma das cinco maiores, o índice de concentração (soma dos quadrados das participações, de 0 a 1), o maior emissor e a maior instituição, e os excessos sobre os tetos de `risk_limits` da política. Também mostra a cobertura do FGC sobre o patrimônio total, por grupo de emissor: o que fica dentro e o que passa do limite por instituição ou conglomerado. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Risk;
    const PHASE: u8 = 6;

    type Input = ConcentrationGetInput;
    type Output = ConcentrationGetOutput;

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
        let top = input.top.unwrap_or(DEFAULT_TOP);
        if top == 0 || top > MAX_TOP {
            return Err(AppError::validation(
                "top",
                format!("`top` precisa ficar entre 1 e {MAX_TOP}; recebido {top}."),
                "Use um valor de 1 a 50.",
            ));
        }
        let base = load_risk_base(store, ctx.effective_as_of())?;
        let concentration = compute_concentration(&base.positions, top, Some(&base.limits));
        let fgc = fgc_rules_for(base.as_of).map(|rules| {
            let coverage = compute_fgc(&base.positions, rules);
            FgcBlock {
                rule_set: coverage.rule_set.clone(),
                groups: coverage
                    .groups
                    .into_iter()
                    .map(|g| FgcGroupOut {
                        key: g.key,
                        issuer_group: g.label,
                        covered_brl: money2(g.covered_brl),
                        within_limit_brl: money2(g.within_limit_brl),
                        above_limit_brl: money2(g.above_limit_brl),
                    })
                    .collect(),
                within_limit_total_brl: money2(coverage.within_limit_total),
                global_cap_brl: money2(coverage.rule_set.global_cap),
                above_global_cap_brl: money2(coverage.above_global_cap),
            }
        });
        Ok(ConcentrationGetOutput {
            as_of: base.as_of,
            investable_total_brl: money2(concentration.investable_total),
            top_positions: concentration
                .top_positions
                .into_iter()
                .map(|p| TopPosition {
                    asset_id: p.asset_id,
                    asset_name: p.asset_name,
                    value_brl: money2(p.value_brl),
                    share_pct: money2(p.share_pct),
                })
                .collect(),
            top5_share_pct: money2(concentration.top5_share_pct),
            concentration_index: fraction4(concentration.concentration_index),
            largest_issuer: concentration.largest_issuer.map(round_group),
            largest_institution: concentration.largest_institution.map(round_group),
            limits: base.limits.clone(),
            limit_breaches: concentration
                .limit_breaches
                .into_iter()
                .map(round_breach)
                .collect(),
            fgc,
            incomplete: incomplete_items(&base.positions, Scope::Total),
            quality: base.quality(Scope::Total),
        })
    }
}

// ============================================================================
// liquidity_get
// ============================================================================

/// Entrada de `liquidity_get`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LiquidityGetInput {
    /// Horizonte do calendário de vencimentos, em meses (padrão 24, máximo 120).
    #[serde(default)]
    pub horizon_months: Option<u32>,
    /// Data de referência (`AAAA-MM-DD`); padrão: hoje em `America/Sao_Paulo`.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub as_of: Option<Date>,
}

/// Saída de `liquidity_get`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LiquidityGetOutput {
    #[schemars(with = "String")]
    pub as_of: Date,
    pub horizon_months: u32,
    /// Patrimônio total com valor, em reais.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub total_brl: Decimal,
    /// Faixas `immediate`, `days`, `month`, `at_maturity`, `restricted` e `illiquid`.
    pub buckets: Vec<LiquidityBucket>,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub available_immediate_brl: Decimal,
    /// `immediate` mais `days`.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub available_5_business_days_brl: Decimal,
    /// A reserva pedida pela política comparada com o disponível imediato.
    pub reserve: ReserveCheck,
    /// Vencimentos por mês, do mês corrente ao horizonte; vencidos entram no mês corrente.
    pub maturities: Vec<MaturityMonth>,
    pub incomplete: Vec<IncompleteItem>,
    pub quality: QualityBlock,
}

pub struct LiquidityGet;

impl Capability for LiquidityGet {
    const NAME: &'static str = "liquidity_get";
    const TITLE: &'static str = "Liquidez, reserva e vencimentos";
    const DESCRIPTION: &'static str = "Distribui o patrimônio total por faixa de liquidez (imediata, dias, mês, no vencimento, restrita, ilíquida), soma o disponível imediato e o disponível em 5 dias úteis, compara a reserva pedida em `risk_limits.reserve` da política com o disponível imediato e monta o calendário de vencimentos por mês até o horizonte (padrão 24 meses, máximo 120). Títulos já vencidos entram no mês corrente; títulos sem data aparecem em `incomplete`. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Risk;
    const PHASE: u8 = 6;

    type Input = LiquidityGetInput;
    type Output = LiquidityGetOutput;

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
        let horizon = input.horizon_months.unwrap_or(DEFAULT_HORIZON_MONTHS);
        if horizon == 0 || horizon > MAX_HORIZON_MONTHS {
            return Err(AppError::validation(
                "horizon_months",
                format!(
                    "`horizon_months` precisa ficar entre 1 e {MAX_HORIZON_MONTHS}; recebido {horizon}."
                ),
                "Use um horizonte de 1 a 120 meses.",
            ));
        }
        let base = load_risk_base(store, ctx.effective_as_of())?;
        let liquidity = liquidity_of(store, &base, horizon)?;
        Ok(LiquidityGetOutput {
            as_of: base.as_of,
            horizon_months: horizon,
            total_brl: money2(liquidity.total),
            buckets: liquidity
                .buckets
                .into_iter()
                .map(|mut b| {
                    b.value_brl = money2(b.value_brl);
                    b.share_pct = money2(b.share_pct);
                    b
                })
                .collect(),
            available_immediate_brl: money2(liquidity.available_immediate),
            available_5_business_days_brl: money2(liquidity.available_5_business_days),
            reserve: round_reserve(liquidity.reserve),
            maturities: liquidity
                .maturities
                .into_iter()
                .map(|mut m| {
                    m.amount = money2(m.amount);
                    m.items = m.items.into_iter().map(round_maturity_item).collect();
                    m
                })
                .collect(),
            incomplete: liquidity.incomplete,
            quality: base.quality(Scope::Total),
        })
    }
}

// ============================================================================
// stress_test_run
// ============================================================================

/// Entrada de `stress_test_run`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StressTestRunInput {
    /// Um cenário de estresse cadastrado.
    #[serde(default)]
    pub stress_scenario_id: Option<i64>,
    /// Choques avulsos, no lugar de um cenário cadastrado: `equity_br`, `real_estate_funds`,
    /// `equity_foreign`, `usd_brl`, `crypto` e `property` em percentual (`"-30"` é −30%) e
    /// `interest_rate_pp` em pontos percentuais.
    #[serde(default)]
    #[schemars(with = "Option<Shocks>")]
    pub shocks: Option<Value>,
    /// Data de referência (`AAAA-MM-DD`); padrão: hoje em `America/Sao_Paulo`.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub as_of: Option<Date>,
}

/// O cenário de estresse aplicado.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StressScenarioRef {
    pub id: i64,
    pub name: String,
    pub builtin: bool,
}

/// O efeito de um cenário de estresse.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StressRunResult {
    /// Nulo para choques avulsos.
    #[serde(default)]
    pub stress_scenario: Option<StressScenarioRef>,
    #[schemars(with = "Shocks")]
    pub shocks: Value,
    /// O cenário não tem nenhum choque: nada muda. Peça os percentuais ao usuário.
    pub empty: bool,
    /// Patrimônio total antes e depois do choque.
    pub total: StressTotals,
    /// Carteira investível antes e depois do choque.
    pub investable: StressTotals,
    pub loss_by_class: Vec<ClassLoss>,
    /// As cinco posições que mais contribuem para a perda.
    pub top_contributors: Vec<Contributor>,
    /// Alocação por classe depois do choque, com a situação diante da banda.
    pub allocation_after: Vec<ClassAllocationRow>,
    /// Títulos prefixados ou de inflação avaliados pela curva: não mudam de valor aqui, mas
    /// sofreriam o efeito dos juros numa venda antecipada.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub curve_rate_sensitive_brl: Decimal,
    /// Posições expostas a fatores sem choque, como moedas que não o dólar.
    pub not_shocked: Vec<NotShocked>,
    /// Aproximações usadas no cálculo.
    pub approximations: Vec<String>,
}

/// Saída de `stress_test_run`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StressTestRunOutput {
    #[schemars(with = "String")]
    pub as_of: Date,
    pub results: Vec<StressRunResult>,
    pub quality: QualityBlock,
}

fn parse_shocks(value: &Value) -> Result<Shocks, AppError> {
    Ok(Shocks::parse(value)?)
}

fn shocks_value(shocks: &Shocks) -> Value {
    serde_json::to_value(shocks).unwrap_or_else(|_| Value::Object(serde_json::Map::new()))
}

/// Business days from `as_of` to the maturity of each position that has one.
fn business_days_to_maturity(
    store: &dyn StoreRead,
    base: &RiskBase,
) -> Result<BTreeMap<(i64, i64), i64>, AppError> {
    let maturities: Vec<(i64, i64, Date)> = base
        .positions
        .iter()
        .filter_map(|p| {
            p.maturity_date
                .filter(|d| *d > base.as_of)
                .map(|d| (p.account_id, p.asset_id, d))
        })
        .collect();
    let Some(last_year) = maturities.iter().map(|(_, _, d)| d.year()).max() else {
        return Ok(BTreeMap::new());
    };
    let calendar = load_br_calendar(store, base.as_of.year(), last_year)?;
    Ok(maturities
        .into_iter()
        .map(|(account, asset, d)| {
            (
                (account, asset),
                calendar.business_days_between(base.as_of, d),
            )
        })
        .collect())
}

pub struct StressTestRun;

impl Capability for StressTestRun {
    const NAME: &'static str = "stress_test_run";
    const TITLE: &'static str = "Teste de estresse";
    const DESCRIPTION: &'static str = "Aplica choques à carteira e mostra o efeito: um cenário cadastrado (`stress_scenario_id`), choques avulsos (`shocks`) ou, sem nenhum dos dois, todos os cenários ativos. Cada resultado traz o patrimônio total e a carteira investível antes e depois, a perda por classe, as cinco posições que mais pesam, a alocação depois do choque diante das bandas, quanto dos títulos pela curva é sensível a juros e as aproximações usadas. Um cenário sem percentuais volta marcado como vazio: peça os números ao usuário e grave-os com `stress_scenario_upsert`. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Risk;
    const PHASE: u8 = 6;

    type Input = StressTestRunInput;
    type Output = StressTestRunOutput;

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
        let runs: Vec<(Option<StressScenarioRef>, Shocks)> =
            match (input.stress_scenario_id, input.shocks.as_ref()) {
                (Some(_), Some(_)) => {
                    return Err(AppError::validation(
                        "shocks",
                        "Informe um cenário cadastrado ou choques avulsos, não os dois.",
                        "Use `stress_scenario_id` ou `shocks`.",
                    ));
                }
                (None, Some(raw)) => vec![(None, parse_shocks(raw)?)],
                (Some(id), None) => {
                    let scenario = store.get_stress_scenario(id)?.ok_or_else(|| {
                        AppError::not_found(
                            format!("Cenário de estresse {id} não encontrado."),
                            Vec::new(),
                        )
                    })?;
                    vec![(
                        Some(scenario_ref(&scenario)),
                        parse_shocks(&scenario.shocks)?,
                    )]
                }
                (None, None) => store
                    .list_stress_scenarios(false)?
                    .iter()
                    .map(|s| Ok((Some(scenario_ref(s)), parse_shocks(&s.shocks)?)))
                    .collect::<Result<_, AppError>>()?,
            };

        let base = load_risk_base(store, ctx.effective_as_of())?;
        let days = business_days_to_maturity(store, &base)?;
        let band_type = base.band_type();
        let results = runs
            .into_iter()
            .map(|(scenario, shocks)| {
                let result = run_stress(&StressInput {
                    positions: &base.positions,
                    business_days_to_maturity: &days,
                    shocks: &shocks,
                    targets: &base.targets,
                    band_type,
                });
                StressRunResult {
                    stress_scenario: scenario,
                    shocks: shocks_value(&shocks),
                    empty: result.empty,
                    total: round_totals(result.total),
                    investable: round_totals(result.investable),
                    loss_by_class: result
                        .loss_by_class
                        .into_iter()
                        .map(|mut c| {
                            c.before = money2(c.before);
                            c.after = money2(c.after);
                            c.loss = money2(c.loss);
                            c
                        })
                        .collect(),
                    top_contributors: result
                        .top_contributors
                        .into_iter()
                        .map(|mut c| {
                            c.before = money2(c.before);
                            c.after = money2(c.after);
                            c.loss = money2(c.loss);
                            c
                        })
                        .collect(),
                    allocation_after: result
                        .allocation_after
                        .classes
                        .into_iter()
                        .map(round_allocation_row)
                        .collect(),
                    curve_rate_sensitive_brl: money2(result.curve_rate_sensitive),
                    not_shocked: result
                        .not_shocked
                        .into_iter()
                        .map(|mut n| {
                            n.value_brl = money2(n.value_brl);
                            n
                        })
                        .collect(),
                    approximations: result.approximations,
                }
            })
            .collect();
        Ok(StressTestRunOutput {
            as_of: base.as_of,
            results,
            quality: base.quality(Scope::Total),
        })
    }
}

fn scenario_ref(s: &StressScenarioRecord) -> StressScenarioRef {
    StressScenarioRef {
        id: s.id,
        name: s.name.clone(),
        builtin: s.builtin,
    }
}

fn round_allocation_row(mut row: ClassAllocationRow) -> ClassAllocationRow {
    row.value_brl = money2(row.value_brl);
    row.actual_pct = money2(row.actual_pct);
    row.deviation_pct = money2(row.deviation_pct);
    row.deviation_amount_brl = money2(row.deviation_amount_brl);
    row
}

// ============================================================================
// stress_scenario_upsert
// ============================================================================

/// Entrada de `stress_scenario_upsert`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StressScenarioUpsertInput {
    /// Identificador do cenário a alterar; omitido cria um novo.
    #[serde(default)]
    pub id: Option<i64>,
    /// Nome do cenário (único).
    pub name: String,
    /// Choques: `equity_br`, `real_estate_funds`, `equity_foreign`, `usd_brl`, `crypto` e
    /// `property` em percentual, nunca abaixo de `"-100"`, e `interest_rate_pp` em pontos
    /// percentuais.
    #[schemars(with = "Shocks")]
    pub shocks: Value,
    /// A hipótese do cenário, em palavras.
    #[serde(default)]
    pub notes: Option<String>,
    /// Falso tira o cenário da lista de ativos, sem apagar. Padrão: verdadeiro ao criar; ao
    /// alterar, mantém.
    #[serde(default)]
    pub active: Option<bool>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Saída de `stress_scenario_upsert`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StressScenarioUpsertOutput {
    pub stress_scenario: StressScenarioRecord,
    pub created: bool,
    pub dry_run: bool,
    #[serde(default)]
    pub audit_id: Option<i64>,
}

fn validate_scenario_name(raw: &str) -> Result<String, AppError> {
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > 120 {
        return Err(AppError::validation(
            "name",
            "O nome do cenário precisa ter de 1 a 120 caracteres.",
            "Use um nome curto, como \"Queda forte de bolsa\".",
        ));
    }
    Ok(name.to_string())
}

fn clean_notes(notes: Option<String>) -> Option<String> {
    notes
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
}

pub struct StressScenarioUpsert;

impl Capability for StressScenarioUpsert {
    const NAME: &'static str = "stress_scenario_upsert";
    const TITLE: &'static str = "Criar ou alterar cenário de estresse";
    const DESCRIPTION: &'static str = "Cria ou altera um cenário de estresse: nome, choques por fator (bolsa brasileira, fundos imobiliários, bolsa no exterior, dólar, cripto e imóveis em percentual; juros em pontos percentuais), notas e se está ativo. Os cinco exemplos de fábrica vêm sem percentuais: peça os números ao usuário antes de gravar. Desativar tira o cenário de `stress_test_run`, sem apagar. Auditado e desfeito por `audit_undo`.";
    const LEVEL: Level = Level::Reversible;
    const TOOLSET: Toolset = Toolset::Risk;
    const PHASE: u8 = 6;
    const HTTP: bool = false;

    type Input = StressScenarioUpsertInput;
    type Output = StressScenarioUpsertOutput;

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

    fn run_write(
        ctx: &Ctx,
        store: &mut dyn StoreWrite,
        input: Self::Input,
    ) -> Result<WriteOutcome<Self::Output>, AppError> {
        let name = validate_scenario_name(&input.name)?;
        let shocks = shocks_value(&parse_shocks(&input.shocks)?);
        let notes = clean_notes(input.notes);
        let now = ctx.clock.now_utc_iso();

        let (after, created, before) = match input.id {
            None => {
                let row = store.insert_stress_scenario(&NewStressScenario {
                    name,
                    shocks,
                    notes,
                    active: input.active.unwrap_or(true),
                    created_at: now,
                })?;
                (row, true, None)
            }
            Some(id) => {
                let existing = store.get_stress_scenario(id)?.ok_or_else(|| {
                    AppError::not_found(
                        format!("Cenário de estresse {id} não encontrado."),
                        Vec::new(),
                    )
                })?;
                let updated = StressScenarioRecord {
                    name,
                    shocks,
                    notes,
                    active: input.active.unwrap_or(existing.active),
                    updated_at: now,
                    ..existing.clone()
                };
                store.update_stress_scenario(&updated)?;
                (updated, false, Some(existing))
            }
        };
        Ok(WriteOutcome::new(
            StressScenarioUpsertOutput {
                stress_scenario: after.clone(),
                created,
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            AuditEffect::StressScenarioUpsert {
                created,
                before,
                after,
            },
        ))
    }
}

// ============================================================================
// risk_history_get
// ============================================================================

/// Entrada de `risk_history_get`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RiskHistoryGetInput {
    /// Período: `month`, `ytd`, `12m` (padrão), `24m`, `36m`, `inception` ou `custom`.
    #[serde(default)]
    pub period: Option<PerformancePeriod>,
    /// Início do período `custom` (`AAAA-MM-DD`).
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub from: Option<Date>,
    /// Fim do período (`AAAA-MM-DD`); padrão: hoje em `America/Sao_Paulo`.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub as_of: Option<Date>,
}

/// Saída de `risk_history_get`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RiskHistoryGetOutput {
    pub period: PerformancePeriod,
    /// Primeiro retrato da série usada.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub from: Option<Date>,
    #[schemars(with = "String")]
    pub to: Date,
    /// Retornos diários na série.
    pub daily_returns: usize,
    /// Desvio padrão amostral dos retornos diários × √252, em percentual.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub volatility_pct: Option<Decimal>,
    /// Maior queda do pico ao vale no índice da TWR.
    #[serde(default)]
    pub max_drawdown: Option<Drawdown>,
    pub complete_months: usize,
    #[serde(default)]
    pub worst_month: Option<MonthReturn>,
    /// Proporção dos meses completos com retorno negativo.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub negative_months_pct: Option<Decimal>,
    /// Medidas sem histórico suficiente (`volatility_pct`, `max_drawdown`, `worst_month`,
    /// `negative_months_pct`): menos de 60 retornos diários ou de 6 meses completos.
    pub insufficient: Vec<String>,
}

pub struct RiskHistoryGet;

impl Capability for RiskHistoryGet {
    const NAME: &'static str = "risk_history_get";
    const TITLE: &'static str = "Medidas históricas de risco";
    const DESCRIPTION: &'static str = "Calcula, da série diária da TWR da carteira investível (a mesma de `performance_get`), a volatilidade anualizada, a maior queda do pico ao vale com as datas, o pior mês civil completo e a proporção de meses negativos, no período pedido (padrão `12m`). Com menos de 60 retornos diários, volatilidade e maior queda saem em `insufficient`; com menos de 6 meses completos, pior mês e meses negativos também. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Risk;
    const PHASE: u8 = 6;

    type Input = RiskHistoryGetInput;
    type Output = RiskHistoryGetOutput;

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
        let to = ctx.effective_as_of();
        let period = input.period.unwrap_or_default();
        if period == PerformancePeriod::Custom && input.from.is_none() {
            return Err(AppError::validation(
                "from",
                "O período `custom` pede a data inicial em `from`.",
                "Informe `from` no formato AAAA-MM-DD.",
            ));
        }
        let from = resolve_period_from(period, to, input.from);
        if let Some(from) = from
            && from >= to
        {
            return Err(AppError::validation(
                "from",
                format!("A data inicial ({from}) precisa ser anterior à final ({to})."),
                "Ajuste `from` ou `as_of`.",
            ));
        }
        let twr = portfolio_twr(store, from, to)?;
        let history = compute_risk_history(&twr.series, to);
        Ok(RiskHistoryGetOutput {
            period,
            from: twr.series.first().map(|p| p.date),
            to,
            daily_returns: history.daily_returns,
            volatility_pct: history.volatility_pct.map(money2),
            max_drawdown: history.max_drawdown.map(|mut d| {
                d.pct = money2(d.pct);
                d
            }),
            complete_months: history.complete_months,
            worst_month: history.worst_month.map(|mut m| {
                m.return_pct = money2(m.return_pct);
                m
            }),
            negative_months_pct: history.negative_months_pct.map(money2),
            insufficient: history.insufficient,
        })
    }
}
