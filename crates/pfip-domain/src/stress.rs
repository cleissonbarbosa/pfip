//! Stress scenarios: shocks to risk factors applied to valued positions
//! (`docs/dominio/risco.md`, "Cenários de estresse").
//!
//! - A factor shock multiplies the value by `1 + shock`.
//! - A dollar shock multiplies positions exposed to USD by `1 + usd_brl`, on top of the factor.
//! - The interest rate shock is a first-order approximation for market-priced titles:
//!   `value × (1 − D × Δ)`, with `D` = business days to maturity ÷ 252 (zero-coupon duration,
//!   no convexity). Curve-valued titles do not move; their value is reported apart.
//! - No value goes below zero.

use std::collections::BTreeMap;

use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::allocation::{
    AllocationComputation, BandType, ClassHoldingValue, PolicyTargetInput, compute_allocation,
};
use crate::asset::ValuationMethod;
use crate::error::DomainError;
use crate::risk::{CURRENCY_CRYPTO, Indexer, RiskPosition, StressFactor, pct_of};

/// Business days in a year for the duration approximation.
pub const BUSINESS_DAYS_PER_YEAR: i64 = 252;
/// Largest contributors listed in a result.
pub const TOP_CONTRIBUTORS: usize = 5;

/// Shocks of one stress scenario. Factor shocks are percent changes (≥ −100);
/// `interest_rate_pp` is in percentage points.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Shocks {
    #[serde(
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub equity_br: Option<Decimal>,
    #[serde(
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub real_estate_funds: Option<Decimal>,
    #[serde(
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub equity_foreign: Option<Decimal>,
    #[serde(
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub usd_brl: Option<Decimal>,
    #[serde(
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub crypto: Option<Decimal>,
    #[serde(
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub property: Option<Decimal>,
    #[serde(
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub interest_rate_pp: Option<Decimal>,
}

const PCT_KEYS: [&str; 6] = [
    "equity_br",
    "real_estate_funds",
    "equity_foreign",
    "usd_brl",
    "crypto",
    "property",
];

fn shock_error(field: &str, message: impl Into<String>) -> DomainError {
    DomainError::validation(
        format!("shocks.{field}"),
        message,
        "Use texto com ponto decimal: \"-30\" para uma queda de 30%, \"2\" para 2 pontos de alta nos juros.",
    )
}

impl Shocks {
    /// Parses and validates a `shocks` object. `{}` is a scenario without percentages.
    pub fn parse(value: &Value) -> Result<Self, DomainError> {
        let empty = Map::new();
        let map = match value {
            Value::Null => &empty,
            Value::Object(map) => map,
            _ => {
                return Err(DomainError::validation(
                    "shocks",
                    "Os choques precisam ser um objeto.",
                    "Use, por exemplo, {\"equity_br\": \"-30\"}.",
                ));
            }
        };
        let mut out = Self::default();
        for (key, raw) in map {
            let number = raw
                .as_str()
                .and_then(|s| Decimal::from_str_exact(s.trim()).ok())
                .ok_or_else(|| {
                    shock_error(
                        key,
                        format!("O choque '{key}' precisa ser um número decimal em texto."),
                    )
                })?;
            if key == "interest_rate_pp" {
                if number.abs() > Decimal::ONE_HUNDRED {
                    return Err(shock_error(
                        key,
                        "O choque de juros vai de -100 a 100 pontos percentuais.",
                    ));
                }
                out.interest_rate_pp = Some(number);
                continue;
            }
            if !PCT_KEYS.contains(&key.as_str()) {
                return Err(DomainError::validation(
                    format!("shocks.{key}"),
                    format!("Choque desconhecido: '{key}'."),
                    "Os choques aceitos são equity_br, real_estate_funds, equity_foreign, usd_brl, crypto, property e interest_rate_pp.",
                ));
            }
            if number < -Decimal::ONE_HUNDRED || number > Decimal::from(1000) {
                return Err(shock_error(
                    key,
                    format!("O choque '{key}' vai de -100 a 1000 por cento."),
                ));
            }
            let slot = match key.as_str() {
                "equity_br" => &mut out.equity_br,
                "real_estate_funds" => &mut out.real_estate_funds,
                "equity_foreign" => &mut out.equity_foreign,
                "usd_brl" => &mut out.usd_brl,
                "crypto" => &mut out.crypto,
                _ => &mut out.property,
            };
            *slot = Some(number);
        }
        Ok(out)
    }

    /// No shock given (an example scenario still waiting for its percentages).
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| json!({}))
    }

    fn factor(&self, factor: StressFactor) -> Option<Decimal> {
        match factor {
            StressFactor::EquityBr => self.equity_br,
            StressFactor::RealEstateFunds => self.real_estate_funds,
            StressFactor::EquityForeign => self.equity_foreign,
            StressFactor::Crypto => self.crypto,
            StressFactor::Property => self.property,
            StressFactor::InterestRate => self.interest_rate_pp,
        }
    }

    fn rate_shock(&self) -> Option<Decimal> {
        self.interest_rate_pp.filter(|pp| !pp.is_zero())
    }
}

/// Input of [`run_stress`].
pub struct StressInput<'a> {
    pub positions: &'a [RiskPosition],
    /// Business days from the reference date to maturity, by `(account_id, asset_id)`, for
    /// market-priced rate-sensitive titles.
    pub business_days_to_maturity: &'a BTreeMap<(i64, i64), i64>,
    pub shocks: &'a Shocks,
    pub targets: &'a [PolicyTargetInput],
    pub band_type: BandType,
}

/// Before, after and loss of a set of positions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StressTotals {
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub before: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub after: Decimal,
    /// `before − after`; negative is a gain.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub loss: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub loss_pct: Decimal,
}

impl StressTotals {
    fn add(&mut self, before: Decimal, after: Decimal) {
        self.before += before;
        self.after += after;
        self.loss = self.before - self.after;
        self.loss_pct = pct_of(self.loss, self.before);
    }
}

/// Loss of one allocation class.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClassLoss {
    pub class_code: String,
    pub class_name: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub before: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub after: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub loss: Decimal,
}

/// Loss of one asset, summed across accounts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Contributor {
    pub asset_id: i64,
    pub asset_name: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub before: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub after: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub loss: Decimal,
}

/// A position a shock could not reach.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NotShocked {
    pub account_id: i64,
    pub asset_id: i64,
    pub asset_name: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub value_brl: Decimal,
    /// `currency` (exposure other than BRL, USD or crypto) or `maturity_date`
    /// (rate-sensitive title without maturity).
    pub reason: String,
}

/// Result of [`run_stress`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StressResult {
    /// The scenario has no shock (an example without percentages).
    pub empty: bool,
    pub total: StressTotals,
    pub investable: StressTotals,
    pub loss_by_class: Vec<ClassLoss>,
    pub top_contributors: Vec<Contributor>,
    pub allocation_after: AllocationComputation,
    /// Curve-valued titles sensitive to rates, left unchanged.
    pub curve_rate_sensitive: Decimal,
    pub not_shocked: Vec<NotShocked>,
    pub approximations: Vec<String>,
}

fn is_rate_sensitive(p: &RiskPosition) -> bool {
    p.attrs.stress_factor == Some(StressFactor::InterestRate)
        || matches!(p.attrs.indexer, Indexer::PreFixed | Indexer::Inflation)
}

/// Applies `shocks` to every valued position (`docs/dominio/risco.md`).
pub fn run_stress(input: &StressInput<'_>) -> StressResult {
    let shocks = input.shocks;
    let rate = shocks.rate_shock();
    let mut total = StressTotals::default();
    let mut investable = StressTotals::default();
    let mut classes: BTreeMap<String, ClassLoss> = BTreeMap::new();
    let mut class_after: BTreeMap<i64, ClassHoldingValue> = BTreeMap::new();
    let mut assets: BTreeMap<i64, Contributor> = BTreeMap::new();
    let mut curve_rate_sensitive = Decimal::ZERO;
    let mut not_shocked = Vec::new();

    for p in input.positions {
        let Some(before) = p.value_brl else { continue };
        let mut multiplier = Decimal::ONE;
        let rate_curve = p.method == ValuationMethod::Curve && is_rate_sensitive(p);
        if rate_curve {
            if rate.is_some() {
                curve_rate_sensitive += before;
            }
        } else if p.attrs.stress_factor == Some(StressFactor::InterestRate) {
            if let Some(pp) = rate {
                match input
                    .business_days_to_maturity
                    .get(&(p.account_id, p.asset_id))
                {
                    Some(days) => {
                        let duration = Decimal::from(*days) / Decimal::from(BUSINESS_DAYS_PER_YEAR);
                        multiplier = (Decimal::ONE - duration * pp / Decimal::ONE_HUNDRED)
                            .max(Decimal::ZERO);
                    }
                    None => not_shocked.push(NotShocked {
                        account_id: p.account_id,
                        asset_id: p.asset_id,
                        asset_name: p.asset_name.clone(),
                        value_brl: before,
                        reason: "maturity_date".to_string(),
                    }),
                }
            }
        } else if let Some(shock) = p.attrs.stress_factor.and_then(|f| shocks.factor(f)) {
            multiplier = (Decimal::ONE + shock / Decimal::ONE_HUNDRED).max(Decimal::ZERO);
        }
        match p.attrs.exposure_currency.as_str() {
            "USD" => {
                if let Some(usd) = shocks.usd_brl {
                    multiplier *= (Decimal::ONE + usd / Decimal::ONE_HUNDRED).max(Decimal::ZERO);
                }
            }
            "BRL" | CURRENCY_CRYPTO => {}
            _ => not_shocked.push(NotShocked {
                account_id: p.account_id,
                asset_id: p.asset_id,
                asset_name: p.asset_name.clone(),
                value_brl: before,
                reason: "currency".to_string(),
            }),
        }
        let after = (before * multiplier).max(Decimal::ZERO);

        total.add(before, after);
        if p.investable {
            investable.add(before, after);
            let holding = class_after
                .entry(p.class_id)
                .or_insert_with(|| ClassHoldingValue {
                    allocation_class_id: p.class_id,
                    class_code: p.class_code.clone(),
                    class_name: p.class_name.clone(),
                    value_brl: Decimal::ZERO,
                    sellable_value_brl: Decimal::ZERO,
                });
            holding.value_brl += after;
            holding.sellable_value_brl += after;
        }
        let class = classes
            .entry(p.class_code.clone())
            .or_insert_with(|| ClassLoss {
                class_code: p.class_code.clone(),
                class_name: p.class_name.clone(),
                before: Decimal::ZERO,
                after: Decimal::ZERO,
                loss: Decimal::ZERO,
            });
        class.before += before;
        class.after += after;
        class.loss = class.before - class.after;
        let asset = assets.entry(p.asset_id).or_insert_with(|| Contributor {
            asset_id: p.asset_id,
            asset_name: p.asset_name.clone(),
            before: Decimal::ZERO,
            after: Decimal::ZERO,
            loss: Decimal::ZERO,
        });
        asset.before += before;
        asset.after += after;
        asset.loss = asset.before - asset.after;
    }

    let mut loss_by_class: Vec<ClassLoss> = classes.into_values().collect();
    loss_by_class.sort_by(|a, b| {
        b.loss
            .cmp(&a.loss)
            .then_with(|| a.class_code.cmp(&b.class_code))
    });
    let mut top_contributors: Vec<Contributor> = assets
        .into_values()
        .filter(|c| c.loss > Decimal::ZERO)
        .collect();
    top_contributors.sort_by(|a, b| {
        b.loss
            .cmp(&a.loss)
            .then_with(|| a.asset_id.cmp(&b.asset_id))
    });
    top_contributors.truncate(TOP_CONTRIBUTORS);

    let holdings: Vec<ClassHoldingValue> = class_after.into_values().collect();
    let allocation_after = compute_allocation(input.targets, &holdings, input.band_type);

    let mut approximations = Vec::new();
    if rate.is_some() {
        approximations.push(
            "O choque de juros é uma aproximação de primeira ordem para títulos a preço de mercado: valor × (1 − prazo × variação), com prazo = dias úteis até o vencimento ÷ 252, como título sem cupom e sem convexidade."
                .to_string(),
        );
    }
    if curve_rate_sensitive > Decimal::ZERO {
        approximations.push(
            "Títulos avaliados na curva não mudam de valor com o choque de juros; o valor deles sensível a juros está em curve_rate_sensitive."
                .to_string(),
        );
    }

    StressResult {
        empty: shocks.is_empty(),
        total,
        investable,
        loss_by_class,
        top_contributors,
        allocation_after,
        curve_rate_sensitive,
        not_shocked,
        approximations,
    }
}
