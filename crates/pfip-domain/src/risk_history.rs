//! Historical risk measures on the investable TWR series (`docs/dominio/risco.md`,
//! "Medidas históricas").
//!
//! - Volatility: sample standard deviation of the daily returns × √252, in percent.
//! - Maximum drawdown: largest fall of the TWR index from a previous peak.
//! - Worst month and share of negative months: over complete calendar months.
//!
//! Fewer than [`MIN_DAILY_RETURNS`] returns, or fewer than [`MIN_COMPLETE_MONTHS`] complete
//! months, leave the corresponding measures out and say so in `insufficient`.

use jiff::ToSpan;
use jiff::civil::Date;
use rust_decimal::{Decimal, MathematicalOps};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::performance::TwrPoint;
use crate::risk::month_key;

pub const MIN_DAILY_RETURNS: usize = 60;
pub const MIN_COMPLETE_MONTHS: usize = 6;
pub const TRADING_DAYS_PER_YEAR: i64 = 252;

/// Largest fall from a peak.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Drawdown {
    /// Negative percent (or zero when the index never fell).
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub pct: Decimal,
    #[schemars(with = "String")]
    pub peak_date: Date,
    #[schemars(with = "String")]
    pub trough_date: Date,
}

/// Return of one complete month.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MonthReturn {
    /// `YYYY-MM`.
    pub month: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub return_pct: Decimal,
}

/// Result of [`compute_risk_history`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RiskHistory {
    pub daily_returns: usize,
    pub volatility_pct: Option<Decimal>,
    pub max_drawdown: Option<Drawdown>,
    pub complete_months: usize,
    pub worst_month: Option<MonthReturn>,
    pub negative_months_pct: Option<Decimal>,
    /// Measures left out for lack of history.
    pub insufficient: Vec<String>,
}

fn last_index_on_or_before(points: &[(Date, Decimal)], day: Date) -> Option<Decimal> {
    points
        .iter()
        .take_while(|(d, _)| *d <= day)
        .last()
        .map(|(_, i)| *i)
}

/// Risk measures of a TWR series (`cumulative` per point) up to `as_of`.
pub fn compute_risk_history(points: &[TwrPoint], as_of: Date) -> RiskHistory {
    let mut series: Vec<(Date, Decimal)> = points
        .iter()
        .filter(|p| p.date <= as_of)
        .map(|p| (p.date, Decimal::ONE + p.cumulative))
        .collect();
    series.sort_by_key(|(d, _)| *d);

    let returns: Vec<Decimal> = series
        .windows(2)
        .filter(|w| w[0].1 > Decimal::ZERO)
        .map(|w| w[1].1 / w[0].1 - Decimal::ONE)
        .collect();
    let mut insufficient = Vec::new();

    let (volatility_pct, max_drawdown) = if returns.len() >= MIN_DAILY_RETURNS {
        (volatility(&returns), Some(drawdown(&series)))
    } else {
        insufficient.push("volatility".to_string());
        insufficient.push("max_drawdown".to_string());
        (None, None)
    };

    let months = complete_month_returns(&series, as_of);
    let (worst_month, negative_months_pct) = if months.len() >= MIN_COMPLETE_MONTHS {
        let worst = months
            .iter()
            .fold(None::<&MonthReturn>, |best, m| match best {
                Some(b) if b.return_pct <= m.return_pct => Some(b),
                _ => Some(m),
            })
            .cloned();
        let negative = months
            .iter()
            .filter(|m| m.return_pct < Decimal::ZERO)
            .count();
        (
            worst,
            Some(Decimal::from(negative) * Decimal::ONE_HUNDRED / Decimal::from(months.len())),
        )
    } else {
        insufficient.push("worst_month".to_string());
        insufficient.push("negative_months_pct".to_string());
        (None, None)
    };

    RiskHistory {
        daily_returns: returns.len(),
        volatility_pct,
        max_drawdown,
        complete_months: months.len(),
        worst_month,
        negative_months_pct,
        insufficient,
    }
}

fn volatility(returns: &[Decimal]) -> Option<Decimal> {
    let n = Decimal::from(returns.len());
    let mean = returns.iter().copied().sum::<Decimal>() / n;
    let squares: Decimal = returns.iter().map(|r| (*r - mean) * (*r - mean)).sum();
    let variance = squares / (n - Decimal::ONE);
    let annual = variance.sqrt()? * Decimal::from(TRADING_DAYS_PER_YEAR).sqrt()?;
    Some(annual * Decimal::ONE_HUNDRED)
}

fn drawdown(series: &[(Date, Decimal)]) -> Drawdown {
    let (first_date, first_index) = series[0];
    let (mut peak_date, mut peak) = (first_date, first_index);
    let mut worst = Drawdown {
        pct: Decimal::ZERO,
        peak_date: first_date,
        trough_date: first_date,
    };
    let mut worst_fraction = Decimal::ZERO;
    for (date, index) in series {
        if *index > peak {
            peak = *index;
            peak_date = *date;
        }
        if peak > Decimal::ZERO {
            let fall = *index / peak - Decimal::ONE;
            if fall < worst_fraction {
                worst_fraction = fall;
                worst = Drawdown {
                    pct: fall * Decimal::ONE_HUNDRED,
                    peak_date,
                    trough_date: *date,
                };
            }
        }
    }
    worst
}

/// Returns of the months that start after the series begins and end by `as_of`.
fn complete_month_returns(series: &[(Date, Decimal)], as_of: Date) -> Vec<MonthReturn> {
    let Some((first, _)) = series.first() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut month = first.first_of_month();
    loop {
        let month_end = month.last_of_month();
        if month_end > as_of {
            break;
        }
        let Ok(previous_end) = month.checked_sub(1.day()) else {
            break;
        };
        if previous_end >= *first {
            let start = last_index_on_or_before(series, previous_end);
            let end = last_index_on_or_before(series, month_end);
            if let (Some(start), Some(end)) = (start, end)
                && start > Decimal::ZERO
            {
                out.push(MonthReturn {
                    month: month_key(month),
                    return_pct: (end / start - Decimal::ONE) * Decimal::ONE_HUNDRED,
                });
            }
        }
        match month.checked_add(1.month()) {
            Ok(next) => month = next,
            Err(_) => break,
        }
    }
    out
}

/// Time-weighted return between `as_of - days` and `as_of`, in percent, from the cumulative
/// TWR series. Each end takes the last point on or before its date. `None` when the series
/// does not reach back to the start or has no point by `as_of`.
pub fn period_return_pct(points: &[TwrPoint], as_of: Date, days: u32) -> Option<Decimal> {
    let start = as_of.checked_sub(i64::from(days).days()).ok()?;
    let at = |date: Date| points.iter().rev().find(|p| p.date <= date);
    let first = at(start)?;
    let last = at(as_of)?;
    let base = Decimal::ONE + first.cumulative;
    if base <= Decimal::ZERO {
        return None;
    }
    Some(((Decimal::ONE + last.cumulative) / base - Decimal::ONE) * Decimal::ONE_HUNDRED)
}
