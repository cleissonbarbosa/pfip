//! Phase 8 hand-checked cases of the network fee paid in the asset itself
//! (`docs/roadmap/especificacoes/fase-8-conexoes-automaticas.md`, section 2.5).
//!
//! Hand check, written before the implementation:
//!
//! - position of 2 ETH bought for 20,000.00 in total: average price 20,000.00 / 2 = 10,000.00;
//! - a fee of 0.01 ETH: quantity 2 − 0.01 = 1.99; the cost leaves in the same proportion,
//!   0.01 × 10,000.00 = 100.00, so the total cost is 20,000.00 − 100.00 = 19,900.00;
//! - average price 19,900.00 / 1.99 = 10,000.00, unchanged; no sale, no realized result.
//!
//! All values are fictitious.

use std::collections::BTreeMap;

use jiff::civil::{Date, date};
use pfip_domain::{
    Account, AccountKind, AccountStatus, Asset, AssetKind, AssetStatus, Currency, DomainErrorCode,
    EntrySource, EntryType, Jurisdiction, LedgerEntry, NewLedgerEntry, TrackingMode,
    reprocess_ledger, validate_entry,
};
use proptest::prelude::*;
use rust_decimal::Decimal;
use serde_json::json;

const WALLET: i64 = 1;
const OTHER_WALLET: i64 = 2;
const ETH: i64 = 10;
const USDC: i64 = 11;
const STOCK: i64 = 12;

fn d(s: &str) -> Decimal {
    Decimal::from_str_exact(s).expect("valid test decimal")
}

fn account(id: i64) -> Account {
    Account {
        id,
        institution_id: 100 + id,
        name: format!("Carteira {id}"),
        kind: AccountKind::CryptoWallet,
        tracking_mode: TrackingMode::Ledger,
        jurisdiction: Jurisdiction::Br,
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

fn asset(id: i64, kind: AssetKind, symbol: &str) -> Asset {
    Asset {
        id,
        kind,
        symbol: Some(symbol.to_string()),
        name: format!("Ativo {symbol}"),
        currency: Currency::brl(),
        identifiers: json!({}),
        terms: json!({}),
        reserved: false,
        price_source: None,
        status: AssetStatus::Active,
        created_at: "2026-01-01T00:00:00Z".to_string(),
        updated_at: "2026-01-01T00:00:00Z".to_string(),
    }
}

fn world() -> (BTreeMap<i64, Account>, BTreeMap<i64, Asset>) {
    let accounts = BTreeMap::from([
        (WALLET, account(WALLET)),
        (OTHER_WALLET, account(OTHER_WALLET)),
    ]);
    let assets = BTreeMap::from([
        (ETH, asset(ETH, AssetKind::Crypto, "ETH")),
        (USDC, asset(USDC, AssetKind::Stablecoin, "USDC")),
        (STOCK, asset(STOCK, AssetKind::StockBr, "AAAA3")),
    ]);
    (accounts, assets)
}

fn blank(id: i64, account_id: i64, on: Date, entry_type: EntryType, sequence: i64) -> LedgerEntry {
    LedgerEntry {
        id,
        account_id,
        date: on,
        settlement_date: None,
        sequence,
        entry_type,
        asset_id: None,
        quantity: None,
        unit_price: None,
        gross_amount: None,
        fees: None,
        tax_withheld: None,
        net_amount: Decimal::ZERO,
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

fn buy(id: i64, account_id: i64, on: Date, asset_id: i64, qty: &str, price: &str) -> LedgerEntry {
    let mut e = blank(id, account_id, on, EntryType::Buy, 30);
    e.asset_id = Some(asset_id);
    e.quantity = Some(d(qty));
    e.unit_price = Some(d(price));
    e.gross_amount = Some(d(qty) * d(price));
    e.net_amount = d(qty) * d(price);
    e
}

fn sell(id: i64, account_id: i64, on: Date, asset_id: i64, qty: &str, price: &str) -> LedgerEntry {
    let mut e = buy(id, account_id, on, asset_id, qty, price);
    e.entry_type = EntryType::Sell;
    e.sequence = 50;
    e
}

fn fee_in_kind(id: i64, account_id: i64, on: Date, asset_id: i64, qty: &str) -> LedgerEntry {
    let mut e = blank(id, account_id, on, EntryType::Fee, 60);
    e.asset_id = Some(asset_id);
    e.quantity = Some(d(qty));
    e
}

fn cash_fee(id: i64, account_id: i64, on: Date, amount: &str) -> LedgerEntry {
    let mut e = blank(id, account_id, on, EntryType::Fee, 60);
    e.net_amount = d(amount);
    e
}

// ---------------------------------------------------------------------------
// Reprocessing
// ---------------------------------------------------------------------------

#[test]
fn fee_in_kind_reduces_quantity_and_cost_keeping_the_average_price() {
    let (accounts, assets) = world();
    let entries = vec![
        buy(1, WALLET, date(2026, 3, 2), ETH, "2", "10000.00"),
        fee_in_kind(2, WALLET, date(2026, 3, 5), ETH, "0.01"),
    ];
    let state = reprocess_ledger(&entries, &accounts, &assets, None).expect("reprocess");

    assert_eq!(
        state.position(WALLET, ETH).unwrap().quantity.value(),
        d("1.99")
    );
    let holding = state.holding(ETH, Jurisdiction::Br).unwrap();
    assert_eq!(holding.quantity.value(), d("1.99"));
    assert_eq!(holding.total_cost, d("19900.00"));
    assert_eq!(holding.avg_price, d("10000.00"));
    assert_eq!(holding.total_cost_brl, d("19900.00"));
    assert_eq!(holding.avg_price_brl, d("10000.00"));
    assert!(state.realized_gains.is_empty(), "a fee is not a sale");
}

/// The market value in `gross_amount` is only information: it changes nothing.
#[test]
fn gross_amount_of_a_fee_in_kind_is_information_only() {
    let (accounts, assets) = world();
    let mut fee = fee_in_kind(2, WALLET, date(2026, 3, 5), ETH, "0.01");
    fee.gross_amount = Some(d("130.00"));
    let entries = vec![buy(1, WALLET, date(2026, 3, 2), ETH, "2", "10000.00"), fee];
    let state = reprocess_ledger(&entries, &accounts, &assets, None).expect("reprocess");
    let holding = state.holding(ETH, Jurisdiction::Br).unwrap();
    assert_eq!(holding.total_cost, d("19900.00"));
    assert!(state.realized_gains.is_empty());
}

/// A later sale uses the average price left by the fee: 1 ETH sold at 12,000.00 with an
/// average of 10,000.00 gives 2,000.00. 0.99 ETH stay, at 9,900.00.
#[test]
fn sale_after_a_fee_in_kind_uses_the_unchanged_average_price() {
    let (accounts, assets) = world();
    let entries = vec![
        buy(1, WALLET, date(2026, 3, 2), ETH, "2", "10000.00"),
        fee_in_kind(2, WALLET, date(2026, 3, 5), ETH, "0.01"),
        sell(3, WALLET, date(2026, 3, 10), ETH, "1", "12000.00"),
    ];
    let state = reprocess_ledger(&entries, &accounts, &assets, None).expect("reprocess");
    let gain = state.realized_gain(3).expect("the sale has a result");
    assert_eq!(gain.cost, d("10000.00"));
    assert_eq!(gain.amount, d("2000.00"));
    assert_eq!(state.realized_gains.len(), 1);
    let holding = state.holding(ETH, Jurisdiction::Br).unwrap();
    assert_eq!(holding.quantity.value(), d("0.99"));
    assert_eq!(holding.total_cost, d("9900.00"));
}

/// The whole position paid as fee: quantity and cost go to zero.
#[test]
fn fee_in_kind_of_the_whole_position_zeroes_it() {
    let (accounts, assets) = world();
    let entries = vec![
        buy(1, WALLET, date(2026, 3, 2), USDC, "5", "5.00"),
        fee_in_kind(2, WALLET, date(2026, 3, 5), USDC, "5"),
    ];
    let state = reprocess_ledger(&entries, &accounts, &assets, None).expect("reprocess");
    assert_eq!(
        state.position(WALLET, USDC).unwrap().quantity.value(),
        Decimal::ZERO
    );
    let holding = state.holding(USDC, Jurisdiction::Br).unwrap();
    assert_eq!(holding.total_cost, Decimal::ZERO);
}

/// The fee is charged in the account that paid it; the other account keeps its units.
/// The average cost is per asset and jurisdiction: 1 ETH at 10,000.00 in each wallet,
/// a fee of 0.5 ETH in the first → 1.5 ETH and 15,000.00 in all.
#[test]
fn fee_in_kind_is_charged_in_its_account() {
    let (accounts, assets) = world();
    let entries = vec![
        buy(1, WALLET, date(2026, 3, 2), ETH, "1", "10000.00"),
        buy(2, OTHER_WALLET, date(2026, 3, 2), ETH, "1", "10000.00"),
        fee_in_kind(3, WALLET, date(2026, 3, 5), ETH, "0.5"),
    ];
    let state = reprocess_ledger(&entries, &accounts, &assets, None).expect("reprocess");
    assert_eq!(
        state.position(WALLET, ETH).unwrap().quantity.value(),
        d("0.5")
    );
    assert_eq!(
        state.position(OTHER_WALLET, ETH).unwrap().quantity.value(),
        d("1")
    );
    let holding = state.holding(ETH, Jurisdiction::Br).unwrap();
    assert_eq!(holding.quantity.value(), d("1.5"));
    assert_eq!(holding.total_cost, d("15000.00"));
    assert_eq!(holding.avg_price, d("10000.00"));
}

/// More than the account holds: the same error as a sale without position.
#[test]
fn fee_in_kind_beyond_the_position_is_refused() {
    let (accounts, assets) = world();
    let entries = vec![
        buy(1, WALLET, date(2026, 3, 2), ETH, "0.005", "10000.00"),
        fee_in_kind(2, WALLET, date(2026, 3, 5), ETH, "0.01"),
    ];
    let err = reprocess_ledger(&entries, &accounts, &assets, None).unwrap_err();
    assert_eq!(err.code, DomainErrorCode::InsufficientPosition);
}

/// A fee in money keeps today's behaviour: no position changes.
#[test]
fn fee_in_money_changes_no_position() {
    let (accounts, assets) = world();
    let entries = vec![
        buy(1, WALLET, date(2026, 3, 2), ETH, "2", "10000.00"),
        cash_fee(2, WALLET, date(2026, 3, 5), "15.00"),
    ];
    let with_fee = reprocess_ledger(&entries, &accounts, &assets, None).expect("reprocess");
    let without = reprocess_ledger(&entries[..1], &accounts, &assets, None).expect("reprocess");
    assert_eq!(with_fee, without);
}

/// A quantity on a fee of an asset that does not accept the fee in kind (never accepted by
/// the validation) changes no position, as before phase 8.
#[test]
fn legacy_fee_with_quantity_on_a_stock_changes_no_position() {
    let (accounts, assets) = world();
    let mut legacy = fee_in_kind(2, WALLET, date(2026, 3, 5), STOCK, "1");
    legacy.net_amount = d("10.00");
    let entries = vec![
        buy(1, WALLET, date(2026, 3, 2), STOCK, "10", "20.00"),
        legacy,
    ];
    let with_fee = reprocess_ledger(&entries, &accounts, &assets, None).expect("reprocess");
    let without = reprocess_ledger(&entries[..1], &accounts, &assets, None).expect("reprocess");
    assert_eq!(with_fee, without);
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

fn new_fee(asset_id: Option<i64>, quantity: Option<&str>, net: &str) -> NewLedgerEntry {
    NewLedgerEntry {
        account_id: WALLET,
        date: date(2026, 3, 5),
        settlement_date: None,
        entry_type: EntryType::Fee,
        asset_id,
        quantity: quantity.map(d),
        unit_price: None,
        gross_amount: None,
        fees: None,
        tax_withheld: None,
        net_amount: d(net),
        currency: Currency::brl(),
        fx_rate: None,
        counterpart_account_id: None,
        related_entry_id: None,
        external_id: None,
        source: EntrySource::Ai,
        notes: None,
    }
}

fn validate(entry: &NewLedgerEntry) -> Result<(), pfip_domain::DomainError> {
    let (accounts, assets) = world();
    validate_entry(
        entry,
        &accounts[&WALLET],
        entry.asset_id.and_then(|id| assets.get(&id)),
        date(2026, 12, 10),
    )
}

#[test]
fn fee_in_kind_on_crypto_and_stablecoin_is_accepted() {
    validate(&new_fee(Some(ETH), Some("0.0021"), "0")).expect("ETH fee in kind");
    validate(&new_fee(Some(USDC), Some("0.5"), "0")).expect("USDC fee in kind");
    let mut with_value = new_fee(Some(ETH), Some("0.01"), "0");
    with_value.unit_price = Some(d("13000.00"));
    with_value.gross_amount = Some(d("130.00"));
    validate(&with_value).expect("market value for information");
}

#[test]
fn fee_in_money_is_unchanged() {
    validate(&new_fee(None, None, "15.00")).expect("cash fee");
    let err = validate(&new_fee(None, None, "0")).unwrap_err();
    assert_eq!(err.code, DomainErrorCode::ValidationFailed);
    assert_eq!(err.field.as_deref(), Some("net_amount"));
}

#[test]
fn asset_and_quantity_go_together() {
    let err = validate(&new_fee(Some(ETH), None, "0")).unwrap_err();
    assert_eq!(err.code, DomainErrorCode::ValidationFailed);
    assert_eq!(err.field.as_deref(), Some("quantity"));

    let err = validate(&new_fee(None, Some("0.01"), "0")).unwrap_err();
    assert_eq!(err.code, DomainErrorCode::ValidationFailed);
    assert_eq!(err.field.as_deref(), Some("asset_id"));
}

#[test]
fn fee_in_kind_quantity_must_be_positive() {
    let err = validate(&new_fee(Some(ETH), Some("0"), "0")).unwrap_err();
    assert_eq!(err.code, DomainErrorCode::ValidationFailed);
    assert_eq!(err.field.as_deref(), Some("quantity"));
    let err = validate(&new_fee(Some(ETH), Some("-0.01"), "0")).unwrap_err();
    assert_eq!(err.field.as_deref(), Some("quantity"));
}

#[test]
fn fee_in_kind_on_other_asset_kinds_is_not_supported() {
    let err = validate(&new_fee(Some(STOCK), Some("1"), "0")).unwrap_err();
    assert_eq!(err.code, DomainErrorCode::NotSupported);
    assert_eq!(err.field.as_deref(), Some("asset_id"));
}

#[test]
fn fee_in_kind_moves_no_money() {
    let err = validate(&new_fee(Some(ETH), Some("0.01"), "130.00")).unwrap_err();
    assert_eq!(err.code, DomainErrorCode::ValidationFailed);
    assert_eq!(err.field.as_deref(), Some("net_amount"));
}

#[test]
fn fee_in_kind_market_value_must_be_coherent() {
    let mut entry = new_fee(Some(ETH), Some("0.01"), "0");
    entry.unit_price = Some(d("13000.00"));
    entry.gross_amount = Some(d("150.00"));
    let err = validate(&entry).unwrap_err();
    assert_eq!(err.field.as_deref(), Some("gross_amount"));
}

#[test]
fn fee_in_kind_with_an_unknown_asset_is_not_found() {
    let (accounts, _) = world();
    let entry = new_fee(Some(999), Some("0.01"), "0");
    let err = validate_entry(&entry, &accounts[&WALLET], None, date(2026, 12, 10)).unwrap_err();
    assert_eq!(err.code, DomainErrorCode::NotFound);
}

// ---------------------------------------------------------------------------
// Properties
// ---------------------------------------------------------------------------

fn units(max: i64) -> impl Strategy<Value = Decimal> {
    (1_i64..max, 0_u32..4).prop_map(|(u, scale)| Decimal::new(u, scale))
}

proptest! {
    /// Fees in money, with or without an asset of another kind, never change positions,
    /// holdings, lots or results: reprocessing without them gives the same state.
    #[test]
    fn fees_without_in_kind_effect_change_nothing(
        buys in prop::collection::vec((0_usize..3, units(10_000), units(100_000)), 1..6),
        fees in prop::collection::vec((0_usize..3, units(1_000), any::<bool>()), 0..6),
        sell_part in 0_u32..100,
    ) {
        let (accounts, assets) = world();
        let asset_ids = [ETH, USDC, STOCK];
        let mut entries = Vec::new();
        let mut id = 0;
        for (i, (asset, qty, price)) in buys.iter().enumerate() {
            id += 1;
            let mut e = buy(id, WALLET, date(2026, 1, 2), asset_ids[*asset], "1", "1");
            e.quantity = Some(*qty);
            e.unit_price = Some(*price);
            e.gross_amount = Some(*qty * *price);
            e.net_amount = *qty * *price;
            e.date = date(2026, 1, 2 + i as i8);
            entries.push(e);
        }
        // A partial sale of the first purchase, so results exist too.
        let first = &buys[0];
        let sold = first.1 * Decimal::new(i64::from(sell_part), 2);
        if sold > Decimal::ZERO {
            id += 1;
            let mut e = sell(id, WALLET, date(2026, 2, 1), asset_ids[first.0], "1", "1");
            e.quantity = Some(sold);
            e.unit_price = Some(first.2);
            e.gross_amount = Some(sold * first.2);
            e.net_amount = sold * first.2;
            entries.push(e);
        }
        let base = entries.clone();
        for (asset, amount, with_asset) in &fees {
            id += 1;
            let mut e = cash_fee(id, WALLET, date(2026, 1, 20), "1");
            e.net_amount = *amount;
            if *with_asset {
                // An asset without quantity, or a quantity on a stock: no in-kind effect.
                e.asset_id = Some(asset_ids[*asset]);
                if asset_ids[*asset] == STOCK {
                    e.quantity = Some(Decimal::ONE);
                }
            }
            entries.push(e);
        }
        let with_fees = reprocess_ledger(&entries, &accounts, &assets, None).expect("reprocess");
        let without = reprocess_ledger(&base, &accounts, &assets, None).expect("reprocess");
        prop_assert_eq!(with_fees, without);
    }

    /// A fee in kind keeps the average price, takes exactly its quantity out, and never
    /// creates a realized result.
    #[test]
    fn fee_in_kind_keeps_the_average_price(
        qty in units(100_000),
        price in units(1_000_000),
        fee_share in 1_u32..100,
    ) {
        let (accounts, assets) = world();
        let fee_qty = (qty * Decimal::new(i64::from(fee_share), 2)).round_dp(8);
        prop_assume!(fee_qty > Decimal::ZERO && fee_qty <= qty);
        let mut purchase = buy(1, WALLET, date(2026, 1, 2), ETH, "1", "1");
        purchase.quantity = Some(qty);
        purchase.unit_price = Some(price);
        purchase.gross_amount = Some(qty * price);
        purchase.net_amount = qty * price;
        let mut fee = fee_in_kind(2, WALLET, date(2026, 1, 3), ETH, "1");
        fee.quantity = Some(fee_qty);

        let before = reprocess_ledger(std::slice::from_ref(&purchase), &accounts, &assets, None)
            .expect("reprocess");
        let after = reprocess_ledger(&[purchase, fee], &accounts, &assets, None).expect("reprocess");
        let h0 = before.holding(ETH, Jurisdiction::Br).unwrap();
        let h1 = after.holding(ETH, Jurisdiction::Br).unwrap();
        prop_assert_eq!(h1.quantity.value(), h0.quantity.value() - fee_qty);
        prop_assert!(after.realized_gains.is_empty());
        if h1.quantity.value() > Decimal::ZERO {
            prop_assert_eq!(h1.avg_price.round_dp(12), h0.avg_price.round_dp(12));
        }
    }
}
