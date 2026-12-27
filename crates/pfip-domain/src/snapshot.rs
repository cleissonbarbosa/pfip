use std::collections::BTreeMap;

use jiff::civil::Date;
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::account::Account;
use crate::asset::{Asset, ValuationMethod};
use crate::money::{Currency, Money, Quantity, round_output_2};
use crate::networth::{NetWorthChange, Period};
use crate::valuation::{FreshnessStatus, PositionValuation};

/// Daily consolidated portfolio snapshot stored in `portfolio_snapshot`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PortfolioSnapshot {
    #[schemars(with = "String")]
    pub date: Date,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub net_worth_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub investable_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub daily_flow_brl: Decimal,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub oldest_data: Option<Date>,
    pub missing_count: i64,
    pub stale_count: i64,
    pub computed_at: String,
}

/// Per-position row inside a daily snapshot stored in `snapshot_position`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SnapshotPosition {
    #[schemars(with = "String")]
    pub date: Date,
    pub account_id: i64,
    pub asset_id: i64,
    pub quantity: Quantity,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub price_used: Option<Decimal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub price_date: Option<Date>,
    pub valuation_method: ValuationMethod,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub value_original: Option<Decimal>,
    pub currency: Currency,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub value_brl: Option<Decimal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allocation_class_id: Option<i64>,
    pub freshness: FreshnessStatus,
}

/// Aggregation granularity for `networth_history`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HistoryGranularity {
    #[default]
    Day,
    Month,
    Year,
}

/// Single output point in a `networth_history` response (values rounded to 2 dp half-to-even).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NetWorthHistoryPoint {
    #[schemars(with = "String")]
    pub date: Date,
    pub net_worth: Money,
    pub investable: Money,
    pub daily_flow: Money,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub oldest_data: Option<Date>,
    pub missing_count: i64,
    pub stale_count: i64,
}

/// Contiguous missing-day range detected in daily snapshot history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HistoryGap {
    #[schemars(with = "String")]
    pub from: Date,
    #[schemars(with = "String")]
    pub to: Date,
    pub missing_days: i64,
}

/// Aggregated net worth time series with explicit gap notices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NetWorthHistory {
    pub granularity: HistoryGranularity,
    pub points: Vec<NetWorthHistoryPoint>,
    pub gaps: Vec<HistoryGap>,
}

/// Computes a daily [`PortfolioSnapshot`] and its [`SnapshotPosition`] rows from evaluated
/// positions on `date`. Full decimal precision is retained inside the snapshot structs.
pub fn compute_daily_snapshot(
    date: Date,
    computed_at: impl Into<String>,
    valuations: &[PositionValuation],
    daily_flow_brl: Decimal,
    accounts: &BTreeMap<i64, Account>,
    assets: &BTreeMap<i64, Asset>,
    asset_class_ids: &BTreeMap<i64, i64>,
) -> (PortfolioSnapshot, Vec<SnapshotPosition>) {
    let mut net_worth_brl = Decimal::ZERO;
    let mut investable_brl = Decimal::ZERO;
    let mut oldest_data: Option<Date> = None;
    let mut missing_count = 0_i64;
    let mut stale_count = 0_i64;
    let mut positions = Vec::with_capacity(valuations.len());

    for ev in valuations {
        let (Some(_account), Some(asset)) =
            (accounts.get(&ev.account_id), assets.get(&ev.asset_id))
        else {
            continue;
        };

        let allocation_class_id = asset_class_ids.get(&ev.asset_id).copied();
        let currency = ev
            .value
            .as_ref()
            .map(|m| m.currency.clone())
            .unwrap_or_else(|| asset.currency.clone());
        let value_original = ev.value.as_ref().map(|m| m.amount);

        match (ev.freshness, ev.value_brl) {
            (FreshnessStatus::Missing, _) | (_, None) => {
                missing_count += 1;
            }
            (freshness, Some(val_brl)) => {
                net_worth_brl += val_brl;
                if asset.is_investable() {
                    investable_brl += val_brl;
                }
                if freshness == FreshnessStatus::Stale {
                    stale_count += 1;
                }
                if let Some(dt) = ev.data_date {
                    oldest_data = Some(match oldest_data {
                        Some(cur) => cur.min(dt),
                        None => dt,
                    });
                }
            }
        }

        positions.push(SnapshotPosition {
            date,
            account_id: ev.account_id,
            asset_id: ev.asset_id,
            quantity: ev.quantity,
            price_used: ev.price_used,
            price_date: ev.data_date,
            valuation_method: ev.method,
            value_original,
            currency,
            value_brl: ev.value_brl,
            allocation_class_id,
            freshness: ev.freshness,
        });
    }

    positions.sort_by_key(|p| (p.account_id, p.asset_id));

    let snapshot = PortfolioSnapshot {
        date,
        net_worth_brl,
        investable_brl,
        daily_flow_brl,
        oldest_data,
        missing_count,
        stale_count,
        computed_at: computed_at.into(),
    };

    (snapshot, positions)
}

/// Computes exact `Day` (previous calendar day), `Month` (last day of previous month),
/// and `Year` (last day of previous year) net worth changes against persisted snapshots.
/// When a starting snapshot is absent, `from`, `amount`, and `pct` are `None`.
pub fn compute_networth_changes(
    as_of: Date,
    current_net_worth_brl: Decimal,
    snapshots: &[PortfolioSnapshot],
) -> Vec<NetWorthChange> {
    let by_date: BTreeMap<Date, &PortfolioSnapshot> =
        snapshots.iter().map(|s| (s.date, s)).collect();

    let prev_day = as_of.yesterday().ok();
    let prev_month_end = as_of.first_of_month().yesterday().ok();
    let prev_year_end = Date::new(as_of.year() - 1, 12, 31).ok();

    let targets = [
        (Period::Day, prev_day),
        (Period::Month, prev_month_end),
        (Period::Year, prev_year_end),
    ];

    targets
        .into_iter()
        .map(|(period, target_date)| {
            let Some(ref_date) = target_date else {
                return NetWorthChange {
                    period,
                    from: None,
                    amount: None,
                    pct: None,
                };
            };
            let Some(start_snap) = by_date.get(&ref_date) else {
                return NetWorthChange {
                    period,
                    from: None,
                    amount: None,
                    pct: None,
                };
            };

            let diff = current_net_worth_brl - start_snap.net_worth_brl;
            let amount = Some(Money::brl(round_output_2(diff)));
            let pct = if start_snap.net_worth_brl.is_zero() {
                None
            } else {
                Some(round_output_2(
                    (diff * Decimal::from(100)) / start_snap.net_worth_brl,
                ))
            };

            NetWorthChange {
                period,
                from: Some(ref_date),
                amount,
                pct,
            }
        })
        .collect()
}

/// Aggregates daily [`PortfolioSnapshot`] rows into `Day`, `Month` (last snapshot of each month),
/// or `Year` (last snapshot of each year) series, while detecting and reporting daily gaps.
pub fn aggregate_networth_history(
    snapshots: &[PortfolioSnapshot],
    granularity: HistoryGranularity,
) -> NetWorthHistory {
    let by_date: BTreeMap<Date, &PortfolioSnapshot> =
        snapshots.iter().map(|s| (s.date, s)).collect();

    let mut gaps = Vec::new();
    let mut prev_date: Option<Date> = None;
    for &dt in by_date.keys() {
        if let Some(prev) = prev_date {
            let span_days = i64::from(prev.until(dt).map(|s| s.get_days()).unwrap_or(0));
            if span_days > 1 {
                gaps.push(HistoryGap {
                    from: prev.tomorrow().expect("next date"),
                    to: dt.yesterday().expect("previous date"),
                    missing_days: span_days - 1,
                });
            }
        }
        prev_date = Some(dt);
    }

    let selected: Vec<&PortfolioSnapshot> = match granularity {
        HistoryGranularity::Day => by_date.into_values().collect(),
        HistoryGranularity::Month => {
            let mut by_month: BTreeMap<(i16, i8), &PortfolioSnapshot> = BTreeMap::new();
            for (&dt, &snap) in &by_date {
                by_month.insert((dt.year(), dt.month()), snap);
            }
            by_month.into_values().collect()
        }
        HistoryGranularity::Year => {
            let mut by_year: BTreeMap<i16, &PortfolioSnapshot> = BTreeMap::new();
            for (&dt, &snap) in &by_date {
                by_year.insert(dt.year(), snap);
            }
            by_year.into_values().collect()
        }
    };

    let points = selected
        .into_iter()
        .map(|s| NetWorthHistoryPoint {
            date: s.date,
            net_worth: Money::brl(round_output_2(s.net_worth_brl)),
            investable: Money::brl(round_output_2(s.investable_brl)),
            daily_flow: Money::brl(round_output_2(s.daily_flow_brl)),
            oldest_data: s.oldest_data,
            missing_count: s.missing_count,
            stale_count: s.stale_count,
        })
        .collect();

    NetWorthHistory {
        granularity,
        points,
        gaps,
    }
}
