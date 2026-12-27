//! Deterministic net worth projection (`docs/dominio/projecoes-e-fluxo-de-caixa.md`).
//!
//! All rates are percent a year, in real terms. Month by month:
//!
//! ```text
//! m   = (1 + R)^(1/12) − 1
//! V_t = V_{t−1} × (1 + m) + C_t
//! C_t = C × (1 + g)^⌊(t−1)/12⌋
//! nominal_t = V_t × (1 + π)^(t/12)
//! ```
//!
//! `R` is the class returns weighted by the policy targets. Values keep full precision;
//! rounding happens at output.

use std::collections::BTreeMap;

use rust_decimal::{Decimal, MathematicalOps};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::allocation::PolicyTargetInput;
use crate::error::DomainError;
use crate::goal::ScopeBasis;

/// Longest projection horizon, in months.
pub const MAX_MONTHS: u32 = 1200;
/// Default projection horizon, in months.
pub const DEFAULT_MONTHS: u32 = 360;
/// Name of the base assumption scenario.
pub const BASE_SCENARIO: &str = "base";

// ---------------------------------------------------------------------------
// Assumptions
// ---------------------------------------------------------------------------

/// One set of assumptions (the base, or a partial scenario override).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AssumptionValues {
    /// Expected real return per class code, percent a year.
    pub expected_real_return: BTreeMap<String, Decimal>,
    pub inflation: Option<Decimal>,
    pub monthly_contribution: Option<Decimal>,
    pub contribution_growth: Option<Decimal>,
    pub withdrawal_rate: Option<Decimal>,
    pub goods_real_growth: Option<Decimal>,
    /// Standard deviation of the yearly real return per class code, percent.
    pub expected_volatility: BTreeMap<String, Decimal>,
}

/// The assumptions of the allocation policy: the base and named scenarios.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Assumptions {
    pub base: AssumptionValues,
    /// Partial overrides of the base, by scenario name.
    pub scenarios: BTreeMap<String, AssumptionValues>,
}

const ASSUMPTION_KEYS: [&str; 8] = [
    "expected_real_return",
    "inflation",
    "monthly_contribution",
    "contribution_growth",
    "withdrawal_rate",
    "goods_real_growth",
    "expected_volatility",
    "scenarios",
];

fn assumption_error(field: &str, message: impl Into<String>) -> DomainError {
    DomainError::validation(
        format!("assumptions.{field}"),
        message,
        "Premissas são percentuais ao ano, em termos reais, como texto decimal: \"6.0\" é 6% ao ano.",
    )
}

fn decimal_of(field: &str, value: &Value) -> Result<Decimal, DomainError> {
    value
        .as_str()
        .and_then(|s| Decimal::from_str_exact(s.trim()).ok())
        .ok_or_else(|| {
            assumption_error(
                field,
                format!("A premissa '{field}' precisa ser um número decimal em texto."),
            )
        })
}

fn bounded(
    field: &str,
    value: &Value,
    low: Decimal,
    high: Decimal,
    low_open: bool,
) -> Result<Decimal, DomainError> {
    let number = decimal_of(field, value)?;
    let below = if low_open {
        number <= low
    } else {
        number < low
    };
    if below || number > high {
        let lower = if low_open {
            "maior que"
        } else {
            "de pelo menos"
        };
        return Err(assumption_error(
            field,
            format!("A premissa '{field}' precisa ser {lower} {low} e no máximo {high}."),
        ));
    }
    Ok(number)
}

fn class_map(
    field: &str,
    value: &Value,
    low: Decimal,
    high: Decimal,
    low_open: bool,
) -> Result<BTreeMap<String, Decimal>, DomainError> {
    let Some(map) = value.as_object() else {
        return Err(assumption_error(
            field,
            format!(
                "A premissa '{field}' precisa ser um objeto por classe, como {{\"acoes_br\": \"6.0\"}}."
            ),
        ));
    };
    let mut out = BTreeMap::new();
    for (code, raw) in map {
        let code = code.trim();
        if code.is_empty() {
            return Err(assumption_error(
                field,
                "O código da classe não pode ser vazio.",
            ));
        }
        out.insert(
            code.to_string(),
            bounded(&format!("{field}.{code}"), raw, low, high, low_open)?,
        );
    }
    Ok(out)
}

fn is_scenario_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 40
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn parse_values(
    map: &Map<String, Value>,
    allow_scenarios: bool,
) -> Result<(AssumptionValues, Option<&Value>), DomainError> {
    let hundred = Decimal::ONE_HUNDRED;
    let mut out = AssumptionValues::default();
    let mut scenarios = None;
    for (key, raw) in map {
        match key.as_str() {
            "expected_real_return" => {
                out.expected_real_return =
                    class_map(key, raw, -hundred, Decimal::from(1000), true)?;
            }
            "expected_volatility" => {
                out.expected_volatility =
                    class_map(key, raw, Decimal::ZERO, Decimal::from(500), false)?;
            }
            "inflation" => {
                out.inflation = Some(bounded(key, raw, -hundred, Decimal::from(1000), true)?)
            }
            "monthly_contribution" => {
                out.monthly_contribution = Some(bounded(
                    key,
                    raw,
                    Decimal::ZERO,
                    Decimal::from(1_000_000_000),
                    false,
                )?);
            }
            "contribution_growth" => {
                out.contribution_growth =
                    Some(bounded(key, raw, -hundred, Decimal::from(1000), true)?);
            }
            "withdrawal_rate" => {
                out.withdrawal_rate = Some(bounded(key, raw, Decimal::ZERO, hundred, true)?)
            }
            "goods_real_growth" => {
                out.goods_real_growth =
                    Some(bounded(key, raw, -hundred, Decimal::from(1000), true)?);
            }
            "scenarios" if allow_scenarios => scenarios = Some(raw),
            "scenarios" => {
                return Err(assumption_error(
                    key,
                    "Um cenário de premissas não tem cenários dentro dele.",
                ));
            }
            other => {
                return Err(DomainError::validation(
                    format!("assumptions.{other}"),
                    format!("Premissa desconhecida: '{other}'."),
                    format!("As premissas aceitas são: {}.", ASSUMPTION_KEYS.join(", ")),
                ));
            }
        }
    }
    Ok((out, scenarios))
}

fn values_to_map(v: &AssumptionValues) -> Map<String, Value> {
    let text = |d: &Decimal| Value::String(d.to_string());
    let class = |m: &BTreeMap<String, Decimal>| {
        Value::Object(m.iter().map(|(k, d)| (k.clone(), text(d))).collect())
    };
    let mut map = Map::new();
    if !v.expected_real_return.is_empty() {
        map.insert(
            "expected_real_return".into(),
            class(&v.expected_real_return),
        );
    }
    let singles = [
        ("inflation", v.inflation),
        ("monthly_contribution", v.monthly_contribution),
        ("contribution_growth", v.contribution_growth),
        ("withdrawal_rate", v.withdrawal_rate),
        ("goods_real_growth", v.goods_real_growth),
    ];
    for (key, value) in singles {
        if let Some(d) = value {
            map.insert(key.into(), text(&d));
        }
    }
    if !v.expected_volatility.is_empty() {
        map.insert("expected_volatility".into(), class(&v.expected_volatility));
    }
    map
}

impl AssumptionValues {
    /// `self` with every field that `over` gives replaced (class maps merge per class).
    fn merged_with(&self, over: &AssumptionValues) -> AssumptionValues {
        let mut out = self.clone();
        out.expected_real_return.extend(
            over.expected_real_return
                .iter()
                .map(|(k, v)| (k.clone(), *v)),
        );
        out.expected_volatility.extend(
            over.expected_volatility
                .iter()
                .map(|(k, v)| (k.clone(), *v)),
        );
        out.inflation = over.inflation.or(self.inflation);
        out.monthly_contribution = over.monthly_contribution.or(self.monthly_contribution);
        out.contribution_growth = over.contribution_growth.or(self.contribution_growth);
        out.withdrawal_rate = over.withdrawal_rate.or(self.withdrawal_rate);
        out.goods_real_growth = over.goods_real_growth.or(self.goods_real_growth);
        out
    }
}

impl Assumptions {
    /// Parses and validates the `assumptions` object. `null` and `{}` mean none.
    pub fn parse(value: &Value) -> Result<Self, DomainError> {
        let map = match value {
            Value::Null => return Ok(Self::default()),
            Value::Object(map) => map,
            _ => {
                return Err(DomainError::validation(
                    "assumptions",
                    "As premissas precisam ser um objeto.",
                    "Use, por exemplo, {\"expected_real_return\": {\"acoes_br\": \"6.0\"}}.",
                ));
            }
        };
        let (base, scenarios_value) = parse_values(map, true)?;
        let mut scenarios = BTreeMap::new();
        if let Some(raw) = scenarios_value {
            let Some(entries) = raw.as_object() else {
                return Err(assumption_error(
                    "scenarios",
                    "Os cenários precisam ser um objeto por nome, como {\"pessimistic\": {...}}.",
                ));
            };
            for (name, scenario) in entries {
                if name == BASE_SCENARIO || !is_scenario_name(name) {
                    return Err(assumption_error(
                        "scenarios",
                        format!(
                            "Nome de cenário inválido: '{name}'. Use letras minúsculas, números e _, e não use 'base'."
                        ),
                    ));
                }
                let Some(scenario_map) = scenario.as_object() else {
                    return Err(assumption_error(
                        "scenarios",
                        format!("O cenário '{name}' precisa ser um objeto."),
                    ));
                };
                let (values, _) = parse_values(scenario_map, false)?;
                scenarios.insert(name.clone(), values);
            }
        }
        Ok(Self { base, scenarios })
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Canonical JSON for storage.
    pub fn to_value(&self) -> Value {
        let mut map = values_to_map(&self.base);
        if !self.scenarios.is_empty() {
            map.insert(
                "scenarios".into(),
                Value::Object(
                    self.scenarios
                        .iter()
                        .map(|(name, v)| (name.clone(), Value::Object(values_to_map(v))))
                        .collect(),
                ),
            );
        }
        Value::Object(map)
    }

    /// `base` first, then the other scenarios by name.
    pub fn scenario_names(&self) -> Vec<String> {
        std::iter::once(BASE_SCENARIO.to_string())
            .chain(self.scenarios.keys().cloned())
            .collect()
    }

    /// The full assumptions of one scenario (base merged with its override).
    pub fn resolve(&self, scenario: &str) -> Option<AssumptionValues> {
        if scenario == BASE_SCENARIO {
            return Some(self.base.clone());
        }
        self.scenarios
            .get(scenario)
            .map(|over| self.base.merged_with(over))
    }

    /// The assumptions of a call: each top-level field `call` gives replaces the policy's.
    pub fn overlay(&self, call: &Assumptions) -> Assumptions {
        let b = &self.base;
        let c = &call.base;
        let pick_map = |over: &BTreeMap<String, Decimal>, own: &BTreeMap<String, Decimal>| {
            if over.is_empty() {
                own.clone()
            } else {
                over.clone()
            }
        };
        Assumptions {
            base: AssumptionValues {
                expected_real_return: pick_map(&c.expected_real_return, &b.expected_real_return),
                inflation: c.inflation.or(b.inflation),
                monthly_contribution: c.monthly_contribution.or(b.monthly_contribution),
                contribution_growth: c.contribution_growth.or(b.contribution_growth),
                withdrawal_rate: c.withdrawal_rate.or(b.withdrawal_rate),
                goods_real_growth: c.goods_real_growth.or(b.goods_real_growth),
                expected_volatility: pick_map(&c.expected_volatility, &b.expected_volatility),
            },
            scenarios: if call.scenarios.is_empty() {
                self.scenarios.clone()
            } else {
                call.scenarios.clone()
            },
        }
    }
}

// ---------------------------------------------------------------------------
// Portfolio return and monthly rate
// ---------------------------------------------------------------------------

/// Classes with a positive target that `values` does not cover.
pub fn missing_classes(
    targets: &[PolicyTargetInput],
    values: &BTreeMap<String, Decimal>,
) -> Vec<String> {
    targets
        .iter()
        .filter(|t| t.target_pct > Decimal::ZERO && !values.contains_key(&t.class_code))
        .map(|t| t.class_code.clone())
        .collect()
}

/// Average of `value_of(class)` weighted by the positive targets.
pub fn weighted_by_targets(
    targets: &[PolicyTargetInput],
    mut value_of: impl FnMut(&str) -> Decimal,
) -> Decimal {
    let mut weight = Decimal::ZERO;
    let mut sum = Decimal::ZERO;
    for t in targets.iter().filter(|t| t.target_pct > Decimal::ZERO) {
        weight += t.target_pct;
        sum += t.target_pct * value_of(&t.class_code);
    }
    if weight.is_zero() {
        Decimal::ZERO
    } else {
        sum / weight
    }
}

/// Expected real return of the portfolio (percent a year): the class returns weighted by
/// the policy targets. `Err` lists the classes with a target and no return.
pub fn portfolio_return(
    targets: &[PolicyTargetInput],
    returns: &BTreeMap<String, Decimal>,
) -> Result<Decimal, Vec<String>> {
    let missing = missing_classes(targets, returns);
    if !missing.is_empty() {
        return Err(missing);
    }
    Ok(weighted_by_targets(targets, |code| {
        returns.get(code).copied().unwrap_or_default()
    }))
}

/// `(1 + annual/100)^(1/12) − 1`; `−1` when the annual rate is −100% or below.
pub fn monthly_rate(annual_pct: Decimal) -> Decimal {
    let factor = Decimal::ONE + annual_pct / Decimal::ONE_HUNDRED;
    if factor <= Decimal::ZERO {
        return -Decimal::ONE;
    }
    if factor == Decimal::ONE {
        return Decimal::ZERO;
    }
    twelfth_root(factor) - Decimal::ONE
}

/// `x^(1/12)` for `x > 0` by Newton's method on `y¹² − x`. The start `1 + (x − 1)/12` is
/// never below the root (Bernoulli's inequality), and the function is convex for `y > 0`,
/// so the iterates fall monotonically to the root; the loop stops when they stop falling.
fn twelfth_root(x: Decimal) -> Decimal {
    let twelve = Decimal::from(12);
    let mut y = Decimal::ONE + (x - Decimal::ONE) / twelve;
    for _ in 0..200 {
        let y2 = y * y;
        let y4 = y2 * y2;
        let y8 = y4 * y4;
        let y11 = y8 * y2 * y;
        let next = y - (y11 * y - x) / (twelve * y11);
        if next >= y {
            break;
        }
        y = next;
    }
    y
}

// ---------------------------------------------------------------------------
// Projection
// ---------------------------------------------------------------------------

/// Input of [`project`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectionParams {
    pub start_investable: Decimal,
    /// Goods (real estate, vehicles, FGTS) when the projection includes them; else zero.
    pub start_goods: Decimal,
    pub months: u32,
    /// `R`, percent a year.
    pub annual_return_pct: Decimal,
    /// `C`, in reais a month.
    pub monthly_contribution: Decimal,
    /// `g`, percent a year.
    pub contribution_growth_pct: Decimal,
    pub goods_growth_pct: Decimal,
    /// `π`, percent a year; `None` leaves out the nominal series.
    pub inflation_pct: Option<Decimal>,
}

/// One month of a projection, in today's money (`real`) and, with inflation, nominal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectionPoint {
    pub month: u32,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub investable: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub goods: Decimal,
    /// `investable + goods`.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub real: Decimal,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub nominal: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub contributed: Decimal,
    /// `real − start − contributed`.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub earned: Decimal,
}

/// Contribution of month `t` (1-based): `C × (1 + g)^⌊(t−1)/12⌋`.
pub(crate) fn contribution_for(monthly: Decimal, growth_factor: Decimal, month: u32) -> Decimal {
    let years = u64::from((month - 1) / 12);
    if years == 0 || growth_factor == Decimal::ONE {
        monthly
    } else {
        growth_factor
            .checked_powu(years)
            .map_or(Decimal::MAX, |factor| monthly.saturating_mul(factor))
    }
}

/// Projects month by month with the monthly rate of each year given by `rate_of_year`
/// (`year` 0 covers months 1 to 12).
pub(crate) fn project_with(
    p: &ProjectionParams,
    mut rate_of_year: impl FnMut(u32) -> Decimal,
) -> Vec<ProjectionPoint> {
    let growth = Decimal::ONE + p.contribution_growth_pct / Decimal::ONE_HUNDRED;
    let goods_rate = monthly_rate(p.goods_growth_pct);
    let inflation_rate = p.inflation_pct.map(monthly_rate);
    let start = p.start_investable + p.start_goods;
    let mut investable = p.start_investable;
    let mut goods = p.start_goods;
    let mut contributed = Decimal::ZERO;
    let mut inflation_factor = Decimal::ONE;
    let mut points = Vec::with_capacity(p.months as usize + 1);
    points.push(ProjectionPoint {
        month: 0,
        investable,
        goods,
        real: start,
        nominal: inflation_rate.map(|_| start),
        contributed,
        earned: Decimal::ZERO,
    });
    let mut year_rate = Decimal::ZERO;
    for month in 1..=p.months {
        if (month - 1) % 12 == 0 {
            year_rate = rate_of_year((month - 1) / 12);
        }
        // Extreme assumptions over long horizons saturate at the largest decimal instead
        // of overflowing.
        let contribution = contribution_for(p.monthly_contribution, growth, month);
        investable = investable
            .saturating_mul(Decimal::ONE + year_rate)
            .saturating_add(contribution);
        goods = goods.saturating_mul(Decimal::ONE + goods_rate);
        contributed = contributed.saturating_add(contribution);
        if let Some(rate) = inflation_rate {
            inflation_factor = inflation_factor.saturating_mul(Decimal::ONE + rate);
        }
        let real = investable.saturating_add(goods);
        points.push(ProjectionPoint {
            month,
            investable,
            goods,
            real,
            nominal: inflation_rate.map(|_| real.saturating_mul(inflation_factor)),
            contributed,
            earned: real.saturating_sub(start).saturating_sub(contributed),
        });
    }
    points
}

/// Deterministic projection, months `0..=p.months`.
pub fn project(p: &ProjectionParams) -> Vec<ProjectionPoint> {
    let rate = monthly_rate(p.annual_return_pct);
    project_with(p, |_| rate)
}

/// Spacing of the returned points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Granularity {
    Month,
    #[default]
    Year,
}

/// Months reported for `months` and `granularity`: every month, or every twelfth plus the last.
pub fn output_months(months: u32, granularity: Granularity) -> Vec<u32> {
    (0..=months)
        .filter(|m| granularity == Granularity::Month || m % 12 == 0 || *m == months)
        .collect()
}

/// The points of `points` at the months of `granularity`.
pub fn select_points(
    points: &[ProjectionPoint],
    granularity: Granularity,
) -> Vec<&ProjectionPoint> {
    let last = points.last().map_or(0, |p| p.month);
    let wanted = output_months(last, granularity);
    points
        .iter()
        .filter(|p| wanted.binary_search(&p.month).is_ok())
        .collect()
}

/// First month whose `value_of(point)` reaches `target`.
pub fn first_month_reaching(
    points: &[ProjectionPoint],
    target: Decimal,
    value_of: impl Fn(&ProjectionPoint) -> Decimal,
) -> Option<u32> {
    points
        .iter()
        .find(|p| value_of(p) >= target)
        .map(|p| p.month)
}

/// Monthly contribution that brings the scope to `target` in `months`, with the same
/// growth (`docs/dominio/projecoes-e-fluxo-de-caixa.md`). The projection is linear in the
/// contribution: `V(C) = A + C × B`, with `A = V(0)` and `B = V(1) − V(0)`. Zero when the
/// target is reached without contributing; `None` without a horizon.
pub fn required_monthly_contribution(
    base: &ProjectionParams,
    months: u32,
    target: Decimal,
    basis: &ScopeBasis,
) -> Option<Decimal> {
    if months == 0 {
        return None;
    }
    let with = |contribution: Decimal| {
        let mut p = base.clone();
        p.months = months;
        p.monthly_contribution = contribution;
        project(&p)
            .last()
            .map(|point| basis.value_at(point))
            .unwrap_or_default()
    };
    let a = with(Decimal::ZERO);
    let b = with(Decimal::ONE) - a;
    if b <= Decimal::ZERO {
        return None;
    }
    Some(((target - a) / b).max(Decimal::ZERO))
}
