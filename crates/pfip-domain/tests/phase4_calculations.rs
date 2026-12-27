//! Phase 4 hand-checked calculations (written before the implementation):
//! performance boundary and flows, TWR, MWR, periods, benchmarks, real return,
//! income and net worth change decomposition (`docs/dominio/calculos.md`).
//!
//! Every expected value below was computed by hand (see
//! `docs/roadmap/especificacoes/fase-4-rentabilidade-e-proventos.md`). All values are synthetic.

use std::collections::BTreeMap;

use jiff::civil::Date;
use proptest::prelude::*;
use rust_decimal::Decimal;
use serde_json::json;

use pfip_domain::{
    Account, AccountKind, AccountStatus, Asset, AssetKind, AssetStatus, BenchmarkCode,
    BusinessCalendar, Currency, EntrySource, EntryType, FlowContext, FreshnessStatus, FxRate,
    IncomeSummaryInput, IndexValue, Jurisdiction, LedgerEntry, MwrStatus, PerformanceFlow,
    PerformancePeriod, PositionKey, PositionPoint, Quantity, SnapshotPosition, TrackingMode,
    ValuationMethod, annualize, collect_income_items, compute_benchmark, compute_mwr,
    compute_performance_flows, compute_twr, decompose_networth_change, in_performance_boundary,
    parse_benchmark_code, parse_policy_benchmark, real_return, resolve_period_from, round_output_2,
    summarize_income, unit_values_from_rows,
};

// ---------------------------------------------------------------------------
// Builders
// ---------------------------------------------------------------------------

fn dec(s: &str) -> Decimal {
    Decimal::from_str_exact(s).expect("valid decimal literal")
}

fn d(year: i16, month: i8, day: i8) -> Date {
    Date::new(year, month, day).expect("valid civil date")
}

fn pct(fraction: Decimal) -> Decimal {
    round_output_2(fraction * Decimal::from(100))
}

fn mk_account(id: i64, mode: TrackingMode, synthetic_asset_id: Option<i64>) -> Account {
    Account {
        id,
        institution_id: 1,
        name: format!("Conta {id}"),
        kind: AccountKind::Brokerage,
        tracking_mode: mode,
        jurisdiction: Jurisdiction::Br,
        currency: Currency::brl(),
        status: AccountStatus::Active,
        history_complete_since: Some(d(2025, 1, 1)),
        synthetic_asset_id,
        external_refs: json!({}),
        notes: None,
        created_at: "2025-01-01T00:00:00Z".to_string(),
        updated_at: "2025-01-01T00:00:00Z".to_string(),
    }
}

fn mk_asset(id: i64, kind: AssetKind, currency: Currency) -> Asset {
    Asset {
        id,
        kind,
        symbol: Some(format!("ATV{id}")),
        name: format!("Ativo {id}"),
        currency,
        identifiers: json!({}),
        terms: json!({}),
        reserved: false,
        price_source: None,
        status: AssetStatus::Active,
        created_at: "2025-01-01T00:00:00Z".to_string(),
        updated_at: "2025-01-01T00:00:00Z".to_string(),
    }
}

#[allow(clippy::too_many_arguments)]
fn mk_entry(
    id: i64,
    account_id: i64,
    date: Date,
    entry_type: EntryType,
    asset_id: Option<i64>,
    quantity: Option<&str>,
    gross: Option<&str>,
    net: &str,
    currency: Currency,
    fx_rate: Option<&str>,
) -> LedgerEntry {
    LedgerEntry {
        id,
        account_id,
        date,
        settlement_date: None,
        sequence: id,
        entry_type,
        asset_id,
        quantity: quantity.map(dec),
        unit_price: None,
        gross_amount: gross.map(dec),
        fees: None,
        tax_withheld: None,
        net_amount: dec(net),
        currency,
        fx_rate: fx_rate.map(dec),
        counterpart_account_id: None,
        related_entry_id: None,
        external_id: None,
        fingerprint: format!("fp-{id}"),
        source: EntrySource::Manual,
        notes: None,
        created_by: "user".to_string(),
        created_at: "2026-01-01T00:00:00Z".to_string(),
        voided_at: None,
        voided_by: None,
        void_reason: None,
    }
}

fn mk_row(
    date: Date,
    account_id: i64,
    asset_id: i64,
    quantity: &str,
    value_brl: Option<&str>,
    currency: Currency,
    value_original: Option<&str>,
) -> SnapshotPosition {
    SnapshotPosition {
        date,
        account_id,
        asset_id,
        quantity: Quantity::new(dec(quantity)),
        price_used: None,
        price_date: Some(date),
        valuation_method: ValuationMethod::MarketPrice,
        value_original: value_original.map(dec),
        currency,
        value_brl: value_brl.map(dec),
        allocation_class_id: None,
        freshness: if value_brl.is_some() {
            FreshnessStatus::Fresh
        } else {
            FreshnessStatus::Missing
        },
    }
}

fn key(account_id: i64, asset_id: i64) -> PositionKey {
    PositionKey {
        account_id,
        asset_id,
    }
}

fn point(quantity: &str, value: Option<&str>) -> PositionPoint {
    PositionPoint {
        quantity: dec(quantity),
        value_brl: value.map(dec),
    }
}

fn flow(date: Date, k: PositionKey, amount: Option<&str>) -> PerformanceFlow {
    PerformanceFlow {
        date,
        key: k,
        amount_brl: amount.map(dec),
    }
}

fn mk_index(code: &str, date: Date, value: &str) -> IndexValue {
    IndexValue {
        index_code: code.to_string(),
        date,
        value: dec(value),
        source: "test".to_string(),
        collected_at: "2026-12-07T21:00:00Z".to_string(),
    }
}

fn mk_fx(date: Date, sell: &str) -> FxRate {
    FxRate {
        currency: Currency::usd(),
        date,
        buy: dec(sell),
        sell: dec(sell),
        source: "bcb_ptax".to_string(),
        collected_at: "2026-12-07T21:00:00Z".to_string(),
    }
}

fn calendar() -> BusinessCalendar {
    BusinessCalendar::br_national(2023, 2028)
}

// ---------------------------------------------------------------------------
// 2.1 Boundary
// ---------------------------------------------------------------------------

#[test]
fn boundary_excludes_cash_real_estate_and_vehicles_only() {
    assert!(!in_performance_boundary(AssetKind::Cash));
    assert!(!in_performance_boundary(AssetKind::RealEstate));
    assert!(!in_performance_boundary(AssetKind::Vehicle));
    for kind in [
        AssetKind::StockBr,
        AssetKind::Fii,
        AssetKind::Treasury,
        AssetKind::Fgts,
        AssetKind::Pension,
        AssetKind::TradingBalance,
        AssetKind::Crypto,
        AssetKind::EtfForeign,
    ] {
        assert!(in_performance_boundary(kind), "{kind:?} must be inside");
    }
}

// ---------------------------------------------------------------------------
// 2.2 Flows
// ---------------------------------------------------------------------------

#[test]
fn flows_follow_the_table_for_ledger_and_balance_accounts() {
    let accounts = BTreeMap::from([
        (1, mk_account(1, TrackingMode::Ledger, None)),
        (2, mk_account(2, TrackingMode::Ledger, None)),
        (3, mk_account(3, TrackingMode::Balance, Some(30))),
    ]);
    let assets = BTreeMap::from([
        (10, mk_asset(10, AssetKind::StockBr, Currency::brl())),
        (11, mk_asset(11, AssetKind::Cash, Currency::brl())),
        (12, mk_asset(12, AssetKind::EtfForeign, Currency::usd())),
        (13, mk_asset(13, AssetKind::StockBr, Currency::brl())),
        (30, mk_asset(30, AssetKind::Fgts, Currency::brl())),
    ]);
    let day = d(2026, 12, 2);
    // Unit value of asset 10 on `day` = 250 / 10 = 25.
    let rows = vec![mk_row(day, 2, 10, "10", Some("250"), Currency::brl(), None)];
    let unit_values = unit_values_from_rows(&rows);
    let fx_rates = vec![mk_fx(day, "5.2")];
    let cal = calendar();
    let ctx = FlowContext {
        accounts: &accounts,
        assets: &assets,
        unit_values: &unit_values,
        fx_rates: &fx_rates,
        calendar: &cal,
    };
    let brl = Currency::brl;
    let entries = vec![
        mk_entry(
            1,
            1,
            day,
            EntryType::Buy,
            Some(10),
            Some("8"),
            Some("200"),
            "200.50",
            brl(),
            None,
        ),
        mk_entry(
            2,
            1,
            day,
            EntryType::Sell,
            Some(10),
            Some("10"),
            Some("300.40"),
            "300",
            brl(),
            None,
        ),
        mk_entry(
            3,
            1,
            day,
            EntryType::Dividend,
            Some(10),
            None,
            Some("8.40"),
            "8.40",
            brl(),
            None,
        ),
        mk_entry(
            4,
            1,
            day,
            EntryType::Interest,
            Some(11),
            None,
            Some("3"),
            "3",
            brl(),
            None,
        ),
        mk_entry(
            5,
            3,
            day,
            EntryType::Deposit,
            None,
            None,
            None,
            "500",
            brl(),
            None,
        ),
        mk_entry(
            6,
            3,
            day,
            EntryType::Withdrawal,
            None,
            None,
            None,
            "100",
            brl(),
            None,
        ),
        mk_entry(
            7,
            3,
            day,
            EntryType::Interest,
            None,
            None,
            None,
            "12",
            brl(),
            None,
        ),
        mk_entry(
            8,
            1,
            day,
            EntryType::TransferOut,
            Some(10),
            Some("10"),
            None,
            "0",
            brl(),
            None,
        ),
        mk_entry(
            9,
            2,
            day,
            EntryType::TransferIn,
            Some(10),
            Some("10"),
            None,
            "0",
            brl(),
            None,
        ),
        mk_entry(
            10,
            2,
            day,
            EntryType::BonusShares,
            Some(10),
            Some("2"),
            None,
            "0",
            brl(),
            None,
        ),
        mk_entry(
            11,
            2,
            day,
            EntryType::OpeningPosition,
            Some(10),
            Some("4"),
            Some("40"),
            "40",
            brl(),
            None,
        ),
        mk_entry(
            12,
            2,
            day,
            EntryType::Split,
            Some(10),
            Some("2"),
            None,
            "0",
            brl(),
            None,
        ),
        mk_entry(
            13,
            1,
            day,
            EntryType::Buy,
            Some(12),
            Some("1"),
            Some("100"),
            "100",
            Currency::usd(),
            Some("5.0"),
        ),
        mk_entry(
            14,
            1,
            day,
            EntryType::Dividend,
            Some(12),
            None,
            Some("10"),
            "10",
            Currency::usd(),
            None,
        ),
        mk_entry(
            15,
            1,
            day,
            EntryType::TransferIn,
            Some(13),
            Some("1"),
            None,
            "0",
            brl(),
            None,
        ),
        // Outside the window (from, to]: ignored.
        mk_entry(
            16,
            1,
            d(2026, 12, 1),
            EntryType::Buy,
            Some(10),
            Some("1"),
            Some("25"),
            "25",
            brl(),
            None,
        ),
    ];
    let flows = compute_performance_flows(&entries, &ctx, d(2026, 12, 1), d(2026, 12, 2));
    let by_entry: Vec<(PositionKey, Option<Decimal>)> =
        flows.iter().map(|f| (f.key, f.amount_brl)).collect();
    let expected = vec![
        (key(1, 10), Some(dec("200.50"))),
        (key(1, 10), Some(dec("-300"))),
        (key(1, 10), Some(dec("-8.40"))),
        (key(3, 30), Some(dec("500"))),
        (key(3, 30), Some(dec("-100"))),
        (key(1, 10), Some(dec("-250"))),
        (key(2, 10), Some(dec("250"))),
        (key(2, 10), Some(dec("50"))),
        (key(2, 10), Some(dec("100"))),
        (key(1, 12), Some(dec("500.0"))),
        (key(1, 12), Some(dec("-52.0"))),
        (key(1, 13), None),
    ];
    assert_eq!(by_entry, expected);
    assert!(flows.iter().all(|f| f.date == day));
}

#[test]
fn voided_entries_produce_no_flow() {
    let accounts = BTreeMap::from([(1, mk_account(1, TrackingMode::Ledger, None))]);
    let assets = BTreeMap::from([(10, mk_asset(10, AssetKind::StockBr, Currency::brl()))]);
    let unit_values = BTreeMap::new();
    let cal = calendar();
    let ctx = FlowContext {
        accounts: &accounts,
        assets: &assets,
        unit_values: &unit_values,
        fx_rates: &[],
        calendar: &cal,
    };
    let mut buy = mk_entry(
        1,
        1,
        d(2026, 12, 2),
        EntryType::Buy,
        Some(10),
        Some("1"),
        Some("10"),
        "10",
        Currency::brl(),
        None,
    );
    buy.voided_at = Some("2026-12-03T00:00:00Z".to_string());
    assert!(compute_performance_flows(&[buy], &ctx, d(2026, 12, 1), d(2026, 12, 3)).is_empty());
}

// ---------------------------------------------------------------------------
// 2.3 TWR
// ---------------------------------------------------------------------------

#[test]
fn twr_hand_checked_spec_case_is_six_percent() {
    let k = key(1, 10);
    let positions = BTreeMap::from([
        (
            d(2026, 11, 30),
            BTreeMap::from([(k, point("10", Some("1000")))]),
        ),
        (
            d(2026, 12, 1),
            BTreeMap::from([(k, point("10", Some("1050")))]),
        ),
        (
            d(2026, 12, 2),
            BTreeMap::from([(k, point("15", Some("1560")))]),
        ),
    ]);
    let flows = vec![flow(d(2026, 12, 2), k, Some("500"))];
    let result = compute_twr(&positions, &flows, d(2026, 11, 30), d(2026, 12, 2));
    let twr = result.twr.expect("twr");
    assert_eq!(pct(twr), dec("6.00"));
    assert!((result.factor - dec("1.06")).abs() < dec("0.000000000000000000001"));
    assert_eq!(result.steps, 2);
    assert_eq!(result.partial_steps, 0);
    assert_eq!(result.start_value, dec("1000"));
    assert_eq!(result.end_value, dec("1560"));
    assert_eq!(result.net_flows, dec("500"));
    // Every position comparable: result = end − start − flows = 1 560 − 1 000 − 500 = 60.
    assert_eq!(result.result, dec("60"));
    assert_eq!(result.series.len(), 3);
    assert_eq!(pct(result.series[1].cumulative), dec("5.00"));
    assert_eq!(pct(result.series[2].cumulative), dec("6.00"));
}

#[test]
fn twr_ignores_positions_without_value_in_a_step() {
    let a = key(1, 10);
    let b = key(1, 11);
    let positions = BTreeMap::from([
        (
            d(2026, 11, 30),
            BTreeMap::from([(a, point("10", Some("1000"))), (b, point("5", Some("500")))]),
        ),
        (
            d(2026, 12, 1),
            BTreeMap::from([(a, point("10", Some("1100"))), (b, point("5", None))]),
        ),
    ]);
    let result = compute_twr(&positions, &[], d(2026, 11, 30), d(2026, 12, 1));
    assert_eq!(pct(result.twr.expect("twr")), dec("10.00"));
    assert_eq!(result.partial_steps, 1);
    // Only A counts in the result: 1 100 − 1 000 = 100 (B lost its value, not 500 reais).
    assert_eq!(result.result, dec("100"));
}

#[test]
fn twr_result_ignores_a_position_that_gains_its_value_in_the_period() {
    // Hand-checked: A goes 1 000 → 1 050 → 1 100; B (5 units) has no quote on the first day
    // and is worth 500 from the second on. Steps: A only (1 050 ÷ 1 000), then A and B
    // ((1 100 + 500) ÷ (1 050 + 500)). Result counts only comparable positions:
    // 50 + (1 600 − 1 550) = 100, not end − start = 1 600 − 1 000 = 600.
    let a = key(1, 10);
    let b = key(1, 11);
    let positions = BTreeMap::from([
        (
            d(2026, 11, 30),
            BTreeMap::from([(a, point("10", Some("1000"))), (b, point("5", None))]),
        ),
        (
            d(2026, 12, 1),
            BTreeMap::from([(a, point("10", Some("1050"))), (b, point("5", Some("500")))]),
        ),
        (
            d(2026, 12, 2),
            BTreeMap::from([(a, point("10", Some("1100"))), (b, point("5", Some("500")))]),
        ),
    ]);
    let result = compute_twr(&positions, &[], d(2026, 11, 30), d(2026, 12, 2));
    assert_eq!(result.start_value, dec("1000"));
    assert_eq!(result.end_value, dec("1600"));
    assert_eq!(result.partial_steps, 1);
    assert_eq!(result.result, dec("100"));
    // 1.05 × (1 600 ÷ 1 550) − 1 = 0.083870967… → 8.39 %
    assert_eq!(pct(result.twr.expect("twr")), dec("8.39"));
}

#[test]
fn twr_spans_days_without_snapshot_and_counts_income_as_outflow() {
    let k = key(1, 10);
    let positions = BTreeMap::from([
        (
            d(2026, 11, 27),
            BTreeMap::from([(k, point("10", Some("1000")))]),
        ),
        (
            d(2026, 11, 30),
            BTreeMap::from([(k, point("10", Some("1000")))]),
        ),
    ]);
    // Dividend of 10 received on a day without snapshot.
    let flows = vec![flow(d(2026, 11, 28), k, Some("-10"))];
    let result = compute_twr(&positions, &flows, d(2026, 11, 27), d(2026, 11, 30));
    assert_eq!(pct(result.twr.expect("twr")), dec("1.00"));
    assert_eq!(result.steps, 1);
}

#[test]
fn twr_series_starts_when_previous_value_is_zero() {
    let k = key(1, 10);
    let positions = BTreeMap::from([
        (d(2026, 11, 30), BTreeMap::new()),
        (
            d(2026, 12, 1),
            BTreeMap::from([(k, point("10", Some("1000")))]),
        ),
        (
            d(2026, 12, 2),
            BTreeMap::from([(k, point("10", Some("1100")))]),
        ),
    ]);
    let flows = vec![flow(d(2026, 12, 1), k, Some("1000"))];
    let result = compute_twr(&positions, &flows, d(2026, 11, 30), d(2026, 12, 2));
    assert_eq!(pct(result.twr.expect("twr")), dec("10.00"));
    assert_eq!(result.series_start, Some(d(2026, 12, 1)));
}

#[test]
fn twr_without_any_valued_step_returns_none() {
    let positions = BTreeMap::from([(d(2026, 11, 30), BTreeMap::new())]);
    let result = compute_twr(&positions, &[], d(2026, 11, 30), d(2026, 11, 30));
    assert!(result.twr.is_none());
    assert_eq!(result.steps, 0);
}

#[test]
fn twr_unvalued_flow_excludes_the_position_from_the_step() {
    let a = key(1, 10);
    let b = key(1, 11);
    let positions = BTreeMap::from([
        (
            d(2026, 11, 30),
            BTreeMap::from([(a, point("10", Some("1000")))]),
        ),
        (
            d(2026, 12, 1),
            BTreeMap::from([(a, point("10", Some("1020"))), (b, point("1", Some("300")))]),
        ),
    ]);
    let flows = vec![flow(d(2026, 12, 1), b, None)];
    let result = compute_twr(&positions, &flows, d(2026, 11, 30), d(2026, 12, 1));
    assert_eq!(pct(result.twr.expect("twr")), dec("2.00"));
    assert_eq!(result.unvalued_flow_steps, 1);
}

proptest! {
    /// "Rentabilidade de um período é o encadeamento das rentabilidades diárias"
    /// (`docs/arquitetura/qualidade.md`).
    #[test]
    fn twr_of_a_period_is_the_chain_of_its_sub_periods(
        v in proptest::collection::vec(100u32..100_000u32, 4),
        f in proptest::collection::vec(-50i32..50i32, 4),
    ) {
        let k = key(1, 10);
        let dates = [d(2026, 12, 1), d(2026, 12, 2), d(2026, 12, 3), d(2026, 12, 4)];
        let positions: BTreeMap<_, _> = dates
            .iter()
            .zip(v.iter())
            .map(|(date, value)| {
                (*date, BTreeMap::from([(k, PositionPoint {
                    quantity: Decimal::ONE,
                    value_brl: Some(Decimal::from(*value)),
                })]))
            })
            .collect();
        let flows: Vec<_> = dates[1..]
            .iter()
            .zip(f.iter())
            .map(|(date, amount)| PerformanceFlow {
                date: *date,
                key: k,
                amount_brl: Some(Decimal::from(*amount)),
            })
            .collect();
        let whole = compute_twr(&positions, &flows, dates[0], dates[3]);
        let first = compute_twr(&positions, &flows, dates[0], dates[1]);
        let rest = compute_twr(&positions, &flows, dates[1], dates[3]);
        let chained = (Decimal::ONE + first.twr.unwrap()) * (Decimal::ONE + rest.twr.unwrap())
            - Decimal::ONE;
        prop_assert!((whole.twr.unwrap() - chained).abs() < dec("0.0000000001"));
    }
}

// ---------------------------------------------------------------------------
// 2.4 MWR
// ---------------------------------------------------------------------------

#[test]
fn mwr_hand_checked_ten_percent_in_one_year() {
    let result = compute_mwr(
        d(2025, 12, 1),
        d(2026, 12, 1),
        dec("1000"),
        &[],
        dec("1100"),
    );
    assert_eq!(result.status, MwrStatus::Ok);
    assert_eq!(pct(result.annual_rate.expect("annual")), dec("10.00"));
    assert_eq!(pct(result.period_rate.expect("period")), dec("10.00"));
}

#[test]
fn mwr_with_contribution_in_the_middle_is_ten_percent_a_year() {
    // -1000 at t=0, -1100 at t=365 (contribution), +2420 at t=730.
    // NPV(10%) = -1000 - 1100/1.1 + 2420/1.21 = 0.
    let from = d(2024, 1, 1);
    let mid = d(2024, 12, 31); // 365 days later (2024 is a leap year)
    let to = d(2025, 12, 31); // 730 days after `from`
    let result = compute_mwr(from, to, dec("1000"), &[(mid, dec("1100"))], dec("2420"));
    assert_eq!(result.status, MwrStatus::Ok);
    assert_eq!(pct(result.annual_rate.expect("annual")), dec("10.00"));
    assert_eq!(pct(result.period_rate.expect("period")), dec("21.00"));
}

#[test]
fn mwr_reports_no_unique_solution_instead_of_a_number() {
    // -1000 at 0, +2470 at 365, -1512 at 730: roots at 12% and 35% a year.
    let from = d(2024, 1, 1);
    let result = compute_mwr(
        from,
        d(2025, 12, 31),
        dec("1000"),
        &[
            (d(2024, 12, 31), dec("-2470")),
            (d(2025, 12, 31), dec("1512")),
        ],
        dec("0"),
    );
    assert_eq!(result.status, MwrStatus::NoUniqueSolution);
    assert!(result.annual_rate.is_none());
    assert!(result.period_rate.is_none());
}

#[test]
fn mwr_reports_no_solution_and_not_enough_data() {
    let total_loss = compute_mwr(d(2025, 12, 1), d(2026, 12, 1), dec("1000"), &[], dec("0"));
    assert_eq!(total_loss.status, MwrStatus::NoSolution);
    let same_day = compute_mwr(
        d(2026, 12, 1),
        d(2026, 12, 1),
        dec("1000"),
        &[],
        dec("1000"),
    );
    assert_eq!(same_day.status, MwrStatus::NotEnoughData);
    let nothing = compute_mwr(d(2025, 12, 1), d(2026, 12, 1), dec("0"), &[], dec("0"));
    assert_eq!(nothing.status, MwrStatus::NotEnoughData);
}

// ---------------------------------------------------------------------------
// 2.5 Periods
// ---------------------------------------------------------------------------

#[test]
fn standard_periods_start_at_the_end_of_the_documented_day() {
    let as_of = d(2026, 12, 7);
    assert_eq!(
        resolve_period_from(PerformancePeriod::Month, as_of, None),
        Some(d(2026, 11, 30))
    );
    assert_eq!(
        resolve_period_from(PerformancePeriod::Ytd, as_of, None),
        Some(d(2025, 12, 31))
    );
    assert_eq!(
        resolve_period_from(PerformancePeriod::M12, as_of, None),
        Some(d(2025, 12, 7))
    );
    assert_eq!(
        resolve_period_from(PerformancePeriod::M24, as_of, None),
        Some(d(2024, 12, 7))
    );
    assert_eq!(
        resolve_period_from(PerformancePeriod::M36, as_of, None),
        Some(d(2023, 12, 7))
    );
    assert_eq!(
        resolve_period_from(PerformancePeriod::Inception, as_of, None),
        None
    );
    assert_eq!(
        resolve_period_from(PerformancePeriod::Custom, as_of, Some(d(2026, 6, 30))),
        Some(d(2026, 6, 30))
    );
    // Month arithmetic clamps to the end of February.
    assert_eq!(
        resolve_period_from(PerformancePeriod::M12, d(2028, 2, 29), None),
        Some(d(2027, 2, 28))
    );
}

#[test]
fn annualize_only_from_one_year_and_real_return() {
    assert_eq!(
        pct(annualize(dec("0.21"), 730).expect("annualized")),
        dec("10.00")
    );
    assert!(annualize(dec("0.05"), 100).is_none());
    assert_eq!(
        pct(real_return(dec("0.10"), dec("0.04")).expect("real")),
        dec("5.77")
    );
    assert!(real_return(dec("0.10"), dec("-1")).is_none());
}

// ---------------------------------------------------------------------------
// 2.6 Benchmarks
// ---------------------------------------------------------------------------

#[test]
fn policy_benchmark_formats_are_parsed() {
    assert_eq!(parse_policy_benchmark("CDI"), Some(BenchmarkCode::Cdi));
    assert_eq!(parse_policy_benchmark(" ipca "), Some(BenchmarkCode::Ipca));
    assert_eq!(
        parse_policy_benchmark("IPCA+6%"),
        Some(BenchmarkCode::IpcaPlus {
            real_rate: dec("0.06")
        })
    );
    assert_eq!(
        parse_policy_benchmark("ipca + 5,5%"),
        Some(BenchmarkCode::IpcaPlus {
            real_rate: dec("0.055")
        })
    );
    assert_eq!(parse_policy_benchmark("IBOV"), Some(BenchmarkCode::Ibov));
    assert_eq!(parse_policy_benchmark("USD"), Some(BenchmarkCode::Usd));
    assert_eq!(
        parse_policy_benchmark("US_EQUITY_BRL"),
        Some(BenchmarkCode::UsEquityBrl)
    );
    assert_eq!(parse_policy_benchmark("IPCA+abc"), None);
    assert_eq!(parse_policy_benchmark("poupança"), None);
    assert_eq!(
        parse_benchmark_code("IPCA_PLUS", Some(dec("0.06"))),
        Some(BenchmarkCode::IpcaPlus {
            real_rate: dec("0.06")
        })
    );
    assert_eq!(parse_benchmark_code("IPCA_PLUS", None), None);
    assert_eq!(parse_benchmark_code("cdi", None), Some(BenchmarkCode::Cdi));
    assert_eq!(
        BenchmarkCode::IpcaPlus {
            real_rate: dec("0.06")
        }
        .label(),
        "IPCA + 6,00%"
    );
    assert_eq!(BenchmarkCode::UsEquityBrl.code(), "US_EQUITY_BRL");
}

#[test]
fn cdi_is_the_product_of_daily_rates_with_one_day_lag_allowed() {
    let cal = calendar();
    let full = vec![
        mk_index("CDI", d(2026, 12, 1), "0.0004"),
        mk_index("CDI", d(2026, 12, 2), "0.0004"),
        mk_index("CDI", d(2026, 12, 3), "0.0004"),
    ];
    let r = compute_benchmark(
        &BenchmarkCode::Cdi,
        d(2026, 11, 30),
        d(2026, 12, 3),
        &full,
        &[],
        &cal,
    );
    assert!(r.available);
    assert_eq!(r.return_rate, Some(dec("0.001200480064")));
    assert_eq!(pct(r.return_rate.unwrap()), dec("0.12"));
    assert!(!r.partial);

    let lagged = &full[..2];
    let r = compute_benchmark(
        &BenchmarkCode::Cdi,
        d(2026, 11, 30),
        d(2026, 12, 3),
        lagged,
        &[],
        &cal,
    );
    assert!(r.available);
    assert_eq!(r.return_rate, Some(dec("0.00080016")));
    assert_eq!(r.coverage_to, Some(d(2026, 12, 2)));

    let gap = vec![full[0].clone(), full[2].clone()];
    let r = compute_benchmark(
        &BenchmarkCode::Cdi,
        d(2026, 11, 30),
        d(2026, 12, 3),
        &gap,
        &[],
        &cal,
    );
    assert!(!r.available);
    assert!(r.return_rate.is_none());
    assert!(r.note.is_some());
}

#[test]
fn ipca_uses_whole_months_and_marks_partial_periods() {
    let cal = calendar();
    let ipca = vec![
        mk_index("IPCA", d(2026, 1, 1), "0.0050"),
        mk_index("IPCA", d(2026, 2, 1), "0.0040"),
        mk_index("IPCA", d(2026, 3, 1), "0.0030"),
    ];
    let r = compute_benchmark(
        &BenchmarkCode::Ipca,
        d(2025, 12, 31),
        d(2026, 3, 31),
        &ipca,
        &[],
        &cal,
    );
    assert!(r.available);
    assert!(!r.partial);
    assert_eq!(r.months, Some(3));
    assert_eq!(r.return_rate, Some(dec("0.012047060")));
    assert_eq!(pct(r.return_rate.unwrap()), dec("1.20"));

    let plus = compute_benchmark(
        &BenchmarkCode::IpcaPlus {
            real_rate: dec("0.06"),
        },
        d(2025, 12, 31),
        d(2026, 3, 31),
        &ipca,
        &[],
        &cal,
    );
    assert!(plus.available);
    assert_eq!(pct(plus.return_rate.unwrap()), dec("2.69"));

    // April is not complete: partial.
    let r = compute_benchmark(
        &BenchmarkCode::Ipca,
        d(2025, 12, 31),
        d(2026, 4, 15),
        &ipca,
        &[],
        &cal,
    );
    assert!(r.available);
    assert!(r.partial);
    assert_eq!(r.months, Some(3));
    // April complete but not published: partial, coverage up to March.
    let r = compute_benchmark(
        &BenchmarkCode::Ipca,
        d(2025, 12, 31),
        d(2026, 4, 30),
        &ipca,
        &[],
        &cal,
    );
    assert!(r.partial);
    assert_eq!(r.coverage_to, Some(d(2026, 3, 31)));
    // No whole month inside the period.
    let r = compute_benchmark(
        &BenchmarkCode::Ipca,
        d(2026, 3, 10),
        d(2026, 3, 31),
        &ipca,
        &[],
        &cal,
    );
    assert!(!r.available);
}

#[test]
fn dollar_levels_and_us_equity_in_reais() {
    let cal = calendar();
    let fx = vec![
        mk_fx(d(2026, 11, 30), "5.00"),
        mk_fx(d(2026, 12, 4), "5.25"),
    ];
    let levels = vec![
        mk_index("IBOV", d(2026, 11, 30), "120000"),
        mk_index("IBOV", d(2026, 12, 4), "126000"),
        mk_index("US_EQUITY", d(2026, 11, 30), "500"),
        mk_index("US_EQUITY", d(2026, 12, 4), "510"),
    ];
    let from = d(2026, 11, 30);
    let to = d(2026, 12, 4);
    let usd = compute_benchmark(&BenchmarkCode::Usd, from, to, &[], &fx, &cal);
    assert_eq!(pct(usd.return_rate.unwrap()), dec("5.00"));
    let ibov = compute_benchmark(&BenchmarkCode::Ibov, from, to, &levels, &fx, &cal);
    assert_eq!(pct(ibov.return_rate.unwrap()), dec("5.00"));
    let us = compute_benchmark(&BenchmarkCode::UsEquityBrl, from, to, &levels, &fx, &cal);
    assert_eq!(pct(us.return_rate.unwrap()), dec("7.10"));
    // A Saturday `to` falls back to the latest level on or before it.
    let sat = compute_benchmark(
        &BenchmarkCode::Ibov,
        from,
        d(2026, 12, 5),
        &levels,
        &fx,
        &cal,
    );
    assert_eq!(pct(sat.return_rate.unwrap()), dec("5.00"));
    // No level near `from`: unavailable.
    let old = compute_benchmark(&BenchmarkCode::Ibov, d(2026, 10, 1), to, &levels, &fx, &cal);
    assert!(!old.available);
    assert!(old.note.is_some());
}

// ---------------------------------------------------------------------------
// 2.7 Income
// ---------------------------------------------------------------------------

#[test]
fn income_hand_checked_fii_yields_and_monthly_breakdown() {
    let brl = Currency::brl;
    let cal = calendar();
    let entries = vec![
        mk_entry(
            1,
            1,
            d(2026, 3, 14),
            EntryType::FundDistribution,
            Some(57),
            None,
            Some("8.40"),
            "8.40",
            brl(),
            None,
        ),
        mk_entry(
            2,
            1,
            d(2026, 6, 14),
            EntryType::FundDistribution,
            Some(57),
            None,
            Some("8.40"),
            "8.40",
            brl(),
            None,
        ),
        mk_entry(
            3,
            1,
            d(2026, 11, 14),
            EntryType::FundDistribution,
            Some(57),
            None,
            Some("8.40"),
            "8.40",
            brl(),
            None,
        ),
        mk_entry(
            4,
            1,
            d(2026, 11, 20),
            EntryType::Jcp,
            Some(41),
            None,
            Some("100"),
            "85",
            brl(),
            None,
        ),
        mk_entry(
            5,
            1,
            d(2026, 11, 25),
            EntryType::Dividend,
            Some(12),
            None,
            Some("10"),
            "10",
            Currency::usd(),
            Some("5.0"),
        ),
        // Before `from`: outside the window and outside `income_12m`.
        mk_entry(
            6,
            1,
            d(2025, 11, 1),
            EntryType::FundDistribution,
            Some(57),
            None,
            Some("7"),
            "7",
            brl(),
            None,
        ),
        // Not income.
        mk_entry(
            7,
            1,
            d(2026, 11, 20),
            EntryType::Buy,
            Some(57),
            Some("1"),
            Some("100"),
            "100",
            brl(),
            None,
        ),
    ];
    let (items, unconverted) = collect_income_items(&entries, &[], &cal);
    assert_eq!(unconverted, 0);
    assert_eq!(items.len(), 6);

    let cost = BTreeMap::from([(57, dec("1000")), (41, dec("0"))]);
    let value = BTreeMap::from([(57, dec("1050"))]);
    let class = BTreeMap::from([(57, 5), (41, 4), (12, 6)]);
    let summary = summarize_income(&IncomeSummaryInput {
        items: &items,
        from: d(2025, 12, 8),
        to: d(2026, 12, 7),
        as_of: d(2026, 12, 7),
        cost_by_asset: &cost,
        value_by_asset: &value,
        class_by_asset: &class,
    });
    assert_eq!(summary.total_gross, dec("175.20"));
    assert_eq!(summary.total_net, dec("160.20"));
    assert_eq!(summary.total_withheld, dec("15.00"));
    assert_eq!(summary.income_12m, dec("160.20"));

    let fii = summary
        .by_asset
        .iter()
        .find(|r| r.asset_id == Some(57))
        .expect("fii row");
    assert_eq!(fii.net, dec("25.20"));
    assert_eq!(fii.income_12m, dec("25.20"));
    assert_eq!(pct(fii.yield_on_cost.unwrap()), dec("2.52"));
    assert_eq!(pct(fii.yield_on_value.unwrap()), dec("2.40"));
    let jcp = summary
        .by_asset
        .iter()
        .find(|r| r.asset_id == Some(41))
        .expect("jcp row");
    assert!(jcp.yield_on_cost.is_none(), "zero cost has no yield");
    assert!(jcp.yield_on_value.is_none(), "missing value has no yield");

    let nov = summary
        .by_month
        .iter()
        .find(|m| m.month == "2026-11")
        .expect("november");
    assert_eq!(nov.gross, dec("158.40"));
    assert_eq!(nov.net, dec("143.40"));
    assert_eq!(nov.by_type.len(), 3);
    // Every month of the window, in order, including those without income.
    let months: Vec<&str> = summary.by_month.iter().map(|m| m.month.as_str()).collect();
    assert_eq!(months.len(), 13, "2025-12 through 2026-12");
    assert_eq!(months.first(), Some(&"2025-12"));
    assert_eq!(months.last(), Some(&"2026-12"));
    assert!(months.windows(2).all(|w| w[0] < w[1]));
    let empty = summary
        .by_month
        .iter()
        .find(|m| m.month == "2026-08")
        .expect("august, without income");
    assert_eq!(empty.gross, Decimal::ZERO);
    assert_eq!(empty.net, Decimal::ZERO);
    assert!(empty.by_type.is_empty());

    let fii_class = summary
        .by_class
        .iter()
        .find(|c| c.allocation_class_id == Some(5))
        .expect("fii class");
    assert_eq!(fii_class.income_12m, dec("25.20"));

    // Average over 12 months of the FII alone: 25.20 / 12 = 2.10.
    let only_fii: Vec<_> = items
        .iter()
        .filter(|i| i.asset_id == Some(57))
        .cloned()
        .collect();
    let fii_summary = summarize_income(&IncomeSummaryInput {
        items: &only_fii,
        from: d(2025, 12, 8),
        to: d(2026, 12, 7),
        as_of: d(2026, 12, 7),
        cost_by_asset: &cost,
        value_by_asset: &value,
        class_by_asset: &class,
    });
    assert_eq!(fii_summary.monthly_avg_12m, dec("2.10"));
}

#[test]
fn income_in_foreign_currency_without_rate_uses_ptax_or_is_counted_unconverted() {
    let cal = calendar();
    let entries = vec![
        mk_entry(
            1,
            1,
            d(2026, 12, 2),
            EntryType::Dividend,
            Some(12),
            None,
            Some("10"),
            "10",
            Currency::usd(),
            None,
        ),
        mk_entry(
            2,
            1,
            d(2026, 12, 2),
            EntryType::Dividend,
            Some(13),
            None,
            Some("5"),
            "5",
            Currency::eur(),
            None,
        ),
    ];
    let (items, unconverted) =
        collect_income_items(&entries, &[mk_fx(d(2026, 12, 2), "5.2")], &cal);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].net_brl, dec("52.0"));
    assert_eq!(unconverted, 1);
}

// ---------------------------------------------------------------------------
// 2.8 Net worth change decomposition
// ---------------------------------------------------------------------------

#[test]
fn decomposition_hand_checked_case_sums_to_the_change() {
    let assets = BTreeMap::from([
        (1, mk_asset(1, AssetKind::Cash, Currency::brl())),
        (10, mk_asset(10, AssetKind::StockBr, Currency::brl())),
        (20, mk_asset(20, AssetKind::RealEstate, Currency::brl())),
        (30, mk_asset(30, AssetKind::EtfForeign, Currency::usd())),
    ]);
    let d0 = d(2026, 11, 30);
    let d1 = d(2026, 12, 1);
    let brl = Currency::brl;
    let rows = BTreeMap::from([
        (
            d0,
            vec![
                mk_row(d0, 1, 1, "5000", Some("5000"), brl(), None),
                mk_row(d0, 1, 10, "40", Some("1000"), brl(), None),
                mk_row(d0, 1, 20, "1", Some("300000"), brl(), None),
                mk_row(d0, 2, 30, "1", Some("500"), Currency::usd(), Some("100")),
            ],
        ),
        (
            d1,
            vec![
                mk_row(d1, 1, 1, "4000", Some("4000"), brl(), None),
                mk_row(d1, 1, 10, "80", Some("2000"), brl(), None),
                mk_row(d1, 1, 20, "1", Some("310000"), brl(), None),
                mk_row(d1, 2, 30, "1", Some("520"), Currency::usd(), Some("100")),
            ],
        ),
    ]);
    let flows = vec![flow(d1, key(1, 10), Some("1000"))];
    let fx = vec![mk_fx(d0, "5.00"), mk_fx(d1, "5.20")];
    let cal = calendar();
    let r = decompose_networth_change(&rows, &flows, &assets, &fx, &cal, d0, d1)
        .expect("both snapshots");
    assert_eq!(r.start_net_worth, dec("306500"));
    assert_eq!(r.end_net_worth, dec("316520"));
    assert_eq!(r.change, dec("10020"));
    assert_eq!(r.net_contributions, dec("1000"));
    assert_eq!(r.fx_effect, dec("20.00"));
    assert_eq!(r.asset_result, dec("0.00"));
    assert_eq!(r.revaluation, dec("10000"));
    assert_eq!(r.cash_change, dec("-1000"));
    assert_eq!(
        r.net_contributions + r.asset_result + r.fx_effect + r.revaluation + r.cash_change,
        r.change
    );
}

#[test]
fn decomposition_requires_both_snapshots() {
    let assets = BTreeMap::new();
    let rows = BTreeMap::from([(d(2026, 12, 1), Vec::new())]);
    let cal = calendar();
    assert!(
        decompose_networth_change(
            &rows,
            &[],
            &assets,
            &[],
            &cal,
            d(2026, 11, 30),
            d(2026, 12, 1)
        )
        .is_none()
    );
}

proptest! {
    /// The five components always add up exactly to the net worth change.
    #[test]
    fn decomposition_identity_holds_for_any_values(
        start in proptest::collection::vec(0u32..1_000_000u32, 4),
        end in proptest::collection::vec(0u32..1_000_000u32, 4),
        flow_amount in -10_000i32..10_000i32,
        rate_cents in 400u32..700u32,
    ) {
        let assets = BTreeMap::from([
            (1, mk_asset(1, AssetKind::Cash, Currency::brl())),
            (10, mk_asset(10, AssetKind::StockBr, Currency::brl())),
            (20, mk_asset(20, AssetKind::Vehicle, Currency::brl())),
            (30, mk_asset(30, AssetKind::StockForeign, Currency::usd())),
        ]);
        let d0 = d(2026, 11, 30);
        let d1 = d(2026, 12, 1);
        let ids = [1_i64, 10, 20, 30];
        let mk = |date: Date, values: &[u32]| -> Vec<SnapshotPosition> {
            ids.iter().zip(values.iter()).map(|(id, value)| {
                let v = Decimal::from(*value);
                let (currency, original) = if *id == 30 {
                    (Currency::usd(), Some(v / Decimal::from(5)))
                } else {
                    (Currency::brl(), None)
                };
                SnapshotPosition {
                    date,
                    account_id: 1,
                    asset_id: *id,
                    quantity: Quantity::new(Decimal::ONE),
                    price_used: None,
                    price_date: Some(date),
                    valuation_method: ValuationMethod::MarketPrice,
                    value_original: original,
                    currency,
                    value_brl: Some(v),
                    allocation_class_id: None,
                    freshness: FreshnessStatus::Fresh,
                }
            }).collect()
        };
        let rows = BTreeMap::from([(d0, mk(d0, &start)), (d1, mk(d1, &end))]);
        let flows = vec![
            PerformanceFlow { date: d1, key: key(1, 10), amount_brl: Some(Decimal::from(flow_amount)) },
            PerformanceFlow { date: d1, key: key(1, 20), amount_brl: Some(Decimal::from(flow_amount / 2)) },
        ];
        let fx = vec![
            mk_fx(d0, "5.00"),
            FxRate { sell: Decimal::new(i64::from(rate_cents), 2), ..mk_fx(d1, "5.00") },
        ];
        let cal = calendar();
        let r = decompose_networth_change(&rows, &flows, &assets, &fx, &cal, d0, d1).unwrap();
        prop_assert_eq!(
            r.net_contributions + r.asset_result + r.fx_effect + r.revaluation + r.cash_change,
            r.change
        );
    }
}

// ---------------------------------------------------------------------------
// lending_fee: stock lending fee (docs/dominio/lancamentos.md, "Renda").
// Hand-checked: a fee of 3.21 on asset 10 is income of 3.21 gross and net, an outflow
// of -3.21 in the TWR, and leaves the 10 shares of the position untouched.
// ---------------------------------------------------------------------------

#[test]
fn lending_fee_is_income_like_a_dividend_and_leaves_the_position_alone() {
    let accounts = BTreeMap::from([(1, mk_account(1, TrackingMode::Ledger, None))]);
    let assets = BTreeMap::from([(10, mk_asset(10, AssetKind::StockBr, Currency::brl()))]);
    let day = d(2026, 12, 2);
    let buy = mk_entry(
        1,
        1,
        d(2026, 11, 2),
        EntryType::Buy,
        Some(10),
        Some("10"),
        Some("250"),
        "250",
        Currency::brl(),
        None,
    );
    let fee = mk_entry(
        2,
        1,
        day,
        EntryType::LendingFee,
        Some(10),
        None,
        Some("3.21"),
        "3.21",
        Currency::brl(),
        None,
    );
    assert_eq!(EntryType::LendingFee.as_str(), "lending_fee");
    assert!(pfip_domain::is_income_entry_type(EntryType::LendingFee));

    // Validation: cash income of an asset, like a dividend.
    let new_fee = pfip_domain::NewLedgerEntry {
        account_id: 1,
        date: day,
        settlement_date: None,
        entry_type: EntryType::LendingFee,
        asset_id: Some(10),
        quantity: None,
        unit_price: None,
        gross_amount: Some(dec("3.21")),
        fees: None,
        tax_withheld: None,
        net_amount: dec("3.21"),
        currency: Currency::brl(),
        fx_rate: None,
        counterpart_account_id: None,
        related_entry_id: None,
        external_id: None,
        source: EntrySource::Manual,
        notes: None,
    };
    let account = &accounts[&1];
    let asset = &assets[&10];
    pfip_domain::validate_entry(&new_fee, account, Some(asset), day).expect("valid lending fee");
    let without_asset = pfip_domain::NewLedgerEntry {
        asset_id: None,
        ..new_fee.clone()
    };
    assert!(pfip_domain::validate_entry(&without_asset, account, None, day).is_err());

    // Income: counted with the other income types.
    let (items, unconverted) = collect_income_items(&[buy.clone(), fee.clone()], &[], &calendar());
    assert_eq!(unconverted, 0);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].entry_type, EntryType::LendingFee);
    assert_eq!(items[0].gross_brl, dec("3.21"));
    assert_eq!(items[0].net_brl, dec("3.21"));

    // TWR: an outflow, as income stays in the cash balance.
    let rows = vec![mk_row(day, 1, 10, "10", Some("250"), Currency::brl(), None)];
    let unit_values = unit_values_from_rows(&rows);
    let cal = calendar();
    let ctx = FlowContext {
        accounts: &accounts,
        assets: &assets,
        unit_values: &unit_values,
        fx_rates: &[],
        calendar: &cal,
    };
    let flows = compute_performance_flows(std::slice::from_ref(&fee), &ctx, d(2026, 12, 1), day);
    assert_eq!(flows, vec![flow(day, key(1, 10), Some("-3.21"))]);

    // Position: unchanged.
    let state =
        pfip_domain::reprocess_ledger(&[buy, fee], &accounts, &assets, None).expect("reprocess");
    let position = state
        .positions
        .iter()
        .find(|p| p.account_id == 1 && p.asset_id == 10)
        .expect("position");
    assert_eq!(position.quantity.value(), dec("10"));
}
