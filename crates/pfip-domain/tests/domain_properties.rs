use std::collections::BTreeMap;

use jiff::civil::{Date, date};
use pfip_domain::{
    Account, AccountKind, AccountStatus, Asset, AssetKind, AssetStatus, Currency, EntrySource,
    EntryType, Jurisdiction, LedgerEntry, Quantity, TrackingMode, canonical_decimal,
    parse_canonical_decimal, reprocess_ledger,
};
use proptest::prelude::*;
use rust_decimal::Decimal;
use serde_json::json;

fn mk_account(id: i64, jurisdiction: Jurisdiction) -> Account {
    Account {
        id,
        institution_id: id,
        name: format!("Conta {id}"),
        kind: AccountKind::Brokerage,
        tracking_mode: TrackingMode::Ledger,
        jurisdiction,
        currency: Currency::brl(),
        status: AccountStatus::Active,
        history_complete_since: Some(date(2020, 1, 1)),
        synthetic_asset_id: None,
        external_refs: json!({}),
        notes: None,
        created_at: "2026-01-01T00:00:00Z".to_string(),
        updated_at: "2026-01-01T00:00:00Z".to_string(),
    }
}

fn mk_asset(id: i64) -> Asset {
    Asset {
        id,
        kind: AssetKind::StockBr,
        symbol: Some(format!("TST{id}")),
        name: format!("Ativo Teste {id}"),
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

#[allow(clippy::too_many_arguments)]
fn mk_trade_entry(
    id: i64,
    account_id: i64,
    entry_date: Date,
    sequence: i64,
    entry_type: EntryType,
    asset_id: i64,
    qty: Decimal,
    price: Decimal,
    fees: Decimal,
) -> LedgerEntry {
    let gross = qty * price;
    let net = match entry_type {
        EntryType::Buy => gross + fees,
        EntryType::Sell => gross - fees,
        _ => Decimal::ZERO,
    };
    LedgerEntry {
        id,
        account_id,
        date: entry_date,
        settlement_date: None,
        sequence,
        entry_type,
        asset_id: Some(asset_id),
        quantity: Some(qty),
        unit_price: Some(price),
        gross_amount: Some(gross),
        fees: Some(fees),
        tax_withheld: None,
        net_amount: net,
        currency: Currency::brl(),
        fx_rate: None,
        counterpart_account_id: None,
        related_entry_id: None,
        external_id: None,
        fingerprint: format!("prop-fp-{id}"),
        source: EntrySource::Manual,
        notes: None,
        created_by: "proptest".to_string(),
        created_at: "2026-01-01T00:00:00Z".to_string(),
        voided_at: None,
        voided_by: None,
        void_reason: None,
    }
}

/// Generates a valid sequence of buys and sells across accounts 1 and 2 (both `br`)
/// where sells never exceed the account's current position.
fn valid_trade_sequence_strategy() -> impl Strategy<Value = Vec<LedgerEntry>> {
    proptest::collection::vec(
        (
            1i64..=2,        // account_id
            any::<bool>(),   // is_buy
            1i64..=500,      // quantity (whole units)
            100i64..=20_000, // price in cents (1.00 .. 200.00)
            0i64..=500,      // fees in cents (0.00 .. 5.00)
        ),
        1..=25,
    )
    .prop_map(|ops| {
        let mut entries = Vec::new();
        let mut acct_qty = BTreeMap::<i64, i64>::new();
        let mut next_id = 1i64;
        let base_date = date(2026, 1, 1);

        for (day_offset, (acct_id, is_buy, raw_qty, price_cents, fee_cents)) in
            ops.into_iter().enumerate()
        {
            let entry_date = base_date
                .checked_add(jiff::Span::new().days(day_offset as i64))
                .unwrap();
            let current = *acct_qty.get(&acct_id).unwrap_or(&0);
            let price = Decimal::new(price_cents, 2);
            let fees = Decimal::new(fee_cents, 2);

            if is_buy || current == 0 {
                let qty = Decimal::from(raw_qty);
                *acct_qty.entry(acct_id).or_insert(0) += raw_qty;
                entries.push(mk_trade_entry(
                    next_id,
                    acct_id,
                    entry_date,
                    1,
                    EntryType::Buy,
                    10,
                    qty,
                    price,
                    fees,
                ));
                next_id += 1;
            } else {
                let sell_qty_i64 = ((raw_qty - 1) % current) + 1;
                let qty = Decimal::from(sell_qty_i64);
                let gross = qty * price;
                let capped_fees = fees.min(gross);
                *acct_qty.entry(acct_id).or_insert(0) -= sell_qty_i64;
                entries.push(mk_trade_entry(
                    next_id,
                    acct_id,
                    entry_date,
                    1,
                    EntryType::Sell,
                    10,
                    qty,
                    price,
                    capped_fees,
                ));
                next_id += 1;
            }
        }
        entries
    })
}

fn setup_two_br_accounts() -> (BTreeMap<i64, Account>, BTreeMap<i64, Asset>) {
    let mut accounts = BTreeMap::new();
    accounts.insert(1, mk_account(1, Jurisdiction::Br));
    accounts.insert(2, mk_account(2, Jurisdiction::Br));
    let mut assets = BTreeMap::new();
    assets.insert(10, mk_asset(10));
    (accounts, assets)
}

/// Like [`valid_trade_sequence_strategy`], but packs five operations into each day, with the
/// purchases of a day ordered before its sales, so same-day purchases and sales happen.
fn same_day_trade_sequence_strategy() -> impl Strategy<Value = Vec<LedgerEntry>> {
    valid_trade_sequence_strategy().prop_map(|mut entries| {
        let base_date = date(2026, 1, 1);
        for (index, entry) in entries.iter_mut().enumerate() {
            entry.date = base_date
                .checked_add(jiff::Span::new().days((index / 5) as i64))
                .unwrap();
            entry.sequence = if entry.entry_type == EntryType::Buy {
                30
            } else {
                50
            };
        }
        entries
    })
}

proptest! {
    /// Property 1: Reprocessing twice (even with reversed input order) yields identical state.
    #[test]
    fn prop_reprocess_determinism(entries in valid_trade_sequence_strategy()) {
        let (accounts, assets) = setup_two_br_accounts();
        let state_a = reprocess_ledger(&entries, &accounts, &assets, None).unwrap();

        let mut reversed = entries.clone();
        reversed.reverse();
        let state_b = reprocess_ledger(&reversed, &accounts, &assets, None).unwrap();

        prop_assert_eq!(state_a, state_b);
    }

    /// Property 2: Sum of per-account positions == holding quantity per jurisdiction.
    #[test]
    fn prop_positions_sum_equals_holding_quantity(entries in valid_trade_sequence_strategy()) {
        let (accounts, assets) = setup_two_br_accounts();
        let state = reprocess_ledger(&entries, &accounts, &assets, None).unwrap();

        let sum_positions: Decimal = state
            .positions
            .iter()
            .filter(|p| p.asset_id == 10 && accounts[&p.account_id].jurisdiction == Jurisdiction::Br)
            .map(|p| p.quantity.value())
            .sum();

        let holding_qty = state
            .holding(10, Jurisdiction::Br)
            .map(|h| h.quantity.value())
            .unwrap_or(Decimal::ZERO);

        prop_assert_eq!(sum_positions, holding_qty);
    }

    /// Property 3: Position, holding, and lot quantities never go negative for accepted entries.
    #[test]
    fn prop_position_never_negative_for_accepted_entries(entries in valid_trade_sequence_strategy()) {
        let (accounts, assets) = setup_two_br_accounts();
        let state = reprocess_ledger(&entries, &accounts, &assets, None).unwrap();

        for pos in &state.positions {
            prop_assert!(!pos.quantity.is_negative());
        }
        for holding in &state.holdings {
            prop_assert!(!holding.quantity.is_negative());
        }
        for lot in &state.lots {
            prop_assert!(!lot.remaining_quantity.is_negative());
        }
    }

    /// Property 4: Transfer between two accounts in the same jurisdiction preserves holding total cost.
    #[test]
    fn prop_transfer_same_jurisdiction_preserves_holding_cost(
        buy_qty in 2i64..=1000,
        price_cents in 100i64..=50_000,
        fee_cents in 0i64..=1_000,
        transfer_frac in 1i64..=100,
    ) {
        let (accounts, assets) = setup_two_br_accounts();
        let price = Decimal::new(price_cents, 2);
        let fees = Decimal::new(fee_cents, 2);
        let buy = mk_trade_entry(
            1,
            1,
            date(2026, 1, 10),
            1,
            EntryType::Buy,
            10,
            Decimal::from(buy_qty),
            price,
            fees,
        );

        let before = reprocess_ledger(std::slice::from_ref(&buy), &accounts, &assets, None).unwrap();
        let holding_before = before.holding(10, Jurisdiction::Br).unwrap().clone();

        let xfer_qty = ((transfer_frac - 1) % buy_qty) + 1;
        let mut tx_out = mk_trade_entry(
            2,
            1,
            date(2026, 2, 10),
            1,
            EntryType::TransferOut,
            10,
            Decimal::from(xfer_qty),
            Decimal::ZERO,
            Decimal::ZERO,
        );
        tx_out.unit_price = None;
        tx_out.gross_amount = None;
        tx_out.fees = None;
        tx_out.counterpart_account_id = Some(2);

        let mut tx_in = mk_trade_entry(
            3,
            2,
            date(2026, 2, 10),
            1,
            EntryType::TransferIn,
            10,
            Decimal::from(xfer_qty),
            Decimal::ZERO,
            Decimal::ZERO,
        );
        tx_in.unit_price = None;
        tx_in.gross_amount = None;
        tx_in.fees = None;
        tx_in.counterpart_account_id = Some(1);
        tx_in.related_entry_id = Some(2);

        let after = reprocess_ledger(&[buy, tx_out, tx_in], &accounts, &assets, None).unwrap();
        let holding_after = after.holding(10, Jurisdiction::Br).unwrap();

        prop_assert_eq!(holding_before.quantity, holding_after.quantity);
        prop_assert_eq!(holding_before.total_cost, holding_after.total_cost);
        prop_assert_eq!(holding_before.avg_price, holding_after.avg_price);
        prop_assert_eq!(holding_before.total_cost_brl, holding_after.total_cost_brl);
        prop_assert_eq!(holding_before.avg_price_brl, holding_after.avg_price_brl);
        prop_assert_eq!(
            after.position(1, 10).unwrap().quantity,
            Quantity::new(Decimal::from(buy_qty - xfer_qty))
        );
        prop_assert_eq!(
            after.position(2, 10).unwrap().quantity,
            Quantity::new(Decimal::from(xfer_qty))
        );
    }

    /// Property 5: Voiding an entry and reprocessing equals never recording it.
    #[test]
    fn prop_voiding_entry_equals_never_recording_it(
        base_entries in valid_trade_sequence_strategy(),
        extra_qty in 1i64..=200,
        extra_price_cents in 100i64..=10_000,
    ) {
        let (accounts, assets) = setup_two_br_accounts();
        let expected = reprocess_ledger(&base_entries, &accounts, &assets, None).unwrap();

        let mut with_voided = base_entries;
        let next_id = with_voided.iter().map(|e| e.id).max().unwrap_or(0) + 1;
        let mut extra = mk_trade_entry(
            next_id,
            1,
            date(2026, 6, 1),
            1,
            EntryType::Buy,
            10,
            Decimal::from(extra_qty),
            Decimal::new(extra_price_cents, 2),
            Decimal::ZERO,
        );
        extra.voided_at = Some("2026-06-02T12:00:00Z".to_string());
        extra.voided_by = Some("proptest".to_string());
        extra.void_reason = Some("Lançamento duplicado".to_string());
        with_voided.push(extra);

        let actual = reprocess_ledger(&with_voided, &accounts, &assets, None).unwrap();
        prop_assert_eq!(expected, actual);
    }

    /// Property 6: Canonical decimal round-trip formatting/parsing is lossless.
    #[test]
    fn prop_canonical_decimal_roundtrip_lossless(
        mantissa in -9_999_999_999_999_999i64..=9_999_999_999_999_999i64,
        scale in 0u32..=18u32,
    ) {
        let val = Decimal::new(mantissa, scale);
        let formatted = canonical_decimal(val);

        // Must never contain scientific notation, whitespace, or thousands separator
        prop_assert!(!formatted.contains('e') && !formatted.contains('E'));
        prop_assert!(!formatted.contains(','));
        prop_assert!(!formatted.contains(' '));
        // Negative zero must normalize to "0"
        if val.is_zero() {
            prop_assert_eq!(formatted.as_str(), "0");
        }
        // No trailing fractional zeros
        if formatted.contains('.') {
            prop_assert!(!formatted.ends_with('0'));
            prop_assert!(!formatted.ends_with('.'));
        }

        let parsed = parse_canonical_decimal(&formatted).unwrap();
        prop_assert_eq!(parsed, val);
        prop_assert_eq!(canonical_decimal(parsed), formatted);
    }

    /// Property 7 (phase 7): without a purchase and a sale of the same asset on the same day,
    /// nothing is day trade, and holdings and gains match a plain average-cost fold.
    #[test]
    fn prop_without_same_day_trades_average_cost_is_unchanged(
        entries in valid_trade_sequence_strategy(),
    ) {
        let (accounts, assets) = setup_two_br_accounts();
        let state = reprocess_ledger(&entries, &accounts, &assets, None).unwrap();

        let mut qty = Decimal::ZERO;
        let mut cost = Decimal::ZERO;
        let mut gains = BTreeMap::new();
        for entry in &entries {
            let q = entry.quantity.unwrap();
            let gross = entry.gross_amount.unwrap();
            let fees = entry.fees.unwrap();
            if entry.entry_type == EntryType::Buy {
                qty += q;
                cost += gross + fees;
            } else {
                let removed = if q >= qty { cost } else { q * (cost / qty) };
                qty -= q;
                cost = if qty.is_zero() { Decimal::ZERO } else { (cost - removed).max(Decimal::ZERO) };
                gains.insert(entry.id, gross - fees - removed);
            }
        }

        prop_assert!(state.realized_gains.iter().all(|g| !g.day_trade));
        prop_assert_eq!(state.realized_gains.len(), gains.len());
        for gain in &state.realized_gains {
            prop_assert_eq!(gain.amount_brl, gains[&gain.entry_id]);
        }
        let holding = state.holding(10, Jurisdiction::Br).unwrap();
        prop_assert_eq!(holding.quantity.value(), qty);
        prop_assert_eq!(holding.total_cost_brl, cost);
    }

    /// Property 8 (phase 7): with same-day purchases and sales, the day-trade and common
    /// parts of every sale add up to the sale, and no cost is created or lost: purchases,
    /// minus net sale proceeds, plus results, equal the cost left in the holding.
    #[test]
    fn prop_day_trade_split_conserves_quantity_and_cost(
        entries in same_day_trade_sequence_strategy(),
    ) {
        let (accounts, assets) = setup_two_br_accounts();
        let state = reprocess_ledger(&entries, &accounts, &assets, None).unwrap();
        let tolerance = Decimal::new(1, 9);

        let mut bought = Decimal::ZERO;
        let mut sold_net = Decimal::ZERO;
        for entry in &entries {
            let gross = entry.gross_amount.unwrap();
            let fees = entry.fees.unwrap();
            if entry.entry_type == EntryType::Buy {
                bought += gross + fees;
            } else {
                sold_net += gross - fees;
                let parts: Vec<_> = state
                    .realized_gains
                    .iter()
                    .filter(|g| g.entry_id == entry.id)
                    .collect();
                let part_qty: Decimal = parts.iter().map(|g| g.quantity).sum();
                let part_sale: Decimal = parts.iter().map(|g| g.sale_amount_brl).sum();
                let part_fees: Decimal = parts.iter().map(|g| g.fees_brl).sum();
                prop_assert_eq!(part_qty, entry.quantity.unwrap());
                prop_assert!((part_sale - gross).abs() <= tolerance);
                prop_assert!((part_fees - fees).abs() <= tolerance);
            }
        }
        let results: Decimal = state.realized_gains.iter().map(|g| g.amount_brl).sum();
        let left = state
            .holding(10, Jurisdiction::Br)
            .map(|h| h.total_cost_brl)
            .unwrap_or(Decimal::ZERO);
        prop_assert!((bought - sold_net + results - left).abs() <= tolerance);

        // Reprocessing in another input order gives the same state.
        let mut reversed = entries.clone();
        reversed.reverse();
        prop_assert_eq!(
            state,
            reprocess_ledger(&reversed, &accounts, &assets, None).unwrap()
        );
    }
}
