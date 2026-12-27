use std::collections::{BTreeMap, BTreeSet};

use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::DomainError;
use crate::money::{canonical_decimal, round_output_2};

/// How allocation bands are interpreted around each class target percentage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BandType {
    /// Percentage points around the target (e.g. target 20% ± 5 pp => [15%, 25%]).
    #[default]
    Absolute,
    /// Relative percentage of the target (e.g. target 20% ± 25% => [15%, 25%]).
    Relative,
}

impl BandType {
    /// Returns the canonical snake_case identifier.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Absolute => "absolute",
            Self::Relative => "relative",
        }
    }

    /// Parses a canonical band type identifier.
    pub fn parse_str(value: &str) -> Result<Self, DomainError> {
        match value.trim() {
            "absolute" => Ok(Self::Absolute),
            "relative" => Ok(Self::Relative),
            other => Err(DomainError::validation(
                "band_type",
                format!("Tipo de banda inválido: '{other}'."),
                "Use 'absolute' (pontos percentuais) ou 'relative' (percentual do alvo).",
            )),
        }
    }
}

/// Policy trigger rule for suggesting portfolio rebalancing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RebalanceRule {
    #[default]
    BandBreach,
    Calendar,
    Never,
}

impl RebalanceRule {
    /// Returns the canonical snake_case identifier.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BandBreach => "band_breach",
            Self::Calendar => "calendar",
            Self::Never => "never",
        }
    }

    /// Parses a canonical rebalance rule identifier.
    pub fn parse_str(value: &str) -> Result<Self, DomainError> {
        match value.trim() {
            "band_breach" => Ok(Self::BandBreach),
            "calendar" => Ok(Self::Calendar),
            "never" => Ok(Self::Never),
            other => Err(DomainError::validation(
                "rebalance_rule",
                format!("Regra de rebalanceamento inválida: '{other}'."),
                "Use 'band_breach', 'calendar' ou 'never'.",
            )),
        }
    }
}

/// Band compliance status of an allocation class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AllocationStatus {
    WithinBand,
    Underweight,
    Overweight,
}

impl AllocationStatus {
    /// Returns the canonical snake_case identifier.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::WithinBand => "within_band",
            Self::Underweight => "underweight",
            Self::Overweight => "overweight",
        }
    }
}

/// Destination mode for a rebalance simulation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RebalanceMode {
    /// Move classes toward their exact target percentages.
    #[default]
    ToTarget,
    /// Move out-of-band classes only to their nearest band edge.
    ToBand,
}

impl RebalanceMode {
    /// Returns the canonical snake_case identifier.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ToTarget => "to_target",
            Self::ToBand => "to_band",
        }
    }

    /// Parses a canonical rebalance mode identifier.
    pub fn parse_str(value: &str) -> Result<Self, DomainError> {
        match value.trim() {
            "to_target" => Ok(Self::ToTarget),
            "to_band" => Ok(Self::ToBand),
            other => Err(DomainError::validation(
                "mode",
                format!("Modo de rebalanceamento inválido: '{other}'."),
                "Use 'to_target' (até o alvo) ou 'to_band' (até a borda da banda).",
            )),
        }
    }
}

/// Policy constraints applied during contribution simulations.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct ContributionRule {
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub min_amount_per_class: Option<Decimal>,
    #[serde(default)]
    pub excluded_class_codes: Vec<String>,
}

/// Explicit inclusions or exclusions from the investable portfolio beyond system defaults.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct InvestableOverrides {
    #[serde(default)]
    pub include_kinds: Vec<String>,
    #[serde(default)]
    pub exclude_kinds: Vec<String>,
    #[serde(default)]
    pub include_asset_ids: Vec<i64>,
    #[serde(default)]
    pub exclude_asset_ids: Vec<i64>,
}

fn default_assumptions() -> Value {
    Value::Object(Map::new())
}

/// Structured rules stored on an `allocation_policy` version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PolicyRules {
    #[serde(default)]
    pub band_type: BandType,
    #[serde(default)]
    pub contribution_rule: ContributionRule,
    #[serde(default)]
    pub rebalance_rule: RebalanceRule,
    #[serde(default)]
    pub investable_overrides: InvestableOverrides,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub benchmark: Option<String>,
    /// Premissas da projeção, em % ao ano e em termos reais: `expected_real_return` (por
    /// classe, obrigatório para projetar), `inflation`, `monthly_contribution` (em reais),
    /// `contribution_growth`, `withdrawal_rate`, `goods_real_growth`, `expected_volatility`
    /// (por classe, para a simulação por sorteio) e `scenarios` (por nome, cada um com os
    /// campos que substitui). A plataforma não traz valores: pergunte ao usuário.
    #[serde(default = "default_assumptions")]
    pub assumptions: Value,
    /// Limites de risco, todos opcionais. Sem limite definido, não há alerta.
    #[serde(
        default = "default_assumptions",
        skip_serializing_if = "is_empty_object"
    )]
    #[schemars(with = "crate::risk::RiskLimits")]
    pub risk_limits: Value,
}

fn is_empty_object(value: &Value) -> bool {
    value.as_object().is_some_and(Map::is_empty) || value.is_null()
}

impl Default for PolicyRules {
    fn default() -> Self {
        Self {
            band_type: BandType::default(),
            contribution_rule: ContributionRule::default(),
            rebalance_rule: RebalanceRule::default(),
            investable_overrides: InvestableOverrides::default(),
            benchmark: None,
            assumptions: default_assumptions(),
            risk_limits: default_assumptions(),
        }
    }
}

/// Target and band definition for a single allocation class in a policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PolicyTargetInput {
    pub allocation_class_id: i64,
    pub class_code: String,
    pub class_name: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub target_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub band_pct: Decimal,
}

/// Aggregated current investable and sellable BRL value for an allocation class.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClassHoldingValue {
    pub allocation_class_id: i64,
    pub class_code: String,
    pub class_name: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub value_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub sellable_value_brl: Decimal,
}

/// Allocation comparison row for a single class.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClassAllocationRow {
    pub allocation_class_id: i64,
    pub class_code: String,
    pub class_name: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub value_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub actual_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub target_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub band_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub lower_bound_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub upper_bound_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub deviation_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub deviation_amount_brl: Decimal,
    pub status: AllocationStatus,
}

/// Portfolio-wide allocation computation result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AllocationComputation {
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub investable_total_brl: Decimal,
    pub classes_out_of_band: usize,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub total_abs_deviation_pct: Decimal,
    pub classes: Vec<ClassAllocationRow>,
}

/// User-locked contribution amount for a specific allocation class.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContributionLock {
    pub class_code: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub amount_brl: Decimal,
}

/// Parameters controlling a contribution simulation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContributionSimParams {
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub amount_brl: Decimal,
    #[serde(default)]
    pub exclude_class_codes: Vec<String>,
    #[serde(default)]
    pub locks: Vec<ContributionLock>,
}

/// Per-class output of a contribution simulation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContributionClassResult {
    pub allocation_class_id: i64,
    pub class_code: String,
    pub class_name: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub current_value_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub allocated_amount_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub pct_before: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub pct_after: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub target_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub deviation_before_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub deviation_after_pct: Decimal,
    pub locked: bool,
    pub excluded: bool,
}

/// Full output of a contribution simulation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContributionSimResult {
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub amount_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub investable_before_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub investable_after_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub total_abs_deviation_before_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub total_abs_deviation_after_pct: Decimal,
    pub classes: Vec<ContributionClassResult>,
}

/// Per-class output of a rebalance simulation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RebalanceClassResult {
    pub allocation_class_id: i64,
    pub class_code: String,
    pub class_name: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub current_value_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub sellable_value_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub sell_amount_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub buy_amount_brl: Decimal,
    pub non_adjustable_by_sale: bool,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub pct_before: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub pct_after: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub target_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub deviation_before_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub deviation_after_pct: Decimal,
    pub status_before: AllocationStatus,
    /// Imposto estimado das vendas simuladas da classe. Zero até a estimativa ser aplicada.
    #[serde(default, with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub estimated_tax_brl: Decimal,
}

/// Full output of a rebalance simulation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RebalanceSimResult {
    pub mode: RebalanceMode,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub investable_total_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub total_sell_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub total_buy_brl: Decimal,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub months_of_contribution_equivalent: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub total_abs_deviation_before_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub total_abs_deviation_after_pct: Decimal,
    /// Imposto estimado de todas as vendas simuladas. Zero até a estimativa ser aplicada.
    #[serde(default, with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub estimated_tax_brl: Decimal,
    pub classes: Vec<RebalanceClassResult>,
}

/// Validates a policy target table:
/// - non-empty;
/// - no duplicate `allocation_class_id`;
/// - each `target_pct >= 0` and `band_pct >= 0`;
/// - sum of `target_pct` equals exactly `100`.
pub fn validate_policy_targets(targets: &[PolicyTargetInput]) -> Result<(), DomainError> {
    if targets.is_empty() {
        return Err(DomainError::validation(
            "targets",
            "A política de alocação deve conter pelo menos uma classe.",
            "Informe ao menos uma classe de alocação com alvos somando 100%.",
        ));
    }

    let mut seen_ids = BTreeSet::new();
    let mut sum = Decimal::ZERO;

    for target in targets {
        if !seen_ids.insert(target.allocation_class_id) {
            return Err(DomainError::duplicate(
                "targets",
                format!(
                    "Classe de alocação duplicada na política (id={}, código='{}').",
                    target.allocation_class_id, target.class_code
                ),
                "Inclua cada classe de alocação no máximo uma vez na lista de alvos.",
            ));
        }
        if target.target_pct < Decimal::ZERO {
            return Err(DomainError::validation(
                "target_pct",
                format!(
                    "O alvo percentual da classe '{}' não pode ser negativo ({}).",
                    target.class_code,
                    canonical_decimal(target.target_pct)
                ),
                "Informe valores de target_pct maiores ou iguais a zero.",
            ));
        }
        if target.band_pct < Decimal::ZERO {
            return Err(DomainError::validation(
                "band_pct",
                format!(
                    "A banda da classe '{}' não pode ser negativa ({}).",
                    target.class_code,
                    canonical_decimal(target.band_pct)
                ),
                "Informe valores de band_pct maiores ou iguais a zero.",
            ));
        }
        sum += target.target_pct;
    }

    let hundred = Decimal::from(100);
    if sum != hundred {
        return Err(DomainError::validation(
            "targets",
            format!(
                "A soma dos alvos percentuais deve ser exatamente 100%, mas resultou em {}%.",
                canonical_decimal(sum)
            ),
            "Ajuste os alvos das classes para que somem exatamente 100.",
        ));
    }

    Ok(())
}

/// Computes `(lower_bound_pct, upper_bound_pct)` clamped to `[0, 100]`.
///
/// - `BandType::Absolute`: `[max(0, target - band), min(100, target + band)]`
/// - `BandType::Relative`: `[max(0, target * (1 - band / 100)), min(100, target * (1 + band / 100))]`
pub fn compute_band_bounds(
    target_pct: Decimal,
    band_pct: Decimal,
    band_type: BandType,
) -> (Decimal, Decimal) {
    let hundred = Decimal::from(100);
    let (raw_lower, raw_upper) = match band_type {
        BandType::Absolute => (
            (target_pct - band_pct).max(Decimal::ZERO),
            (target_pct + band_pct).min(hundred),
        ),
        BandType::Relative => {
            let factor = band_pct / hundred;
            let lower = (target_pct * (Decimal::ONE - factor)).max(Decimal::ZERO);
            let upper = (target_pct * (Decimal::ONE + factor)).min(hundred);
            (lower, upper)
        }
    };
    (round_output_2(raw_lower), round_output_2(raw_upper))
}

#[derive(Debug, Clone)]
struct MergedClass {
    allocation_class_id: i64,
    class_code: String,
    class_name: String,
    target_pct: Decimal,
    band_pct: Decimal,
    value_brl: Decimal,
    sellable_value_brl: Decimal,
    in_policy: bool,
}

fn merge_targets_and_holdings(
    targets: &[PolicyTargetInput],
    holdings: &[ClassHoldingValue],
) -> Vec<MergedClass> {
    let mut holding_map: BTreeMap<i64, (String, String, Decimal, Decimal)> = BTreeMap::new();
    for h in holdings {
        let entry = holding_map.entry(h.allocation_class_id).or_insert_with(|| {
            (
                h.class_code.clone(),
                h.class_name.clone(),
                Decimal::ZERO,
                Decimal::ZERO,
            )
        });
        entry.2 += h.value_brl;
        entry.3 += h.sellable_value_brl;
    }

    let mut merged = Vec::with_capacity(targets.len() + holding_map.len());
    let mut seen_ids = BTreeSet::new();

    for t in targets {
        seen_ids.insert(t.allocation_class_id);
        let (val, sellable) = holding_map
            .get(&t.allocation_class_id)
            .map(|(_, _, v, s)| (*v, (*s).max(Decimal::ZERO).min((*v).max(Decimal::ZERO))))
            .unwrap_or((Decimal::ZERO, Decimal::ZERO));
        merged.push(MergedClass {
            allocation_class_id: t.allocation_class_id,
            class_code: t.class_code.clone(),
            class_name: t.class_name.clone(),
            target_pct: t.target_pct,
            band_pct: t.band_pct,
            value_brl: val,
            sellable_value_brl: sellable,
            in_policy: true,
        });
    }

    // Any investable holding whose class is not in the policy targets has 0% target and 0% band.
    for (id, (code, name, val, sellable)) in holding_map {
        if seen_ids.contains(&id) {
            continue;
        }
        let clamped_sellable = sellable.max(Decimal::ZERO).min(val.max(Decimal::ZERO));
        merged.push(MergedClass {
            allocation_class_id: id,
            class_code: code,
            class_name: name,
            target_pct: Decimal::ZERO,
            band_pct: Decimal::ZERO,
            value_brl: val,
            sellable_value_brl: clamped_sellable,
            in_policy: false,
        });
    }

    merged
}

/// Computes current portfolio allocation, band bounds, percentage/BRL deviations, and statuses.
pub fn compute_allocation(
    targets: &[PolicyTargetInput],
    holdings: &[ClassHoldingValue],
    band_type: BandType,
) -> AllocationComputation {
    let merged = merge_targets_and_holdings(targets, holdings);
    let hundred = Decimal::from(100);
    let investable_total: Decimal = merged.iter().map(|c| c.value_brl).sum();

    let mut rows = Vec::with_capacity(merged.len());
    let mut classes_out_of_band = 0usize;
    let mut total_abs_deviation = Decimal::ZERO;

    for class in &merged {
        let (lower_bound_pct, upper_bound_pct) =
            compute_band_bounds(class.target_pct, class.band_pct, band_type);

        let (actual_pct, deviation_pct, deviation_amount_brl, status) =
            if investable_total > Decimal::ZERO {
                let raw_actual = (class.value_brl * hundred) / investable_total;
                let actual = round_output_2(raw_actual);
                let dev_pct = round_output_2(raw_actual - class.target_pct);
                let target_value = (investable_total * class.target_pct) / hundred;
                let dev_amt = round_output_2(class.value_brl - target_value);
                let status = if actual < lower_bound_pct {
                    AllocationStatus::Underweight
                } else if actual > upper_bound_pct {
                    AllocationStatus::Overweight
                } else {
                    AllocationStatus::WithinBand
                };
                (actual, dev_pct, dev_amt, status)
            } else {
                (
                    Decimal::ZERO,
                    Decimal::ZERO,
                    Decimal::ZERO,
                    AllocationStatus::WithinBand,
                )
            };

        if status != AllocationStatus::WithinBand {
            classes_out_of_band += 1;
        }
        total_abs_deviation += deviation_pct.abs();

        rows.push(ClassAllocationRow {
            allocation_class_id: class.allocation_class_id,
            class_code: class.class_code.clone(),
            class_name: class.class_name.clone(),
            value_brl: round_output_2(class.value_brl),
            actual_pct,
            target_pct: class.target_pct,
            band_pct: class.band_pct,
            lower_bound_pct,
            upper_bound_pct,
            deviation_pct,
            deviation_amount_brl,
            status,
        });
    }

    AllocationComputation {
        investable_total_brl: round_output_2(investable_total),
        classes_out_of_band,
        total_abs_deviation_pct: round_output_2(total_abs_deviation),
        classes: rows,
    }
}

/// Rounds non-negative raw decimal shares to exact centavos (2 dp) using Largest Remainder
/// adjustment so the sum equals `total` to the exact centavo.
fn distribute_centavos(total: Decimal, raw_shares: &[(usize, Decimal)]) -> Vec<(usize, Decimal)> {
    let target_total = round_output_2(total);
    if target_total <= Decimal::ZERO || raw_shares.is_empty() {
        return raw_shares
            .iter()
            .map(|&(idx, _)| (idx, Decimal::ZERO))
            .collect();
    }

    let mut allocs: Vec<(usize, Decimal, Decimal)> = raw_shares
        .iter()
        .map(|&(idx, raw)| {
            let clamped = raw.max(Decimal::ZERO);
            (idx, clamped, round_output_2(clamped))
        })
        .collect();

    let sum_rounded: Decimal = allocs.iter().map(|(_, _, r)| *r).sum();
    let mut residue = round_output_2(target_total - sum_rounded);
    let cent = Decimal::new(1, 2);

    while residue >= cent {
        let best = allocs
            .iter()
            .enumerate()
            .filter(|(_, (_, raw, _))| *raw > Decimal::ZERO)
            .max_by(
                |(_, (idx_a, raw_a, alloc_a)), (_, (idx_b, raw_b, alloc_b))| {
                    (*raw_a - *alloc_a)
                        .cmp(&(*raw_b - *alloc_b))
                        .then_with(|| raw_a.cmp(raw_b))
                        .then_with(|| idx_b.cmp(idx_a))
                },
            )
            .map(|(pos, _)| pos);
        match best {
            Some(pos) => {
                allocs[pos].2 += cent;
                residue -= cent;
            }
            None => break,
        }
    }

    while residue <= -cent {
        let best = allocs
            .iter()
            .enumerate()
            .filter(|(_, (_, _, alloc))| *alloc >= cent)
            .min_by(
                |(_, (idx_a, raw_a, alloc_a)), (_, (idx_b, raw_b, alloc_b))| {
                    (*raw_a - *alloc_a)
                        .cmp(&(*raw_b - *alloc_b))
                        .then_with(|| raw_a.cmp(raw_b))
                        .then_with(|| idx_b.cmp(idx_a))
                },
            )
            .map(|(pos, _)| pos);
        match best {
            Some(pos) => {
                allocs[pos].2 -= cent;
                residue += cent;
            }
            None => break,
        }
    }

    allocs
        .into_iter()
        .map(|(idx, _, alloc)| (idx, alloc))
        .collect()
}

/// Simulates a new contribution according to `docs/dominio/alocacao.md`:
/// - validates policy targets, positive contribution amount, locks, and exclusions;
/// - computes `ideal = w * (V + C)` and `shortfall = max(0, ideal - (v + lock))`;
/// - allocates remaining contribution proportionally to shortfalls (falling back to target weights
///   when all eligible shortfalls are zero);
/// - iteratively zeros and redistributes shares below `min_amount_per_class`;
/// - adjusts centavo residue so `sum(allocated_amount_brl) == amount_brl`.
pub fn simulate_contribution(
    targets: &[PolicyTargetInput],
    holdings: &[ClassHoldingValue],
    rules: &PolicyRules,
    params: &ContributionSimParams,
) -> Result<ContributionSimResult, DomainError> {
    validate_policy_targets(targets)?;

    if params.amount_brl <= Decimal::ZERO {
        return Err(DomainError::validation(
            "amount_brl",
            "O valor do aporte deve ser maior que zero.",
            "Informe um valor positivo em reais para simular o aporte.",
        ));
    }

    let min_amount = match rules.contribution_rule.min_amount_per_class {
        Some(min) if min < Decimal::ZERO => {
            return Err(DomainError::validation(
                "min_amount_per_class",
                "O valor mínimo por classe não pode ser negativo.",
                "Informe um valor mínimo maior ou igual a zero na política.",
            ));
        }
        other => other,
    };

    let merged = merge_targets_and_holdings(targets, holdings);
    let total_c = round_output_2(params.amount_brl);
    let hundred = Decimal::from(100);

    // Build excluded set from policy rules + per-simulation overrides.
    let mut excluded_codes: BTreeSet<String> = rules
        .contribution_rule
        .excluded_class_codes
        .iter()
        .cloned()
        .collect();
    for code in &params.exclude_class_codes {
        excluded_codes.insert(code.clone());
    }

    // Validate locks: known class, no duplicates, non-negative, not excluded, sum <= total_c.
    let known_codes: BTreeSet<&str> = merged.iter().map(|c| c.class_code.as_str()).collect();
    let mut lock_map: BTreeMap<String, Decimal> = BTreeMap::new();
    let mut sum_locks = Decimal::ZERO;

    for lock in &params.locks {
        if !known_codes.contains(lock.class_code.as_str()) {
            return Err(DomainError::validation(
                "locks",
                format!(
                    "A classe travada '{}' não existe na política de alocação.",
                    lock.class_code
                ),
                "Use apenas códigos de classes cadastradas na política ativa.",
            ));
        }
        if lock.amount_brl < Decimal::ZERO {
            return Err(DomainError::validation(
                "locks",
                format!(
                    "O valor travado para a classe '{}' não pode ser negativo.",
                    lock.class_code
                ),
                "Informe um valor maior ou igual a zero para cada trava.",
            ));
        }
        if excluded_codes.contains(&lock.class_code) {
            return Err(DomainError::validation(
                "locks",
                format!(
                    "A classe '{}' está simultaneamente travada e excluída do aporte.",
                    lock.class_code
                ),
                "Remova a classe das exclusões ou das travas antes de simular.",
            ));
        }
        let rounded_lock = round_output_2(lock.amount_brl);
        if lock_map
            .insert(lock.class_code.clone(), rounded_lock)
            .is_some()
        {
            return Err(DomainError::duplicate(
                "locks",
                format!(
                    "A classe '{}' foi informada mais de uma vez nas travas.",
                    lock.class_code
                ),
                "Informe no máximo uma trava por classe de alocação.",
            ));
        }
        sum_locks += rounded_lock;
    }

    if sum_locks > total_c {
        return Err(DomainError::validation(
            "locks",
            format!(
                "A soma dos valores travados ({}) excede o valor total do aporte ({}).",
                canonical_decimal(sum_locks),
                canonical_decimal(total_c)
            ),
            "Reduza os valores travados ou aumente o valor total do aporte.",
        ));
    }

    let investable_before: Decimal = merged.iter().map(|c| c.value_brl).sum();
    let investable_after = investable_before + total_c;
    let remaining_c = round_output_2(total_c - sum_locks);

    // Pre-populate locked amounts and identify eligible classes for remaining_c.
    let mut allocated = vec![Decimal::ZERO; merged.len()];
    let mut locked_flags = vec![false; merged.len()];
    let mut excluded_flags = vec![false; merged.len()];
    let mut eligible_indices: Vec<usize> = Vec::new();

    for (idx, class) in merged.iter().enumerate() {
        if let Some(&lock_amt) = lock_map.get(&class.class_code) {
            allocated[idx] = lock_amt;
            locked_flags[idx] = true;
        } else if excluded_codes.contains(&class.class_code) {
            excluded_flags[idx] = true;
        } else if class.in_policy {
            eligible_indices.push(idx);
        }
    }

    if remaining_c > Decimal::ZERO {
        if eligible_indices.is_empty() {
            return Err(DomainError::validation(
                "exclude_class_codes",
                "Não há classes elegíveis para receber o restante do aporte.",
                "Remova alguma classe das exclusões ou aloque todo o aporte via travas.",
            ));
        }

        // Compute ideal = w * (V + C) and shortfall = max(0, ideal - (v + lock)) for every class.
        let shortfalls: Vec<Decimal> = merged
            .iter()
            .enumerate()
            .map(|(idx, class)| {
                let ideal = (class.target_pct / hundred) * investable_after;
                (ideal - (class.value_brl + allocated[idx])).max(Decimal::ZERO)
            })
            .collect();

        // Iteratively allocate remaining_c and enforce min_amount_per_class.
        let mut active = eligible_indices;
        let final_raw_shares: Vec<(usize, Decimal)> = loop {
            let sum_shortfalls: Decimal = active.iter().map(|&idx| shortfalls[idx]).sum();
            let raw_shares: Vec<(usize, Decimal)> = if sum_shortfalls > Decimal::ZERO {
                active
                    .iter()
                    .map(|&idx| (idx, (remaining_c * shortfalls[idx]) / sum_shortfalls))
                    .collect()
            } else {
                let sum_targets: Decimal = active.iter().map(|&idx| merged[idx].target_pct).sum();
                if sum_targets > Decimal::ZERO {
                    active
                        .iter()
                        .map(|&idx| (idx, (remaining_c * merged[idx].target_pct) / sum_targets))
                        .collect()
                } else {
                    let count = Decimal::from(active.len() as u64);
                    active
                        .iter()
                        .map(|&idx| (idx, remaining_c / count))
                        .collect()
                }
            };

            let Some(min_amt) = min_amount.filter(|&m| m > Decimal::ZERO) else {
                break raw_shares;
            };

            let positive_count = raw_shares
                .iter()
                .filter(|&&(_, share)| share > Decimal::ZERO)
                .count();
            if positive_count <= 1 {
                break raw_shares;
            }

            // Drop the single smallest positive share below min_amt and re-run.
            let smallest_below = raw_shares
                .iter()
                .filter(|&&(_, share)| share > Decimal::ZERO && share < min_amt)
                .min_by(|&&(idx_a, share_a), &&(idx_b, share_b)| {
                    share_a
                        .cmp(&share_b)
                        .then_with(|| shortfalls[idx_a].cmp(&shortfalls[idx_b]))
                        .then_with(|| merged[idx_a].target_pct.cmp(&merged[idx_b].target_pct))
                        .then_with(|| {
                            merged[idx_b]
                                .allocation_class_id
                                .cmp(&merged[idx_a].allocation_class_id)
                        })
                })
                .map(|&(idx, _)| idx);

            match smallest_below {
                Some(drop_idx) => {
                    active.retain(|&idx| idx != drop_idx);
                }
                None => break raw_shares,
            }
        };

        for (idx, centavo_share) in distribute_centavos(remaining_c, &final_raw_shares) {
            allocated[idx] += centavo_share;
        }
    }

    let mut class_results = Vec::with_capacity(merged.len());
    let mut total_abs_before = Decimal::ZERO;
    let mut total_abs_after = Decimal::ZERO;

    for (idx, class) in merged.iter().enumerate() {
        let alloc = round_output_2(allocated[idx]);
        let value_after = class.value_brl + alloc;

        let (pct_before, dev_before) = if investable_before > Decimal::ZERO {
            let raw_before = (class.value_brl * hundred) / investable_before;
            (
                round_output_2(raw_before),
                round_output_2(raw_before - class.target_pct),
            )
        } else {
            (Decimal::ZERO, Decimal::ZERO)
        };

        let raw_after = (value_after * hundred) / investable_after;
        let pct_after = round_output_2(raw_after);
        let dev_after = round_output_2(raw_after - class.target_pct);

        total_abs_before += dev_before.abs();
        total_abs_after += dev_after.abs();

        class_results.push(ContributionClassResult {
            allocation_class_id: class.allocation_class_id,
            class_code: class.class_code.clone(),
            class_name: class.class_name.clone(),
            current_value_brl: round_output_2(class.value_brl),
            allocated_amount_brl: alloc,
            pct_before,
            pct_after,
            target_pct: class.target_pct,
            deviation_before_pct: dev_before,
            deviation_after_pct: dev_after,
            locked: locked_flags[idx],
            excluded: excluded_flags[idx],
        });
    }

    Ok(ContributionSimResult {
        amount_brl: total_c,
        investable_before_brl: round_output_2(investable_before),
        investable_after_brl: round_output_2(investable_after),
        total_abs_deviation_before_pct: round_output_2(total_abs_before),
        total_abs_deviation_after_pct: round_output_2(total_abs_after),
        classes: class_results,
    })
}

/// Simulates a portfolio rebalance (sell + buy) respecting per-class sellable liquidity.
///
/// - `RebalanceMode::ToTarget`: moves each class toward its exact `target_pct`.
/// - `RebalanceMode::ToBand`: moves out-of-band classes to their nearest band edge, closing
///   sells and buys using above-target or below-target classes as needed.
/// - Caps sells at `sellable_value_brl`; marks `non_adjustable_by_sale = true` when an
///   overweight class has zero sellable value.
/// - Scales buys so `total_buy_brl == total_sell_brl` to the exact centavo.
/// - Computes `months_of_contribution_equivalent` when `avg_monthly_contribution_brl > 0`
///   and there is excess or breach to absorb without selling.
pub fn simulate_rebalance(
    targets: &[PolicyTargetInput],
    holdings: &[ClassHoldingValue],
    band_type: BandType,
    mode: RebalanceMode,
    avg_monthly_contribution_brl: Option<Decimal>,
) -> Result<RebalanceSimResult, DomainError> {
    validate_policy_targets(targets)?;

    if let Some(avg) = avg_monthly_contribution_brl
        && avg < Decimal::ZERO
    {
        return Err(DomainError::validation(
            "avg_monthly_contribution_brl",
            "O aporte mensal médio não pode ser negativo.",
            "Informe um valor maior ou igual a zero ou omita o campo.",
        ));
    }

    let merged = merge_targets_and_holdings(targets, holdings);
    let initial_alloc = compute_allocation(targets, holdings, band_type);
    let investable_total: Decimal = merged.iter().map(|c| c.value_brl).sum();
    let hundred = Decimal::from(100);

    if investable_total <= Decimal::ZERO {
        let classes = merged
            .iter()
            .zip(initial_alloc.classes.iter())
            .map(|(class, row)| RebalanceClassResult {
                allocation_class_id: class.allocation_class_id,
                class_code: class.class_code.clone(),
                class_name: class.class_name.clone(),
                current_value_brl: Decimal::ZERO,
                sellable_value_brl: Decimal::ZERO,
                sell_amount_brl: Decimal::ZERO,
                buy_amount_brl: Decimal::ZERO,
                non_adjustable_by_sale: false,
                pct_before: Decimal::ZERO,
                pct_after: Decimal::ZERO,
                target_pct: class.target_pct,
                deviation_before_pct: Decimal::ZERO,
                deviation_after_pct: Decimal::ZERO,
                status_before: row.status,
                estimated_tax_brl: round_output_2(Decimal::ZERO),
            })
            .collect();

        return Ok(RebalanceSimResult {
            mode,
            investable_total_brl: Decimal::ZERO,
            total_sell_brl: Decimal::ZERO,
            total_buy_brl: Decimal::ZERO,
            months_of_contribution_equivalent: None,
            total_abs_deviation_before_pct: Decimal::ZERO,
            total_abs_deviation_after_pct: Decimal::ZERO,
            estimated_tax_brl: round_output_2(Decimal::ZERO),
            classes,
        });
    }

    let n = merged.len();
    let mut raw_sells = vec![Decimal::ZERO; n];
    let mut desired_buys = vec![Decimal::ZERO; n];
    let mut non_adjustable = vec![false; n];

    for idx in 0..n {
        if initial_alloc.classes[idx].status == AllocationStatus::Overweight
            && merged[idx].sellable_value_brl <= Decimal::ZERO
        {
            non_adjustable[idx] = true;
        }
    }

    match mode {
        RebalanceMode::ToTarget => {
            for idx in 0..n {
                let target_val = (investable_total * merged[idx].target_pct) / hundred;
                let diff = merged[idx].value_brl - target_val;
                if diff > Decimal::ZERO {
                    raw_sells[idx] = diff.min(merged[idx].sellable_value_brl);
                } else if diff < Decimal::ZERO {
                    desired_buys[idx] = -diff;
                }
            }
        }
        RebalanceMode::ToBand => {
            // 1. Overweight classes sell down to upper band; underweight classes buy up to lower band.
            for idx in 0..n {
                let row = &initial_alloc.classes[idx];
                match row.status {
                    AllocationStatus::Overweight => {
                        let upper_val = (investable_total * row.upper_bound_pct) / hundred;
                        let need_sell = (merged[idx].value_brl - upper_val).max(Decimal::ZERO);
                        raw_sells[idx] = need_sell.min(merged[idx].sellable_value_brl);
                    }
                    AllocationStatus::Underweight => {
                        let lower_val = (investable_total * row.lower_bound_pct) / hundred;
                        desired_buys[idx] = (lower_val - merged[idx].value_brl).max(Decimal::ZERO);
                    }
                    AllocationStatus::WithinBand => {}
                }
            }

            let sum_overweight_sells: Decimal = raw_sells.iter().copied().sum();
            let sum_underweight_buys: Decimal = desired_buys.iter().copied().sum();

            // 2. If underweight buys exceed overweight sells, fund the gap from WithinBand classes
            //    above their target (capped at excess over target and sellable value).
            if sum_underweight_buys > sum_overweight_sells {
                let gap = sum_underweight_buys - sum_overweight_sells;
                let mut extra_caps: Vec<(usize, Decimal)> = Vec::new();
                for idx in 0..n {
                    if initial_alloc.classes[idx].status == AllocationStatus::WithinBand {
                        let target_val = (investable_total * merged[idx].target_pct) / hundred;
                        let excess = (merged[idx].value_brl - target_val).max(Decimal::ZERO);
                        let cap = excess.min(merged[idx].sellable_value_brl);
                        if cap > Decimal::ZERO {
                            extra_caps.push((idx, cap));
                        }
                    }
                }
                let total_extra_cap: Decimal = extra_caps.iter().map(|(_, cap)| *cap).sum();
                if total_extra_cap > Decimal::ZERO {
                    let take = gap.min(total_extra_cap);
                    for (idx, cap) in extra_caps {
                        raw_sells[idx] += (take * cap) / total_extra_cap;
                    }
                }
            }

            // 3. If overweight sells exceed underweight buys, direct remaining proceeds to
            //    classes still below their exact target.
            let total_planned_sells: Decimal = raw_sells.iter().copied().sum();
            if total_planned_sells > sum_underweight_buys {
                let surplus = total_planned_sells - sum_underweight_buys;
                let mut extra_needs: Vec<(usize, Decimal)> = Vec::new();
                for idx in 0..n {
                    if raw_sells[idx] == Decimal::ZERO {
                        let target_val = (investable_total * merged[idx].target_pct) / hundred;
                        let need = (target_val - (merged[idx].value_brl + desired_buys[idx]))
                            .max(Decimal::ZERO);
                        if need > Decimal::ZERO {
                            extra_needs.push((idx, need));
                        }
                    }
                }
                let total_extra_need: Decimal = extra_needs.iter().map(|(_, need)| *need).sum();
                if total_extra_need > Decimal::ZERO {
                    for (idx, need) in extra_needs {
                        desired_buys[idx] += (surplus * need) / total_extra_need;
                    }
                } else {
                    // Fallback: allocate surplus across non-selling policy classes by target weight.
                    let non_sell_targets: Decimal = (0..n)
                        .filter(|&idx| raw_sells[idx] == Decimal::ZERO && merged[idx].in_policy)
                        .map(|idx| merged[idx].target_pct)
                        .sum();
                    if non_sell_targets > Decimal::ZERO {
                        for idx in 0..n {
                            if raw_sells[idx] == Decimal::ZERO && merged[idx].in_policy {
                                desired_buys[idx] +=
                                    (surplus * merged[idx].target_pct) / non_sell_targets;
                            }
                        }
                    }
                }
            }
        }
    }

    // Round sells to exact centavos, respecting sellable liquidity.
    let sells: Vec<Decimal> = (0..n)
        .map(|idx| {
            let max_sell = round_output_2(merged[idx].sellable_value_brl);
            round_output_2(raw_sells[idx]).min(max_sell)
        })
        .collect();
    let total_sell_brl: Decimal = round_output_2(sells.iter().copied().sum());

    // Scale buys to match total_sell_brl to the exact centavo.
    let mut buys = vec![Decimal::ZERO; n];
    if total_sell_brl > Decimal::ZERO {
        let sum_desired_buys: Decimal = desired_buys.iter().copied().sum();
        let raw_buys: Vec<(usize, Decimal)> = if sum_desired_buys > Decimal::ZERO {
            desired_buys
                .iter()
                .enumerate()
                .filter(|&(_, &b)| b > Decimal::ZERO)
                .map(|(idx, &b)| (idx, (total_sell_brl * b) / sum_desired_buys))
                .collect()
        } else {
            // Fallback: distribute proceeds across non-selling classes by target weight.
            let non_sell_targets: Decimal = (0..n)
                .filter(|&idx| sells[idx] == Decimal::ZERO && merged[idx].in_policy)
                .map(|idx| merged[idx].target_pct)
                .sum();
            if non_sell_targets > Decimal::ZERO {
                (0..n)
                    .filter(|&idx| sells[idx] == Decimal::ZERO && merged[idx].in_policy)
                    .map(|idx| {
                        (
                            idx,
                            (total_sell_brl * merged[idx].target_pct) / non_sell_targets,
                        )
                    })
                    .collect()
            } else {
                Vec::new()
            }
        };

        for (idx, buy_amt) in distribute_centavos(total_sell_brl, &raw_buys) {
            buys[idx] = buy_amt;
        }
    }

    let total_buy_brl = round_output_2(buys.iter().copied().sum());

    // Compute months of contribution equivalent to reach the same destination without selling.
    let months_of_contribution_equivalent = compute_months_of_contribution_equivalent(
        &merged,
        &initial_alloc.classes,
        investable_total,
        mode,
        avg_monthly_contribution_brl,
    );

    let mut class_results = Vec::with_capacity(n);
    let mut total_abs_before = Decimal::ZERO;
    let mut total_abs_after = Decimal::ZERO;

    for idx in 0..n {
        let class = &merged[idx];
        let row = &initial_alloc.classes[idx];
        let value_after = class.value_brl - sells[idx] + buys[idx];
        let raw_after = (value_after * hundred) / investable_total;
        let pct_after = round_output_2(raw_after);
        let dev_after = round_output_2(raw_after - class.target_pct);

        total_abs_before += row.deviation_pct.abs();
        total_abs_after += dev_after.abs();

        class_results.push(RebalanceClassResult {
            allocation_class_id: class.allocation_class_id,
            class_code: class.class_code.clone(),
            class_name: class.class_name.clone(),
            current_value_brl: round_output_2(class.value_brl),
            sellable_value_brl: round_output_2(class.sellable_value_brl),
            sell_amount_brl: sells[idx],
            buy_amount_brl: buys[idx],
            non_adjustable_by_sale: non_adjustable[idx],
            pct_before: row.actual_pct,
            pct_after,
            target_pct: class.target_pct,
            deviation_before_pct: row.deviation_pct,
            deviation_after_pct: dev_after,
            status_before: row.status,
            estimated_tax_brl: round_output_2(Decimal::ZERO),
        });
    }

    Ok(RebalanceSimResult {
        mode,
        investable_total_brl: round_output_2(investable_total),
        total_sell_brl,
        total_buy_brl,
        months_of_contribution_equivalent,
        total_abs_deviation_before_pct: round_output_2(total_abs_before),
        total_abs_deviation_after_pct: round_output_2(total_abs_after),
        estimated_tax_brl: round_output_2(Decimal::ZERO),
        classes: class_results,
    })
}

/// Takes the estimated tax of the simulated sales out of the purchases
/// (`docs/dominio/alocacao.md`, "Simulação de rebalanceamento"): what is bought is what is
/// sold less the tax, the purchases shrink in proportion, and the allocation after the trade
/// is recomputed over what is left.
///
/// `tax_by_class` is the estimated tax of the sales of each allocation class. The class
/// amounts are rounded so that they add up to the total to the cent. No tax, or no sale,
/// changes nothing.
pub fn apply_rebalance_tax(sim: &mut RebalanceSimResult, tax_by_class: &BTreeMap<i64, Decimal>) {
    let raw_taxes: Vec<(usize, Decimal)> = sim
        .classes
        .iter()
        .enumerate()
        .filter_map(|(idx, class)| {
            let tax = tax_by_class.get(&class.allocation_class_id).copied()?;
            (tax > Decimal::ZERO).then_some((idx, tax))
        })
        .collect();
    let total_tax = round_output_2(raw_taxes.iter().map(|(_, tax)| *tax).sum());
    if total_tax <= Decimal::ZERO || sim.total_sell_brl <= Decimal::ZERO {
        return;
    }
    for (idx, tax) in distribute_centavos(total_tax, &raw_taxes) {
        sim.classes[idx].estimated_tax_brl = tax;
    }
    sim.estimated_tax_brl = total_tax;
    if sim.total_buy_brl <= Decimal::ZERO {
        return;
    }

    let net = round_output_2((sim.total_sell_brl - total_tax).max(Decimal::ZERO));
    let raw_buys: Vec<(usize, Decimal)> = sim
        .classes
        .iter()
        .enumerate()
        .filter(|(_, c)| c.buy_amount_brl > Decimal::ZERO)
        .map(|(idx, c)| (idx, (net * c.buy_amount_brl) / sim.total_buy_brl))
        .collect();
    for class in &mut sim.classes {
        class.buy_amount_brl = round_output_2(Decimal::ZERO);
    }
    for (idx, amount) in distribute_centavos(net, &raw_buys) {
        sim.classes[idx].buy_amount_brl = round_output_2(amount);
    }
    sim.total_buy_brl = round_output_2(sim.classes.iter().map(|c| c.buy_amount_brl).sum());

    let value_after =
        |c: &RebalanceClassResult| c.current_value_brl - c.sell_amount_brl + c.buy_amount_brl;
    let total_after: Decimal = sim.classes.iter().map(value_after).sum();
    if total_after <= Decimal::ZERO {
        return;
    }
    let hundred = Decimal::from(100);
    let mut total_abs_after = Decimal::ZERO;
    for class in &mut sim.classes {
        let raw_after = (value_after(class) * hundred) / total_after;
        class.pct_after = round_output_2(raw_after);
        class.deviation_after_pct = round_output_2(raw_after - class.target_pct);
        total_abs_after += class.deviation_after_pct.abs();
    }
    sim.total_abs_deviation_after_pct = round_output_2(total_abs_after);
}

/// Splits the simulated sale of a class among its sellable positions, in proportion to the
/// value of each one (`fase-7-impostos.md`, section 2.12). One amount per position, in the
/// same order, adding up to the sale to the cent and never above the value of the position.
pub fn split_class_sale(sell_amount_brl: Decimal, sellable_values_brl: &[Decimal]) -> Vec<Decimal> {
    let zero = round_output_2(Decimal::ZERO);
    let total: Decimal = sellable_values_brl
        .iter()
        .map(|value| (*value).max(Decimal::ZERO))
        .sum();
    if sell_amount_brl <= Decimal::ZERO || total <= Decimal::ZERO {
        return vec![zero; sellable_values_brl.len()];
    }
    let sell = sell_amount_brl.min(total);
    let raw: Vec<(usize, Decimal)> = sellable_values_brl
        .iter()
        .enumerate()
        .filter(|(_, value)| **value > Decimal::ZERO)
        .map(|(idx, value)| (idx, (sell * *value) / total))
        .collect();
    let mut amounts = vec![zero; sellable_values_brl.len()];
    for (idx, amount) in distribute_centavos(sell, &raw) {
        amounts[idx] = round_output_2(amount.min(sellable_values_brl[idx]));
    }
    amounts
}

/// Computes how many months of `avg_monthly_contribution_brl` would absorb the current
/// allocation excess / band breach without selling any position.
///
/// - For `ToTarget`: exact minimum contribution `C* = max_i(v_i / w_i) - V` over classes
///   above target. If an above-target class has `target_pct == 0`, dilution cannot reach 0%,
///   so `None` is returned.
/// - For `ToBand`: exact minimum contribution to satisfy all overweight upper bounds
///   (`v_i / u_i - V`) and all underweight lower bounds (`sum(l_j*V - v_j) / (1 - sum(l_j))`).
fn compute_months_of_contribution_equivalent(
    merged: &[MergedClass],
    rows: &[ClassAllocationRow],
    investable_total: Decimal,
    mode: RebalanceMode,
    avg_monthly_contribution_brl: Option<Decimal>,
) -> Option<Decimal> {
    let avg = avg_monthly_contribution_brl.filter(|&a| a > Decimal::ZERO)?;
    let hundred = Decimal::from(100);
    let mut required_contribution = Decimal::ZERO;

    match mode {
        RebalanceMode::ToTarget => {
            for class in merged {
                let target_val = (investable_total * class.target_pct) / hundred;
                if class.value_brl > target_val {
                    if class.target_pct <= Decimal::ZERO {
                        return None;
                    }
                    let weight = class.target_pct / hundred;
                    let needed = (class.value_brl / weight) - investable_total;
                    if needed > required_contribution {
                        required_contribution = needed;
                    }
                }
            }
        }
        RebalanceMode::ToBand => {
            let mut sum_under_lower_weights = Decimal::ZERO;
            let mut sum_under_deficits = Decimal::ZERO;

            for (class, row) in merged.iter().zip(rows.iter()) {
                match row.status {
                    AllocationStatus::Overweight => {
                        if row.upper_bound_pct <= Decimal::ZERO {
                            return None;
                        }
                        let upper_w = row.upper_bound_pct / hundred;
                        let needed = (class.value_brl / upper_w) - investable_total;
                        if needed > required_contribution {
                            required_contribution = needed;
                        }
                    }
                    AllocationStatus::Underweight => {
                        let lower_w = row.lower_bound_pct / hundred;
                        let deficit =
                            (lower_w * investable_total - class.value_brl).max(Decimal::ZERO);
                        sum_under_lower_weights += lower_w;
                        sum_under_deficits += deficit;
                    }
                    AllocationStatus::WithinBand => {}
                }
            }

            if sum_under_deficits > Decimal::ZERO {
                let denom = Decimal::ONE - sum_under_lower_weights;
                if denom <= Decimal::ZERO {
                    return None;
                }
                let needed = sum_under_deficits / denom;
                if needed > required_contribution {
                    required_contribution = needed;
                }
            }
        }
    }

    if required_contribution <= Decimal::ZERO {
        return None;
    }

    Some(round_output_2(required_contribution / avg))
}
