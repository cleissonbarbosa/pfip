use std::collections::BTreeMap;

use jiff::civil::{Date, date};
use pfip_domain::{
    Account, AccountKind, AccountStatus, Asset, AssetKind, AssetStatus, Currency, DomainErrorCode,
    EntrySource, EntryType, FreshnessStatus, GroupBy, Institution, InstitutionKind, Jurisdiction,
    LedgerEntry, Money, NewLedgerEntry, Period, Position, Quantity, Scope, TrackingMode, Valuation,
    ValuationMethod, ValuationSource, assign_sequence_priority, canonical_decimal,
    compute_fingerprint, compute_networth, evaluate_positions, parse_canonical_decimal,
    reprocess_ledger, round_half_to_even, round_output_2, validate_entry,
};
use rust_decimal::Decimal;
use serde_json::json;

fn d(s: &str) -> Decimal {
    Decimal::from_str_exact(s).expect("valid test decimal")
}

fn mk_institution(id: i64, name: &str, kind: InstitutionKind, country: &str) -> Institution {
    Institution {
        id,
        name: name.to_string(),
        kind,
        country: country.to_string(),
        created_at: "2026-01-01T00:00:00Z".to_string(),
    }
}

fn mk_account(
    id: i64,
    institution_id: i64,
    name: &str,
    kind: AccountKind,
    tracking_mode: TrackingMode,
    jurisdiction: Jurisdiction,
    currency: Currency,
) -> Account {
    Account {
        id,
        institution_id,
        name: name.to_string(),
        kind,
        tracking_mode,
        jurisdiction,
        currency,
        status: AccountStatus::Active,
        history_complete_since: Some(date(2024, 1, 1)),
        synthetic_asset_id: None,
        external_refs: json!({}),
        notes: None,
        created_at: "2026-01-01T00:00:00Z".to_string(),
        updated_at: "2026-01-01T00:00:00Z".to_string(),
    }
}

fn mk_asset(
    id: i64,
    kind: AssetKind,
    symbol: Option<&str>,
    name: &str,
    currency: Currency,
    reserved: bool,
) -> Asset {
    Asset {
        id,
        kind,
        symbol: symbol.map(str::to_string),
        name: name.to_string(),
        currency,
        identifiers: json!({}),
        terms: json!({}),
        reserved,
        price_source: None,
        status: AssetStatus::Active,
        created_at: "2026-01-01T00:00:00Z".to_string(),
        updated_at: "2026-01-01T00:00:00Z".to_string(),
    }
}

#[allow(clippy::too_many_arguments)]
fn mk_entry(
    id: i64,
    account_id: i64,
    entry_date: Date,
    sequence: i64,
    entry_type: EntryType,
    asset_id: Option<i64>,
    quantity: Option<&str>,
    unit_price: Option<&str>,
    gross_amount: Option<&str>,
    fees: Option<&str>,
    net_amount: &str,
    currency: Currency,
    fx_rate: Option<&str>,
) -> LedgerEntry {
    LedgerEntry {
        id,
        account_id,
        date: entry_date,
        settlement_date: None,
        sequence,
        entry_type,
        asset_id,
        quantity: quantity.map(d),
        unit_price: unit_price.map(d),
        gross_amount: gross_amount.map(d),
        fees: fees.map(d),
        tax_withheld: None,
        net_amount: d(net_amount),
        currency,
        fx_rate: fx_rate.map(d),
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

fn mk_valuation(
    id: i64,
    account_id: i64,
    asset_id: i64,
    val_date: Date,
    amount: &str,
    currency: Currency,
    fx_rate: Option<&str>,
) -> Valuation {
    Valuation {
        id,
        account_id,
        asset_id,
        date: val_date,
        amount: d(amount),
        currency,
        fx_rate: fx_rate.map(d),
        source: ValuationSource::Manual,
        notes: None,
        created_by: "test".to_string(),
        created_at: "2026-12-07T00:00:00Z".to_string(),
        voided_at: None,
    }
}

// ============================================================================
// Scenario 1: Weighted average price, partial sell, realized gain, zero & reopen
// Spec: docs/roadmap/especificacoes/fase-0-fundacao.md section 4.1
// ============================================================================
#[test]
fn scenario_1_weighted_average_price_sell_and_reopen() {
    let mut accounts = BTreeMap::new();
    accounts.insert(
        1,
        mk_account(
            1,
            1,
            "Corretora Alfa",
            AccountKind::Brokerage,
            TrackingMode::Ledger,
            Jurisdiction::Br,
            Currency::brl(),
        ),
    );
    let mut assets = BTreeMap::new();
    assets.insert(
        10,
        mk_asset(
            10,
            AssetKind::StockBr,
            Some("EXEM3"),
            "Exemplo S.A.",
            Currency::brl(),
            false,
        ),
    );

    // Step 1: Buy 100 @ 10.00 + fee 2.00 -> qty 100, cost 1002.00, avg 10.02
    let e1 = mk_entry(
        1,
        1,
        date(2026, 1, 10),
        1,
        EntryType::Buy,
        Some(10),
        Some("100"),
        Some("10.00"),
        Some("1000.00"),
        Some("2.00"),
        "1002.00",
        Currency::brl(),
        None,
    );
    let state1 = reprocess_ledger(std::slice::from_ref(&e1), &accounts, &assets, None).unwrap();
    let h1 = state1.holding(10, Jurisdiction::Br).unwrap();
    assert_eq!(h1.quantity, Quantity::new(d("100")));
    assert_eq!(h1.total_cost, d("1002.00"));
    assert_eq!(h1.avg_price, d("10.02"));

    // Step 2: Buy 100 @ 14.00 + fee 2.00 -> qty 200, cost 2404.00, avg 12.02
    let e2 = mk_entry(
        2,
        1,
        date(2026, 2, 10),
        1,
        EntryType::Buy,
        Some(10),
        Some("100"),
        Some("14.00"),
        Some("1400.00"),
        Some("2.00"),
        "1402.00",
        Currency::brl(),
        None,
    );
    let state2 = reprocess_ledger(&[e1.clone(), e2.clone()], &accounts, &assets, None).unwrap();
    let h2 = state2.holding(10, Jurisdiction::Br).unwrap();
    assert_eq!(h2.quantity, Quantity::new(d("200")));
    assert_eq!(h2.total_cost, d("2404.00"));
    assert_eq!(h2.avg_price, d("12.02"));

    // Step 3: Sell 50 @ 15.00 + fee 1.00 -> qty 150, cost 1803.00, avg 12.02, realized gain 148.00
    let e3 = mk_entry(
        3,
        1,
        date(2026, 3, 10),
        1,
        EntryType::Sell,
        Some(10),
        Some("50"),
        Some("15.00"),
        Some("750.00"),
        Some("1.00"),
        "749.00",
        Currency::brl(),
        None,
    );
    let state3 = reprocess_ledger(
        &[e1.clone(), e2.clone(), e3.clone()],
        &accounts,
        &assets,
        None,
    )
    .unwrap();
    let p3 = state3.position(1, 10).unwrap();
    let h3 = state3.holding(10, Jurisdiction::Br).unwrap();
    let g3 = state3.realized_gain(3).unwrap();
    assert_eq!(p3.quantity, Quantity::new(d("150")));
    assert_eq!(h3.quantity, Quantity::new(d("150")));
    assert_eq!(h3.total_cost, d("1803.00"));
    assert_eq!(h3.avg_price, d("12.02"));
    assert_eq!(g3.amount, d("148.00"));
    assert_eq!(g3.amount_brl, d("148.00"));

    // Step 4: Full sell 150 @ 16.00 -> qty 0, cost 0, realized gain = 2400 - 1803 = 597.00
    let e4 = mk_entry(
        4,
        1,
        date(2026, 4, 10),
        1,
        EntryType::Sell,
        Some(10),
        Some("150"),
        Some("16.00"),
        Some("2400.00"),
        Some("0.00"),
        "2400.00",
        Currency::brl(),
        None,
    );
    let state4 = reprocess_ledger(
        &[e1.clone(), e2.clone(), e3.clone(), e4.clone()],
        &accounts,
        &assets,
        None,
    )
    .unwrap();
    let h4 = state4.holding(10, Jurisdiction::Br).unwrap();
    assert_eq!(h4.quantity, Quantity::zero());
    assert_eq!(h4.total_cost, Decimal::ZERO);
    assert_eq!(h4.avg_price, Decimal::ZERO);
    assert_eq!(state4.realized_gain(4).unwrap().amount, d("597.00"));

    // Step 5: Reopen position buying 20 @ 20.00 -> qty 20, cost 400.00, new avg 20.00
    let e5 = mk_entry(
        5,
        1,
        date(2026, 5, 10),
        1,
        EntryType::Buy,
        Some(10),
        Some("20"),
        Some("20.00"),
        Some("400.00"),
        Some("0.00"),
        "400.00",
        Currency::brl(),
        None,
    );
    let state5 = reprocess_ledger(&[e1, e2, e3, e4, e5], &accounts, &assets, None).unwrap();
    let p5 = state5.position(1, 10).unwrap();
    let h5 = state5.holding(10, Jurisdiction::Br).unwrap();
    assert_eq!(p5.quantity, Quantity::new(d("20")));
    assert_eq!(h5.quantity, Quantity::new(d("20")));
    assert_eq!(h5.total_cost, d("400.00"));
    assert_eq!(h5.avg_price, d("20.00"));
}

// ============================================================================
// Scenario 2: Split 2:1 and Reverse Split 10:1
// Spec: docs/roadmap/especificacoes/fase-0-fundacao.md section 4.2
// ============================================================================
#[test]
fn scenario_2_split_and_reverse_split() {
    let mut accounts = BTreeMap::new();
    accounts.insert(
        1,
        mk_account(
            1,
            1,
            "Corretora Alfa",
            AccountKind::Brokerage,
            TrackingMode::Ledger,
            Jurisdiction::Br,
            Currency::brl(),
        ),
    );
    let mut assets = BTreeMap::new();
    assets.insert(
        10,
        mk_asset(
            10,
            AssetKind::StockBr,
            Some("ABCD3"),
            "ABCD S.A.",
            Currency::brl(),
            false,
        ),
    );

    // 100 shares, cost 1200.00 (avg 12.00)
    let e1 = mk_entry(
        1,
        1,
        date(2026, 1, 5),
        1,
        EntryType::OpeningPosition,
        Some(10),
        Some("100"),
        Some("12.00"),
        Some("1200.00"),
        None,
        "1200.00",
        Currency::brl(),
        None,
    );
    // Split 2:1 (factor = 2) -> 200 shares, cost 1200.00 (avg 6.00)
    let e2 = mk_entry(
        2,
        1,
        date(2026, 2, 5),
        1,
        EntryType::Split,
        Some(10),
        Some("2"),
        None,
        None,
        None,
        "0",
        Currency::brl(),
        None,
    );
    let state_split =
        reprocess_ledger(&[e1.clone(), e2.clone()], &accounts, &assets, None).unwrap();
    let h_split = state_split.holding(10, Jurisdiction::Br).unwrap();
    assert_eq!(
        state_split.position(1, 10).unwrap().quantity,
        Quantity::new(d("200"))
    );
    assert_eq!(h_split.quantity, Quantity::new(d("200")));
    assert_eq!(h_split.total_cost, d("1200.00"));
    assert_eq!(h_split.avg_price, d("6.00"));

    // Reverse split 10:1 (factor = 10) -> 20 shares, cost 1200.00 (avg 60.00)
    let e3 = mk_entry(
        3,
        1,
        date(2026, 3, 5),
        1,
        EntryType::ReverseSplit,
        Some(10),
        Some("10"),
        None,
        None,
        None,
        "0",
        Currency::brl(),
        None,
    );
    // Sell 5 @ 70.00 after reverse split -> qty 15, cost 900.00, realized gain = 350 - 300 = 50.00
    let e4 = mk_entry(
        4,
        1,
        date(2026, 4, 5),
        1,
        EntryType::Sell,
        Some(10),
        Some("5"),
        Some("70.00"),
        Some("350.00"),
        None,
        "350.00",
        Currency::brl(),
        None,
    );
    let state_rev = reprocess_ledger(&[e1, e2, e3, e4], &accounts, &assets, None).unwrap();
    let h_rev = state_rev.holding(10, Jurisdiction::Br).unwrap();
    assert_eq!(
        state_rev.position(1, 10).unwrap().quantity,
        Quantity::new(d("15"))
    );
    assert_eq!(h_rev.quantity, Quantity::new(d("15")));
    assert_eq!(h_rev.total_cost, d("900.00"));
    assert_eq!(h_rev.avg_price, d("60.00"));
    assert_eq!(state_rev.realized_gain(4).unwrap().amount, d("50.00"));
}

// ============================================================================
// Scenario 3: Transfer between two brokers in the same jurisdiction
// Spec: docs/roadmap/especificacoes/fase-0-fundacao.md section 4.3
// ============================================================================
#[test]
fn scenario_3_transfer_between_accounts_same_jurisdiction_preserves_holding() {
    let mut accounts = BTreeMap::new();
    accounts.insert(
        1,
        mk_account(
            1,
            1,
            "Corretora A",
            AccountKind::Brokerage,
            TrackingMode::Ledger,
            Jurisdiction::Br,
            Currency::brl(),
        ),
    );
    accounts.insert(
        2,
        mk_account(
            2,
            2,
            "Corretora B",
            AccountKind::Brokerage,
            TrackingMode::Ledger,
            Jurisdiction::Br,
            Currency::brl(),
        ),
    );
    let mut assets = BTreeMap::new();
    assets.insert(
        10,
        mk_asset(
            10,
            AssetKind::StockBr,
            Some("EXEM3"),
            "Exemplo S.A.",
            Currency::brl(),
            false,
        ),
    );

    let buy_a = mk_entry(
        1,
        1,
        date(2026, 1, 10),
        1,
        EntryType::Buy,
        Some(10),
        Some("100"),
        Some("25.00"),
        Some("2500.00"),
        None,
        "2500.00",
        Currency::brl(),
        None,
    );
    let mut tx_out = mk_entry(
        2,
        1,
        date(2026, 2, 10),
        1,
        EntryType::TransferOut,
        Some(10),
        Some("50"),
        None,
        None,
        None,
        "0",
        Currency::brl(),
        None,
    );
    tx_out.counterpart_account_id = Some(2);

    let mut tx_in = mk_entry(
        3,
        2,
        date(2026, 2, 10),
        1,
        EntryType::TransferIn,
        Some(10),
        Some("50"),
        None,
        None,
        None,
        "0",
        Currency::brl(),
        None,
    );
    tx_in.counterpart_account_id = Some(1);
    tx_in.related_entry_id = Some(2);

    let state = reprocess_ledger(&[buy_a, tx_out, tx_in], &accounts, &assets, None).unwrap();
    assert_eq!(
        state.position(1, 10).unwrap().quantity,
        Quantity::new(d("50"))
    );
    assert_eq!(
        state.position(2, 10).unwrap().quantity,
        Quantity::new(d("50"))
    );

    let h = state.holding(10, Jurisdiction::Br).unwrap();
    assert_eq!(h.quantity, Quantity::new(d("100")));
    assert_eq!(h.total_cost, d("2500.00"));
    assert_eq!(h.avg_price, d("25.00"));
    assert_eq!(h.total_cost_brl, d("2500.00"));
    assert_eq!(h.avg_price_brl, d("25.00"));
}

// ============================================================================
// Scenario 4: Foreign currency (USD) with different PTAX per purchase
// Spec: docs/roadmap/especificacoes/fase-0-fundacao.md section 4.4
// ============================================================================
#[test]
fn scenario_4_foreign_currency_ptax_cost_and_fx_realized_gain() {
    let mut accounts = BTreeMap::new();
    accounts.insert(
        1,
        mk_account(
            1,
            1,
            "Corretora Exterior",
            AccountKind::Brokerage,
            TrackingMode::Ledger,
            Jurisdiction::Foreign,
            Currency::usd(),
        ),
    );
    let mut assets = BTreeMap::new();
    assets.insert(
        20,
        mk_asset(
            20,
            AssetKind::EtfForeign,
            Some("VT"),
            "Global Equity ETF",
            Currency::usd(),
            false,
        ),
    );

    // Buy 10 @ USD 100.00 (PTAX 5.00) -> cost USD 1000.00, BRL 5000.00
    let e1 = mk_entry(
        1,
        1,
        date(2026, 1, 15),
        1,
        EntryType::Buy,
        Some(20),
        Some("10"),
        Some("100.00"),
        Some("1000.00"),
        None,
        "1000.00",
        Currency::usd(),
        Some("5.00"),
    );
    // Buy 10 @ USD 120.00 (PTAX 5.50) -> cost USD 2200.00 (avg 110.00), BRL 11600.00 (avg 580.00)
    let e2 = mk_entry(
        2,
        1,
        date(2026, 2, 15),
        1,
        EntryType::Buy,
        Some(20),
        Some("10"),
        Some("120.00"),
        Some("1200.00"),
        None,
        "1200.00",
        Currency::usd(),
        Some("5.50"),
    );

    let state2 = reprocess_ledger(&[e1.clone(), e2.clone()], &accounts, &assets, None).unwrap();
    let h2 = state2.holding(20, Jurisdiction::Foreign).unwrap();
    assert_eq!(h2.quantity, Quantity::new(d("20")));
    assert_eq!(h2.currency, Currency::usd());
    assert_eq!(h2.total_cost, d("2200.00"));
    assert_eq!(h2.avg_price, d("110.00"));
    assert_eq!(h2.total_cost_brl, d("11600.00"));
    assert_eq!(h2.avg_price_brl, d("580.00"));

    // Sell 5 @ USD 130.00 (PTAX 6.00)
    // USD proceeds = 650.00, USD cost = 5 * 110.00 = 550.00 -> USD gain = 100.00
    // BRL proceeds = 650.00 * 6.00 = 3900.00, BRL cost = 5 * 580.00 = 2900.00 -> BRL gain = 1000.00
    let e3 = mk_entry(
        3,
        1,
        date(2026, 3, 15),
        1,
        EntryType::Sell,
        Some(20),
        Some("5"),
        Some("130.00"),
        Some("650.00"),
        None,
        "650.00",
        Currency::usd(),
        Some("6.00"),
    );
    let state3 = reprocess_ledger(&[e1, e2, e3], &accounts, &assets, None).unwrap();
    let h3 = state3.holding(20, Jurisdiction::Foreign).unwrap();
    let g3 = state3.realized_gain(3).unwrap();
    assert_eq!(h3.quantity, Quantity::new(d("15")));
    assert_eq!(h3.total_cost, d("1650.00"));
    assert_eq!(h3.avg_price, d("110.00"));
    assert_eq!(h3.total_cost_brl, d("8700.00"));
    assert_eq!(h3.avg_price_brl, d("580.00"));
    assert_eq!(g3.amount, d("100.00"));
    assert_eq!(g3.amount_brl, d("1000.00"));
}

// ============================================================================
// Scenario 5: Fixed-income lots (CDB) with FIFO partial redemption
// Spec: docs/roadmap/especificacoes/fase-0-fundacao.md section 4.5
// ============================================================================
#[test]
fn scenario_5_fixed_income_lots_fifo_redemption() {
    let mut accounts = BTreeMap::new();
    accounts.insert(
        1,
        mk_account(
            1,
            1,
            "Banco Alfa",
            AccountKind::Brokerage,
            TrackingMode::Ledger,
            Jurisdiction::Br,
            Currency::brl(),
        ),
    );
    let mut assets = BTreeMap::new();
    let mut cdb = mk_asset(
        30,
        AssetKind::BankBond,
        None,
        "CDB Banco Alfa 110% CDI 2028",
        Currency::brl(),
        false,
    );
    cdb.terms = json!({
        "issuer": "Banco Alfa",
        "indexer": "CDI",
        "rate": "1.10",
        "maturity": "2028-01-10"
    });
    assets.insert(30, cdb);

    let lot1_buy = mk_entry(
        101,
        1,
        date(2025, 1, 10),
        1,
        EntryType::Buy,
        Some(30),
        Some("1000"),
        Some("1.00"),
        Some("1000.00"),
        None,
        "1000.00",
        Currency::brl(),
        None,
    );
    let lot2_buy = mk_entry(
        102,
        1,
        date(2025, 6, 15),
        1,
        EntryType::Buy,
        Some(30),
        Some("2000"),
        Some("1.00"),
        Some("2000.00"),
        None,
        "2000.00",
        Currency::brl(),
        None,
    );

    let before_redeem = reprocess_ledger(
        &[lot1_buy.clone(), lot2_buy.clone()],
        &accounts,
        &assets,
        None,
    )
    .unwrap();
    let lots_before = before_redeem.lots_for(1, 30);
    assert_eq!(lots_before.len(), 2);
    assert_eq!(lots_before[0].origin_entry_id, 101);
    assert_eq!(lots_before[0].initial_quantity, Quantity::new(d("1000")));
    assert_eq!(lots_before[0].remaining_quantity, Quantity::new(d("1000")));
    assert_eq!(lots_before[0].unit_cost, d("1.00"));
    assert_eq!(lots_before[1].origin_entry_id, 102);
    assert_eq!(lots_before[1].initial_quantity, Quantity::new(d("2000")));
    assert_eq!(lots_before[1].remaining_quantity, Quantity::new(d("2000")));

    // Partial redemption of 1500 units @ 1.12 (gross 1680.00) consumes Lot 1 (1000) + 500 of Lot 2
    let redeem = mk_entry(
        103,
        1,
        date(2026, 1, 20),
        1,
        EntryType::Redemption,
        Some(30),
        Some("1500"),
        Some("1.12"),
        Some("1680.00"),
        None,
        "1680.00",
        Currency::brl(),
        None,
    );
    let after_redeem =
        reprocess_ledger(&[lot1_buy, lot2_buy, redeem], &accounts, &assets, None).unwrap();
    let lots_after = after_redeem.lots_for(1, 30);
    assert_eq!(lots_after.len(), 2);
    assert_eq!(lots_after[0].origin_entry_id, 101);
    assert_eq!(lots_after[0].remaining_quantity, Quantity::zero());
    assert_eq!(lots_after[1].origin_entry_id, 102);
    assert_eq!(lots_after[1].remaining_quantity, Quantity::new(d("1500")));
    assert_eq!(
        after_redeem.position(1, 30).unwrap().quantity,
        Quantity::new(d("1500"))
    );
    assert_eq!(after_redeem.realized_gain(103).unwrap().amount, d("180.00"));
}

// ============================================================================
// Scenario 6: Invariants and validation rejections
// Spec: docs/roadmap/especificacoes/fase-0-fundacao.md section 4.6
// ============================================================================
#[test]
fn scenario_6_invariants_and_rejections() {
    let as_of = date(2026, 12, 7);
    let ledger_account = mk_account(
        1,
        1,
        "Corretora Alfa",
        AccountKind::Brokerage,
        TrackingMode::Ledger,
        Jurisdiction::Br,
        Currency::brl(),
    );
    let balance_account = mk_account(
        2,
        2,
        "FGTS",
        AccountKind::Fgts,
        TrackingMode::Balance,
        Jurisdiction::Br,
        Currency::brl(),
    );
    let stock = mk_asset(
        10,
        AssetKind::StockBr,
        Some("EXEM3"),
        "Exemplo S.A.",
        Currency::brl(),
        false,
    );

    // 1) Sell exceeding position on date -> insufficient_position
    let mut accounts = BTreeMap::new();
    accounts.insert(1, ledger_account.clone());
    let mut assets = BTreeMap::new();
    assets.insert(10, stock.clone());
    let buy = mk_entry(
        1,
        1,
        date(2026, 1, 10),
        1,
        EntryType::Buy,
        Some(10),
        Some("80"),
        Some("10.00"),
        Some("800.00"),
        None,
        "800.00",
        Currency::brl(),
        None,
    );
    let oversell = mk_entry(
        2,
        1,
        date(2026, 1, 11),
        1,
        EntryType::Sell,
        Some(10),
        Some("100"),
        Some("10.00"),
        Some("1000.00"),
        None,
        "1000.00",
        Currency::brl(),
        None,
    );
    let err = reprocess_ledger(&[buy, oversell], &accounts, &assets, None).unwrap_err();
    assert_eq!(err.code, DomainErrorCode::InsufficientPosition);

    // 2) Buy in a balance-mode account -> not_supported
    let buy_in_balance = NewLedgerEntry {
        account_id: 2,
        date: date(2026, 11, 10),
        settlement_date: None,
        entry_type: EntryType::Buy,
        asset_id: Some(10),
        quantity: Some(d("10")),
        unit_price: Some(d("20.00")),
        gross_amount: Some(d("200.00")),
        fees: None,
        tax_withheld: None,
        net_amount: d("200.00"),
        currency: Currency::brl(),
        fx_rate: None,
        counterpart_account_id: None,
        related_entry_id: None,
        external_id: None,
        source: EntrySource::Manual,
        notes: None,
    };
    let err = validate_entry(&buy_in_balance, &balance_account, Some(&stock), as_of).unwrap_err();
    assert_eq!(err.code, DomainErrorCode::NotSupported);

    // 3) come_cotas on stock_br -> not_supported
    let come_cotas_stock = NewLedgerEntry {
        account_id: 1,
        date: date(2026, 11, 30),
        settlement_date: None,
        entry_type: EntryType::ComeCotas,
        asset_id: Some(10),
        quantity: Some(d("5")),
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
        source: EntrySource::Manual,
        notes: None,
    };
    let err = validate_entry(&come_cotas_stock, &ledger_account, Some(&stock), as_of).unwrap_err();
    assert_eq!(err.code, DomainErrorCode::NotSupported);

    // 4) adjustment without notes -> validation_failed
    let adj_no_notes = NewLedgerEntry {
        account_id: 1,
        date: date(2026, 11, 30),
        settlement_date: None,
        entry_type: EntryType::Adjustment,
        asset_id: Some(10),
        quantity: Some(d("1")),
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
        source: EntrySource::Manual,
        notes: None,
    };
    let err = validate_entry(&adj_no_notes, &ledger_account, Some(&stock), as_of).unwrap_err();
    assert_eq!(err.code, DomainErrorCode::ValidationFailed);
    assert_eq!(err.field.as_deref(), Some("notes"));

    // 5) adjustment with blank whitespace notes -> validation_failed
    let mut adj_blank_notes = adj_no_notes.clone();
    adj_blank_notes.notes = Some("   ".to_string());
    let err = validate_entry(&adj_blank_notes, &ledger_account, Some(&stock), as_of).unwrap_err();
    assert_eq!(err.code, DomainErrorCode::ValidationFailed);

    // 6) adjustment with real explanation -> accepted
    let mut adj_with_notes = adj_no_notes;
    adj_with_notes.notes = Some("Acerto de fração após conferência de extrato".to_string());
    assert!(validate_entry(&adj_with_notes, &ledger_account, Some(&stock), as_of).is_ok());

    // 7) Future date rejected
    let future_buy = NewLedgerEntry {
        account_id: 1,
        date: date(2026, 12, 8),
        settlement_date: None,
        entry_type: EntryType::Buy,
        asset_id: Some(10),
        quantity: Some(d("10")),
        unit_price: Some(d("10.00")),
        gross_amount: Some(d("100.00")),
        fees: None,
        tax_withheld: None,
        net_amount: d("100.00"),
        currency: Currency::brl(),
        fx_rate: None,
        counterpart_account_id: None,
        related_entry_id: None,
        external_id: None,
        source: EntrySource::Manual,
        notes: None,
    };
    let err = validate_entry(&future_buy, &ledger_account, Some(&stock), as_of).unwrap_err();
    assert_eq!(err.code, DomainErrorCode::ValidationFailed);
    assert_eq!(err.field.as_deref(), Some("date"));

    // 8) Foreign currency without fx_rate rejected
    let foreign_stock = mk_asset(
        20,
        AssetKind::StockForeign,
        Some("DEMO"),
        "Demo Corp",
        Currency::usd(),
        false,
    );
    let foreign_no_fx = NewLedgerEntry {
        account_id: 1,
        date: date(2026, 11, 10),
        settlement_date: None,
        entry_type: EntryType::Buy,
        asset_id: Some(20),
        quantity: Some(d("5")),
        unit_price: Some(d("100.00")),
        gross_amount: Some(d("500.00")),
        fees: None,
        tax_withheld: None,
        net_amount: d("500.00"),
        currency: Currency::usd(),
        fx_rate: None,
        counterpart_account_id: None,
        related_entry_id: None,
        external_id: None,
        source: EntrySource::Manual,
        notes: None,
    };
    let err =
        validate_entry(&foreign_no_fx, &ledger_account, Some(&foreign_stock), as_of).unwrap_err();
    assert_eq!(err.code, DomainErrorCode::ValidationFailed);
    assert_eq!(err.field.as_deref(), Some("fx_rate"));
}

// ============================================================================
// Scenario 7: Net worth vs investable portfolio, quality, all 5 group_by, scope
// Spec: docs/roadmap/especificacoes/fase-0-fundacao.md section 4.7
// ============================================================================
#[test]
fn scenario_7_networth_investable_quality_groups_and_scope() {
    let as_of = date(2026, 12, 7);

    let mut institutions = BTreeMap::new();
    institutions.insert(
        1,
        mk_institution(1, "Corretora Alfa", InstitutionKind::Broker, "BR"),
    );
    institutions.insert(
        2,
        mk_institution(2, "Corretora Exterior", InstitutionKind::Broker, "US"),
    );
    institutions.insert(
        3,
        mk_institution(3, "Patrimônio Próprio", InstitutionKind::SelfOwned, "BR"),
    );
    institutions.insert(
        4,
        mk_institution(4, "Caixa Governo", InstitutionKind::Government, "BR"),
    );
    institutions.insert(
        5,
        mk_institution(5, "Seguradora Beta", InstitutionKind::Insurer, "BR"),
    );
    institutions.insert(
        6,
        mk_institution(6, "Banco Sem Saldo", InstitutionKind::Bank, "BR"),
    );

    let mut accounts = BTreeMap::new();
    accounts.insert(
        1,
        mk_account(
            1,
            1,
            "Alfa BR",
            AccountKind::Brokerage,
            TrackingMode::Ledger,
            Jurisdiction::Br,
            Currency::brl(),
        ),
    );
    accounts.insert(
        2,
        mk_account(
            2,
            2,
            "Exterior US",
            AccountKind::Brokerage,
            TrackingMode::Ledger,
            Jurisdiction::Foreign,
            Currency::usd(),
        ),
    );
    accounts.insert(
        3,
        mk_account(
            3,
            3,
            "Bens Pessoais",
            AccountKind::PersonalAssets,
            TrackingMode::Ledger,
            Jurisdiction::Br,
            Currency::brl(),
        ),
    );
    accounts.insert(
        4,
        mk_account(
            4,
            4,
            "FGTS",
            AccountKind::Fgts,
            TrackingMode::Balance,
            Jurisdiction::Br,
            Currency::brl(),
        ),
    );
    accounts.insert(
        5,
        mk_account(
            5,
            5,
            "Previdência",
            AccountKind::Pension,
            TrackingMode::Balance,
            Jurisdiction::Br,
            Currency::brl(),
        ),
    );
    // Active account with zero positions / no valuation at all
    accounts.insert(
        6,
        mk_account(
            6,
            6,
            "Conta Corrente Vazia",
            AccountKind::Bank,
            TrackingMode::Balance,
            Jurisdiction::Br,
            Currency::brl(),
        ),
    );

    let mut assets = BTreeMap::new();
    assets.insert(
        10,
        mk_asset(
            10,
            AssetKind::StockBr,
            Some("EXEM3"),
            "Exemplo S.A.",
            Currency::brl(),
            false,
        ),
    );
    assets.insert(
        11,
        mk_asset(
            11,
            AssetKind::Fii,
            Some("EXEM11"),
            "FII Sem Valor",
            Currency::brl(),
            false,
        ),
    );
    assets.insert(
        12,
        mk_asset(
            12,
            AssetKind::BankBond,
            None,
            "CDB Reserva",
            Currency::brl(),
            true,
        ),
    );
    assets.insert(
        20,
        mk_asset(
            20,
            AssetKind::EtfForeign,
            Some("VT"),
            "Global ETF",
            Currency::usd(),
            false,
        ),
    );
    assets.insert(
        30,
        mk_asset(
            30,
            AssetKind::RealEstate,
            None,
            "Apartamento",
            Currency::brl(),
            false,
        ),
    );
    assets.insert(
        31,
        mk_asset(
            31,
            AssetKind::Vehicle,
            None,
            "Carro",
            Currency::brl(),
            false,
        ),
    );
    assets.insert(
        40,
        mk_asset(
            40,
            AssetKind::Fgts,
            None,
            "Saldo FGTS",
            Currency::brl(),
            false,
        ),
    );
    assets.insert(
        50,
        mk_asset(50, AssetKind::Pension, None, "VGBL", Currency::brl(), false),
    );

    let positions = vec![
        Position {
            account_id: 1,
            asset_id: 10,
            quantity: Quantity::new(d("100")),
        },
        Position {
            account_id: 1,
            asset_id: 11,
            quantity: Quantity::new(d("50")),
        }, // NO valuation!
        Position {
            account_id: 1,
            asset_id: 12,
            quantity: Quantity::new(d("20000")),
        },
        Position {
            account_id: 2,
            asset_id: 20,
            quantity: Quantity::new(d("10")),
        },
        Position {
            account_id: 3,
            asset_id: 30,
            quantity: Quantity::new(d("1")),
        },
        Position {
            account_id: 3,
            asset_id: 31,
            quantity: Quantity::new(d("1")),
        },
        Position {
            account_id: 4,
            asset_id: 40,
            quantity: Quantity::new(d("1")),
        },
        Position {
            account_id: 5,
            asset_id: 50,
            quantity: Quantity::new(d("1")),
        },
    ];

    let valuations = vec![
        mk_valuation(
            1,
            1,
            10,
            date(2026, 12, 6),
            "10000.00",
            Currency::brl(),
            None,
        ),
        mk_valuation(
            2,
            1,
            12,
            date(2026, 12, 6),
            "20000.00",
            Currency::brl(),
            None,
        ),
        mk_valuation(
            3,
            2,
            20,
            date(2026, 12, 5),
            "1000.00",
            Currency::usd(),
            Some("5.00"),
        ), // 5000 BRL
        mk_valuation(
            4,
            3,
            30,
            date(2026, 11, 1),
            "500000.00",
            Currency::brl(),
            None,
        ),
        mk_valuation(
            5,
            3,
            31,
            date(2026, 11, 15),
            "80000.00",
            Currency::brl(),
            None,
        ),
        mk_valuation(
            6,
            4,
            40,
            date(2026, 11, 20),
            "30000.00",
            Currency::brl(),
            None,
        ),
        mk_valuation(
            7,
            5,
            50,
            date(2026, 12, 1),
            "15000.00",
            Currency::brl(),
            None,
        ),
    ];

    let evals = evaluate_positions(&positions, &[], &valuations, &accounts, &assets, as_of);

    // Check unvalued FII is marked Missing
    let fii_eval = evals.iter().find(|e| e.asset_id == 11).unwrap();
    assert_eq!(fii_eval.freshness, FreshnessStatus::Missing);
    assert!(fii_eval.value_brl.is_none());

    // Group by Account, Scope::Total
    let summary_acct = compute_networth(
        &evals,
        &accounts,
        &institutions,
        &assets,
        as_of,
        GroupBy::Account,
        Scope::Total,
    );

    // Net worth = 10000 + 20000 + 5000 + 500000 + 80000 + 30000 + 15000 = 660000.00
    assert_eq!(summary_acct.net_worth.value, Money::brl(d("660000.00")));
    // Investable = 10000 (stock_br) + 5000 (etf_foreign) + 15000 (pension) = 30000.00
    // Excluded: real_estate (500k), vehicle (80k), fgts (30k), reserved bank_bond (20k)
    assert_eq!(summary_acct.investable.value, Money::brl(d("30000.00")));

    // Missing FII appears in both net_worth and investable quality.missing
    assert!(
        summary_acct
            .net_worth
            .quality
            .missing
            .iter()
            .any(|m| m.asset_id == Some(11))
    );
    assert!(
        summary_acct
            .investable
            .quality
            .missing
            .iter()
            .any(|m| m.asset_id == Some(11))
    );
    assert_eq!(
        summary_acct.net_worth.quality.oldest_data,
        Some(date(2026, 11, 1))
    );

    // Phase 0 changes: day, month, year all null
    assert_eq!(summary_acct.changes.len(), 3);
    assert_eq!(summary_acct.changes[0].period, Period::Day);
    assert_eq!(summary_acct.changes[1].period, Period::Month);
    assert_eq!(summary_acct.changes[2].period, Period::Year);
    assert!(
        summary_acct
            .changes
            .iter()
            .all(|c| c.from.is_none() && c.amount.is_none() && c.pct.is_none())
    );

    // All 6 active accounts must appear in GroupBy::Account, including empty active account #6
    assert_eq!(summary_acct.groups.len(), 6);
    // Descending order: Bens Pessoais (580k) first, Conta Corrente Vazia (None) last
    assert_eq!(summary_acct.groups[0].name, "Bens Pessoais");
    assert_eq!(
        summary_acct.groups[0].amount,
        Some(Money::brl(d("580000.00")))
    );
    let empty_acct_group = summary_acct.groups.iter().find(|g| g.id == "6").unwrap();
    assert!(empty_acct_group.amount.is_none());
    assert!(empty_acct_group.pct.is_none());
    assert!(!empty_acct_group.quality.missing.is_empty());

    // Scope::Investable with GroupBy::Currency
    let summary_curr = compute_networth(
        &evals,
        &accounts,
        &institutions,
        &assets,
        as_of,
        GroupBy::Currency,
        Scope::Investable,
    );
    assert_eq!(summary_curr.groups.len(), 2);
    // BRL investable: 10000 + 15000 = 25000 (83.33%), USD investable: 5000 (16.67%)
    assert_eq!(summary_curr.groups[0].id, "BRL");
    assert_eq!(
        summary_curr.groups[0].amount,
        Some(Money::brl(d("25000.00")))
    );
    assert_eq!(summary_curr.groups[0].pct, Some(d("83.33")));
    assert_eq!(summary_curr.groups[1].id, "USD");
    assert_eq!(
        summary_curr.groups[1].amount,
        Some(Money::brl(d("5000.00")))
    );
    assert_eq!(summary_curr.groups[1].pct, Some(d("16.67")));

    // Test remaining GroupBy dimensions: Institution, Kind, Class
    let by_inst = compute_networth(
        &evals,
        &accounts,
        &institutions,
        &assets,
        as_of,
        GroupBy::Institution,
        Scope::Total,
    );
    assert_eq!(by_inst.groups[0].name, "Patrimônio Próprio");
    assert_eq!(by_inst.groups[0].amount, Some(Money::brl(d("580000.00"))));

    let by_kind = compute_networth(
        &evals,
        &accounts,
        &institutions,
        &assets,
        as_of,
        GroupBy::Kind,
        Scope::Investable,
    );
    assert!(by_kind.groups.iter().any(|g| g.id == "stock_br"));
    assert!(by_kind.groups.iter().any(|g| g.id == "etf_foreign"));
    assert!(by_kind.groups.iter().any(|g| g.id == "pension"));
    assert!(!by_kind.groups.iter().any(|g| g.id == "real_estate"));

    let by_class = compute_networth(
        &evals,
        &accounts,
        &institutions,
        &assets,
        as_of,
        GroupBy::Class,
        Scope::Investable,
    );
    assert!(!by_class.groups.is_empty());
    let sum_class_brl: Decimal = by_class
        .groups
        .iter()
        .filter_map(|g| g.amount.as_ref().map(|m| m.amount))
        .sum();
    assert_eq!(sum_class_brl, d("30000.00"));
}

// ============================================================================
// Additional Domain Edge Cases
// ============================================================================

#[test]
fn edge_case_amortization_reduces_cost_without_changing_quantity() {
    let mut accounts = BTreeMap::new();
    accounts.insert(
        1,
        mk_account(
            1,
            1,
            "Corretora",
            AccountKind::Brokerage,
            TrackingMode::Ledger,
            Jurisdiction::Br,
            Currency::brl(),
        ),
    );
    let mut assets = BTreeMap::new();
    assets.insert(
        10,
        mk_asset(
            10,
            AssetKind::Fii,
            Some("EXEM11"),
            "FII Exemplo",
            Currency::brl(),
            false,
        ),
    );

    let e1 = mk_entry(
        1,
        1,
        date(2026, 1, 10),
        1,
        EntryType::Buy,
        Some(10),
        Some("100"),
        Some("100.00"),
        Some("10000.00"),
        None,
        "10000.00",
        Currency::brl(),
        None,
    );
    let e2 = mk_entry(
        2,
        1,
        date(2026, 2, 10),
        1,
        EntryType::Amortization,
        Some(10),
        None,
        None,
        Some("500.00"),
        None,
        "500.00",
        Currency::brl(),
        None,
    );

    let state = reprocess_ledger(&[e1, e2], &accounts, &assets, None).unwrap();
    let h = state.holding(10, Jurisdiction::Br).unwrap();
    assert_eq!(h.quantity, Quantity::new(d("100")));
    assert_eq!(h.total_cost, d("9500.00"));
    assert_eq!(h.avg_price, d("95.00"));
}

#[test]
fn edge_case_bonus_shares_adds_quantity_and_declared_unit_cost() {
    let mut accounts = BTreeMap::new();
    accounts.insert(
        1,
        mk_account(
            1,
            1,
            "Corretora",
            AccountKind::Brokerage,
            TrackingMode::Ledger,
            Jurisdiction::Br,
            Currency::brl(),
        ),
    );
    let mut assets = BTreeMap::new();
    assets.insert(
        10,
        mk_asset(
            10,
            AssetKind::StockBr,
            Some("EXEM3"),
            "Exemplo S.A.",
            Currency::brl(),
            false,
        ),
    );

    // 100 @ 10.00 = 1000.00; bonus 20 @ 5.00 = 100.00 -> 120 shares, cost 1100.00
    let e1 = mk_entry(
        1,
        1,
        date(2026, 1, 10),
        1,
        EntryType::Buy,
        Some(10),
        Some("100"),
        Some("10.00"),
        Some("1000.00"),
        None,
        "1000.00",
        Currency::brl(),
        None,
    );
    let e2 = mk_entry(
        2,
        1,
        date(2026, 3, 10),
        1,
        EntryType::BonusShares,
        Some(10),
        Some("20"),
        Some("5.00"),
        Some("100.00"),
        None,
        "0",
        Currency::brl(),
        None,
    );

    let state = reprocess_ledger(&[e1, e2], &accounts, &assets, None).unwrap();
    let h = state.holding(10, Jurisdiction::Br).unwrap();
    assert_eq!(h.quantity, Quantity::new(d("120")));
    assert_eq!(h.total_cost, d("1100.00"));
    assert_eq!(round_output_2(h.avg_price), d("9.17"));
}

#[test]
fn edge_case_crypto_reward_increases_quantity_and_cost_at_market_value() {
    let mut accounts = BTreeMap::new();
    accounts.insert(
        1,
        mk_account(
            1,
            1,
            "Wallet",
            AccountKind::CryptoWallet,
            TrackingMode::Ledger,
            Jurisdiction::Br,
            Currency::usd(),
        ),
    );
    let mut assets = BTreeMap::new();
    assets.insert(
        10,
        mk_asset(
            10,
            AssetKind::Crypto,
            Some("ETH"),
            "Ether",
            Currency::usd(),
            false,
        ),
    );

    let e1 = mk_entry(
        1,
        1,
        date(2026, 1, 10),
        1,
        EntryType::Buy,
        Some(10),
        Some("1.00000000"),
        Some("2000.00"),
        Some("2000.00"),
        None,
        "2000.00",
        Currency::usd(),
        Some("5.00"),
    );
    let e2 = mk_entry(
        2,
        1,
        date(2026, 2, 10),
        1,
        EntryType::Reward,
        Some(10),
        Some("0.05000000"),
        Some("2000.00"),
        Some("100.00"),
        None,
        "0",
        Currency::usd(),
        Some("5.50"),
    );

    let state = reprocess_ledger(&[e1, e2], &accounts, &assets, None).unwrap();
    let h = state.holding(10, Jurisdiction::Br).unwrap();
    assert_eq!(h.quantity, Quantity::new(d("1.05")));
    assert_eq!(h.total_cost, d("2100.00"));
    assert_eq!(h.avg_price, d("2000.00"));
    assert_eq!(h.total_cost_brl, d("10550.00"));
}

#[test]
fn edge_case_symbol_change_preserves_quantity_and_cost_on_new_asset() {
    let mut accounts = BTreeMap::new();
    accounts.insert(
        1,
        mk_account(
            1,
            1,
            "Corretora",
            AccountKind::Brokerage,
            TrackingMode::Ledger,
            Jurisdiction::Br,
            Currency::brl(),
        ),
    );
    let mut assets = BTreeMap::new();
    assets.insert(
        10,
        mk_asset(
            10,
            AssetKind::StockBr,
            Some("OLD3"),
            "Antiga S.A.",
            Currency::brl(),
            false,
        ),
    );
    assets.insert(
        11,
        mk_asset(
            11,
            AssetKind::StockBr,
            Some("NEW3"),
            "Nova S.A.",
            Currency::brl(),
            false,
        ),
    );

    let buy = mk_entry(
        1,
        1,
        date(2026, 1, 10),
        1,
        EntryType::Buy,
        Some(10),
        Some("100"),
        Some("15.00"),
        Some("1500.00"),
        None,
        "1500.00",
        Currency::brl(),
        None,
    );
    let sym_out = mk_entry(
        2,
        1,
        date(2026, 4, 1),
        1,
        EntryType::SymbolChange,
        Some(10),
        Some("100"),
        None,
        None,
        None,
        "0",
        Currency::brl(),
        None,
    );
    let mut sym_in = mk_entry(
        3,
        1,
        date(2026, 4, 1),
        2,
        EntryType::SymbolChange,
        Some(11),
        Some("100"),
        None,
        None,
        None,
        "0",
        Currency::brl(),
        None,
    );
    sym_in.related_entry_id = Some(2);

    let state = reprocess_ledger(&[buy, sym_out, sym_in], &accounts, &assets, None).unwrap();
    assert_eq!(state.position(1, 10).unwrap().quantity, Quantity::zero());
    assert_eq!(
        state.holding(10, Jurisdiction::Br).unwrap().total_cost,
        Decimal::ZERO
    );

    assert_eq!(
        state.position(1, 11).unwrap().quantity,
        Quantity::new(d("100"))
    );
    let h_new = state.holding(11, Jurisdiction::Br).unwrap();
    assert_eq!(h_new.quantity, Quantity::new(d("100")));
    assert_eq!(h_new.total_cost, d("1500.00"));
    assert_eq!(h_new.avg_price, d("15.00"));
}

#[test]
fn edge_case_come_cotas_reduces_quotas_without_changing_total_cost() {
    let mut accounts = BTreeMap::new();
    accounts.insert(
        1,
        mk_account(
            1,
            1,
            "Corretora",
            AccountKind::Brokerage,
            TrackingMode::Ledger,
            Jurisdiction::Br,
            Currency::brl(),
        ),
    );
    let mut assets = BTreeMap::new();
    assets.insert(
        10,
        mk_asset(
            10,
            AssetKind::Fund,
            None,
            "Fundo Multimercado Exemplo",
            Currency::brl(),
            false,
        ),
    );

    let buy = mk_entry(
        1,
        1,
        date(2026, 1, 10),
        1,
        EntryType::Buy,
        Some(10),
        Some("1000"),
        Some("10.00"),
        Some("10000.00"),
        None,
        "10000.00",
        Currency::brl(),
        None,
    );
    let cc = mk_entry(
        2,
        1,
        date(2026, 5, 31),
        1,
        EntryType::ComeCotas,
        Some(10),
        Some("50"),
        None,
        None,
        None,
        "0",
        Currency::brl(),
        None,
    );

    let state = reprocess_ledger(&[buy, cc], &accounts, &assets, None).unwrap();
    assert_eq!(
        state.position(1, 10).unwrap().quantity,
        Quantity::new(d("950"))
    );
    let h = state.holding(10, Jurisdiction::Br).unwrap();
    assert_eq!(h.quantity, Quantity::new(d("950")));
    assert_eq!(h.total_cost, d("10000.00"));
    assert_eq!(round_output_2(h.avg_price), d("10.53")); // 10000 / 950 = 10.5263...
}

#[test]
fn edge_case_rounding_half_to_even_and_canonical_decimal() {
    // Banker's rounding (half-to-even): 2.5 -> 2, 3.5 -> 4
    assert_eq!(round_half_to_even(d("2.5"), 0), d("2"));
    assert_eq!(round_half_to_even(d("3.5"), 0), d("4"));
    assert_eq!(round_half_to_even(d("-2.5"), 0), d("-2"));
    assert_eq!(round_half_to_even(d("-3.5"), 0), d("-4"));

    // Output rounding to 2 decimal places (half-to-even)
    assert_eq!(round_output_2(d("0.025")), d("0.02"));
    assert_eq!(round_output_2(d("0.035")), d("0.04"));
    assert_eq!(round_output_2(d("2.505")), d("2.50"));
    assert_eq!(round_output_2(d("2.515")), d("2.52"));

    // Canonical decimal formatting & parsing
    assert_eq!(canonical_decimal(d("1234.5000")), "1234.5");
    assert_eq!(canonical_decimal(d("-0.00")), "0");
    assert_eq!(canonical_decimal(d("100.00")), "100");
    assert_eq!(canonical_decimal(d("0.5312748900")), "0.53127489");
    assert_eq!(parse_canonical_decimal("-1234.5").unwrap(), d("-1234.5"));
    assert!(parse_canonical_decimal("1e5").is_err());
    assert!(parse_canonical_decimal("1,234.56").is_err());
}

#[test]
fn edge_case_money_currency_mismatch_returns_validation_error() {
    let brl = Money::brl(d("100.00"));
    let usd = Money::usd(d("50.00"));

    let err_add = brl.checked_add(&usd).unwrap_err();
    assert_eq!(err_add.code, DomainErrorCode::ValidationFailed);
    assert_eq!(err_add.field.as_deref(), Some("currency"));

    let err_sub = brl.checked_sub(&usd).unwrap_err();
    assert_eq!(err_sub.code, DomainErrorCode::ValidationFailed);
    assert_eq!(err_sub.field.as_deref(), Some("currency"));

    let sum = brl.checked_add(&Money::brl(d("25.50"))).unwrap();
    assert_eq!(sum, Money::brl(d("125.50")));
}

#[test]
fn edge_case_valuation_freshness_thresholds_voided_and_future() {
    let as_of = date(2026, 12, 7);
    let mut accounts = BTreeMap::new();
    accounts.insert(
        1,
        mk_account(
            1,
            1,
            "Conta Geral",
            AccountKind::Bank,
            TrackingMode::Balance,
            Jurisdiction::Br,
            Currency::brl(),
        ),
    );

    let mut assets = BTreeMap::new();
    assets.insert(
        1,
        mk_asset(1, AssetKind::Cash, None, "Saldo CC", Currency::brl(), false),
    ); // 35d
    assets.insert(
        2,
        mk_asset(2, AssetKind::Pension, None, "VGBL", Currency::brl(), false),
    ); // 100d
    assets.insert(
        3,
        mk_asset(3, AssetKind::Vehicle, None, "Carro", Currency::brl(), false),
    ); // 190d
    assets.insert(
        4,
        mk_asset(
            4,
            AssetKind::RealEstate,
            None,
            "Imóvel",
            Currency::brl(),
            false,
        ),
    ); // 370d

    let positions = vec![
        Position {
            account_id: 1,
            asset_id: 1,
            quantity: Quantity::new(d("1")),
        },
        Position {
            account_id: 1,
            asset_id: 2,
            quantity: Quantity::new(d("1")),
        },
        Position {
            account_id: 1,
            asset_id: 3,
            quantity: Quantity::new(d("1")),
        },
        Position {
            account_id: 1,
            asset_id: 4,
            quantity: Quantity::new(d("1")),
        },
    ];

    // Asset 1 (cash, 35d): 36 days old (2026-11-01) -> Stale; also add a future valuation (2026-12-08) that must be ignored
    let mut voided_val = mk_valuation(
        10,
        1,
        2,
        date(2026, 12, 7),
        "999999.00",
        Currency::brl(),
        None,
    );
    voided_val.voided_at = Some("2026-12-07T01:00:00Z".to_string());

    let valuations = vec![
        mk_valuation(1, 1, 1, date(2026, 11, 1), "5000.00", Currency::brl(), None), // age 36 > 35 -> Stale
        mk_valuation(2, 1, 1, date(2026, 12, 8), "9999.00", Currency::brl(), None), // future -> ignored
        mk_valuation(
            3,
            1,
            2,
            date(2026, 8, 29),
            "15000.00",
            Currency::brl(),
            None,
        ), // age 100 <= 100 -> Fresh
        voided_val, // voided -> ignored
        mk_valuation(
            4,
            1,
            3,
            date(2026, 5, 30),
            "70000.00",
            Currency::brl(),
            None,
        ), // age 191 > 190 -> Stale
                    // Asset 4 has NO valuation -> Missing
    ];

    let evals = evaluate_positions(&positions, &[], &valuations, &accounts, &assets, as_of);

    let e_cash = evals.iter().find(|e| e.asset_id == 1).unwrap();
    assert_eq!(e_cash.freshness, FreshnessStatus::Stale);
    assert_eq!(e_cash.value_brl, Some(d("5000.00")));
    assert_eq!(e_cash.method, ValuationMethod::Declared);

    let e_pension = evals.iter().find(|e| e.asset_id == 2).unwrap();
    assert_eq!(e_pension.freshness, FreshnessStatus::Fresh);
    assert_eq!(e_pension.value_brl, Some(d("15000.00")));

    let e_vehicle = evals.iter().find(|e| e.asset_id == 3).unwrap();
    assert_eq!(e_vehicle.freshness, FreshnessStatus::Stale);

    let e_real_estate = evals.iter().find(|e| e.asset_id == 4).unwrap();
    assert_eq!(e_real_estate.freshness, FreshnessStatus::Missing);
    assert!(e_real_estate.value_brl.is_none());
}

#[test]
fn edge_case_fingerprint_determinism_and_sequence_priority() {
    let e_a = NewLedgerEntry {
        account_id: 1,
        date: date(2026, 11, 10),
        settlement_date: None,
        entry_type: EntryType::Buy,
        asset_id: Some(41),
        quantity: Some(d("10.00")),
        unit_price: Some(d("20.00")),
        gross_amount: Some(d("200.00")),
        fees: Some(d("0.50")),
        tax_withheld: None,
        net_amount: d("200.50"),
        currency: Currency::brl(),
        fx_rate: None,
        counterpart_account_id: None,
        related_entry_id: None,
        external_id: None,
        source: EntrySource::Manual,
        notes: None,
    };
    let mut e_b = e_a.clone();
    e_b.quantity = Some(d("10"));
    e_b.unit_price = Some(d("20"));
    e_b.gross_amount = Some(d("200"));

    let fp_a = compute_fingerprint(&e_a);
    let fp_b = compute_fingerprint(&e_b);
    assert_eq!(fp_a.len(), 64);
    assert_eq!(fp_a, fp_b);

    let mut e_c = e_a;
    e_c.net_amount = d("201.00");
    assert_ne!(fp_a, compute_fingerprint(&e_c));

    // Inflows before outflows on same day
    assert!(
        assign_sequence_priority(EntryType::OpeningPosition)
            < assign_sequence_priority(EntryType::Buy)
    );
    assert!(assign_sequence_priority(EntryType::Buy) < assign_sequence_priority(EntryType::Sell));
    assert!(
        assign_sequence_priority(EntryType::TransferIn)
            < assign_sequence_priority(EntryType::TransferOut)
    );
}
