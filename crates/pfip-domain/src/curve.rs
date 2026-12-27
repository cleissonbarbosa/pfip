use std::collections::BTreeMap;

use jiff::civil::Date;
use rust_decimal::{Decimal, MathematicalOps};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::calendar::BusinessCalendar;
use crate::market::IndexValue;
use crate::position::Lot;

const BUSINESS_DAYS_PER_YEAR: i64 = 252;

/// Fixed-income bond indexation contract parsed from `asset.terms` or `lot.terms`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BondIndexation {
    /// Fixed annual rate (e.g. `0.12` = 12% a.a.).
    FixedRate {
        #[serde(with = "rust_decimal::serde::str")]
        #[schemars(with = "String")]
        annual_rate: Decimal,
    },
    /// Percentage of daily CDI (e.g. `1.10` = 110% CDI).
    CdiPercent {
        #[serde(with = "rust_decimal::serde::str")]
        #[schemars(with = "String")]
        pct_of_cdi: Decimal,
    },
    /// Daily CDI compounded with an annual fixed spread (e.g. `0.02` = CDI + 2% a.a.).
    CdiPlus {
        #[serde(with = "rust_decimal::serde::str")]
        #[schemars(with = "String")]
        spread_annual: Decimal,
    },
    /// Period IPCA compounded with an annual fixed spread (e.g. `0.06` = IPCA + 6% a.a.).
    IpcaPlus {
        #[serde(with = "rust_decimal::serde::str")]
        #[schemars(with = "String")]
        spread_annual: Decimal,
    },
}

fn parse_decimal_field(obj: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<Decimal> {
    for key in keys {
        if let Some(Value::String(raw)) = obj.get(*key) {
            return Decimal::from_str_exact(raw.trim()).ok();
        }
    }
    None
}

/// Parses fixed-income bond indexation terms from a JSON object such as:
/// - `{"indexer": "PRE", "rate": "0.12"}`
/// - `{"indexer": "CDI", "rate": "1.10"}`
/// - `{"indexer": "CDI_PLUS", "rate": "0.02"}`
/// - `{"indexer": "IPCA_PLUS", "rate": "0.06"}`
pub fn parse_bond_terms(terms: &Value) -> Option<BondIndexation> {
    let obj = terms.as_object()?;
    let indexer = obj.get("indexer")?.as_str()?.trim().to_ascii_uppercase();

    match indexer.as_str() {
        "PRE" | "PREFIXADO" | "FIXED" | "FIXED_RATE" => {
            let annual_rate = parse_decimal_field(obj, &["rate", "annual_rate"])?;
            if Decimal::ONE.checked_add(annual_rate)? <= Decimal::ZERO {
                return None;
            }
            Some(BondIndexation::FixedRate { annual_rate })
        }
        "CDI" | "CDI_PERCENT" => {
            let pct_of_cdi = parse_decimal_field(obj, &["rate", "pct_of_cdi"])?;
            if pct_of_cdi < Decimal::ZERO {
                return None;
            }
            Some(BondIndexation::CdiPercent { pct_of_cdi })
        }
        "CDI_PLUS" | "CDI+" => {
            let spread_annual = parse_decimal_field(obj, &["rate", "spread", "spread_annual"])?;
            if Decimal::ONE.checked_add(spread_annual)? <= Decimal::ZERO {
                return None;
            }
            Some(BondIndexation::CdiPlus { spread_annual })
        }
        "IPCA_PLUS" | "IPCA+" | "IPCA" => {
            let spread_annual = parse_decimal_field(obj, &["rate", "spread", "spread_annual"])?;
            if Decimal::ONE.checked_add(spread_annual)? <= Decimal::ZERO {
                return None;
            }
            Some(BondIndexation::IpcaPlus { spread_annual })
        }
        _ => None,
    }
}

/// Computes `(1 + annual_rate)^(business_days / 252)` using exact `Decimal` math
/// (`rust_decimal::MathematicalOps::checked_powd`).
fn compound_annual_rate(annual_rate: Decimal, business_days: i64) -> Option<Decimal> {
    if business_days == 0 || annual_rate.is_zero() {
        return Some(Decimal::ONE);
    }
    let base = Decimal::ONE.checked_add(annual_rate)?;
    if base <= Decimal::ZERO {
        return None;
    }
    if business_days == BUSINESS_DAYS_PER_YEAR {
        return Some(base);
    }
    let exponent =
        Decimal::from(business_days).checked_div(Decimal::from(BUSINESS_DAYS_PER_YEAR))?;
    base.checked_powd(exponent)
}

/// Evaluates a single fixed-income [`Lot`] on its accrual curve as of `as_of` in `lot.currency`,
/// returning `(gross_value, data_date)` or `None` if `as_of < lot.date` or required index
/// observations are missing/gapped.
pub fn evaluate_lot_on_curve(
    lot: &Lot,
    indexation: &BondIndexation,
    as_of: Date,
    cdi_series: &[IndexValue],
    ipca_series: &[IndexValue],
    calendar: &BusinessCalendar,
) -> Option<(Decimal, Date)> {
    if as_of < lot.date {
        return None;
    }

    let principal = lot.remaining_quantity.value().checked_mul(lot.unit_cost)?;
    if lot.remaining_quantity.is_zero() {
        return Some((Decimal::ZERO, as_of));
    }

    let du = calendar.business_days_between(lot.date, as_of);
    if du == 0 {
        return Some((principal, as_of));
    }

    match indexation {
        BondIndexation::FixedRate { annual_rate } => {
            let factor = compound_annual_rate(*annual_rate, du)?;
            let value = principal.checked_mul(factor)?;
            Some((value, as_of))
        }
        BondIndexation::CdiPercent { pct_of_cdi } => {
            if *pct_of_cdi < Decimal::ZERO {
                return None;
            }
            let (required_days, cdi_map, last_cdi_date) =
                contiguous_cdi_window(lot.date, as_of, cdi_series, calendar)?;
            let mut factor = Decimal::ONE;
            for day in required_days {
                let daily_cdi = *cdi_map.get(&day)?;
                let scaled = daily_cdi.checked_mul(*pct_of_cdi)?;
                let step = Decimal::ONE.checked_add(scaled)?;
                factor = factor.checked_mul(step)?;
            }
            let value = principal.checked_mul(factor)?;
            Some((value, last_cdi_date))
        }
        BondIndexation::CdiPlus { spread_annual } => {
            let (required_days, cdi_map, last_cdi_date) =
                contiguous_cdi_window(lot.date, as_of, cdi_series, calendar)?;
            let mut cdi_factor = Decimal::ONE;
            for day in &required_days {
                let daily_cdi = *cdi_map.get(day)?;
                let step = Decimal::ONE.checked_add(daily_cdi)?;
                cdi_factor = cdi_factor.checked_mul(step)?;
            }
            let effective_du = i64::try_from(required_days.len()).ok()?;
            let spread_factor = compound_annual_rate(*spread_annual, effective_du)?;
            let value = principal
                .checked_mul(cdi_factor)?
                .checked_mul(spread_factor)?;
            Some((value, last_cdi_date))
        }
        BondIndexation::IpcaPlus { spread_annual } => {
            let mut ipca_map: BTreeMap<Date, Decimal> = BTreeMap::new();
            for item in ipca_series {
                if item.index_code.eq_ignore_ascii_case("IPCA")
                    && item.date > lot.date
                    && item.date <= as_of
                {
                    ipca_map.insert(item.date, item.value);
                }
            }
            let (&last_ipca_date, _) = ipca_map.iter().next_back()?;
            let mut ipca_factor = Decimal::ONE;
            for &monthly_ipca in ipca_map.values() {
                let step = Decimal::ONE.checked_add(monthly_ipca)?;
                ipca_factor = ipca_factor.checked_mul(step)?;
            }
            let spread_factor = compound_annual_rate(*spread_annual, du)?;
            let value = principal
                .checked_mul(ipca_factor)?
                .checked_mul(spread_factor)?;
            Some((value, last_ipca_date))
        }
    }
}

/// Validates a contiguous CDI series for `(start, last_available <= as_of]`.
/// Returns `None` if no CDI observations exist in `(start, as_of]` or if any business day
/// inside `(start, last_available]` is missing (internal gap).
fn contiguous_cdi_window(
    start: Date,
    as_of: Date,
    cdi_series: &[IndexValue],
    calendar: &BusinessCalendar,
) -> Option<(Vec<Date>, BTreeMap<Date, Decimal>, Date)> {
    let mut cdi_map: BTreeMap<Date, Decimal> = BTreeMap::new();
    for item in cdi_series {
        if item.index_code.eq_ignore_ascii_case("CDI") && item.date > start && item.date <= as_of {
            cdi_map.insert(item.date, item.value);
        }
    }

    let (&last_cdi_date, _) = cdi_map.iter().next_back()?;
    let required_days = calendar.business_days_in_range(start, last_cdi_date);
    if required_days.is_empty() {
        return None;
    }

    for day in &required_days {
        if !cdi_map.contains_key(day) {
            return None;
        }
    }

    Some((required_days, cdi_map, last_cdi_date))
}
