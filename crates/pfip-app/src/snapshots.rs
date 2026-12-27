//! Daily snapshot computation shared by the `daily_snapshot` routine (forward fill) and by
//! `price_history_import` (rebuilding the snapshots of a past range).
//!
//! Snapshots are a derived table: computing a date again from the ledger, the prices and the
//! valuations always gives the same rows, so rebuilding replaces them.

use std::collections::BTreeMap;

use jiff::civil::Date;
use pfip_domain::{
    BR_CALENDAR, BusinessCalendar, EntryType, FxRate, LedgerEntry, MarketEvaluationInput,
    compute_daily_snapshot, evaluate_positions_with_market, reprocess_ledger,
    resolve_allocation_class, resolve_ptax_sell,
};
use rust_decimal::Decimal;

use crate::error::AppError;
use crate::ports::StoreWrite;

/// Outcome of [`rebuild_snapshots`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SnapshotRebuild {
    /// Dates written, in order.
    pub dates: Vec<Date>,
    /// Positions without value in the last date written.
    pub last_missing: i64,
    /// Positions with a stale value in the last date written.
    pub last_stale: i64,
}

/// Every calendar day in `[from, to]`.
pub fn calendar_days(from: Date, to: Date) -> Result<Vec<Date>, AppError> {
    let mut dates = Vec::new();
    let mut cur = from;
    while cur <= to {
        dates.push(cur);
        cur = cur.tomorrow().map_err(|err| {
            AppError::internal(
                "snapshot-date-step",
                format!("Falha ao avançar data do retrato diário: {err}"),
            )
        })?;
    }
    Ok(dates)
}

/// Computes and writes the snapshot of each date in `dates` (replacing what exists), using the
/// current ledger, valuations, prices, rates and indices.
pub fn rebuild_snapshots(
    tx: &mut dyn StoreWrite,
    dates: &[Date],
    computed_at: &str,
) -> Result<SnapshotRebuild, AppError> {
    let mut out = SnapshotRebuild::default();
    let (Some(&first), Some(&last)) = (dates.first(), dates.last()) else {
        return Ok(out);
    };

    let accounts: BTreeMap<i64, _> = tx
        .list_all_accounts()?
        .into_iter()
        .map(|a| (a.id, a))
        .collect();
    let assets: BTreeMap<i64, _> = tx
        .list_all_assets()?
        .into_iter()
        .map(|a| (a.id, a))
        .collect();
    let entries = tx.list_all_active_entries()?;
    let valuations = tx.list_all_active_valuations()?;
    let prices = tx.list_all_prices()?;
    let fx_rates = tx.list_all_fx_rates()?;
    let indices = tx.list_all_index_values()?;

    let allocation_classes: BTreeMap<i64, _> = tx
        .list_allocation_classes(true)?
        .into_iter()
        .map(|c| (c.id, c))
        .collect();
    let asset_kind_classes = tx.list_asset_kind_classes()?;
    let explicit_class_map = tx.get_asset_allocation_class_map()?;

    let mut resolved_asset_class_ids = BTreeMap::new();
    for asset in assets.values() {
        if let Some(class) = resolve_allocation_class(
            asset,
            explicit_class_map.get(&asset.id).copied(),
            &asset_kind_classes,
            &allocation_classes,
        ) {
            resolved_asset_class_ids.insert(asset.id, class.id);
        }
    }

    let min_year = entries
        .iter()
        .map(|e| e.date.year())
        .chain(std::iter::once(first.year() - 1))
        .min()
        .unwrap_or(first.year() - 1);
    let max_year = last.year() + 1;
    let mut calendar = BusinessCalendar::br_national(min_year, max_year);
    for holiday in tx.list_holidays(Some(BR_CALENDAR))? {
        calendar.add_holiday(holiday.date);
    }

    for &target_date in dates {
        let state = reprocess_ledger(&entries, &accounts, &assets, Some(target_date))?;
        let evals = evaluate_positions_with_market(&MarketEvaluationInput {
            positions: &state.positions,
            holdings: &state.holdings,
            lots: &state.lots,
            valuations: &valuations,
            prices: &prices,
            fx_rates: &fx_rates,
            indices: &indices,
            accounts: &accounts,
            assets: &assets,
            calendar: &calendar,
            as_of: target_date,
        });
        let daily_flow_brl = compute_daily_flow_brl(&entries, target_date, &fx_rates, &calendar);

        let (snapshot, positions) = compute_daily_snapshot(
            target_date,
            computed_at,
            &evals,
            daily_flow_brl,
            &accounts,
            &assets,
            &resolved_asset_class_ids,
        );
        out.last_missing = snapshot.missing_count;
        out.last_stale = snapshot.stale_count;
        tx.upsert_portfolio_snapshot(&snapshot, &positions)?;
        out.dates.push(target_date);
    }
    Ok(out)
}

/// Computes `F = buys + subscriptions - sells - redemptions - cash income` in BRL on
/// `target_date` (`docs/dominio/calculos.md`), stored in `portfolio_snapshot.daily_flow`.
pub fn compute_daily_flow_brl(
    entries: &[LedgerEntry],
    target_date: Date,
    fx_rates: &[FxRate],
    calendar: &BusinessCalendar,
) -> Decimal {
    let mut flow = Decimal::ZERO;
    for entry in entries {
        if entry.date != target_date || entry.voided_at.is_some() {
            continue;
        }
        let sign = match entry.entry_type {
            EntryType::Buy | EntryType::Subscription => Decimal::ONE,
            EntryType::Sell
            | EntryType::Redemption
            | EntryType::Dividend
            | EntryType::Jcp
            | EntryType::FundDistribution
            | EntryType::Interest
            | EntryType::LendingFee
            | EntryType::Amortization => -Decimal::ONE,
            _ => continue,
        };
        let amount_brl = if entry.currency.is_brl() {
            entry.net_amount
        } else if let Some(rate) = entry.fx_rate {
            entry.net_amount * rate
        } else if let Some((ptax, _)) =
            resolve_ptax_sell(&entry.currency, target_date, fx_rates, calendar)
        {
            entry.net_amount * ptax
        } else {
            continue;
        };
        flow += sign * amount_brl;
    }
    flow
}
