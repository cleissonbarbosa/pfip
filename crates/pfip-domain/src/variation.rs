//! Net worth change decomposition (decomposição da variação do patrimônio): net contributions,
//! asset result, exchange rate effect, revaluation of goods and cash change
//! (`docs/dominio/calculos.md`, "Evolução do patrimônio").
//!
//! The asset result is the residual of the boundary, so the five components always add up
//! exactly to the net worth change.

use std::collections::BTreeMap;

use jiff::civil::Date;
use rust_decimal::Decimal;

use crate::asset::{Asset, AssetKind};
use crate::calendar::BusinessCalendar;
use crate::market::{FxRate, resolve_ptax_sell};
use crate::performance::{PerformanceFlow, in_performance_boundary, is_declared_goods};
use crate::snapshot::SnapshotPosition;

/// Decomposition of the net worth change between two snapshots, in reais.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetWorthDecomposition {
    pub start_net_worth: Decimal,
    pub end_net_worth: Decimal,
    pub change: Decimal,
    pub net_contributions: Decimal,
    pub asset_result: Decimal,
    pub fx_effect: Decimal,
    pub revaluation: Decimal,
    pub cash_change: Decimal,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Boundary,
    Goods,
    Cash,
}

fn part_of(assets: &BTreeMap<i64, Asset>, asset_id: i64) -> Part {
    match assets.get(&asset_id).map(|a| a.kind) {
        Some(AssetKind::Cash) => Part::Cash,
        Some(kind) if is_declared_goods(kind) => Part::Goods,
        Some(kind) if in_performance_boundary(kind) => Part::Boundary,
        _ => Part::Boundary,
    }
}

fn sum_part(rows: &[SnapshotPosition], assets: &BTreeMap<i64, Asset>, part: Part) -> Decimal {
    rows.iter()
        .filter(|r| part_of(assets, r.asset_id) == part)
        .filter_map(|r| r.value_brl)
        .sum()
}

/// Decomposes the change between the snapshots of `from` and `to`. `rows_by_date` holds the
/// snapshot rows of every snapshot date in `[from, to]` (used day by day for the exchange rate
/// effect); `flows` are the performance flows (boundary and goods). `None` when either snapshot
/// is missing.
pub fn decompose_networth_change(
    rows_by_date: &BTreeMap<Date, Vec<SnapshotPosition>>,
    flows: &[PerformanceFlow],
    assets: &BTreeMap<i64, Asset>,
    fx_rates: &[FxRate],
    calendar: &BusinessCalendar,
    from: Date,
    to: Date,
) -> Option<NetWorthDecomposition> {
    if from > to {
        return None;
    }
    let start = rows_by_date.get(&from)?;
    let end = rows_by_date.get(&to)?;

    let total =
        |rows: &[SnapshotPosition]| -> Decimal { rows.iter().filter_map(|r| r.value_brl).sum() };
    let start_net_worth = total(start);
    let end_net_worth = total(end);

    let (mut boundary_flows, mut goods_flows) = (Decimal::ZERO, Decimal::ZERO);
    for flow in flows.iter().filter(|f| f.date > from && f.date <= to) {
        let Some(amount) = flow.amount_brl else {
            continue;
        };
        match part_of(assets, flow.key.asset_id) {
            Part::Boundary => boundary_flows += amount,
            Part::Goods => goods_flows += amount,
            Part::Cash => {}
        }
    }

    let mut fx_effect = Decimal::ZERO;
    let dates: Vec<&Date> = rows_by_date.range(from..=to).map(|(d, _)| d).collect();
    for pair in dates.windows(2) {
        let (prev, cur) = (*pair[0], *pair[1]);
        for row in &rows_by_date[&prev] {
            if row.currency.is_brl()
                || row.value_brl.is_none()
                || part_of(assets, row.asset_id) != Part::Boundary
            {
                continue;
            }
            let Some(original) = row.value_original else {
                continue;
            };
            let rate_prev = resolve_ptax_sell(&row.currency, prev, fx_rates, calendar);
            let rate_cur = resolve_ptax_sell(&row.currency, cur, fx_rates, calendar);
            if let (Some((p, _)), Some((c, _))) = (rate_prev, rate_cur) {
                fx_effect += original * (c - p);
            }
        }
    }

    let boundary_change =
        sum_part(end, assets, Part::Boundary) - sum_part(start, assets, Part::Boundary);
    let goods_change = sum_part(end, assets, Part::Goods) - sum_part(start, assets, Part::Goods);
    let cash_change = sum_part(end, assets, Part::Cash) - sum_part(start, assets, Part::Cash);

    Some(NetWorthDecomposition {
        start_net_worth,
        end_net_worth,
        change: end_net_worth - start_net_worth,
        net_contributions: boundary_flows + goods_flows,
        asset_result: boundary_change - boundary_flows - fx_effect,
        fx_effect,
        revaluation: goods_change - goods_flows,
        cash_change,
    })
}
