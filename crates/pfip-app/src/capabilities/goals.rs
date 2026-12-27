//! Phase 6 goals and projections (`fase-6-risco-e-projecoes.md`, sections 2.8, 2.9 and 2.11):
//! `goal_list`, `goal_upsert` and `projection_run`, plus the projection setup that
//! `scenario_diff` reuses.

use std::collections::BTreeMap;

use jiff::ToSpan;
use jiff::civil::Date;
use pfip_domain::goal::{
    ScopeBasis, fi_target, months_between, validate_goal_name, validate_goal_target,
};
use pfip_domain::projection::{
    AssumptionValues, Assumptions, BASE_SCENARIO, DEFAULT_MONTHS, Granularity, MAX_MONTHS,
    ProjectionParams, ProjectionPoint, first_month_reaching, missing_classes, output_months,
    portfolio_return, project, required_monthly_contribution, select_points,
};
use pfip_domain::simulation::{
    Band, DEFAULT_RUNS, DEFAULT_SEED, MAX_RUNS, MIN_RUNS, SimGoal, SimGoalResult, SimulationInput,
    simulate,
};
use pfip_domain::{
    AssetKind, Currency, Goal, GoalKind, GoalScope, GoalStatus, PolicyTargetInput, QualityBlock,
    Scope, compute_monthly_ledger_flows,
};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::audit::AuditEffect;
use crate::capabilities::performance::CalcWarning;
use crate::capabilities::risk::{RiskBase, load_risk_base, money2, recurring_expenses};
use crate::capability::{Capability, Level, Toolset, WriteOutcome};
use crate::context::{CallOptions, Ctx};
use crate::error::AppError;
use crate::ports::{NewGoal, StoreRead, StoreWrite};

/// Asset kinds that enter a projection as goods (`include_goods`).
const GOODS_KINDS: [AssetKind; 3] = [AssetKind::RealEstate, AssetKind::Vehicle, AssetKind::Fgts];

// ============================================================================
// Projection setup
// ============================================================================

/// Documented shape of `assumptions` (percent a year, in real terms, as decimal text).
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct AssumptionsSchema {
    /// Retorno real esperado por classe, % ao ano: `{ "acoes_br": "6.0" }`. Obrigatório para
    /// toda classe com alvo maior que zero.
    #[serde(default)]
    pub expected_real_return: Option<BTreeMap<String, String>>,
    /// Inflação anual esperada, % ao ano. Pedida para a série nominal.
    #[serde(default)]
    pub inflation: Option<String>,
    /// Aporte mensal, em reais. Sem ele, a média do aporte líquido dos últimos 12 meses.
    #[serde(default)]
    pub monthly_contribution: Option<String>,
    /// Crescimento real anual do aporte, % ao ano. Sem ele, zero.
    #[serde(default)]
    pub contribution_growth: Option<String>,
    /// Taxa de retirada anual, %. Pedida pela meta de independência financeira.
    #[serde(default)]
    pub withdrawal_rate: Option<String>,
    /// Valorização real anual de imóveis, veículos e FGTS, %. Pedida por `include_goods`.
    #[serde(default)]
    pub goods_real_growth: Option<String>,
    /// Desvio padrão anual do retorno real por classe, %. Pedido pela simulação por sorteio.
    #[serde(default)]
    pub expected_volatility: Option<BTreeMap<String, String>>,
    /// Cenários além do `base` (`pessimistic`, `optimistic`...). Cada um substitui só os
    /// campos que informa.
    #[serde(default)]
    pub scenarios: Option<BTreeMap<String, AssumptionsSchema>>,
}

/// The assumptions used and where each one came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AssumptionsUsed {
    /// As premissas efetivas (política sobreposta pela entrada).
    #[schemars(with = "AssumptionsSchema")]
    pub values: Value,
    /// Origem de cada campo: `policy`, `input`, `derived` (calculado dos lançamentos),
    /// `default` (zero) ou `missing`.
    pub sources: BTreeMap<String, String>,
    /// Aporte mensal derivado dos lançamentos (média dos últimos 12 meses), em reais.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub derived_monthly_contribution_brl: Decimal,
}

/// Why a goal has no value or no projected date.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Unavailable {
    /// `goods_not_included`, `class_without_target`, `no_cashflow`, `no_withdrawal_rate`,
    /// `assumptions_missing` ou `not_reached`.
    pub code: String,
    pub message: String,
}

impl Unavailable {
    fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
        }
    }
}

/// Everything a projection needs, loaded once.
pub(crate) struct ProjectionSetup {
    pub as_of: Date,
    pub base: RiskBase,
    pub targets: Vec<PolicyTargetInput>,
    pub assumptions: Assumptions,
    pub sources: BTreeMap<String, String>,
    pub investable: Decimal,
    pub goods: Decimal,
    pub derived_contribution: Decimal,
    pub expenses: Vec<Decimal>,
}

fn source(call: bool, policy: bool) -> &'static str {
    if call {
        "input"
    } else if policy {
        "policy"
    } else {
        "missing"
    }
}

/// Average monthly net contribution of the 12 calendar months before `as_of`'s month.
fn derived_contribution(store: &dyn StoreRead, as_of: Date) -> Result<Decimal, AppError> {
    let entries = store.list_all_active_entries()?;
    let mut month = as_of.first_of_month();
    let mut sum = Decimal::ZERO;
    for _ in 0..12 {
        month = month
            .checked_sub(1.month())
            .map_err(|e| AppError::internal("projection-month", e.to_string()))?;
        let key = format!("{:04}-{:02}", month.year(), month.month());
        sum += compute_monthly_ledger_flows(&entries, &key).0;
    }
    Ok(sum / Decimal::from(12))
}

impl ProjectionSetup {
    pub fn load(
        store: &dyn StoreRead,
        as_of: Date,
        call: Option<&Value>,
    ) -> Result<Self, AppError> {
        let base = load_risk_base(store, as_of)?;
        let policy_assumptions = match &base.policy {
            Some(p) => Assumptions::parse(&p.rules.assumptions)?,
            None => Assumptions::default(),
        };
        let call_assumptions = match call {
            Some(v) => Assumptions::parse(v)?,
            None => Assumptions::default(),
        };
        let assumptions = policy_assumptions.overlay(&call_assumptions);
        let (c, p) = (&call_assumptions.base, &policy_assumptions.base);
        let mut sources = BTreeMap::new();
        sources.insert(
            "expected_real_return".into(),
            source(
                !c.expected_real_return.is_empty(),
                !p.expected_real_return.is_empty(),
            )
            .into(),
        );
        sources.insert(
            "expected_volatility".into(),
            source(
                !c.expected_volatility.is_empty(),
                !p.expected_volatility.is_empty(),
            )
            .into(),
        );
        sources.insert(
            "inflation".into(),
            source(c.inflation.is_some(), p.inflation.is_some()).into(),
        );
        sources.insert(
            "withdrawal_rate".into(),
            source(c.withdrawal_rate.is_some(), p.withdrawal_rate.is_some()).into(),
        );
        sources.insert(
            "goods_real_growth".into(),
            source(c.goods_real_growth.is_some(), p.goods_real_growth.is_some()).into(),
        );
        let contribution = source(
            c.monthly_contribution.is_some(),
            p.monthly_contribution.is_some(),
        );
        sources.insert(
            "monthly_contribution".into(),
            if contribution == "missing" {
                "derived"
            } else {
                contribution
            }
            .into(),
        );
        let growth = source(
            c.contribution_growth.is_some(),
            p.contribution_growth.is_some(),
        );
        sources.insert(
            "contribution_growth".into(),
            if growth == "missing" {
                "default"
            } else {
                growth
            }
            .into(),
        );
        if !assumptions.scenarios.is_empty() {
            sources.insert(
                "scenarios".into(),
                source(
                    !call_assumptions.scenarios.is_empty(),
                    !policy_assumptions.scenarios.is_empty(),
                )
                .into(),
            );
        }

        let investable = base.total(Scope::Investable);
        let goods = base
            .positions
            .iter()
            .filter(|p| GOODS_KINDS.contains(&p.asset_kind))
            .filter_map(|p| p.value_brl)
            .sum();
        Ok(Self {
            as_of,
            targets: base.targets.clone(),
            base,
            assumptions,
            sources,
            investable,
            goods,
            derived_contribution: derived_contribution(store, as_of)?,
            expenses: recurring_expenses(store)?,
        })
    }

    pub fn assumptions_used(&self) -> AssumptionsUsed {
        AssumptionsUsed {
            values: self.assumptions.to_value(),
            sources: self.sources.clone(),
            derived_monthly_contribution_brl: money2(self.derived_contribution),
        }
    }

    /// Projection parameters of one assumption scenario.
    pub fn params(
        &self,
        values: &AssumptionValues,
        months: u32,
        include_goods: bool,
    ) -> Result<ProjectionParams, AppError> {
        if !self.targets.iter().any(|t| t.target_pct > Decimal::ZERO) {
            return Err(AppError::assumptions_missing(
                "policy",
                "A projeção pondera os retornos pelos alvos da política vigente, e não há política com alvos.",
                "Defina a política com `policy_set` antes de projetar.",
                Vec::new(),
            ));
        }
        let annual = portfolio_return(&self.targets, &values.expected_real_return).map_err(
            |missing| {
                AppError::assumptions_missing(
                    "assumptions.expected_real_return",
                    format!(
                        "Falta o retorno real esperado das classes: {}. A plataforma não traz valor de premissa.",
                        missing.join(", ")
                    ),
                    "Pergunte ao usuário o retorno real esperado de cada classe e grave em `policy_set` (rules.assumptions.expected_real_return), ou passe em `assumptions` nesta chamada.",
                    missing,
                )
            },
        )?;
        if include_goods && values.goods_real_growth.is_none() {
            return Err(AppError::assumptions_missing(
                "assumptions.goods_real_growth",
                "Incluir os bens pede a valorização real anual deles (goods_real_growth).",
                "Pergunte ao usuário a valorização esperada de imóveis, veículos e FGTS, ou projete sem `include_goods`.",
                vec!["goods_real_growth".to_string()],
            ));
        }
        Ok(ProjectionParams {
            start_investable: self.investable,
            start_goods: if include_goods {
                self.goods
            } else {
                Decimal::ZERO
            },
            months,
            annual_return_pct: annual,
            monthly_contribution: values
                .monthly_contribution
                .unwrap_or(self.derived_contribution),
            contribution_growth_pct: values.contribution_growth.unwrap_or_default(),
            goods_growth_pct: values.goods_real_growth.unwrap_or_default(),
            inflation_pct: values.inflation,
        })
    }

    /// The value of `goal` in today's money under `values`, and whether it is low-confidence.
    pub fn goal_target(
        &self,
        goal: &Goal,
        values: &AssumptionValues,
    ) -> Result<(Decimal, bool), Unavailable> {
        match goal.kind {
            GoalKind::Amount => goal
                .target_amount
                .map(|v| (v, false))
                .ok_or_else(|| Unavailable::new("no_target", "A meta não tem valor.")),
            GoalKind::FinancialIndependence => fi_target(&self.expenses, values.withdrawal_rate)
                .map(|t| (t.amount, t.low_confidence))
                .map_err(|e| Unavailable::new(e.as_str(), e.message())),
        }
    }

    /// How `goal` is read from a projection.
    pub fn goal_basis(&self, goal: &Goal, include_goods: bool) -> Result<ScopeBasis, Unavailable> {
        let scope = GoalScope::parse(&goal.scope)
            .map_err(|e| Unavailable::new("invalid_scope", e.message))?;
        scope
            .basis(&self.targets, include_goods)
            .map_err(|e| Unavailable::new(e.as_str(), e.message()))
    }

    /// Current value of a goal scope.
    pub fn current_of(&self, goal: &Goal) -> Decimal {
        match GoalScope::parse(&goal.scope) {
            Ok(GoalScope::NetWorth) => self.base.total(Scope::Total),
            Ok(GoalScope::Investable) => self.investable,
            Ok(GoalScope::Class(code)) => self
                .base
                .positions
                .iter()
                .filter(|p| p.investable && p.class_code == code)
                .filter_map(|p| p.value_brl)
                .sum(),
            Err(_) => Decimal::ZERO,
        }
    }

    pub fn date_of(&self, month: u32) -> Option<Date> {
        self.as_of.checked_add(i64::from(month).months()).ok()
    }

    /// Months from `as_of` to the goal date, when it is in the future.
    pub fn months_to(&self, date: Option<Date>) -> Option<u32> {
        let months = months_between(self.as_of, date?);
        u32::try_from(months).ok().filter(|m| *m > 0)
    }
}

/// Active goals, by priority.
fn active_goals(store: &dyn StoreRead) -> Result<Vec<Goal>, AppError> {
    store.list_goals(Some(GoalStatus::Active))
}

/// Horizon that covers every goal date, at least [`DEFAULT_MONTHS`].
fn goals_horizon(setup: &ProjectionSetup, goals: &[Goal]) -> u32 {
    goals
        .iter()
        .filter_map(|g| setup.months_to(g.target_date))
        .map(|m| m.saturating_add(12))
        .max()
        .unwrap_or(0)
        .clamp(DEFAULT_MONTHS, MAX_MONTHS)
}

/// The base projected date of each active goal, for `scenario_diff`. Empty without
/// assumptions.
pub(crate) fn goal_base_dates(
    store: &dyn StoreRead,
    as_of: Date,
) -> Result<BTreeMap<i64, (String, Option<Date>)>, AppError> {
    let setup = ProjectionSetup::load(store, as_of, None)?;
    let goals = active_goals(store)?;
    let base = &setup.assumptions.base;
    let include_goods = base.goods_real_growth.is_some();
    let Ok(params) = setup.params(base, goals_horizon(&setup, &goals), include_goods) else {
        return Ok(BTreeMap::new());
    };
    let points = project(&params);
    Ok(goals
        .iter()
        .map(|g| {
            let date = match (
                setup.goal_basis(g, include_goods),
                setup.goal_target(g, base),
            ) {
                (Ok(basis), Ok((target, _))) => {
                    first_month_reaching(&points, target, |p| basis.value_at(p))
                        .and_then(|m| setup.date_of(m))
                }
                _ => None,
            };
            (g.id, (g.name.clone(), date))
        })
        .collect())
}

fn round_point(p: &ProjectionPoint) -> ProjectionPoint {
    ProjectionPoint {
        month: p.month,
        investable: money2(p.investable),
        goods: money2(p.goods),
        real: money2(p.real),
        nominal: p.nominal.map(money2),
        contributed: money2(p.contributed),
        earned: money2(p.earned),
    }
}

// ============================================================================
// projection_run
// ============================================================================

/// Pedido de simulação por sorteio.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SimulationRequest {
    /// Número de simulações, de 100 a 10000 (padrão 1000).
    #[serde(default)]
    pub runs: Option<u32>,
    /// Semente do gerador (padrão 1). A mesma semente dá o mesmo resultado.
    #[serde(default)]
    pub seed: Option<u64>,
}

/// Entrada de `projection_run`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct ProjectionRunInput {
    /// Horizonte em meses, de 1 a 1200 (padrão 360).
    #[serde(default)]
    pub months: Option<u32>,
    /// `month` ou `year` (padrão): espaçamento dos pontos devolvidos.
    #[serde(default)]
    pub granularity: Option<Granularity>,
    /// Inclui imóveis, veículos e FGTS, com `goods_real_growth`.
    #[serde(default)]
    pub include_goods: bool,
    /// Premissas que substituem as da política só nesta chamada.
    #[serde(default)]
    #[schemars(with = "Option<AssumptionsSchema>")]
    pub assumptions: Option<Value>,
    /// Simulação por sorteio sobre o cenário `base`. Pede `expected_volatility`.
    #[serde(default)]
    pub simulation: Option<SimulationRequest>,
    /// Data de referência (`AAAA-MM-DD`); padrão: hoje em `America/Sao_Paulo`.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub as_of: Option<Date>,
}

/// O marco de uma meta numa série projetada.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoalMilestone {
    pub goal_id: i64,
    pub name: String,
    /// Valor da meta em reais de hoje, neste cenário de premissas.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub target_brl: Option<Decimal>,
    /// Primeiro mês em que a projeção alcança a meta.
    #[serde(default)]
    pub month: Option<u32>,
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub date: Option<Date>,
    #[serde(default)]
    pub unavailable: Option<Unavailable>,
}

/// A série de um cenário de premissas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectionScenario {
    /// `base` ou o nome do cenário de premissas.
    pub name: String,
    /// Retorno real anual da carteira: média dos retornos das classes ponderada pelos alvos.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub annual_return_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub monthly_contribution_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub contribution_growth_pct: Decimal,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub inflation_pct: Option<Decimal>,
    /// Patrimônio real (`real`), nominal, total aportado e total rendido em cada ponto.
    pub points: Vec<DatedPoint>,
    pub goals: Vec<GoalMilestone>,
}

/// Um ponto da projeção, com a data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DatedPoint {
    /// `as_of` mais `month` meses.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub date: Option<Date>,
    #[serde(flatten)]
    pub point: ProjectionPoint,
}

/// Percentis 10, 50 e 90 do patrimônio real num ponto, com a data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DatedBand {
    /// `as_of` mais `month` meses.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub date: Option<Date>,
    #[serde(flatten)]
    pub band: Band,
}

/// Uma meta na simulação por sorteio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SimulationGoal {
    pub goal_id: i64,
    pub name: String,
    /// Proporção das simulações que alcançam a meta até a data desejada.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub reach_share_pct: Option<Decimal>,
    /// Mês mediano em que a meta é alcançada; nulo quando menos da metade a alcança.
    #[serde(default)]
    pub median_month: Option<u32>,
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub median_date: Option<Date>,
}

/// Resultado da simulação por sorteio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SimulationOutput {
    pub runs: u32,
    pub seed: u64,
    /// Percentis 10, 50 e 90 do patrimônio real em cada ponto.
    pub bands: Vec<DatedBand>,
    pub goals: Vec<SimulationGoal>,
    pub notes: Vec<String>,
}

/// Saída de `projection_run`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectionRunOutput {
    #[schemars(with = "String")]
    pub as_of: Date,
    pub months: u32,
    pub granularity: Granularity,
    pub include_goods: bool,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub start_investable_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub start_goods_brl: Decimal,
    pub scenarios: Vec<ProjectionScenario>,
    #[serde(default)]
    pub simulation: Option<SimulationOutput>,
    pub assumptions_used: AssumptionsUsed,
    pub warnings: Vec<CalcWarning>,
    pub quality: QualityBlock,
}

pub struct ProjectionRun;

impl Capability for ProjectionRun {
    const NAME: &'static str = "projection_run";
    const TITLE: &'static str = "Projeção do patrimônio";
    const DESCRIPTION: &'static str = "Projeta a carteira investível mês a mês, em reais de hoje, pelas premissas da política (`rules.assumptions`) ou pelas informadas em `assumptions`, que valem só nesta chamada. Devolve, por cenário de premissas (`base` e os demais), o patrimônio real e nominal, o total aportado e o rendido em cada ponto, e o mês em que cada meta ativa é alcançada. Com `simulation`, sorteia o retorno de cada classe a cada ano e devolve os percentis 10, 50 e 90 e a chance de alcançar cada meta. Sempre traz as premissas usadas e de onde veio cada uma. Sem retorno esperado para alguma classe com alvo, recusa com `assumptions_missing`: a plataforma não traz valor de premissa, pergunte ao usuário. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Risk;
    const PHASE: u8 = 6;

    type Input = ProjectionRunInput;
    type Output = ProjectionRunOutput;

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
        let months = input.months.unwrap_or(DEFAULT_MONTHS);
        if months == 0 || months > MAX_MONTHS {
            return Err(AppError::validation(
                "months",
                format!("`months` precisa ficar entre 1 e {MAX_MONTHS}; recebido {months}."),
                "Use um horizonte de 1 a 1200 meses.",
            ));
        }
        let granularity = input.granularity.unwrap_or_default();
        let setup =
            ProjectionSetup::load(store, ctx.effective_as_of(), input.assumptions.as_ref())?;
        let goals = active_goals(store)?;
        let mut warnings = Vec::new();
        if setup
            .sources
            .get("monthly_contribution")
            .map(String::as_str)
            == Some("derived")
        {
            warnings.push(CalcWarning::new(
                "contribution_derived",
                "Sem aporte mensal nas premissas: a projeção usa a média do aporte líquido dos últimos 12 meses de lançamentos.",
            ));
        }

        let mut scenarios = Vec::new();
        let mut base_params = None;
        for name in setup.assumptions.scenario_names() {
            let Some(values) = setup.assumptions.resolve(&name) else {
                continue;
            };
            let params = setup.params(&values, months, input.include_goods)?;
            if params.inflation_pct.is_none() && name == BASE_SCENARIO {
                warnings.push(CalcWarning::new(
                    "nominal_unavailable",
                    "Sem `inflation` nas premissas, a série nominal não é calculada.",
                ));
            }
            let points = project(&params);
            let milestones = goals
                .iter()
                .map(|g| milestone(&setup, g, &values, &points, input.include_goods))
                .collect();
            scenarios.push(ProjectionScenario {
                name: name.clone(),
                annual_return_pct: money2(params.annual_return_pct),
                monthly_contribution_brl: money2(params.monthly_contribution),
                contribution_growth_pct: money2(params.contribution_growth_pct),
                inflation_pct: params.inflation_pct,
                points: select_points(&points, granularity)
                    .into_iter()
                    .map(|p| DatedPoint {
                        date: setup.date_of(p.month),
                        point: round_point(p),
                    })
                    .collect(),
                goals: milestones,
            });
            if name == BASE_SCENARIO {
                base_params = Some(params);
            }
        }

        let simulation = match (&input.simulation, &base_params) {
            (Some(request), Some(params)) => Some(run_simulation(
                &setup,
                &goals,
                params,
                request,
                months,
                granularity,
                input.include_goods,
            )?),
            _ => None,
        };

        Ok(ProjectionRunOutput {
            as_of: setup.as_of,
            months,
            granularity,
            include_goods: input.include_goods,
            start_investable_brl: money2(setup.investable),
            start_goods_brl: money2(if input.include_goods {
                setup.goods
            } else {
                Decimal::ZERO
            }),
            scenarios,
            simulation,
            assumptions_used: setup.assumptions_used(),
            warnings,
            quality: setup.base.quality(Scope::Investable),
        })
    }
}

fn milestone(
    setup: &ProjectionSetup,
    goal: &Goal,
    values: &AssumptionValues,
    points: &[ProjectionPoint],
    include_goods: bool,
) -> GoalMilestone {
    let mut out = GoalMilestone {
        goal_id: goal.id,
        name: goal.name.clone(),
        target_brl: None,
        month: None,
        date: None,
        unavailable: None,
    };
    let target = match setup.goal_target(goal, values) {
        Ok((target, _)) => target,
        Err(reason) => {
            out.unavailable = Some(reason);
            return out;
        }
    };
    out.target_brl = Some(money2(target));
    match setup.goal_basis(goal, include_goods) {
        Ok(basis) => {
            out.month = first_month_reaching(points, target, |p| basis.value_at(p));
            out.date = out.month.and_then(|m| setup.date_of(m));
            if out.month.is_none() {
                out.unavailable = Some(Unavailable::new(
                    "not_reached",
                    "A projeção não alcança a meta dentro do horizonte.",
                ));
            }
        }
        Err(reason) => out.unavailable = Some(reason),
    }
    out
}

fn run_simulation(
    setup: &ProjectionSetup,
    goals: &[Goal],
    params: &ProjectionParams,
    request: &SimulationRequest,
    months: u32,
    granularity: Granularity,
    include_goods: bool,
) -> Result<SimulationOutput, AppError> {
    let runs = request.runs.unwrap_or(DEFAULT_RUNS);
    if !(MIN_RUNS..=MAX_RUNS).contains(&runs) {
        return Err(AppError::validation(
            "simulation.runs",
            format!("`runs` precisa ficar entre {MIN_RUNS} e {MAX_RUNS}; recebido {runs}."),
            "Use de 100 a 10000 simulações.",
        ));
    }
    let base = &setup.assumptions.base;
    let missing = missing_classes(&setup.targets, &base.expected_volatility);
    if !missing.is_empty() {
        return Err(AppError::assumptions_missing(
            "assumptions.expected_volatility",
            format!(
                "A simulação pede o desvio padrão anual do retorno real das classes: {}. A plataforma não traz valor de premissa.",
                missing.join(", ")
            ),
            "Pergunte ao usuário a volatilidade esperada de cada classe e grave em `policy_set` (rules.assumptions.expected_volatility), ou passe em `assumptions`.",
            missing,
        ));
    }
    let mut sim_goals = Vec::new();
    let mut names = BTreeMap::new();
    for goal in goals {
        if let (Ok(basis), Ok((target, _))) = (
            setup.goal_basis(goal, include_goods),
            setup.goal_target(goal, base),
        ) {
            names.insert(goal.id, goal.name.clone());
            sim_goals.push(SimGoal {
                goal_id: goal.id,
                basis,
                target,
                by_month: setup.months_to(goal.target_date),
            });
        }
    }
    let wanted = output_months(months, granularity);
    let result = simulate(&SimulationInput {
        params,
        targets: &setup.targets,
        returns: &base.expected_real_return,
        volatility: &base.expected_volatility,
        runs,
        seed: request.seed.unwrap_or(DEFAULT_SEED),
        output_months: &wanted,
        goals: &sim_goals,
    })
    .map_err(|missing| {
        AppError::assumptions_missing(
            "assumptions",
            format!("Faltam premissas das classes: {}.", missing.join(", ")),
            "Complete `expected_real_return` e `expected_volatility`.",
            missing,
        )
    })?;
    Ok(SimulationOutput {
        runs: result.runs,
        seed: result.seed,
        bands: result
            .bands
            .into_iter()
            .map(|b| DatedBand {
                date: setup.date_of(b.month),
                band: Band {
                    month: b.month,
                    p10: money2(b.p10),
                    p50: money2(b.p50),
                    p90: money2(b.p90),
                },
            })
            .collect(),
        goals: result
            .goals
            .into_iter()
            .map(|g: SimGoalResult| SimulationGoal {
                name: names.get(&g.goal_id).cloned().unwrap_or_default(),
                goal_id: g.goal_id,
                reach_share_pct: g.reach_share_pct.map(money2),
                median_date: g.median_month.and_then(|m| setup.date_of(m)),
                median_month: g.median_month,
            })
            .collect(),
        notes: result.notes,
    })
}

// ============================================================================
// goal_list
// ============================================================================

/// Entrada de `goal_list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoalListInput {
    /// Situação: `active`, `achieved` ou `archived`. Padrão: ativas e alcançadas.
    #[serde(default)]
    pub status: Option<GoalStatus>,
    /// Data de referência (`AAAA-MM-DD`); padrão: hoje em `America/Sao_Paulo`.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub as_of: Option<Date>,
}

/// Uma meta com o acompanhamento.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoalItem {
    pub goal: Goal,
    /// Valor atual do escopo da meta, em reais.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub current_brl: Decimal,
    /// Valor da meta em reais de hoje (o informado, ou o da independência financeira).
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub target_brl: Option<Decimal>,
    /// Valor atual ÷ valor da meta, em percentual.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub progress_pct: Option<Decimal>,
    /// Data projetada em cada cenário de premissas; nula quando não alcança ou não há como
    /// projetar.
    #[schemars(with = "BTreeMap<String, Option<String>>")]
    pub projected: BTreeMap<String, Option<Date>>,
    /// Aporte mensal que alcança a meta na data desejada, no cenário base.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub required_monthly_contribution_brl: Option<Decimal>,
    /// Meses entre a data projetada no cenário base e a desejada: positivo é folga, negativo
    /// é atraso.
    #[serde(default)]
    pub slack_months: Option<i64>,
    pub warnings: Vec<CalcWarning>,
}

/// Saída de `goal_list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoalListOutput {
    #[schemars(with = "String")]
    pub as_of: Date,
    pub items: Vec<GoalItem>,
    pub assumptions_used: AssumptionsUsed,
    pub warnings: Vec<CalcWarning>,
    pub quality: QualityBlock,
}

/// One projected series of `goal_list`.
struct GoalSeries {
    name: String,
    values: AssumptionValues,
    params: ProjectionParams,
    points: Vec<ProjectionPoint>,
}

pub struct GoalList;

impl Capability for GoalList {
    const NAME: &'static str = "goal_list";
    const TITLE: &'static str = "Metas e acompanhamento";
    const DESCRIPTION: &'static str = "Lista as metas (padrão: ativas e alcançadas) com o valor atual do escopo, o valor da meta em reais de hoje, o progresso, a data projetada em cada cenário de premissas, o aporte mensal necessário para chegar na data desejada e a folga ou atraso em meses. A meta de independência financeira tem o valor calculado da despesa recorrente e da taxa de retirada. Sem premissas na política, as datas ficam vazias e um aviso diz o que falta. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Risk;
    const PHASE: u8 = 6;

    type Input = GoalListInput;
    type Output = GoalListOutput;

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
        let goals: Vec<Goal> = match input.status {
            Some(status) => store.list_goals(Some(status))?,
            None => store
                .list_goals(None)?
                .into_iter()
                .filter(|g| g.status != GoalStatus::Archived)
                .collect(),
        };
        let setup = ProjectionSetup::load(store, ctx.effective_as_of(), None)?;
        let base_values = setup.assumptions.base.clone();
        let include_goods = base_values.goods_real_growth.is_some();
        let horizon = goals_horizon(&setup, &goals);
        let mut warnings = Vec::new();

        // Projected points by assumption scenario; none when the assumptions are missing.
        let mut series = Vec::new();
        for name in setup.assumptions.scenario_names() {
            let Some(values) = setup.assumptions.resolve(&name) else {
                continue;
            };
            match setup.params(&values, horizon, include_goods) {
                Ok(params) => {
                    let points = project(&params);
                    series.push(GoalSeries {
                        name,
                        values,
                        params,
                        points,
                    });
                }
                Err(err) => {
                    warnings.push(CalcWarning::new("assumptions_missing", err.message));
                    series.clear();
                    break;
                }
            }
        }

        let items = goals
            .into_iter()
            .map(|goal| goal_item(&setup, goal, &base_values, &series, include_goods))
            .collect();
        Ok(GoalListOutput {
            as_of: setup.as_of,
            items,
            assumptions_used: setup.assumptions_used(),
            warnings,
            quality: setup.base.quality(Scope::Total),
        })
    }
}

fn goal_item(
    setup: &ProjectionSetup,
    goal: Goal,
    base_values: &AssumptionValues,
    series: &[GoalSeries],
    include_goods: bool,
) -> GoalItem {
    let current = setup.current_of(&goal);
    let mut warnings = Vec::new();
    let target = match setup.goal_target(&goal, base_values) {
        Ok((target, low_confidence)) => {
            if low_confidence {
                warnings.push(CalcWarning::new(
                    "low_confidence",
                    "Menos de três meses de fluxo de caixa: o valor da independência financeira é pouco confiável.",
                ));
            }
            Some(target)
        }
        Err(reason) => {
            warnings.push(CalcWarning::new(&reason.code, reason.message));
            None
        }
    };
    let progress = target
        .filter(|t| *t > Decimal::ZERO)
        .map(|t| money2(current * Decimal::ONE_HUNDRED / t));

    let basis = setup.goal_basis(&goal, include_goods);
    if let Err(reason) = &basis
        && !series.is_empty()
    {
        warnings.push(CalcWarning::new(&reason.code, reason.message.clone()));
    }

    let mut projected = BTreeMap::new();
    let mut base_month = None;
    let mut required = None;
    for s in series {
        let month = match (&basis, setup.goal_target(&goal, &s.values)) {
            (Ok(basis), Ok((t, _))) => first_month_reaching(&s.points, t, |p| basis.value_at(p)),
            _ => None,
        };
        projected.insert(s.name.clone(), month.and_then(|m| setup.date_of(m)));
        if s.name == BASE_SCENARIO {
            base_month = month;
            if let (Ok(basis), Some(t), Some(by)) =
                (&basis, target, setup.months_to(goal.target_date))
            {
                required = required_monthly_contribution(&s.params, by, t, basis).map(money2);
            }
        }
    }
    let slack = match (base_month, setup.months_to(goal.target_date)) {
        (Some(projected), Some(by)) => Some(i64::from(by) - i64::from(projected)),
        _ => None,
    };
    GoalItem {
        goal,
        current_brl: money2(current),
        target_brl: target.map(money2),
        progress_pct: progress,
        projected,
        required_monthly_contribution_brl: required,
        slack_months: slack,
        warnings,
    }
}

// ============================================================================
// goal_upsert
// ============================================================================

/// Entrada de `goal_upsert`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoalUpsertInput {
    /// Identificador da meta a alterar; omitido cria uma nova.
    #[serde(default)]
    pub id: Option<i64>,
    /// Nome da meta, como "Reserva para a casa".
    pub name: String,
    /// `amount` (um valor) ou `financial_independence` (valor calculado da despesa e da taxa
    /// de retirada).
    pub kind: GoalKind,
    /// `net_worth`, `investable` (padrão) ou `class:<código da classe>`.
    #[serde(default)]
    pub scope: Option<String>,
    /// Valor da meta em reais de hoje, como texto decimal. Só em `amount`.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub target_amount: Option<Decimal>,
    /// Data desejada (`AAAA-MM-DD`).
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub target_date: Option<Date>,
    /// Prioridade: menor vem primeiro (padrão 0).
    #[serde(default)]
    pub priority: Option<i64>,
    #[serde(default)]
    pub notes: Option<String>,
    /// `active` (padrão ao criar), `achieved` ou `archived`.
    #[serde(default)]
    pub status: Option<GoalStatus>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Saída de `goal_upsert`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoalUpsertOutput {
    pub goal: Goal,
    pub created: bool,
    pub dry_run: bool,
    #[serde(default)]
    pub audit_id: Option<i64>,
}

pub struct GoalUpsert;

impl Capability for GoalUpsert {
    const NAME: &'static str = "goal_upsert";
    const TITLE: &'static str = "Criar ou alterar meta";
    const DESCRIPTION: &'static str = "Cria ou altera uma meta financeira: nome, tipo (`amount`, com valor em reais de hoje, ou `financial_independence`, com valor calculado da despesa recorrente e da taxa de retirada), escopo (`net_worth`, `investable` ou `class:<código>`), data desejada, prioridade, notas e situação. Auditado e desfeito por `audit_undo`.";
    const LEVEL: Level = Level::Reversible;
    const TOOLSET: Toolset = Toolset::Risk;
    const PHASE: u8 = 6;
    const HTTP: bool = false;

    type Input = GoalUpsertInput;
    type Output = GoalUpsertOutput;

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
        let name = validate_goal_name(&input.name)?;
        validate_goal_target(input.kind, input.target_amount)?;
        let scope = GoalScope::parse(input.scope.as_deref().unwrap_or("investable"))?;
        if let GoalScope::Class(code) = &scope {
            let classes = store.list_allocation_classes(true)?;
            if !classes.iter().any(|c| &c.code == code) {
                return Err(AppError::validation(
                    "scope",
                    format!("Classe de alocação '{code}' não encontrada."),
                    format!(
                        "Use class:<código> com uma destas classes: {}.",
                        classes
                            .iter()
                            .map(|c| c.code.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                ));
            }
        }
        let notes = input
            .notes
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty());
        let now = ctx.clock.now_utc_iso();

        let (after, created, before) = match input.id {
            None => {
                let goal = store.insert_goal(&NewGoal {
                    name,
                    kind: input.kind,
                    scope: scope.as_string(),
                    target_amount: input.target_amount,
                    currency: Currency::brl(),
                    target_date: input.target_date,
                    priority: input.priority.unwrap_or(0),
                    params: Value::Object(serde_json::Map::new()),
                    notes,
                    status: input.status.unwrap_or_default(),
                    created_by: ctx.actor.as_str().to_string(),
                    created_at: now,
                })?;
                (goal, true, None)
            }
            Some(id) => {
                let existing = store.get_goal(id)?.ok_or_else(|| {
                    AppError::not_found(format!("Meta {id} não encontrada."), Vec::new())
                })?;
                let updated = Goal {
                    name,
                    kind: input.kind,
                    scope: scope.as_string(),
                    target_amount: input.target_amount,
                    target_date: input.target_date,
                    priority: input.priority.unwrap_or(existing.priority),
                    notes,
                    status: input.status.unwrap_or(existing.status),
                    updated_at: now,
                    ..existing.clone()
                };
                store.update_goal(&updated)?;
                (updated, false, Some(existing))
            }
        };
        Ok(WriteOutcome::new(
            GoalUpsertOutput {
                goal: after.clone(),
                created,
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            AuditEffect::GoalUpsert {
                created,
                before,
                after,
            },
        ))
    }
}
