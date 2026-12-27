//! Performance (rentabilidade) calculations: boundary, daily flows, time-weighted return (TWR),
//! money-weighted return (MWR), standard periods, annualization and real return.
//!
//! Rules: `docs/dominio/calculos.md`, section "Rentabilidade", and
//! `docs/roadmap/especificacoes/fase-4-rentabilidade-e-proventos.md`, section 2.
//! No floating point is used anywhere: fractional powers use `rust_decimal`'s `MathematicalOps`.

use std::collections::{BTreeMap, BTreeSet};

use jiff::ToSpan;
use jiff::civil::Date;
use rust_decimal::{Decimal, MathematicalOps};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::account::{Account, TrackingMode};
use crate::asset::{Asset, AssetKind};
use crate::calendar::BusinessCalendar;
use crate::ledger::{EntryType, LedgerEntry};
use crate::market::{FxRate, resolve_ptax_sell};
use crate::money::Currency;
use crate::snapshot::SnapshotPosition;

/// Days in the year used for annualization and for the MWR exponent (`dias corridos / 365`).
pub const DAYS_PER_YEAR: i64 = 365;

/// Returns `true` when positions of `kind` count for performance: everything in the snapshots
/// except account cash (`cash`), real estate and vehicles.
pub fn in_performance_boundary(kind: AssetKind) -> bool {
    !matches!(
        kind,
        AssetKind::Cash | AssetKind::RealEstate | AssetKind::Vehicle
    )
}

/// Returns `true` for declared goods (`real_estate`, `vehicle`), reported as revaluation.
pub fn is_declared_goods(kind: AssetKind) -> bool {
    matches!(kind, AssetKind::RealEstate | AssetKind::Vehicle)
}

/// Identifies one position: an asset inside an account.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
pub struct PositionKey {
    pub account_id: i64,
    pub asset_id: i64,
}

/// Quantity and value in reais of one position in one snapshot (`None` = no value that day).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PositionPoint {
    pub quantity: Decimal,
    pub value_brl: Option<Decimal>,
}

impl PositionPoint {
    fn is_comparable(&self) -> bool {
        self.value_brl.is_some() || self.quantity.is_zero()
    }
}

/// Positions per snapshot date. Every snapshot date is present, even with no position.
pub type DailyPositions = BTreeMap<Date, BTreeMap<PositionKey, PositionPoint>>;

/// Builds [`DailyPositions`] for the given snapshot `dates` from snapshot rows accepted by
/// `include` (the caller applies the boundary and the slice).
pub fn daily_positions_from_rows<'a>(
    dates: &[Date],
    rows: impl IntoIterator<Item = &'a SnapshotPosition>,
    mut include: impl FnMut(&SnapshotPosition) -> bool,
) -> DailyPositions {
    let mut out: DailyPositions = dates.iter().map(|d| (*d, BTreeMap::new())).collect();
    for row in rows {
        if !include(row) {
            continue;
        }
        if let Some(day) = out.get_mut(&row.date) {
            day.insert(
                PositionKey {
                    account_id: row.account_id,
                    asset_id: row.asset_id,
                },
                PositionPoint {
                    quantity: row.quantity.value(),
                    value_brl: row.value_brl,
                },
            );
        }
    }
    out
}

/// Unit value in reais of each asset on each snapshot date (`value_brl ÷ quantity`), used to
/// value non-cash flows (openings, transfers, bonus shares, rewards) at market.
pub fn unit_values_from_rows(rows: &[SnapshotPosition]) -> BTreeMap<(Date, i64), Decimal> {
    let mut out = BTreeMap::new();
    for row in rows {
        let quantity = row.quantity.value();
        if quantity <= Decimal::ZERO {
            continue;
        }
        if let Some(value) = row.value_brl
            && let Some(unit) = value.checked_div(quantity)
        {
            out.entry((row.date, row.asset_id)).or_insert(unit);
        }
    }
    out
}

/// One flow into (+) or out of (−) the performance boundary, in reais. `amount_brl = None`
/// means the flow exists but could not be valued (`flow_unvalued`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerformanceFlow {
    pub date: Date,
    pub key: PositionKey,
    pub amount_brl: Option<Decimal>,
}

/// Reference data needed to turn ledger entries into [`PerformanceFlow`]s.
pub struct FlowContext<'a> {
    pub accounts: &'a BTreeMap<i64, Account>,
    pub assets: &'a BTreeMap<i64, Asset>,
    pub unit_values: &'a BTreeMap<(Date, i64), Decimal>,
    pub fx_rates: &'a [FxRate],
    pub calendar: &'a BusinessCalendar,
}

/// Converts `amount` in `currency` on `date` to reais: the rate recorded in the entry, or the
/// PTAX sell rate of the date.
pub fn amount_in_brl(
    amount: Decimal,
    currency: &Currency,
    recorded_rate: Option<Decimal>,
    date: Date,
    fx_rates: &[FxRate],
    calendar: &BusinessCalendar,
) -> Option<Decimal> {
    if currency.is_brl() {
        return Some(amount);
    }
    let rate = match recorded_rate {
        Some(rate) => rate,
        None => resolve_ptax_sell(currency, date, fx_rates, calendar)?.0,
    };
    amount.checked_mul(rate)
}

/// Flows of non-voided `entries` dated in `(from, to]`, in input order, following the table
/// of `docs/dominio/calculos.md` ("Fluxo por lançamento"). Flows of declared goods are
/// included (needed by the net worth decomposition); cash positions never produce flows.
pub fn compute_performance_flows(
    entries: &[LedgerEntry],
    ctx: &FlowContext<'_>,
    from: Date,
    to: Date,
) -> Vec<PerformanceFlow> {
    let mut flows = Vec::new();
    for entry in entries {
        if entry.voided_at.is_some() || entry.date <= from || entry.date > to {
            continue;
        }
        let Some(account) = ctx.accounts.get(&entry.account_id) else {
            continue;
        };
        let asset_id = match (entry.asset_id, account.tracking_mode) {
            (Some(id), _) => id,
            (None, TrackingMode::Balance) => match account.synthetic_asset_id {
                Some(id) => id,
                None => continue,
            },
            (None, TrackingMode::Ledger) => continue,
        };
        let Some(asset) = ctx.assets.get(&asset_id) else {
            continue;
        };
        if asset.kind == AssetKind::Cash {
            continue;
        }
        let money = || {
            amount_in_brl(
                entry.net_amount,
                &entry.currency,
                entry.fx_rate,
                entry.date,
                ctx.fx_rates,
                ctx.calendar,
            )
        };
        let market = || {
            let quantity = entry.quantity?;
            let unit = ctx.unit_values.get(&(entry.date, asset_id))?;
            quantity.checked_mul(*unit)
        };
        let amount: Option<Option<Decimal>> = match (account.tracking_mode, entry.entry_type) {
            (TrackingMode::Ledger, EntryType::Buy | EntryType::Subscription) => Some(money()),
            (
                TrackingMode::Ledger,
                EntryType::Sell | EntryType::Redemption | EntryType::Amortization,
            ) => Some(money().map(|v| -v)),
            (
                TrackingMode::Ledger,
                EntryType::Dividend
                | EntryType::Jcp
                | EntryType::FundDistribution
                | EntryType::Interest
                | EntryType::LendingFee,
            ) if in_performance_boundary(asset.kind) => Some(money().map(|v| -v)),
            (
                TrackingMode::Ledger,
                EntryType::OpeningPosition
                | EntryType::TransferIn
                | EntryType::BonusShares
                | EntryType::Reward,
            ) => Some(market()),
            (TrackingMode::Ledger, EntryType::TransferOut) => Some(market().map(|v| -v)),
            (TrackingMode::Balance, EntryType::Deposit) => Some(money()),
            (TrackingMode::Balance, EntryType::Withdrawal) => Some(money().map(|v| -v)),
            (TrackingMode::Balance, EntryType::OpeningPosition) => Some(market()),
            _ => None,
        };
        if let Some(amount_brl) = amount {
            flows.push(PerformanceFlow {
                date: entry.date,
                key: PositionKey {
                    account_id: entry.account_id,
                    asset_id,
                },
                amount_brl,
            });
        }
    }
    flows
}

/// Cumulative TWR at one snapshot date (fraction, e.g. `0.06` for 6%).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TwrPoint {
    #[schemars(with = "String")]
    pub date: Date,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub cumulative: Decimal,
}

/// Result of [`compute_twr`]. Fractions keep full precision; rounding happens at output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TwrResult {
    /// `None` when no step had a positive starting value.
    pub twr: Option<Decimal>,
    pub factor: Decimal,
    /// Steps with a positive starting value (the ones that enter the product).
    pub steps: usize,
    /// Steps in which some position without value was left out (`partial_valuation`).
    pub partial_steps: usize,
    /// Steps in which some flow without value was left out (`flow_unvalued`).
    pub unvalued_flow_steps: usize,
    pub start_value: Decimal,
    pub end_value: Decimal,
    pub net_flows: Decimal,
    /// Sum of each step's `V₁ − V₀ − F` over comparable positions only. Equals
    /// `end_value − start_value − net_flows` when every position has a value on every day; a
    /// position that gains or loses its value in the period does not count as gain or loss.
    pub result: Decimal,
    /// First snapshot date in the period with a positive value.
    pub series_start: Option<Date>,
    pub series: Vec<TwrPoint>,
}

fn total_value(day: &BTreeMap<PositionKey, PositionPoint>) -> Decimal {
    day.values().filter_map(|p| p.value_brl).sum()
}

/// Time-weighted return over the snapshots of `positions` dated in `[from, to]`.
///
/// `flows` must already be restricted to the slice. Each step between consecutive snapshots
/// `(d₀, d₁]` uses only comparable positions (value on both sides, or zero quantity on one),
/// so a missing quote never becomes a gain or a loss.
pub fn compute_twr(
    positions: &DailyPositions,
    flows: &[PerformanceFlow],
    from: Date,
    to: Date,
) -> TwrResult {
    let dates: Vec<Date> = positions.range(from..=to).map(|(d, _)| *d).collect();
    let mut result = TwrResult {
        twr: None,
        factor: Decimal::ONE,
        steps: 0,
        partial_steps: 0,
        unvalued_flow_steps: 0,
        start_value: Decimal::ZERO,
        end_value: Decimal::ZERO,
        net_flows: Decimal::ZERO,
        result: Decimal::ZERO,
        series_start: None,
        series: Vec::with_capacity(dates.len()),
    };
    let (Some(&first), Some(&last)) = (dates.first(), dates.last()) else {
        return result;
    };
    result.start_value = total_value(&positions[&first]);
    result.end_value = total_value(&positions[&last]);
    result.net_flows = flows
        .iter()
        .filter(|f| f.date > first && f.date <= last)
        .filter_map(|f| f.amount_brl)
        .sum();
    result.series_start = dates
        .iter()
        .find(|d| total_value(&positions[d]) > Decimal::ZERO)
        .copied();
    result.series.push(TwrPoint {
        date: first,
        cumulative: Decimal::ZERO,
    });

    for window in dates.windows(2) {
        let (d0, d1) = (window[0], window[1]);
        let p0 = &positions[&d0];
        let p1 = &positions[&d1];

        let mut step_flows: BTreeMap<PositionKey, Decimal> = BTreeMap::new();
        let mut unvalued_keys: BTreeSet<PositionKey> = BTreeSet::new();
        for f in flows.iter().filter(|f| f.date > d0 && f.date <= d1) {
            match f.amount_brl {
                Some(amount) => *step_flows.entry(f.key).or_insert(Decimal::ZERO) += amount,
                None => {
                    unvalued_keys.insert(f.key);
                }
            }
        }

        let keys: BTreeSet<PositionKey> = p0
            .keys()
            .chain(p1.keys())
            .chain(step_flows.keys())
            .chain(unvalued_keys.iter())
            .copied()
            .collect();

        let (mut v0, mut v1, mut f) = (Decimal::ZERO, Decimal::ZERO, Decimal::ZERO);
        let (mut partial, mut unvalued) = (false, false);
        for k in &keys {
            let side0 = p0.get(k);
            let side1 = p1.get(k);
            let comparable = side0.is_none_or(PositionPoint::is_comparable)
                && side1.is_none_or(PositionPoint::is_comparable);
            if !comparable {
                partial = true;
                continue;
            }
            if unvalued_keys.contains(k) {
                unvalued = true;
                continue;
            }
            v0 += side0.and_then(|p| p.value_brl).unwrap_or(Decimal::ZERO);
            v1 += side1.and_then(|p| p.value_brl).unwrap_or(Decimal::ZERO);
            f += step_flows.get(k).copied().unwrap_or(Decimal::ZERO);
        }
        result.result += v1 - v0 - f;
        if partial {
            result.partial_steps += 1;
        }
        if unvalued {
            result.unvalued_flow_steps += 1;
        }
        if v0 > Decimal::ZERO
            && let Some(growth) = (v1 - f).checked_div(v0)
            && let Some(factor) = result.factor.checked_mul(growth)
        {
            result.factor = factor;
            result.steps += 1;
        }
        result.series.push(TwrPoint {
            date: d1,
            cumulative: result.factor - Decimal::ONE,
        });
    }
    if result.steps > 0 {
        result.twr = Some(result.factor - Decimal::ONE);
    }
    result
}

/// Outcome of the MWR search.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MwrStatus {
    Ok,
    NoSolution,
    NoUniqueSolution,
    NotEnoughData,
}

/// Money-weighted return: annual rate and the equivalent rate over the period.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MwrResult {
    pub status: MwrStatus,
    pub annual_rate: Option<Decimal>,
    pub period_rate: Option<Decimal>,
}

impl MwrResult {
    fn without_number(status: MwrStatus) -> Self {
        Self {
            status,
            annual_rate: None,
            period_rate: None,
        }
    }
}

/// Calendar days from `a` to `b` (negative when `b` is before `a`).
pub fn days_between(a: Date, b: Date) -> i64 {
    a.until(b).map(|s| i64::from(s.get_days())).unwrap_or(0)
}

fn mwr_grid() -> Vec<Decimal> {
    [
        "-0.99", "-0.95", "-0.9", "-0.8", "-0.7", "-0.6", "-0.5", "-0.4", "-0.3", "-0.25", "-0.2",
        "-0.15", "-0.1", "-0.075", "-0.05", "-0.025", "0", "0.025", "0.05", "0.075", "0.1", "0.15",
        "0.2", "0.25", "0.3", "0.4", "0.5", "0.75", "1", "1.5", "2", "3", "5", "7.5", "10",
    ]
    .iter()
    .filter_map(|s| Decimal::from_str_exact(s).ok())
    .collect()
}

/// Net present value of `cashflows` (time in years, amount) at annual `rate`. A discount
/// factor that overflows makes its term vanish; `None` if the value cannot be computed.
fn npv(cashflows: &[(Decimal, Decimal)], rate: Decimal) -> Option<Decimal> {
    let base = Decimal::ONE.checked_add(rate)?;
    if base <= Decimal::ZERO {
        return None;
    }
    let mut total = Decimal::ZERO;
    for (years, amount) in cashflows {
        if years.is_zero() {
            total = total.checked_add(*amount)?;
            continue;
        }
        match base.checked_powd(*years) {
            Some(discount) if discount > Decimal::ZERO => {
                total = total.checked_add(amount.checked_div(discount)?)?;
            }
            Some(_) => return None,
            None => {}
        }
    }
    Some(total)
}

/// Money-weighted return (internal rate of return) of the investor's cash flows: `−start_value`
/// on `from`, `−F` on each flow date, `+end_value` on `to`. `flows` are `(date, F)` pairs with
/// the boundary sign convention (+ = money into the boundary).
pub fn compute_mwr(
    from: Date,
    to: Date,
    start_value: Decimal,
    flows: &[(Date, Decimal)],
    end_value: Decimal,
) -> MwrResult {
    let days = days_between(from, to);
    if days <= 0 {
        return MwrResult::without_number(MwrStatus::NotEnoughData);
    }
    let mut by_day: BTreeMap<i64, Decimal> = BTreeMap::new();
    *by_day.entry(0).or_insert(Decimal::ZERO) -= start_value;
    for (date, amount) in flows {
        if *date > from && *date <= to {
            *by_day
                .entry(days_between(from, *date))
                .or_insert(Decimal::ZERO) -= *amount;
        }
    }
    *by_day.entry(days).or_insert(Decimal::ZERO) += end_value;

    let year = Decimal::from(DAYS_PER_YEAR);
    let cashflows: Vec<(Decimal, Decimal)> = by_day
        .into_iter()
        .filter(|(_, amount)| !amount.is_zero())
        .map(|(day, amount)| (Decimal::from(day) / year, amount))
        .collect();
    if cashflows.is_empty() {
        return MwrResult::without_number(MwrStatus::NotEnoughData);
    }
    let has_in = cashflows.iter().any(|(_, a)| *a > Decimal::ZERO);
    let has_out = cashflows.iter().any(|(_, a)| *a < Decimal::ZERO);
    if !(has_in && has_out) {
        return MwrResult::without_number(MwrStatus::NoSolution);
    }

    let values: Vec<(Decimal, Decimal)> = mwr_grid()
        .into_iter()
        .filter_map(|r| npv(&cashflows, r).map(|v| (r, v)))
        .collect();
    let mut brackets: Vec<(Decimal, Decimal)> = Vec::new();
    for pair in values.windows(2) {
        let (r0, v0) = pair[0];
        let (r1, v1) = pair[1];
        if v0.is_zero() {
            brackets.push((r0, r0));
        } else if !v1.is_zero() && v0.is_sign_negative() != v1.is_sign_negative() {
            brackets.push((r0, r1));
        }
    }
    if let Some(&(r, v)) = values.last()
        && v.is_zero()
    {
        brackets.push((r, r));
    }
    let annual = match brackets.as_slice() {
        [] => return MwrResult::without_number(MwrStatus::NoSolution),
        [(lo, hi)] => bisect(&cashflows, *lo, *hi),
        _ => return MwrResult::without_number(MwrStatus::NoUniqueSolution),
    };
    let Some(annual) = annual else {
        return MwrResult::without_number(MwrStatus::NoSolution);
    };
    let period = Decimal::ONE
        .checked_add(annual)
        .and_then(|b| b.checked_powd(Decimal::from(days) / year))
        .map(|f| f - Decimal::ONE);
    MwrResult {
        status: MwrStatus::Ok,
        annual_rate: Some(annual),
        period_rate: period,
    }
}

fn bisect(cashflows: &[(Decimal, Decimal)], lo: Decimal, hi: Decimal) -> Option<Decimal> {
    if lo == hi {
        return Some(lo);
    }
    let tolerance = Decimal::new(1, 10);
    let two = Decimal::TWO;
    let (mut lo, mut hi) = (lo, hi);
    let mut v_lo = npv(cashflows, lo)?;
    for _ in 0..200 {
        if hi - lo < tolerance {
            break;
        }
        let mid = (lo + hi) / two;
        let v_mid = npv(cashflows, mid)?;
        if v_mid.is_zero() {
            return Some(mid);
        }
        if v_mid.is_sign_negative() == v_lo.is_sign_negative() {
            lo = mid;
            v_lo = v_mid;
        } else {
            hi = mid;
        }
    }
    Some((lo + hi) / two)
}

/// Standard performance periods (`docs/dominio/calculos.md`, "Recortes").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
pub enum PerformancePeriod {
    #[serde(rename = "month")]
    Month,
    #[serde(rename = "ytd")]
    Ytd,
    #[default]
    #[serde(rename = "12m")]
    M12,
    #[serde(rename = "24m")]
    M24,
    #[serde(rename = "36m")]
    M36,
    #[serde(rename = "inception")]
    Inception,
    #[serde(rename = "custom")]
    Custom,
}

impl PerformancePeriod {
    /// Periods shown in the performance table, in order.
    pub const STANDARD: [Self; 6] = [
        Self::Month,
        Self::Ytd,
        Self::M12,
        Self::M24,
        Self::M36,
        Self::Inception,
    ];

    /// Canonical identifier used in JSON.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Month => "month",
            Self::Ytd => "ytd",
            Self::M12 => "12m",
            Self::M24 => "24m",
            Self::M36 => "36m",
            Self::Inception => "inception",
            Self::Custom => "custom",
        }
    }
}

/// End of the day on which `period` starts, for a period ending on `as_of`. `None` for
/// `inception` (first snapshot with value, decided by the caller) and for `custom` without
/// `custom_from`.
pub fn resolve_period_from(
    period: PerformancePeriod,
    as_of: Date,
    custom_from: Option<Date>,
) -> Option<Date> {
    match period {
        PerformancePeriod::Month => as_of.first_of_month().yesterday().ok(),
        PerformancePeriod::Ytd => as_of.first_of_year().yesterday().ok(),
        PerformancePeriod::M12 => as_of.checked_sub(12.months()).ok(),
        PerformancePeriod::M24 => as_of.checked_sub(24.months()).ok(),
        PerformancePeriod::M36 => as_of.checked_sub(36.months()).ok(),
        PerformancePeriod::Inception => None,
        PerformancePeriod::Custom => custom_from,
    }
}

/// Annualizes a period return of `days` calendar days: `(1 + r)^(365/days) − 1`. Only for
/// periods of 365 days or more.
pub fn annualize(rate: Decimal, days: i64) -> Option<Decimal> {
    if days < DAYS_PER_YEAR {
        return None;
    }
    let base = Decimal::ONE.checked_add(rate)?;
    if base <= Decimal::ZERO {
        return None;
    }
    let exponent = Decimal::from(DAYS_PER_YEAR).checked_div(Decimal::from(days))?;
    Some(base.checked_powd(exponent)? - Decimal::ONE)
}

/// Real return: `(1 + nominal) ÷ (1 + inflation) − 1`.
pub fn real_return(nominal: Decimal, inflation: Decimal) -> Option<Decimal> {
    let denominator = Decimal::ONE.checked_add(inflation)?;
    if denominator <= Decimal::ZERO {
        return None;
    }
    Some(
        Decimal::ONE
            .checked_add(nominal)?
            .checked_div(denominator)?
            - Decimal::ONE,
    )
}
