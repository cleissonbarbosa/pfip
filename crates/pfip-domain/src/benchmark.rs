//! Performance benchmarks (referências): CDI, IPCA, IPCA plus a real rate, Ibovespa, dollar and
//! US equities in reais (`docs/dominio/calculos.md`, "Referências").
//!
//! A benchmark without data covering the period is reported as unavailable, with the reason,
//! never as a partial number presented as complete.

use std::collections::BTreeMap;
use std::str::FromStr;

use jiff::ToSpan;
use jiff::civil::Date;
use rust_decimal::{Decimal, MathematicalOps};

use crate::calendar::BusinessCalendar;
use crate::market::{FxRate, IndexValue, resolve_ptax_sell};
use crate::money::Currency;

/// Index code of the Ibovespa in `index_value`.
pub const INDEX_IBOV: &str = "IBOV";
/// Index code of the US equity proxy (ETF `IVV`, in dollars) in `index_value`.
pub const INDEX_US_EQUITY: &str = "US_EQUITY";
/// Maximum distance, in calendar days, between a requested date and the level used for it.
pub const LEVEL_MAX_LAG_DAYS: i64 = 7;

/// A benchmark the portfolio can be compared with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BenchmarkCode {
    Cdi,
    Ipca,
    /// IPCA compounded with an annual real rate (fraction, e.g. `0.06` for 6%).
    IpcaPlus {
        real_rate: Decimal,
    },
    Ibov,
    Usd,
    UsEquityBrl,
}

impl BenchmarkCode {
    /// Canonical code used in tool input and output.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Cdi => "CDI",
            Self::Ipca => "IPCA",
            Self::IpcaPlus { .. } => "IPCA_PLUS",
            Self::Ibov => "IBOV",
            Self::Usd => "USD",
            Self::UsEquityBrl => "US_EQUITY_BRL",
        }
    }

    /// Portuguese label shown to the person.
    pub fn label(&self) -> String {
        match self {
            Self::Cdi => "CDI".to_string(),
            Self::Ipca => "IPCA".to_string(),
            Self::IpcaPlus { real_rate } => {
                let pct = crate::money::round_output_2(*real_rate * Decimal::from(100));
                format!("IPCA + {}%", format!("{pct:.2}").replace('.', ","))
            }
            Self::Ibov => "Ibovespa".to_string(),
            Self::Usd => "Dólar".to_string(),
            Self::UsEquityBrl => "Ações dos EUA em reais".to_string(),
        }
    }
}

/// Parses the `benchmark` field of the allocation policy: `CDI`, `IPCA`, `IBOV`, `USD`,
/// `US_EQUITY_BRL` or `IPCA+<rate>%` (`IPCA+6%`, `IPCA + 5,5%`). `None` for anything else.
pub fn parse_policy_benchmark(raw: &str) -> Option<BenchmarkCode> {
    let compact: String = raw
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_uppercase();
    match compact.as_str() {
        "CDI" => return Some(BenchmarkCode::Cdi),
        "IPCA" => return Some(BenchmarkCode::Ipca),
        "IBOV" => return Some(BenchmarkCode::Ibov),
        "USD" => return Some(BenchmarkCode::Usd),
        "US_EQUITY_BRL" => return Some(BenchmarkCode::UsEquityBrl),
        _ => {}
    }
    let rate_text = compact.strip_prefix("IPCA+")?;
    let rate_text = rate_text
        .strip_suffix('%')
        .unwrap_or(rate_text)
        .replace(',', ".");
    let rate = Decimal::from_str(&rate_text).ok()?;
    if rate < Decimal::ZERO || rate >= Decimal::from(100) {
        return None;
    }
    Some(BenchmarkCode::IpcaPlus {
        real_rate: rate / Decimal::from(100),
    })
}

/// Parses a benchmark code from tool input. `IPCA_PLUS` needs the policy real rate.
pub fn parse_benchmark_code(raw: &str, policy_real_rate: Option<Decimal>) -> Option<BenchmarkCode> {
    match raw.trim().to_uppercase().as_str() {
        "CDI" => Some(BenchmarkCode::Cdi),
        "IPCA" => Some(BenchmarkCode::Ipca),
        "IPCA_PLUS" => policy_real_rate.map(|real_rate| BenchmarkCode::IpcaPlus { real_rate }),
        "IBOV" => Some(BenchmarkCode::Ibov),
        "USD" => Some(BenchmarkCode::Usd),
        "US_EQUITY_BRL" => Some(BenchmarkCode::UsEquityBrl),
        _ => None,
    }
}

/// Return of a benchmark over `(from, to]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BenchmarkResult {
    pub code: String,
    pub label: String,
    pub available: bool,
    /// Fraction (e.g. `0.0012` for 0.12%). `None` when unavailable.
    pub return_rate: Option<Decimal>,
    /// Last date the data covers.
    pub coverage_to: Option<Date>,
    /// The data does not cover the whole period (lagged publication, partial months).
    pub partial: bool,
    /// Whole months used (IPCA based benchmarks).
    pub months: Option<u32>,
    /// Portuguese explanation when unavailable or partial.
    pub note: Option<String>,
}

impl BenchmarkResult {
    fn unavailable(code: &BenchmarkCode, note: impl Into<String>) -> Self {
        Self {
            code: code.code().to_string(),
            label: code.label(),
            available: false,
            return_rate: None,
            coverage_to: None,
            partial: false,
            months: None,
            note: Some(note.into()),
        }
    }

    fn available(code: &BenchmarkCode, rate: Decimal, coverage_to: Option<Date>) -> Self {
        Self {
            code: code.code().to_string(),
            label: code.label(),
            available: true,
            return_rate: Some(rate),
            coverage_to,
            partial: false,
            months: None,
            note: None,
        }
    }
}

fn br(date: Date) -> String {
    date.strftime("%d/%m/%Y").to_string()
}

fn series(index_values: &[IndexValue], code: &str) -> BTreeMap<Date, Decimal> {
    index_values
        .iter()
        .filter(|v| v.index_code.eq_ignore_ascii_case(code))
        .map(|v| (v.date, v.value))
        .collect()
}

/// Computes the return of `code` over `(from, to]`.
pub fn compute_benchmark(
    code: &BenchmarkCode,
    from: Date,
    to: Date,
    index_values: &[IndexValue],
    fx_rates: &[FxRate],
    calendar: &BusinessCalendar,
) -> BenchmarkResult {
    if from >= to {
        return BenchmarkResult::unavailable(code, "Período vazio.");
    }
    match code {
        BenchmarkCode::Cdi => daily_rate(code, "CDI", from, to, index_values, calendar),
        BenchmarkCode::Ipca => monthly_rate(code, from, to, index_values, None),
        BenchmarkCode::IpcaPlus { real_rate } => {
            monthly_rate(code, from, to, index_values, Some(*real_rate))
        }
        BenchmarkCode::Ibov => match level_return(INDEX_IBOV, from, to, index_values) {
            Ok((rate, used)) => BenchmarkResult::available(code, rate, Some(used)),
            Err(note) => BenchmarkResult::unavailable(code, note),
        },
        BenchmarkCode::Usd => match dollar_return(from, to, fx_rates, calendar) {
            Ok((rate, used)) => BenchmarkResult::available(code, rate, Some(used)),
            Err(note) => BenchmarkResult::unavailable(code, note),
        },
        BenchmarkCode::UsEquityBrl => {
            let equity = level_return(INDEX_US_EQUITY, from, to, index_values);
            let dollar = dollar_return(from, to, fx_rates, calendar);
            match (equity, dollar) {
                (Ok((a, used_a)), Ok((b, used_b))) => {
                    let rate = (Decimal::ONE + a) * (Decimal::ONE + b) - Decimal::ONE;
                    BenchmarkResult::available(code, rate, Some(used_a.min(used_b)))
                }
                (Err(note), _) | (_, Err(note)) => BenchmarkResult::unavailable(code, note),
            }
        }
    }
}

fn daily_rate(
    code: &BenchmarkCode,
    index: &str,
    from: Date,
    to: Date,
    index_values: &[IndexValue],
    calendar: &BusinessCalendar,
) -> BenchmarkResult {
    let values = series(index_values, index);
    let mut business_days = Vec::new();
    let mut day = from;
    while day < to {
        let Ok(next) = day.tomorrow() else { break };
        day = next;
        if calendar.is_business_day(day) {
            business_days.push(day);
        }
    }
    if business_days.is_empty() {
        return BenchmarkResult::unavailable(code, "Nenhum dia útil no período.");
    }
    let missing: Vec<Date> = business_days
        .iter()
        .filter(|d| !values.contains_key(d))
        .copied()
        .collect();
    let lagged = match missing.as_slice() {
        [] => false,
        [only] if Some(only) == business_days.last() => true,
        _ => {
            return BenchmarkResult::unavailable(
                code,
                format!(
                    "Série do {index} sem dado em {} dia(s) útil(eis) do período.",
                    missing.len()
                ),
            );
        }
    };
    let mut factor = Decimal::ONE;
    let mut coverage_to = None;
    for (date, value) in values.range(from..=to) {
        if *date <= from {
            continue;
        }
        factor *= Decimal::ONE + value;
        coverage_to = Some(*date);
    }
    let mut result = BenchmarkResult::available(code, factor - Decimal::ONE, coverage_to);
    if lagged {
        result.partial = true;
        result.note = coverage_to.map(|d| format!("{index} disponível até {}.", br(d)));
    }
    result
}

fn month_key(date: Date) -> (i16, i8) {
    (date.year(), date.month())
}

fn monthly_rate(
    code: &BenchmarkCode,
    from: Date,
    to: Date,
    index_values: &[IndexValue],
    real_rate: Option<Decimal>,
) -> BenchmarkResult {
    let by_month: BTreeMap<(i16, i8), Decimal> = series(index_values, "IPCA")
        .into_iter()
        .map(|(date, value)| (month_key(date), value))
        .collect();
    let Ok(day_after) = from.tomorrow() else {
        return BenchmarkResult::unavailable(code, "Data inicial inválida.");
    };
    let start_aligned = day_after.day() == 1;
    let first_month = if start_aligned {
        day_after
    } else {
        day_after
            .first_of_month()
            .checked_add(1.month())
            .unwrap_or(day_after)
    };
    let end_aligned = to == to.last_of_month();
    let last_month = if end_aligned {
        to.first_of_month()
    } else {
        to.first_of_month().checked_sub(1.month()).unwrap_or(to)
    };
    if first_month > last_month {
        return BenchmarkResult::unavailable(code, "Nenhum mês inteiro de IPCA no período.");
    }

    let mut months: Vec<Date> = Vec::new();
    let mut cursor = first_month;
    while cursor <= last_month {
        months.push(cursor);
        match cursor.checked_add(1.month()) {
            Ok(next) => cursor = next,
            Err(_) => break,
        }
    }
    let published: Vec<bool> = months
        .iter()
        .map(|m| by_month.contains_key(&month_key(*m)))
        .collect();
    let used = published.iter().take_while(|p| **p).count();
    if published[used..].iter().any(|p| *p) {
        let gap = months[used];
        return BenchmarkResult::unavailable(
            code,
            format!("IPCA sem dado de {}.", gap.strftime("%m/%Y")),
        );
    }
    if used == 0 {
        return BenchmarkResult::unavailable(code, "IPCA ainda não publicado para o período.");
    }

    let mut factor = Decimal::ONE;
    for month in &months[..used] {
        factor *= Decimal::ONE + by_month[&month_key(*month)];
    }
    let used_u32 = u32::try_from(used).unwrap_or(u32::MAX);
    if let Some(real) = real_rate {
        let exponent = Decimal::from(used_u32) / Decimal::from(12);
        match (Decimal::ONE + real).checked_powd(exponent) {
            Some(extra) => factor *= extra,
            None => return BenchmarkResult::unavailable(code, "Taxa real inválida."),
        }
    }
    let coverage_to = months[used - 1].last_of_month();
    let partial = !start_aligned || !end_aligned || used < months.len();
    let mut result = BenchmarkResult::available(code, factor - Decimal::ONE, Some(coverage_to));
    result.months = Some(used_u32);
    if partial {
        result.partial = true;
        result.note = Some(format!(
            "IPCA de {} mês(es) inteiro(s), até {}; o período não é coberto por inteiro.",
            used,
            coverage_to.strftime("%m/%Y")
        ));
    }
    result
}

fn level_on_or_before(values: &BTreeMap<Date, Decimal>, date: Date) -> Option<(Date, Decimal)> {
    let (&used, &value) = values.range(..=date).next_back()?;
    let lag = crate::performance::days_between(used, date);
    (lag <= LEVEL_MAX_LAG_DAYS && value > Decimal::ZERO).then_some((used, value))
}

fn level_return(
    index: &str,
    from: Date,
    to: Date,
    index_values: &[IndexValue],
) -> Result<(Decimal, Date), String> {
    let values = series(index_values, index);
    let label = if index == INDEX_IBOV {
        "Ibovespa"
    } else {
        "índice dos EUA"
    };
    let (_, start) = level_on_or_before(&values, from)
        .ok_or_else(|| format!("Sem dado do {label} perto de {}.", br(from)))?;
    let (used, end) = level_on_or_before(&values, to)
        .ok_or_else(|| format!("Sem dado do {label} perto de {}.", br(to)))?;
    let rate = end
        .checked_div(start)
        .ok_or_else(|| format!("Dado inválido do {label}."))?
        - Decimal::ONE;
    Ok((rate, used))
}

fn dollar_return(
    from: Date,
    to: Date,
    fx_rates: &[FxRate],
    calendar: &BusinessCalendar,
) -> Result<(Decimal, Date), String> {
    let usd = Currency::usd();
    let near = |date: Date| -> Result<(Decimal, Date), String> {
        let (rate, used) = resolve_ptax_sell(&usd, date, fx_rates, calendar)
            .ok_or_else(|| format!("Sem PTAX perto de {}.", br(date)))?;
        if crate::performance::days_between(used, date) > LEVEL_MAX_LAG_DAYS {
            return Err(format!("Sem PTAX perto de {}.", br(date)));
        }
        Ok((rate, used))
    };
    let (start, _) = near(from)?;
    let (end, used) = near(to)?;
    let rate = end
        .checked_div(start)
        .ok_or_else(|| "PTAX inválida.".to_string())?
        - Decimal::ONE;
    Ok((rate, used))
}
