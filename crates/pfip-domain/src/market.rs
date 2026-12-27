use std::collections::BTreeMap;

use jiff::civil::Date;
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::calendar::BusinessCalendar;
use crate::money::{Currency, round_output_2};

/// Daily closing market price or fund quota stored in `price`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Price {
    pub id: i64,
    pub asset_id: i64,
    #[schemars(with = "String")]
    pub date: Date,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub close: Decimal,
    pub currency: Currency,
    pub source: String,
    pub collected_at: String,
    #[serde(default)]
    pub suspect: bool,
}

/// Daily PTAX buy/sell exchange rate stored in `fx_rate` (units of BRL per 1 unit of `currency`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FxRate {
    pub currency: Currency,
    #[schemars(with = "String")]
    pub date: Date,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub buy: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub sell: Decimal,
    pub source: String,
    pub collected_at: String,
}

/// Single market index observation stored in `index_value`.
/// Percentage series (`CDI`, `SELIC`, `IPCA`, `IGPM`) are stored as decimal fractions
/// (e.g. `0.0004` for `0.04%`); level series (`IBOV`, `US_EQUITY`) are stored as index points.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IndexValue {
    pub index_code: String,
    #[schemars(with = "String")]
    pub date: Date,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub value: Decimal,
    pub source: String,
    pub collected_at: String,
}

/// Accumulation semantics of a market index series.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IndexKind {
    /// Daily percentage return stored as decimal fraction (`CDI`, `SELIC`).
    DailyRate,
    /// Monthly percentage return stored as decimal fraction (`IPCA`, `IGPM`).
    MonthlyRate,
    /// Annualized target rate (`SELIC_META`), not directly compounded without day count.
    AnnualRate,
    /// Index level in points (`IBOV`, `US_EQUITY`).
    Level,
}

impl IndexKind {
    /// Maps a canonical index code (case-insensitive) to its [`IndexKind`].
    pub fn for_code(code: &str) -> Option<Self> {
        match code.trim().to_ascii_uppercase().as_str() {
            "CDI" | "SELIC" => Some(Self::DailyRate),
            "IPCA" | "IGPM" => Some(Self::MonthlyRate),
            "SELIC_META" => Some(Self::AnnualRate),
            "IBOV" | "US_EQUITY" => Some(Self::Level),
            _ => None,
        }
    }
}

/// Exact accumulated factor and return over a market index series.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IndexAccumulation {
    pub index_code: String,
    pub kind: IndexKind,
    #[schemars(with = "String")]
    pub from: Date,
    #[schemars(with = "String")]
    pub to: Date,
    pub observations: usize,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub factor: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub accumulated_return: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub accumulated_pct: Decimal,
}

/// Computes exact index accumulation for `index_code` over the given `series`:
/// - `DailyRate` / `MonthlyRate`: product of `(1 + value_i)` across sorted dates.
/// - `Level`: `last / first` (returns `None` if `first <= 0`).
/// - `AnnualRate`: returns `None` (target rate series is not directly accumulable).
pub fn compute_index_accumulation(
    index_code: &str,
    kind: IndexKind,
    series: &[IndexValue],
) -> Option<IndexAccumulation> {
    if matches!(kind, IndexKind::AnnualRate) {
        return None;
    }

    let mut ordered: BTreeMap<Date, Decimal> = BTreeMap::new();
    for item in series {
        if item.index_code.eq_ignore_ascii_case(index_code) {
            ordered.insert(item.date, item.value);
        }
    }

    let (&from, &first_val) = ordered.iter().next()?;
    let (&to, &last_val) = ordered.iter().next_back()?;
    let observations = ordered.len();

    let factor = match kind {
        IndexKind::DailyRate | IndexKind::MonthlyRate => {
            let mut acc = Decimal::ONE;
            for &val in ordered.values() {
                let step = Decimal::ONE.checked_add(val)?;
                acc = acc.checked_mul(step)?;
            }
            acc
        }
        IndexKind::Level => {
            if first_val <= Decimal::ZERO {
                return None;
            }
            last_val.checked_div(first_val)?
        }
        IndexKind::AnnualRate => return None,
    };

    let accumulated_return = factor.checked_sub(Decimal::ONE)?;
    let accumulated_pct = round_output_2(accumulated_return.checked_mul(Decimal::from(100))?);

    Some(IndexAccumulation {
        index_code: index_code.trim().to_ascii_uppercase(),
        kind,
        from,
        to,
        observations,
        factor,
        accumulated_return,
        accumulated_pct,
    })
}

/// Resolves the PTAX sell exchange rate for `currency` as of `as_of`:
/// - `BRL` always returns `Some((1, as_of))`.
/// - Prefers an exact rate on `as_of`, then the previous business day according to `calendar`,
///   and finally falls back to the latest available positive sell rate with `date <= as_of`.
pub fn resolve_ptax_sell(
    currency: &Currency,
    as_of: Date,
    fx_rates: &[FxRate],
    calendar: &BusinessCalendar,
) -> Option<(Decimal, Date)> {
    if currency.is_brl() {
        return Some((Decimal::ONE, as_of));
    }

    let mut by_date: BTreeMap<Date, Decimal> = BTreeMap::new();
    for rate in fx_rates {
        if &rate.currency == currency && rate.date <= as_of && rate.sell > Decimal::ZERO {
            by_date.insert(rate.date, rate.sell);
        }
    }

    if let Some(&sell) = by_date.get(&as_of) {
        return Some((sell, as_of));
    }

    let prev_bd = calendar.previous_business_day(as_of);
    if let Some(&sell) = by_date.get(&prev_bd) {
        return Some((sell, prev_bd));
    }

    by_date
        .iter()
        .next_back()
        .map(|(&date, &sell)| (sell, date))
}
