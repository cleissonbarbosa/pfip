//! Income (proventos) calculations: income by month and type, by asset and by class, gross,
//! net and withheld, yield on cost and on value, and the 12-month average
//! (`docs/dominio/calculos.md`, "Proventos").

use std::collections::BTreeMap;

use jiff::ToSpan;
use jiff::civil::Date;
use rust_decimal::Decimal;

use crate::calendar::BusinessCalendar;
use crate::ledger::{EntryType, LedgerEntry};
use crate::market::FxRate;
use crate::performance::amount_in_brl;

/// Entry types that count as income.
pub const INCOME_ENTRY_TYPES: [EntryType; 5] = [
    EntryType::Dividend,
    EntryType::Jcp,
    EntryType::FundDistribution,
    EntryType::Interest,
    EntryType::LendingFee,
];

/// Returns `true` when `entry_type` counts as income.
pub fn is_income_entry_type(entry_type: EntryType) -> bool {
    INCOME_ENTRY_TYPES.contains(&entry_type)
}

/// One income entry converted to reais.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomeItem {
    pub entry_id: i64,
    pub date: Date,
    pub account_id: i64,
    pub asset_id: Option<i64>,
    pub entry_type: EntryType,
    pub gross_brl: Decimal,
    pub net_brl: Decimal,
}

/// Income items of the non-voided income `entries`, converted to reais by the rate recorded in
/// the entry or by the PTAX sell rate of the receipt date. Also returns how many income entries
/// could not be converted (no rate).
pub fn collect_income_items(
    entries: &[LedgerEntry],
    fx_rates: &[FxRate],
    calendar: &BusinessCalendar,
) -> (Vec<IncomeItem>, usize) {
    let mut items = Vec::new();
    let mut unconverted = 0;
    for entry in entries {
        if entry.voided_at.is_some() || !is_income_entry_type(entry.entry_type) {
            continue;
        }
        let gross = entry.gross_amount.unwrap_or(entry.net_amount);
        let convert = |amount| {
            amount_in_brl(
                amount,
                &entry.currency,
                entry.fx_rate,
                entry.date,
                fx_rates,
                calendar,
            )
        };
        match (convert(gross), convert(entry.net_amount)) {
            (Some(gross_brl), Some(net_brl)) => items.push(IncomeItem {
                entry_id: entry.id,
                date: entry.date,
                account_id: entry.account_id,
                asset_id: entry.asset_id,
                entry_type: entry.entry_type,
                gross_brl,
                net_brl,
            }),
            _ => unconverted += 1,
        }
    }
    (items, unconverted)
}

/// Input of [`summarize_income`]. Costs and values are current, in reais, per asset.
pub struct IncomeSummaryInput<'a> {
    pub items: &'a [IncomeItem],
    /// First day of the window (inclusive).
    pub from: Date,
    /// Last day of the window (inclusive).
    pub to: Date,
    /// Reference date of the 12-month figures: `(as_of − 12 months, as_of]`.
    pub as_of: Date,
    pub cost_by_asset: &'a BTreeMap<i64, Decimal>,
    pub value_by_asset: &'a BTreeMap<i64, Decimal>,
    pub class_by_asset: &'a BTreeMap<i64, i64>,
}

/// Gross and net income of one entry type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomeTypeAmount {
    pub entry_type: EntryType,
    pub gross: Decimal,
    pub net: Decimal,
}

/// Income of one month (`AAAA-MM`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomeMonth {
    pub month: String,
    pub gross: Decimal,
    pub net: Decimal,
    pub by_type: Vec<IncomeTypeAmount>,
}

/// Income of one asset (`None` = income without asset, such as interest on an account balance).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomeAssetRow {
    pub asset_id: Option<i64>,
    pub gross: Decimal,
    pub net: Decimal,
    pub income_12m: Decimal,
    pub cost_brl: Option<Decimal>,
    pub value_brl: Option<Decimal>,
    pub yield_on_cost: Option<Decimal>,
    pub yield_on_value: Option<Decimal>,
}

/// Income of one allocation class (`None` = no class).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomeClassRow {
    pub allocation_class_id: Option<i64>,
    pub gross: Decimal,
    pub net: Decimal,
    pub income_12m: Decimal,
    pub cost_brl: Option<Decimal>,
    pub value_brl: Option<Decimal>,
    pub yield_on_cost: Option<Decimal>,
    pub yield_on_value: Option<Decimal>,
}

/// Summary of income in a window plus the 12-month figures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomeSummary {
    pub total_gross: Decimal,
    pub total_net: Decimal,
    pub total_withheld: Decimal,
    pub income_12m: Decimal,
    pub monthly_avg_12m: Decimal,
    pub by_month: Vec<IncomeMonth>,
    pub by_asset: Vec<IncomeAssetRow>,
    pub by_class: Vec<IncomeClassRow>,
}

fn month_key(date: Date) -> String {
    format!("{:04}-{:02}", date.year(), date.month())
}

fn ratio(numerator: Decimal, denominator: Option<Decimal>) -> Option<Decimal> {
    let denominator = denominator?;
    if denominator <= Decimal::ZERO {
        return None;
    }
    numerator.checked_div(denominator)
}

#[derive(Default, Clone, Copy)]
struct Acc {
    gross: Decimal,
    net: Decimal,
    income_12m: Decimal,
}

/// Summarizes income items: totals and breakdowns in `[from, to]`, and the 12-month figures
/// relative to `as_of`.
pub fn summarize_income(input: &IncomeSummaryInput<'_>) -> IncomeSummary {
    let twelve_months_ago = input.as_of.checked_sub(12.months()).unwrap_or(input.as_of);
    let in_window = |d: Date| d >= input.from && d <= input.to;
    let in_12m = |d: Date| d > twelve_months_ago && d <= input.as_of;

    let mut total_gross = Decimal::ZERO;
    let mut total_net = Decimal::ZERO;
    let mut income_12m = Decimal::ZERO;
    // Every month of the window is listed, in order, even without income, so
    // a monthly series has no hidden gaps.
    let mut months: BTreeMap<String, BTreeMap<usize, (Decimal, Decimal)>> = BTreeMap::new();
    let mut month_start = input.from.first_of_month();
    while month_start <= input.to {
        months.insert(month_key(month_start), BTreeMap::new());
        match month_start.checked_add(1.month()) {
            Ok(next) => month_start = next,
            Err(_) => break,
        }
    }
    let mut assets: BTreeMap<Option<i64>, Acc> = BTreeMap::new();

    for item in input.items {
        let window = in_window(item.date);
        let last_12m = in_12m(item.date);
        if !window && !last_12m {
            continue;
        }
        let acc = assets.entry(item.asset_id).or_default();
        if window {
            total_gross += item.gross_brl;
            total_net += item.net_brl;
            acc.gross += item.gross_brl;
            acc.net += item.net_brl;
            let month = month_key(item.date);
            let type_index = INCOME_ENTRY_TYPES
                .iter()
                .position(|t| *t == item.entry_type)
                .unwrap_or(0);
            let slot = months
                .entry(month)
                .or_default()
                .entry(type_index)
                .or_insert((Decimal::ZERO, Decimal::ZERO));
            slot.0 += item.gross_brl;
            slot.1 += item.net_brl;
        }
        if last_12m {
            income_12m += item.net_brl;
            acc.income_12m += item.net_brl;
        }
    }

    let by_month = months
        .into_iter()
        .map(|(month, types)| {
            let by_type: Vec<IncomeTypeAmount> = types
                .into_iter()
                .map(|(index, (gross, net))| IncomeTypeAmount {
                    entry_type: INCOME_ENTRY_TYPES[index],
                    gross,
                    net,
                })
                .collect();
            IncomeMonth {
                month,
                gross: by_type.iter().map(|t| t.gross).sum(),
                net: by_type.iter().map(|t| t.net).sum(),
                by_type,
            }
        })
        .collect();

    let by_asset: Vec<IncomeAssetRow> = assets
        .iter()
        .map(|(asset_id, acc)| {
            let cost_brl = asset_id.and_then(|id| input.cost_by_asset.get(&id).copied());
            let value_brl = asset_id.and_then(|id| input.value_by_asset.get(&id).copied());
            IncomeAssetRow {
                asset_id: *asset_id,
                gross: acc.gross,
                net: acc.net,
                income_12m: acc.income_12m,
                cost_brl,
                value_brl,
                yield_on_cost: ratio(acc.income_12m, cost_brl),
                yield_on_value: ratio(acc.income_12m, value_brl),
            }
        })
        .collect();

    let mut classes: BTreeMap<Option<i64>, Acc> = BTreeMap::new();
    for (asset_id, acc) in &assets {
        let class_id = asset_id.and_then(|id| input.class_by_asset.get(&id).copied());
        let slot = classes.entry(class_id).or_default();
        slot.gross += acc.gross;
        slot.net += acc.net;
        slot.income_12m += acc.income_12m;
    }
    let class_total = |class_id: Option<i64>, values: &BTreeMap<i64, Decimal>| {
        let class_id = class_id?;
        let total: Decimal = input
            .class_by_asset
            .iter()
            .filter(|(_, c)| **c == class_id)
            .filter_map(|(asset, _)| values.get(asset))
            .sum();
        Some(total)
    };
    let by_class = classes
        .into_iter()
        .map(|(class_id, acc)| {
            let cost_brl = class_total(class_id, input.cost_by_asset);
            let value_brl = class_total(class_id, input.value_by_asset);
            IncomeClassRow {
                allocation_class_id: class_id,
                gross: acc.gross,
                net: acc.net,
                income_12m: acc.income_12m,
                cost_brl,
                value_brl,
                yield_on_cost: ratio(acc.income_12m, cost_brl),
                yield_on_value: ratio(acc.income_12m, value_brl),
            }
        })
        .collect();

    IncomeSummary {
        total_gross,
        total_net,
        total_withheld: total_gross - total_net,
        income_12m,
        monthly_avg_12m: income_12m / Decimal::from(12),
        by_month,
        by_asset,
        by_class,
    }
}
