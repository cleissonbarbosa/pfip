//! Phase 7 hand-checked cases for day-trade matching inside the ledger reprocessing
//! (`docs/roadmap/especificacoes/fase-7-impostos.md`, section 2.3).
//!
//! Every expected number below was worked out by hand before the implementation.

use std::collections::BTreeMap;

use jiff::civil::{Date, date};
use pfip_domain::{
    Account, AccountKind, AccountStatus, Asset, AssetKind, AssetStatus, Currency, EntrySource,
    EntryType, Jurisdiction, LedgerEntry, TrackingMode, reprocess_ledger,
};
use rust_decimal::Decimal;
use serde_json::json;

fn d(s: &str) -> Decimal {
    Decimal::from_str_exact(s).expect("valid test decimal")
}

fn account(id: i64, institution_id: i64, jurisdiction: Jurisdiction) -> Account {
    Account {
        id,
        institution_id,
        name: format!("Conta {id}"),
        kind: AccountKind::Brokerage,
        tracking_mode: TrackingMode::Ledger,
        jurisdiction,
        currency: Currency::brl(),
        status: AccountStatus::Active,
        history_complete_since: Some(date(2024, 1, 1)),
        synthetic_asset_id: None,
        external_refs: json!({}),
        notes: None,
        created_at: "2026-01-01T00:00:00Z".to_string(),
        updated_at: "2026-01-01T00:00:00Z".to_string(),
    }
}

fn asset(id: i64, kind: AssetKind, currency: Currency) -> Asset {
    Asset {
        id,
        kind,
        symbol: Some(format!("TST{id}")),
        name: format!("Ativo Teste {id}"),
        currency,
        identifiers: json!({}),
        terms: json!({}),
        reserved: false,
        price_source: None,
        status: AssetStatus::Active,
        created_at: "2026-01-01T00:00:00Z".to_string(),
        updated_at: "2026-01-01T00:00:00Z".to_string(),
    }
}

#[allow(clippy::too_many_arguments)]
fn trade(
    id: i64,
    account_id: i64,
    on: Date,
    sequence: i64,
    entry_type: EntryType,
    asset_id: i64,
    qty: &str,
    price: &str,
    fees: &str,
) -> LedgerEntry {
    let gross = d(qty) * d(price);
    let fees = d(fees);
    let net = if entry_type == EntryType::Sell || entry_type == EntryType::Redemption {
        gross - fees
    } else {
        gross + fees
    };
    LedgerEntry {
        id,
        account_id,
        date: on,
        settlement_date: None,
        sequence,
        entry_type,
        asset_id: Some(asset_id),
        quantity: Some(d(qty)),
        unit_price: Some(d(price)),
        gross_amount: Some(gross),
        fees: Some(fees),
        tax_withheld: None,
        net_amount: net,
        currency: Currency::brl(),
        fx_rate: None,
        counterpart_account_id: None,
        related_entry_id: None,
        external_id: None,
        fingerprint: format!("fp-{id}"),
        source: EntrySource::Manual,
        notes: None,
        created_by: "test".to_string(),
        created_at: "2026-01-01T00:00:00Z".to_string(),
        voided_at: None,
        voided_by: None,
        void_reason: None,
    }
}

fn world() -> (BTreeMap<i64, Account>, BTreeMap<i64, Asset>) {
    let accounts = BTreeMap::from([
        // Accounts 1 and 3 belong to institution 10; account 2 to institution 20.
        (1, account(1, 10, Jurisdiction::Br)),
        (2, account(2, 20, Jurisdiction::Br)),
        (3, account(3, 10, Jurisdiction::Br)),
        (4, account(4, 30, Jurisdiction::Foreign)),
    ]);
    let assets = BTreeMap::from([
        (1, asset(1, AssetKind::StockBr, Currency::brl())),
        (2, asset(2, AssetKind::Fii, Currency::brl())),
        (3, asset(3, AssetKind::Crypto, Currency::brl())),
        (4, asset(4, AssetKind::BankBond, Currency::brl())),
        (5, asset(5, AssetKind::StockForeign, Currency::brl())),
    ]);
    (accounts, assets)
}

const DAY: Date = date(2026, 3, 10);
const BEFORE: Date = date(2026, 3, 2);

/// Spec example. Position of 100 at 8.00. On the day: buy 50 at 10.00, sell 80 at 11.00.
///
/// - Day trade: 50 matched, 50 × (11.00 − 10.00) = 50.00.
/// - Common: 30 against the average price of 8.00, 30 × (11.00 − 8.00) = 90.00.
/// - After: 70 at 8.00 (cost 560.00).
#[test]
fn day_trade_with_previous_position_keeps_average_price() {
    let (accounts, assets) = world();
    let entries = vec![
        trade(1, 1, BEFORE, 30, EntryType::Buy, 1, "100", "8.00", "0"),
        trade(2, 1, DAY, 30, EntryType::Buy, 1, "50", "10.00", "0"),
        trade(3, 1, DAY, 50, EntryType::Sell, 1, "80", "11.00", "0"),
    ];
    let state = reprocess_ledger(&entries, &accounts, &assets, None).unwrap();

    let parts: Vec<_> = state
        .realized_gains
        .iter()
        .filter(|g| g.entry_id == 3)
        .collect();
    assert_eq!(parts.len(), 2);
    let dt = parts.iter().find(|g| g.day_trade).unwrap();
    let common = parts.iter().find(|g| !g.day_trade).unwrap();

    assert_eq!(dt.quantity, d("50"));
    assert_eq!(dt.sale_amount_brl, d("550.00"));
    assert_eq!(dt.cost_brl, d("500.00"));
    assert_eq!(dt.amount_brl, d("50.00"));
    assert_eq!(dt.date, DAY);
    assert_eq!(dt.account_id, 1);

    assert_eq!(common.quantity, d("30"));
    assert_eq!(common.sale_amount_brl, d("330.00"));
    assert_eq!(common.cost_brl, d("240.00"));
    assert_eq!(common.amount_brl, d("90.00"));

    let holding = state.holding(1, Jurisdiction::Br).unwrap();
    assert_eq!(holding.quantity.value(), d("70"));
    assert_eq!(holding.total_cost_brl, d("560.00"));
    assert_eq!(holding.avg_price_brl, d("8.00"));
    assert_eq!(state.position(1, 1).unwrap().quantity.value(), d("70"));
}

/// Pure day trade with costs. Buy 100 at 20.00 (cost 1.00); sell 100 at 21.00 (cost 1.00).
/// Result: (2100.00 − 1.00) − (2000.00 + 1.00) = 98.00. Nothing is left in the position.
#[test]
fn pure_day_trade_with_costs() {
    let (accounts, assets) = world();
    let entries = vec![
        trade(1, 1, DAY, 30, EntryType::Buy, 1, "100", "20.00", "1.00"),
        trade(2, 1, DAY, 50, EntryType::Sell, 1, "100", "21.00", "1.00"),
    ];
    let state = reprocess_ledger(&entries, &accounts, &assets, None).unwrap();

    assert_eq!(state.realized_gains.len(), 1);
    let dt = &state.realized_gains[0];
    assert!(dt.day_trade);
    assert_eq!(dt.quantity, d("100"));
    assert_eq!(dt.sale_amount_brl, d("2100.00"));
    assert_eq!(dt.fees_brl, d("1.00"));
    assert_eq!(dt.cost_brl, d("2001.00"));
    assert_eq!(dt.amount_brl, d("98.00"));

    let holding = state.holding(1, Jurisdiction::Br).unwrap();
    assert!(holding.quantity.is_zero());
    assert_eq!(holding.total_cost_brl, d("0"));
    assert!(state.position(1, 1).unwrap().quantity.is_zero());
}

/// The purchase is larger than the sale. Buy 100 at 10.00 (cost 2.00); sell 50 at 12.00
/// (cost 1.50).
///
/// - Day trade: 50 matched. Purchase part: 1002.00 × 50/100 = 501.00.
///   Sale part: 600.00 − 1.50 = 598.50. Result: 97.50.
/// - The other 50 enter the average price: cost 501.00, 10.02 each.
#[test]
fn leftover_purchase_enters_the_average_price() {
    let (accounts, assets) = world();
    let entries = vec![
        trade(1, 1, DAY, 30, EntryType::Buy, 1, "100", "10.00", "2.00"),
        trade(2, 1, DAY, 50, EntryType::Sell, 1, "50", "12.00", "1.50"),
    ];
    let state = reprocess_ledger(&entries, &accounts, &assets, None).unwrap();

    assert_eq!(state.realized_gains.len(), 1);
    let dt = &state.realized_gains[0];
    assert!(dt.day_trade);
    assert_eq!(dt.cost_brl, d("501.00"));
    assert_eq!(dt.amount_brl, d("97.50"));

    let holding = state.holding(1, Jurisdiction::Br).unwrap();
    assert_eq!(holding.quantity.value(), d("50"));
    assert_eq!(holding.total_cost_brl, d("501.00"));
    assert_eq!(holding.avg_price_brl, d("10.02"));
}

/// Two purchases and two sales on the day, matched first with first.
///
/// Purchases: 30 at 10.00, then 50 at 11.00. Sales: 40 at 12.00, then 20 at 13.00.
///
/// - Sale 1 (40): 30 of purchase 1 (300.00) + 10 of purchase 2 (110.00) = 410.00.
///   Proceeds 480.00. Result 70.00.
/// - Sale 2 (20): 20 of purchase 2 (220.00). Proceeds 260.00. Result 40.00.
/// - Left: 20 of purchase 2, cost 220.00.
#[test]
fn entries_are_split_and_matched_first_with_first() {
    let (accounts, assets) = world();
    let entries = vec![
        trade(1, 1, DAY, 30, EntryType::Buy, 1, "30", "10.00", "0"),
        trade(2, 1, DAY, 31, EntryType::Buy, 1, "50", "11.00", "0"),
        trade(3, 1, DAY, 50, EntryType::Sell, 1, "40", "12.00", "0"),
        trade(4, 1, DAY, 51, EntryType::Sell, 1, "20", "13.00", "0"),
    ];
    let state = reprocess_ledger(&entries, &accounts, &assets, None).unwrap();

    assert_eq!(state.realized_gains.len(), 2);
    let s1 = state.realized_gain(3).unwrap();
    let s2 = state.realized_gain(4).unwrap();
    assert!(s1.day_trade && s2.day_trade);
    assert_eq!(s1.cost_brl, d("410.00"));
    assert_eq!(s1.amount_brl, d("70.00"));
    assert_eq!(s2.cost_brl, d("220.00"));
    assert_eq!(s2.amount_brl, d("40.00"));

    let holding = state.holding(1, Jurisdiction::Br).unwrap();
    assert_eq!(holding.quantity.value(), d("20"));
    assert_eq!(holding.total_cost_brl, d("220.00"));
}

/// The same asset bought at one institution and sold at another on the same day is not a
/// day trade.
///
/// Account 2 (institution 20) holds 100 at 8.00. On the day, account 1 (institution 10)
/// buys 100 at 10.00 and account 2 sells 100 at 11.00. Average price after the purchase:
/// 1800.00 / 200 = 9.00. Common gain: 1100.00 − 900.00 = 200.00.
#[test]
fn different_institutions_do_not_make_a_day_trade() {
    let (accounts, assets) = world();
    let entries = vec![
        trade(1, 2, BEFORE, 30, EntryType::Buy, 1, "100", "8.00", "0"),
        trade(2, 1, DAY, 30, EntryType::Buy, 1, "100", "10.00", "0"),
        trade(3, 2, DAY, 50, EntryType::Sell, 1, "100", "11.00", "0"),
    ];
    let state = reprocess_ledger(&entries, &accounts, &assets, None).unwrap();

    assert_eq!(state.realized_gains.len(), 1);
    let gain = &state.realized_gains[0];
    assert!(!gain.day_trade);
    assert_eq!(gain.cost_brl, d("900.00"));
    assert_eq!(gain.amount_brl, d("200.00"));
    let holding = state.holding(1, Jurisdiction::Br).unwrap();
    assert_eq!(holding.quantity.value(), d("100"));
    assert_eq!(holding.total_cost_brl, d("900.00"));
}

/// Two accounts of the same institution make a day trade.
///
/// Account 3 (institution 10) holds 100 at 8.00. On the day, account 1 (institution 10)
/// buys 100 at 10.00 and account 3 sells 100 at 11.00: day trade of 100.00, and the 100 at
/// 8.00 stay in the average price.
#[test]
fn two_accounts_of_one_institution_make_a_day_trade() {
    let (accounts, assets) = world();
    let entries = vec![
        trade(1, 3, BEFORE, 30, EntryType::Buy, 1, "100", "8.00", "0"),
        trade(2, 1, DAY, 30, EntryType::Buy, 1, "100", "10.00", "0"),
        trade(3, 3, DAY, 50, EntryType::Sell, 1, "100", "11.00", "0"),
    ];
    let state = reprocess_ledger(&entries, &accounts, &assets, None).unwrap();

    assert_eq!(state.realized_gains.len(), 1);
    let gain = &state.realized_gains[0];
    assert!(gain.day_trade);
    assert_eq!(gain.amount_brl, d("100.00"));
    let holding = state.holding(1, Jurisdiction::Br).unwrap();
    assert_eq!(holding.quantity.value(), d("100"));
    assert_eq!(holding.total_cost_brl, d("800.00"));
    assert_eq!(state.position(1, 1).unwrap().quantity.value(), d("100"));
    assert!(state.position(3, 1).unwrap().quantity.is_zero());
}

/// FIIs are matched like shares.
#[test]
fn fii_same_day_trade_is_a_day_trade() {
    let (accounts, assets) = world();
    let entries = vec![
        trade(1, 1, DAY, 30, EntryType::Buy, 2, "10", "100.00", "0"),
        trade(2, 1, DAY, 50, EntryType::Sell, 2, "10", "101.00", "0"),
    ];
    let state = reprocess_ledger(&entries, &accounts, &assets, None).unwrap();
    assert!(state.realized_gains[0].day_trade);
    assert_eq!(state.realized_gains[0].amount_brl, d("10.00"));
}

/// Crypto assets and foreign accounts are never matched: the sale leaves by the average
/// price, as before phase 7.
///
/// Position of 2 at 100.00; buy 2 at 200.00 and sell 2 at 250.00 on the same day.
/// Average price: 600.00 / 4 = 150.00. Gain: 500.00 − 300.00 = 200.00.
#[test]
fn crypto_and_foreign_accounts_are_not_matched() {
    let (accounts, assets) = world();
    for (account_id, asset_id) in [(1, 3), (4, 5)] {
        let entries = vec![
            trade(
                1,
                account_id,
                BEFORE,
                30,
                EntryType::Buy,
                asset_id,
                "2",
                "100.00",
                "0",
            ),
            trade(
                2,
                account_id,
                DAY,
                30,
                EntryType::Buy,
                asset_id,
                "2",
                "200.00",
                "0",
            ),
            trade(
                3,
                account_id,
                DAY,
                50,
                EntryType::Sell,
                asset_id,
                "2",
                "250.00",
                "0",
            ),
        ];
        let state = reprocess_ledger(&entries, &accounts, &assets, None).unwrap();
        assert_eq!(state.realized_gains.len(), 1);
        let gain = &state.realized_gains[0];
        assert!(!gain.day_trade);
        assert_eq!(gain.cost_brl, d("300.00"));
        assert_eq!(gain.amount_brl, d("200.00"));
    }
}

/// A fixed-income redemption records the lots it consumed, oldest first.
///
/// Lots: 10 at 100.00 on 2025-01-10, 10 at 110.00 on 2025-06-10. Redemption of 15 at 120.00:
/// 10 of the first lot (1000.00) and 5 of the second (550.00). Gain: 1800.00 − 1550.00 = 250.00.
#[test]
fn redemption_records_the_consumed_lots() {
    let (accounts, assets) = world();
    let entries = vec![
        trade(
            1,
            1,
            date(2025, 1, 10),
            30,
            EntryType::Buy,
            4,
            "10",
            "100.00",
            "0",
        ),
        trade(
            2,
            1,
            date(2025, 6, 10),
            30,
            EntryType::Buy,
            4,
            "10",
            "110.00",
            "0",
        ),
        trade(3, 1, DAY, 50, EntryType::Redemption, 4, "15", "120.00", "0"),
    ];
    let state = reprocess_ledger(&entries, &accounts, &assets, None).unwrap();

    let gain = state.realized_gain(3).unwrap();
    assert!(!gain.day_trade);
    assert_eq!(gain.amount_brl, d("250.00"));
    assert_eq!(gain.lots.len(), 2);
    assert_eq!(gain.lots[0].date, date(2025, 1, 10));
    assert_eq!(gain.lots[0].quantity, d("10"));
    assert_eq!(gain.lots[0].cost_brl, d("1000.00"));
    assert_eq!(gain.lots[1].date, date(2025, 6, 10));
    assert_eq!(gain.lots[1].quantity, d("5"));
    assert_eq!(gain.lots[1].cost_brl, d("550.00"));
}

/// Without a purchase and a sale of the same asset on the same day nothing is matched.
#[test]
fn sale_on_another_day_is_common() {
    let (accounts, assets) = world();
    let entries = vec![
        trade(1, 1, BEFORE, 30, EntryType::Buy, 1, "100", "8.00", "0"),
        trade(2, 1, DAY, 50, EntryType::Sell, 1, "40", "11.00", "0"),
    ];
    let state = reprocess_ledger(&entries, &accounts, &assets, None).unwrap();
    assert_eq!(state.realized_gains.len(), 1);
    assert!(!state.realized_gains[0].day_trade);
    assert_eq!(state.realized_gains[0].amount_brl, d("120.00"));
    assert_eq!(state.realized_gains[0].quantity, d("40"));
    assert_eq!(state.realized_gains[0].sale_amount_brl, d("440.00"));
}
