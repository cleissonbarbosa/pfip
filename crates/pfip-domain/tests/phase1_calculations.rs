use std::collections::BTreeMap;

use jiff::civil::Date;
use rust_decimal::Decimal;
use serde_json::json;

use pfip_domain::{
    Account, AccountKind, AccountStatus, AllocationClass, Asset, AssetKind, AssetKindClass,
    AssetStatus, BondIndexation, BusinessCalendar, Currency, DataQualityInput, EntrySource,
    EntryType, FreshnessStatus, FxRate, GroupBy, HistoryGranularity, Holding, Holiday, IndexKind,
    IndexValue, Institution, InstitutionKind, Jurisdiction, LedgerEntry, Lot,
    MarketEvaluationInput, Money, Period, PortfolioSnapshot, Position, Price, Quantity, Scope,
    TrackingMode, Valuation, ValuationMethod, ValuationSource, aggregate_networth_history,
    br_national_holidays, build_data_quality_report, compute_daily_snapshot,
    compute_index_accumulation, compute_networth_changes, compute_networth_with_context,
    easter_sunday, evaluate_lot_on_curve, evaluate_positions_with_market, parse_bond_terms,
    resolve_allocation_class, resolve_ptax_sell, round_output_2,
};

fn dec(s: &str) -> Decimal {
    Decimal::from_str_exact(s).expect("valid decimal literal")
}

fn d(year: i16, month: i8, day: i8) -> Date {
    Date::new(year, month, day).expect("valid civil date")
}

fn mk_institution(id: i64, name: &str) -> Institution {
    Institution {
        id,
        name: name.to_string(),
        kind: InstitutionKind::Broker,
        country: "BR".to_string(),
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
    history_complete_since: Option<Date>,
) -> Account {
    Account {
        id,
        institution_id,
        name: name.to_string(),
        kind,
        tracking_mode,
        jurisdiction,
        currency: if jurisdiction == Jurisdiction::Foreign {
            Currency::usd()
        } else {
            Currency::brl()
        },
        status: AccountStatus::Active,
        history_complete_since,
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
    terms: serde_json::Value,
    reserved: bool,
) -> Asset {
    Asset {
        id,
        kind,
        symbol: symbol.map(ToString::to_string),
        name: name.to_string(),
        currency,
        identifiers: json!({}),
        terms,
        reserved,
        price_source: None,
        status: AssetStatus::Active,
        created_at: "2026-01-01T00:00:00Z".to_string(),
        updated_at: "2026-01-01T00:00:00Z".to_string(),
    }
}

fn mk_lot(
    account_id: i64,
    asset_id: i64,
    date: Date,
    principal: Decimal,
    terms: serde_json::Value,
) -> Lot {
    Lot {
        id: Some(1),
        account_id,
        asset_id,
        origin_entry_id: 1,
        date,
        initial_quantity: Quantity::new(Decimal::ONE),
        remaining_quantity: Quantity::new(Decimal::ONE),
        unit_cost: principal,
        unit_cost_brl: principal,
        currency: Currency::brl(),
        terms,
    }
}

fn mk_price(
    id: i64,
    asset_id: i64,
    date: Date,
    close: Decimal,
    currency: Currency,
    suspect: bool,
) -> Price {
    Price {
        id,
        asset_id,
        date,
        close,
        currency,
        source: "brapi".to_string(),
        collected_at: "2026-12-07T21:00:00Z".to_string(),
        suspect,
    }
}

fn mk_fx(currency: Currency, date: Date, buy: Decimal, sell: Decimal) -> FxRate {
    FxRate {
        currency,
        date,
        buy,
        sell,
        source: "bcb_ptax".to_string(),
        collected_at: "2026-12-07T21:00:00Z".to_string(),
    }
}

fn mk_index(code: &str, date: Date, value: Decimal) -> IndexValue {
    IndexValue {
        index_code: code.to_string(),
        date,
        value,
        source: "bcb_sgs".to_string(),
        collected_at: "2026-12-07T21:00:00Z".to_string(),
    }
}

fn mk_valuation(
    id: i64,
    account_id: i64,
    asset_id: i64,
    date: Date,
    amount: Decimal,
    currency: Currency,
) -> Valuation {
    Valuation {
        id,
        account_id,
        asset_id,
        date,
        amount,
        currency,
        fx_rate: None,
        source: ValuationSource::Statement,
        notes: None,
        created_by: "user".to_string(),
        created_at: "2026-12-07T12:00:00Z".to_string(),
        voided_at: None,
    }
}

fn advance_n_business_days(calendar: &BusinessCalendar, start: Date, n: usize) -> Date {
    let mut cur = start;
    let mut count = 0usize;
    while count < n {
        cur = cur.tomorrow().expect("next date");
        if calendar.is_business_day(cur) {
            count += 1;
        }
    }
    cur
}

// ---------------------------------------------------------------------------
// Scenario 1: Brazilian business calendar & Meeus/Jones/Butcher Easter
// ---------------------------------------------------------------------------

#[test]
fn scenario_1_br_business_calendar_holidays_and_previous_business_day() {
    // Verify Easter Sunday across multiple years (Meeus/Jones/Butcher)
    assert_eq!(easter_sunday(2023), d(2023, 4, 9));
    assert_eq!(easter_sunday(2024), d(2024, 3, 31));
    assert_eq!(easter_sunday(2025), d(2025, 4, 20));
    assert_eq!(easter_sunday(2026), d(2026, 4, 5));
    assert_eq!(easter_sunday(2027), d(2027, 3, 28));

    // Consciência Negra (Nov 20) became national holiday in 2024 (Lei 14.759/2023)
    let cal_2023 = BusinessCalendar::br_national(2023, 2023);
    assert!(cal_2023.is_business_day(d(2023, 11, 20)));
    let cal_2024 = BusinessCalendar::br_national(2024, 2024);
    assert!(!cal_2024.is_business_day(d(2024, 11, 20)));

    let cal = BusinessCalendar::br_national(2025, 2027);

    // Spec hand-checked 2026 non-business days
    assert!(!cal.is_business_day(d(2026, 1, 1))); // Confraternização Universal
    assert!(!cal.is_business_day(d(2026, 2, 16))); // Carnaval Segunda
    assert!(!cal.is_business_day(d(2026, 2, 17))); // Carnaval Terça
    assert!(!cal.is_business_day(d(2026, 4, 3))); // Sexta-feira Santa
    assert!(!cal.is_business_day(d(2026, 6, 4))); // Corpus Christi
    assert!(!cal.is_business_day(d(2026, 11, 20))); // Consciência Negra

    // Ordinary weekday is a business day
    assert!(cal.is_business_day(d(2026, 12, 4))); // Friday
    assert!(!cal.is_business_day(d(2026, 12, 5))); // Saturday
    assert!(!cal.is_business_day(d(2026, 12, 6))); // Sunday

    // Spec hand-checked previous_business_day
    assert_eq!(cal.previous_business_day(d(2026, 12, 6)), d(2026, 12, 4));
    assert_eq!(cal.previous_business_day(d(2026, 12, 7)), d(2026, 12, 4));
    // Day after Good Friday (Saturday 2026-04-04) -> Thursday 2026-04-02
    assert_eq!(cal.previous_business_day(d(2026, 4, 4)), d(2026, 4, 2));
    // New Year 2026 (Thu) -> 2025-12-31 (Wed)
    assert_eq!(cal.previous_business_day(d(2026, 1, 1)), d(2025, 12, 31));

    // business_days_between: exclusive start, inclusive end
    assert_eq!(cal.business_days_between(d(2026, 1, 2), d(2026, 1, 2)), 0);
    assert_eq!(cal.business_days_between(d(2026, 1, 5), d(2026, 1, 2)), 0);
    // Fri Jan 2 to Mon Jan 5 -> only Mon Jan 5 = 1 DU
    assert_eq!(cal.business_days_between(d(2026, 1, 2), d(2026, 1, 5)), 1);
    // Fri Jan 2 to Sun Jan 4 -> 0 DU
    assert_eq!(cal.business_days_between(d(2026, 1, 2), d(2026, 1, 4)), 0);
    // Across Carnaval (Fri Feb 13 to Thu Feb 19): Wed Feb 18 + Thu Feb 19 = 2 DU
    assert_eq!(cal.business_days_between(d(2026, 2, 13), d(2026, 2, 19)), 2);

    // Custom holiday list support
    let custom = BusinessCalendar::new(vec![Holiday {
        calendar: "BR".to_string(),
        date: d(2026, 12, 7),
        name: "Feriado Extra".to_string(),
    }]);
    assert!(!custom.is_business_day(d(2026, 12, 7)));
    assert_eq!(br_national_holidays(2026).len(), 13);
}

// ---------------------------------------------------------------------------
// Scenario 2: Curve valuation (FixedRate, CdiPercent, CdiPlus, IpcaPlus)
// ---------------------------------------------------------------------------

#[test]
fn scenario_2_curve_fixed_rate_252_and_126_du() {
    let cal = BusinessCalendar::br_national(2026, 2028);
    let start = d(2026, 1, 2);
    let lot = mk_lot(
        1,
        10,
        start,
        dec("1000.00"),
        json!({"indexer": "PRE", "rate": "0.12"}),
    );

    let indexation = parse_bond_terms(&lot.terms).expect("parse PRE terms");
    assert_eq!(
        indexation,
        BondIndexation::FixedRate {
            annual_rate: dec("0.12")
        }
    );

    // 0 DU -> principal unchanged
    let (v0, dt0) = evaluate_lot_on_curve(&lot, &indexation, start, &[], &[], &cal).unwrap();
    assert_eq!(v0, dec("1000.00"));
    assert_eq!(dt0, start);

    // 252 DU -> 1000.00 * (1.12)^(252/252) = 1120.00
    let date_252 = advance_n_business_days(&cal, start, 252);
    assert_eq!(cal.business_days_between(start, date_252), 252);
    let (v252, dt252) = evaluate_lot_on_curve(&lot, &indexation, date_252, &[], &[], &cal).unwrap();
    assert_eq!(round_output_2(v252), dec("1120.00"));
    assert_eq!(dt252, date_252);

    // 126 DU -> 1000.00 * (1.12)^0.5 = 1058.3005244... -> 1058.30
    let date_126 = advance_n_business_days(&cal, start, 126);
    assert_eq!(cal.business_days_between(start, date_126), 126);
    let (v126, dt126) = evaluate_lot_on_curve(&lot, &indexation, date_126, &[], &[], &cal).unwrap();
    assert_eq!(round_output_2(v126), dec("1058.30"));
    assert_eq!(dt126, date_126);
}

#[test]
fn scenario_2_curve_cdi_percent_110_two_business_days() {
    let cal = BusinessCalendar::br_national(2026, 2026);
    let start = d(2026, 1, 2); // Friday
    let end = d(2026, 1, 6); // Tuesday (2 DU: Jan 5, Jan 6)
    let lot = mk_lot(
        1,
        11,
        start,
        dec("1000.00"),
        json!({"indexer": "CDI", "rate": "1.10"}),
    );

    let indexation = parse_bond_terms(&lot.terms).expect("parse CDI terms");
    assert_eq!(
        indexation,
        BondIndexation::CdiPercent {
            pct_of_cdi: dec("1.10")
        }
    );

    let cdi = vec![
        mk_index("CDI", d(2026, 1, 5), dec("0.0004")),
        mk_index("CDI", d(2026, 1, 6), dec("0.0004")),
    ];

    let (val, data_date) = evaluate_lot_on_curve(&lot, &indexation, end, &cdi, &[], &cal).unwrap();
    // 1000.00 * (1 + 0.00044)^2 = 1000.8801936 exact
    assert_eq!(val, dec("1000.8801936"));
    assert_eq!(round_output_2(val), dec("1000.88"));
    assert_eq!(data_date, d(2026, 1, 6));
}

#[test]
fn scenario_2_curve_cdi_plus_and_ipca_plus_hand_checked() {
    let cal = BusinessCalendar::br_national(2026, 2028);
    let start = d(2026, 1, 2);

    // CDI + 2% a.a., 2 DU with CDI 0.0004:
    // 1000 * (1.0004)^2 * (1.02)^(2/252) = 1000 * 1.00080016 * 1.000157176... = 1000.95746... -> 1000.96
    let lot_cdi_plus = mk_lot(
        1,
        12,
        start,
        dec("1000.00"),
        json!({"indexer": "CDI_PLUS", "rate": "0.02"}),
    );
    let idx_cdi_plus = parse_bond_terms(&lot_cdi_plus.terms).expect("parse CDI_PLUS");
    assert_eq!(
        idx_cdi_plus,
        BondIndexation::CdiPlus {
            spread_annual: dec("0.02")
        }
    );
    let cdi = vec![
        mk_index("CDI", d(2026, 1, 5), dec("0.0004")),
        mk_index("CDI", d(2026, 1, 6), dec("0.0004")),
    ];
    let (v_cdi_plus, dt_cdi_plus) =
        evaluate_lot_on_curve(&lot_cdi_plus, &idx_cdi_plus, d(2026, 1, 6), &cdi, &[], &cal)
            .unwrap();
    assert_eq!(round_output_2(v_cdi_plus), dec("1000.96"));
    assert_eq!(dt_cdi_plus, d(2026, 1, 6));

    // IPCA + 6% a.a., 252 DU with 2 monthly IPCA observations (0.5% and 0.4%):
    // 1000 * 1.005 * 1.004 * (1.06)^(252/252) = 1000 * 1.00902 * 1.06 = 1069.5612 -> 1069.56
    let date_252 = advance_n_business_days(&cal, start, 252);
    let lot_ipca = mk_lot(
        1,
        13,
        start,
        dec("1000.00"),
        json!({"indexer": "IPCA_PLUS", "rate": "0.06"}),
    );
    let idx_ipca = parse_bond_terms(&lot_ipca.terms).expect("parse IPCA_PLUS");
    assert_eq!(
        idx_ipca,
        BondIndexation::IpcaPlus {
            spread_annual: dec("0.06")
        }
    );
    let ipca = vec![
        mk_index("IPCA", d(2026, 2, 1), dec("0.005")),
        mk_index("IPCA", d(2026, 3, 1), dec("0.004")),
    ];
    let (v_ipca_252, dt_ipca) =
        evaluate_lot_on_curve(&lot_ipca, &idx_ipca, date_252, &[], &ipca, &cal).unwrap();
    assert_eq!(v_ipca_252, dec("1069.5612"));
    assert_eq!(round_output_2(v_ipca_252), dec("1069.56"));
    assert_eq!(dt_ipca, d(2026, 3, 1));

    // IPCA + 6% a.a., 126 DU with same IPCA observations:
    // 1000 * 1.00902 * sqrt(1.06) = 1038.84967... -> 1038.85
    let date_126 = advance_n_business_days(&cal, start, 126);
    let (v_ipca_126, _) =
        evaluate_lot_on_curve(&lot_ipca, &idx_ipca, date_126, &[], &ipca, &cal).unwrap();
    assert_eq!(round_output_2(v_ipca_126), dec("1038.85"));
}

#[test]
fn edge_case_curve_missing_cdi_ipca_and_invalid_dates_or_terms() {
    let cal = BusinessCalendar::br_national(2026, 2026);
    let start = d(2026, 1, 2); // Friday
    let lot = mk_lot(
        1,
        14,
        start,
        dec("1000.00"),
        json!({"indexer": "CDI", "rate": "1.00"}),
    );
    let idx_cdi = parse_bond_terms(&lot.terms).unwrap();

    // as_of before lot date -> None
    assert!(evaluate_lot_on_curve(&lot, &idx_cdi, d(2026, 1, 1), &[], &[], &cal).is_none());

    // 0 DU (weekend immediately after Friday purchase) -> principal even with empty CDI
    let (v_wknd, dt_wknd) =
        evaluate_lot_on_curve(&lot, &idx_cdi, d(2026, 1, 4), &[], &[], &cal).unwrap();
    assert_eq!(v_wknd, dec("1000.00"));
    assert_eq!(dt_wknd, d(2026, 1, 4));

    // Empty CDI series when DU > 0 -> None
    assert!(evaluate_lot_on_curve(&lot, &idx_cdi, d(2026, 1, 7), &[], &[], &cal).is_none());

    // Internal gap in CDI series (Jan 5 present, Jan 6 missing, Jan 7 present) -> None
    let gapped_cdi = vec![
        mk_index("CDI", d(2026, 1, 5), dec("0.0004")),
        mk_index("CDI", d(2026, 1, 7), dec("0.0004")),
    ];
    assert!(evaluate_lot_on_curve(&lot, &idx_cdi, d(2026, 1, 7), &gapped_cdi, &[], &cal).is_none());

    // Trailing D+1 lag (Jan 5 present, Jan 6 not yet published): evaluates cleanly up to Jan 5
    let lagged_cdi = vec![mk_index("CDI", d(2026, 1, 5), dec("0.0004"))];
    let (v_lag, dt_lag) =
        evaluate_lot_on_curve(&lot, &idx_cdi, d(2026, 1, 6), &lagged_cdi, &[], &cal).unwrap();
    assert_eq!(v_lag, dec("1000.40"));
    assert_eq!(dt_lag, d(2026, 1, 5));

    // IPCA+ with missing IPCA observations when DU > 0 -> None
    let idx_ipca = BondIndexation::IpcaPlus {
        spread_annual: dec("0.06"),
    };
    assert!(evaluate_lot_on_curve(&lot, &idx_ipca, d(2026, 2, 10), &[], &[], &cal).is_none());

    // Invalid terms JSON -> None
    assert!(parse_bond_terms(&json!({})).is_none());
    assert!(parse_bond_terms(&json!({"indexer": "UNKNOWN", "rate": "0.10"})).is_none());
    assert!(parse_bond_terms(&json!({"indexer": "PRE", "rate": "not_a_number"})).is_none());
}

// ---------------------------------------------------------------------------
// Scenario 3: Valuation preference order & all 4 valuation methods
// ---------------------------------------------------------------------------

#[test]
fn scenario_3_valuation_preference_order_and_four_methods() {
    let cal = BusinessCalendar::br_national(2026, 2026);
    let as_of = d(2026, 12, 7);

    let mut accounts = BTreeMap::new();
    accounts.insert(
        1,
        mk_account(
            1,
            1,
            "Corretora BR",
            AccountKind::Brokerage,
            TrackingMode::Ledger,
            Jurisdiction::Br,
            Some(d(2026, 1, 1)),
        ),
    );

    let mut assets = BTreeMap::new();
    // Asset 1: stock with exact-date declared valuation AND market price -> declared on as_of wins
    assets.insert(
        1,
        mk_asset(
            1,
            AssetKind::StockBr,
            Some("PETR4"),
            "Petrobras PN",
            Currency::brl(),
            json!({}),
            false,
        ),
    );
    // Asset 2: stock with prior declared valuation AND market price -> market price wins
    assets.insert(
        2,
        mk_asset(
            2,
            AssetKind::StockBr,
            Some("VALE3"),
            "Vale ON",
            Currency::brl(),
            json!({}),
            false,
        ),
    );
    // Asset 3: stock with NO market price, only stale prior declared valuation (>35d) -> Stale
    assets.insert(
        3,
        mk_asset(
            3,
            AssetKind::StockBr,
            Some("ITUB4"),
            "Itaú PN",
            Currency::brl(),
            json!({}),
            false,
        ),
    );
    // Asset 4: stock with NO market price and NO declared valuation -> Missing
    assets.insert(
        4,
        mk_asset(
            4,
            AssetKind::StockBr,
            Some("WEGE3"),
            "WEG ON",
            Currency::brl(),
            json!({}),
            false,
        ),
    );
    // Asset 5: fund evaluated via FundQuota from prices
    assets.insert(
        5,
        mk_asset(
            5,
            AssetKind::Fund,
            None,
            "Fundo DI",
            Currency::brl(),
            json!({}),
            false,
        ),
    );
    // Asset 6: bank_bond evaluated via Curve
    assets.insert(
        6,
        mk_asset(
            6,
            AssetKind::BankBond,
            None,
            "CDB 110% CDI",
            Currency::brl(),
            json!({"indexer": "CDI", "rate": "1.10"}),
            false,
        ),
    );

    let positions = vec![
        Position {
            account_id: 1,
            asset_id: 1,
            quantity: Quantity::new(dec("100")),
        },
        Position {
            account_id: 1,
            asset_id: 2,
            quantity: Quantity::new(dec("50")),
        },
        Position {
            account_id: 1,
            asset_id: 3,
            quantity: Quantity::new(dec("10")),
        },
        Position {
            account_id: 1,
            asset_id: 4,
            quantity: Quantity::new(dec("20")),
        },
        Position {
            account_id: 1,
            asset_id: 5,
            quantity: Quantity::new(dec("200")),
        },
        Position {
            account_id: 1,
            asset_id: 6,
            quantity: Quantity::new(dec("1")),
        },
    ];

    let holdings = vec![Holding {
        asset_id: 2,
        jurisdiction: Jurisdiction::Br,
        quantity: Quantity::new(dec("50")),
        total_cost: dec("2500.00"),
        avg_price: dec("50.00"),
        currency: Currency::brl(),
        total_cost_brl: dec("2500.00"),
        avg_price_brl: dec("50.00"),
    }];

    let lots = vec![mk_lot(
        1,
        6,
        d(2026, 12, 3), // Thu -> Fri Dec 4 + Mon Dec 7 = 2 DU
        dec("1000.00"),
        json!({"indexer": "CDI", "rate": "1.10"}),
    )];

    let prices = vec![
        mk_price(1, 1, as_of, dec("40.00"), Currency::brl(), false), // 4000, overridden by declared 4200
        mk_price(2, 2, d(2026, 12, 4), dec("60.00"), Currency::brl(), false), // 3000, beats prior declared
        mk_price(3, 5, d(2026, 12, 4), dec("12.50"), Currency::brl(), false), // 2500 via fund_quota
    ];

    let valuations = vec![
        mk_valuation(1, 1, 1, as_of, dec("4200.00"), Currency::brl()), // exact as_of -> wins
        mk_valuation(2, 1, 2, d(2026, 12, 1), dec("2800.00"), Currency::brl()), // prior -> beaten by market price
        mk_valuation(3, 1, 3, d(2026, 10, 1), dec("300.00"), Currency::brl()), // 67 days old > 35 -> Stale
    ];

    let indices = vec![
        mk_index("CDI", d(2026, 12, 4), dec("0.0004")),
        mk_index("CDI", d(2026, 12, 7), dec("0.0004")),
    ];

    let input = MarketEvaluationInput {
        positions: &positions,
        holdings: &holdings,
        lots: &lots,
        valuations: &valuations,
        prices: &prices,
        fx_rates: &[],
        indices: &indices,
        accounts: &accounts,
        assets: &assets,
        calendar: &cal,
        as_of,
    };

    let evals = evaluate_positions_with_market(&input);
    let by_asset: BTreeMap<i64, _> = evals.iter().map(|e| (e.asset_id, e)).collect();

    // Asset 1: exact-date declared valuation wins over market price
    let e1 = by_asset[&1];
    assert_eq!(e1.method, ValuationMethod::Declared);
    assert_eq!(e1.value_brl, Some(dec("4200.00")));
    assert_eq!(e1.freshness, FreshnessStatus::Fresh);
    assert_eq!(e1.data_date, Some(as_of));

    // Asset 2: market price wins over prior declared valuation
    let e2 = by_asset[&2];
    assert_eq!(e2.method, ValuationMethod::MarketPrice);
    assert_eq!(e2.value_brl, Some(dec("3000.00")));
    assert_eq!(e2.price_used, Some(dec("60.00")));
    assert_eq!(e2.freshness, FreshnessStatus::Fresh);
    assert_eq!(e2.data_date, Some(d(2026, 12, 4)));
    assert_eq!(e2.unrealized_gain_brl, Some(dec("500.00")));

    // Asset 3: fallback to stale prior declared valuation
    let e3 = by_asset[&3];
    assert_eq!(e3.method, ValuationMethod::Declared);
    assert_eq!(e3.value_brl, Some(dec("300.00")));
    assert_eq!(e3.freshness, FreshnessStatus::Stale);
    assert_eq!(e3.age_days, Some(67));

    // Asset 4: Missing
    let e4 = by_asset[&4];
    assert_eq!(e4.method, ValuationMethod::MarketPrice);
    assert_eq!(e4.value_brl, None);
    assert_eq!(e4.freshness, FreshnessStatus::Missing);
    assert!(e4.missing_reason.is_some());

    // Asset 5: FundQuota
    let e5 = by_asset[&5];
    assert_eq!(e5.method, ValuationMethod::FundQuota);
    assert_eq!(e5.value_brl, Some(dec("2500.00")));
    assert_eq!(e5.price_used, Some(dec("12.50")));
    assert_eq!(e5.freshness, FreshnessStatus::Fresh);

    // Asset 6: Curve
    let e6 = by_asset[&6];
    assert_eq!(e6.method, ValuationMethod::Curve);
    assert_eq!(e6.value_brl, Some(dec("1000.8801936")));
    assert_eq!(e6.freshness, FreshnessStatus::Fresh);
    assert_eq!(e6.data_date, Some(d(2026, 12, 7)));
}

// ---------------------------------------------------------------------------
// Scenario 4: PTAX FX conversion on weekend & missing FX handling
// ---------------------------------------------------------------------------

#[test]
fn scenario_4_ptax_fx_conversion_weekend_fallback_and_missing_fx() {
    let cal = BusinessCalendar::br_national(2026, 2026);
    let sunday = d(2026, 12, 6);
    let friday = d(2026, 12, 4);

    let fx_rates = vec![
        mk_fx(Currency::usd(), d(2026, 12, 3), dec("5.78"), dec("5.80")),
        mk_fx(Currency::usd(), friday, dec("5.83"), dec("5.85")),
    ];

    // Direct PTAX resolution on Sunday falls back to Friday sell rate
    let resolved = resolve_ptax_sell(&Currency::usd(), sunday, &fx_rates, &cal);
    assert_eq!(resolved, Some((dec("5.85"), friday)));

    // BRL always resolves to 1.0 on as_of
    assert_eq!(
        resolve_ptax_sell(&Currency::brl(), sunday, &fx_rates, &cal),
        Some((Decimal::ONE, sunday))
    );

    // Missing currency -> None
    assert_eq!(
        resolve_ptax_sell(&Currency::eur(), sunday, &fx_rates, &cal),
        None
    );

    // End-to-end valuation of USD stock and EUR stock (missing FX) on Sunday
    let mut accounts = BTreeMap::new();
    accounts.insert(
        1,
        mk_account(
            1,
            1,
            "Exterior",
            AccountKind::Brokerage,
            TrackingMode::Ledger,
            Jurisdiction::Foreign,
            Some(d(2026, 1, 1)),
        ),
    );
    let mut assets = BTreeMap::new();
    assets.insert(
        10,
        mk_asset(
            10,
            AssetKind::StockForeign,
            Some("AAPL"),
            "Apple Inc.",
            Currency::usd(),
            json!({}),
            false,
        ),
    );
    assets.insert(
        11,
        mk_asset(
            11,
            AssetKind::EtfForeign,
            Some("VWCE"),
            "Vanguard FTSE All-World",
            Currency::eur(),
            json!({}),
            false,
        ),
    );

    let positions = vec![
        Position {
            account_id: 1,
            asset_id: 10,
            quantity: Quantity::new(dec("10")),
        },
        Position {
            account_id: 1,
            asset_id: 11,
            quantity: Quantity::new(dec("5")),
        },
    ];
    let prices = vec![
        mk_price(1, 10, friday, dec("150.00"), Currency::usd(), false),
        mk_price(2, 11, friday, dec("100.00"), Currency::eur(), false),
    ];

    let input = MarketEvaluationInput {
        positions: &positions,
        holdings: &[],
        lots: &[],
        valuations: &[],
        prices: &prices,
        fx_rates: &fx_rates,
        indices: &[],
        accounts: &accounts,
        assets: &assets,
        calendar: &cal,
        as_of: sunday,
    };

    let evals = evaluate_positions_with_market(&input);
    let by_asset: BTreeMap<i64, _> = evals.iter().map(|e| (e.asset_id, e)).collect();

    // USD stock: 10 * 150.00 * 5.85 = 8775.00 BRL
    let aapl = by_asset[&10];
    assert_eq!(aapl.freshness, FreshnessStatus::Fresh);
    assert_eq!(aapl.value, Some(Money::usd(dec("1500.00"))));
    assert_eq!(aapl.value_brl, Some(dec("8775.00")));
    assert_eq!(aapl.data_date, Some(friday));

    // EUR stock without EUR PTAX: Missing with clear message mentioning EUR/PTAX
    let vwce = by_asset[&11];
    assert_eq!(vwce.freshness, FreshnessStatus::Missing);
    assert_eq!(vwce.value_brl, None);
    let reason = vwce.missing_reason.as_deref().unwrap_or("");
    assert!(reason.contains("PTAX") && reason.contains("EUR"));
}

#[test]
fn market_index_accumulation_daily_monthly_level_and_annual() {
    // Daily percentage series (CDI)
    let cdi = vec![
        mk_index("CDI", d(2026, 1, 5), dec("0.0004")),
        mk_index("CDI", d(2026, 1, 6), dec("0.0004")),
    ];
    let acc_cdi = compute_index_accumulation("CDI", IndexKind::DailyRate, &cdi).unwrap();
    assert_eq!(acc_cdi.observations, 2);
    assert_eq!(acc_cdi.factor, dec("1.00080016"));
    assert_eq!(acc_cdi.accumulated_return, dec("0.00080016"));
    assert_eq!(acc_cdi.accumulated_pct, dec("0.08"));

    // Monthly percentage series (IPCA)
    let ipca = vec![
        mk_index("IPCA", d(2026, 1, 1), dec("0.005")),
        mk_index("IPCA", d(2026, 2, 1), dec("0.004")),
    ];
    let acc_ipca = compute_index_accumulation("IPCA", IndexKind::MonthlyRate, &ipca).unwrap();
    assert_eq!(acc_ipca.factor, dec("1.00902"));
    assert_eq!(acc_ipca.accumulated_pct, dec("0.90"));

    // Level series (IBOV)
    let ibov = vec![
        mk_index("IBOV", d(2026, 1, 2), dec("120000")),
        mk_index("IBOV", d(2026, 1, 30), dec("126000")),
    ];
    let acc_ibov = compute_index_accumulation("IBOV", IndexKind::Level, &ibov).unwrap();
    assert_eq!(acc_ibov.factor, dec("1.05"));
    assert_eq!(acc_ibov.accumulated_return, dec("0.05"));
    assert_eq!(acc_ibov.accumulated_pct, dec("5.00"));

    // Annual rate (SELIC_META) is a level target, not directly accumulated
    let meta = vec![mk_index("SELIC_META", d(2026, 1, 2), dec("0.1125"))];
    assert!(compute_index_accumulation("SELIC_META", IndexKind::AnnualRate, &meta).is_none());

    assert_eq!(IndexKind::for_code("cdi"), Some(IndexKind::DailyRate));
    assert_eq!(IndexKind::for_code("IPCA"), Some(IndexKind::MonthlyRate));
    assert_eq!(IndexKind::for_code("IBOV"), Some(IndexKind::Level));
    assert_eq!(
        IndexKind::for_code("SELIC_META"),
        Some(IndexKind::AnnualRate)
    );
}

// ---------------------------------------------------------------------------
// Scenario 5: Daily snapshots, networth changes, history aggregation & gaps
// ---------------------------------------------------------------------------

#[test]
fn scenario_5_daily_snapshot_networth_changes_and_history_aggregation() {
    let as_of = d(2026, 12, 7);

    let snapshots = vec![
        PortfolioSnapshot {
            date: d(2025, 12, 31),
            net_worth_brl: dec("100000.00"),
            investable_brl: dec("80000.00"),
            daily_flow_brl: dec("0"),
            oldest_data: Some(d(2025, 12, 30)),
            missing_count: 0,
            stale_count: 0,
            computed_at: "2025-12-31T22:00:00Z".to_string(),
        },
        PortfolioSnapshot {
            date: d(2026, 11, 30),
            net_worth_brl: dec("105000.00"),
            investable_brl: dec("85000.00"),
            daily_flow_brl: dec("1000.00"),
            oldest_data: Some(d(2026, 11, 30)),
            missing_count: 0,
            stale_count: 0,
            computed_at: "2026-11-30T22:00:00Z".to_string(),
        },
        PortfolioSnapshot {
            date: d(2026, 12, 6),
            net_worth_brl: dec("109500.00"),
            investable_brl: dec("89500.00"),
            daily_flow_brl: dec("0"),
            oldest_data: Some(d(2026, 12, 4)),
            missing_count: 0,
            stale_count: 0,
            computed_at: "2026-12-06T22:00:00Z".to_string(),
        },
        PortfolioSnapshot {
            date: as_of,
            net_worth_brl: dec("110000.00"),
            investable_brl: dec("90000.00"),
            daily_flow_brl: dec("500.00"),
            oldest_data: Some(d(2026, 12, 7)),
            missing_count: 0,
            stale_count: 0,
            computed_at: "2026-12-07T22:00:00Z".to_string(),
        },
    ];

    // Exact Day, Month, Year changes
    let changes = compute_networth_changes(as_of, dec("110000.00"), &snapshots);
    assert_eq!(changes.len(), 3);

    assert_eq!(changes[0].period, Period::Day);
    assert_eq!(changes[0].from, Some(d(2026, 12, 6)));
    assert_eq!(changes[0].amount, Some(Money::brl(dec("500.00"))));
    assert_eq!(changes[0].pct, Some(dec("0.46")));

    assert_eq!(changes[1].period, Period::Month);
    assert_eq!(changes[1].from, Some(d(2026, 11, 30)));
    assert_eq!(changes[1].amount, Some(Money::brl(dec("5000.00"))));
    assert_eq!(changes[1].pct, Some(dec("4.76")));

    assert_eq!(changes[2].period, Period::Year);
    assert_eq!(changes[2].from, Some(d(2025, 12, 31)));
    assert_eq!(changes[2].amount, Some(Money::brl(dec("10000.00"))));
    assert_eq!(changes[2].pct, Some(dec("10.00")));

    // Missing prior snapshots -> None for missing periods
    let partial = compute_networth_changes(as_of, dec("110000.00"), &snapshots[2..]);
    assert_eq!(partial[0].amount, Some(Money::brl(dec("500.00"))));
    assert_eq!(partial[1].from, None);
    assert_eq!(partial[1].amount, None);
    assert_eq!(partial[1].pct, None);
    assert_eq!(partial[2].from, None);

    // History aggregation: Day, Month, Year + gap reporting
    let hist_day = aggregate_networth_history(&snapshots, HistoryGranularity::Day);
    assert_eq!(hist_day.points.len(), 4);
    assert_eq!(hist_day.gaps.len(), 2); // 2025-12-31..2026-11-30 and 2026-11-30..2026-12-06
    assert_eq!(hist_day.gaps[1].from, d(2026, 12, 1));
    assert_eq!(hist_day.gaps[1].to, d(2026, 12, 5));
    assert_eq!(hist_day.gaps[1].missing_days, 5);

    let hist_month = aggregate_networth_history(&snapshots, HistoryGranularity::Month);
    assert_eq!(hist_month.points.len(), 3); // 2025-12, 2026-11, 2026-12 (takes last: Dec 7)
    assert_eq!(hist_month.points[2].date, d(2026, 12, 7));
    assert_eq!(hist_month.points[2].net_worth, Money::brl(dec("110000.00")));

    let hist_year = aggregate_networth_history(&snapshots, HistoryGranularity::Year);
    assert_eq!(hist_year.points.len(), 2); // 2025 (Dec 31) and 2026 (Dec 7)
    assert_eq!(hist_year.points[0].date, d(2025, 12, 31));
    assert_eq!(hist_year.points[1].date, d(2026, 12, 7));
}

#[test]
fn compute_daily_snapshot_allocation_classes_and_networth_with_context() {
    let cal = BusinessCalendar::br_national(2026, 2026);
    let as_of = d(2026, 12, 7);

    let mut institutions = BTreeMap::new();
    institutions.insert(1, mk_institution(1, "Corretora"));

    let mut accounts = BTreeMap::new();
    accounts.insert(
        1,
        mk_account(
            1,
            1,
            "Carteira",
            AccountKind::Brokerage,
            TrackingMode::Ledger,
            Jurisdiction::Br,
            Some(d(2026, 1, 1)),
        ),
    );

    let mut assets = BTreeMap::new();
    assets.insert(
        1,
        mk_asset(
            1,
            AssetKind::StockBr,
            Some("PETR4"),
            "Petrobras",
            Currency::brl(),
            json!({}),
            false,
        ),
    );
    assets.insert(
        2,
        mk_asset(
            2,
            AssetKind::RealEstate,
            None,
            "Apartamento",
            Currency::brl(),
            json!({}),
            false,
        ),
    );
    assets.insert(
        3,
        mk_asset(
            3,
            AssetKind::StockBr,
            Some("ABEV3"),
            "Ambev",
            Currency::brl(),
            json!({}),
            false,
        ),
    );

    // Allocation classes
    let mut classes = BTreeMap::new();
    classes.insert(
        10,
        AllocationClass {
            id: 10,
            code: "acoes_br".to_string(),
            name: "Ações Brasil".to_string(),
            sort_order: 1,
            archived: false,
        },
    );
    classes.insert(
        20,
        AllocationClass {
            id: 20,
            code: "tatico".to_string(),
            name: "Carteira Tática".to_string(),
            sort_order: 2,
            archived: false,
        },
    );
    let kind_defaults = vec![AssetKindClass {
        asset_kind: AssetKind::StockBr,
        allocation_class_id: 10,
    }];

    // Explicit override beats kind default
    assert_eq!(
        resolve_allocation_class(&assets[&1], Some(20), &kind_defaults, &classes).map(|c| c.id),
        Some(20)
    );
    // Fallback to kind default
    assert_eq!(
        resolve_allocation_class(&assets[&1], None, &kind_defaults, &classes).map(|c| c.id),
        Some(10)
    );
    // Unmapped kind -> None
    assert_eq!(
        resolve_allocation_class(&assets[&2], None, &kind_defaults, &classes),
        None
    );

    let positions = vec![
        Position {
            account_id: 1,
            asset_id: 1,
            quantity: Quantity::new(dec("100")),
        },
        Position {
            account_id: 1,
            asset_id: 2,
            quantity: Quantity::new(dec("1")),
        },
        Position {
            account_id: 1,
            asset_id: 3,
            quantity: Quantity::new(dec("50")),
        },
    ];
    let prices = vec![mk_price(1, 1, as_of, dec("35.00"), Currency::brl(), false)];
    let valuations = vec![mk_valuation(
        1,
        1,
        2,
        d(2025, 11, 1),
        dec("500000.00"),
        Currency::brl(),
    )]; // >370d -> stale

    let evals = evaluate_positions_with_market(&MarketEvaluationInput {
        positions: &positions,
        holdings: &[],
        lots: &[],
        valuations: &valuations,
        prices: &prices,
        fx_rates: &[],
        indices: &[],
        accounts: &accounts,
        assets: &assets,
        calendar: &cal,
        as_of,
    });

    let mut asset_class_ids = BTreeMap::new();
    asset_class_ids.insert(1, 20); // custom override "Carteira Tática"

    let (snap, snap_positions) = compute_daily_snapshot(
        as_of,
        "2026-12-07T22:00:00Z",
        &evals,
        dec("500.00"),
        &accounts,
        &assets,
        &asset_class_ids,
    );

    assert_eq!(snap.date, as_of);
    assert_eq!(snap.net_worth_brl, dec("503500.00"));
    assert_eq!(snap.investable_brl, dec("3500.00")); // excludes RealEstate
    assert_eq!(snap.daily_flow_brl, dec("500.00"));
    assert_eq!(snap.oldest_data, Some(d(2025, 11, 1)));
    assert_eq!(snap.missing_count, 1); // ABEV3 missing
    assert_eq!(snap.stale_count, 1); // Apartamento stale
    assert_eq!(snap_positions.len(), 3);
    assert_eq!(snap_positions[0].allocation_class_id, Some(20));
    assert_eq!(snap_positions[0].price_used, Some(dec("35.00")));

    // compute_networth_with_context uses custom allocation class & snapshots
    let prev_snap = PortfolioSnapshot {
        date: d(2026, 12, 6),
        net_worth_brl: dec("500000.00"),
        investable_brl: dec("0.00"),
        daily_flow_brl: dec("0"),
        oldest_data: Some(d(2025, 11, 1)),
        missing_count: 0,
        stale_count: 1,
        computed_at: "2026-12-06T22:00:00Z".to_string(),
    };
    let summary = compute_networth_with_context(
        &evals,
        &accounts,
        &institutions,
        &assets,
        as_of,
        GroupBy::Class,
        Scope::Investable,
        &[prev_snap],
        &classes,
        &kind_defaults,
        &asset_class_ids,
    );
    assert_eq!(summary.changes[0].amount, Some(Money::brl(dec("3500.00"))));
    assert_eq!(summary.changes[0].pct, Some(dec("0.70")));
    assert_eq!(summary.groups[0].id, "tatico");
    assert_eq!(summary.groups[0].name, "Carteira Tática");
}

// ---------------------------------------------------------------------------
// DataQualityReport (data_quality_get)
// ---------------------------------------------------------------------------

#[test]
fn data_quality_report_collects_missing_stale_incomplete_suspect_and_adjustments() {
    let cal = BusinessCalendar::br_national(2026, 2026);
    let as_of = d(2026, 12, 7);

    let mut accounts = BTreeMap::new();
    // Ledger account WITHOUT history_complete_since -> incomplete_history
    accounts.insert(
        1,
        mk_account(
            1,
            1,
            "Corretora Sem Histórico",
            AccountKind::Brokerage,
            TrackingMode::Ledger,
            Jurisdiction::Br,
            None,
        ),
    );

    let mut assets = BTreeMap::new();
    assets.insert(
        1,
        mk_asset(
            1,
            AssetKind::StockBr,
            Some("PETR4"),
            "Petrobras",
            Currency::brl(),
            json!({}),
            false,
        ),
    );
    assets.insert(
        2,
        mk_asset(
            2,
            AssetKind::StockBr,
            Some("VALE3"),
            "Vale",
            Currency::brl(),
            json!({}),
            false,
        ),
    );
    assets.insert(
        3,
        mk_asset(
            3,
            AssetKind::Cash,
            None,
            "Saldo",
            Currency::brl(),
            json!({}),
            false,
        ),
    );

    let positions = vec![
        Position {
            account_id: 1,
            asset_id: 1,
            quantity: Quantity::new(dec("100")),
        },
        Position {
            account_id: 1,
            asset_id: 2,
            quantity: Quantity::new(dec("50")),
        },
        Position {
            account_id: 1,
            asset_id: 3,
            quantity: Quantity::new(dec("1")),
        },
    ];
    let prices = vec![
        // Suspect price on PETR4 (e.g. >35% daily jump)
        mk_price(1, 1, as_of, dec("80.00"), Currency::brl(), true),
    ];
    let valuations = vec![
        // Stale cash valuation (>35 days)
        mk_valuation(1, 1, 3, d(2026, 10, 1), dec("500.00"), Currency::brl()),
    ];

    let evals = evaluate_positions_with_market(&MarketEvaluationInput {
        positions: &positions,
        holdings: &[],
        lots: &[],
        valuations: &valuations,
        prices: &prices,
        fx_rates: &[],
        indices: &[],
        accounts: &accounts,
        assets: &assets,
        calendar: &cal,
        as_of,
    });

    let adjustment_entry = LedgerEntry {
        id: 99,
        account_id: 1,
        date: d(2026, 12, 1),
        settlement_date: None,
        sequence: 70,
        entry_type: EntryType::Adjustment,
        asset_id: Some(1),
        quantity: Some(dec("1")),
        unit_price: None,
        gross_amount: Some(dec("0")),
        fees: None,
        tax_withheld: None,
        net_amount: dec("0"),
        currency: Currency::brl(),
        fx_rate: None,
        counterpart_account_id: None,
        related_entry_id: None,
        external_id: None,
        fingerprint: "fp99".to_string(),
        source: EntrySource::Manual,
        notes: Some("Ajuste manual para bater extrato".to_string()),
        created_by: "user".to_string(),
        created_at: "2026-12-01T12:00:00Z".to_string(),
        voided_at: None,
        voided_by: None,
        void_reason: None,
    };

    let report = build_data_quality_report(&DataQualityInput {
        as_of,
        evaluations: &evals,
        accounts: &accounts,
        assets: &assets,
        prices: &prices,
        entries: &[adjustment_entry],
    });

    assert_eq!(report.as_of, as_of);
    assert_eq!(report.oldest_data, Some(d(2026, 10, 1)));
    assert_eq!(report.missing_prices.len(), 1); // VALE3
    assert_eq!(report.stale_valuations.len(), 1); // Saldo
    assert_eq!(report.incomplete_history.len(), 1); // Corretora Sem Histórico
    assert_eq!(report.suspect_prices.len(), 1); // PETR4
    assert_eq!(report.unexplained_adjustments.len(), 1); // entry 99
    assert_eq!(report.total_issues, 5);
}

#[test]
fn edge_cases_manual_price_precedence_multi_lot_curve_and_declared_usd_ptax() {
    let cal = BusinessCalendar::br_national(2026, 2028);
    let as_of = d(2026, 12, 7);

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
            Some(d(2026, 1, 1)),
        ),
    );
    accounts.insert(
        2,
        mk_account(
            2,
            1,
            "Conta Dólar",
            AccountKind::Bank,
            TrackingMode::Balance,
            Jurisdiction::Foreign,
            None,
        ),
    );

    let mut assets = BTreeMap::new();
    assets.insert(
        1,
        mk_asset(
            1,
            AssetKind::StockBr,
            Some("BBAS3"),
            "Banco do Brasil",
            Currency::brl(),
            json!({}),
            false,
        ),
    );
    assets.insert(
        2,
        mk_asset(
            2,
            AssetKind::BankBond,
            None,
            "CDB Multi-lote",
            Currency::brl(),
            json!({"indexer": "PREFIXADO", "rate": "0.12"}),
            false,
        ),
    );
    assets.insert(
        3,
        mk_asset(
            3,
            AssetKind::BankBond,
            None,
            "CDB Sem CDI",
            Currency::brl(),
            json!({"indexer": "CDI", "rate": "1.00"}),
            false,
        ),
    );
    assets.insert(
        4,
        mk_asset(
            4,
            AssetKind::Cash,
            None,
            "Saldo USD",
            Currency::usd(),
            json!({}),
            false,
        ),
    );

    let positions = vec![
        Position {
            account_id: 1,
            asset_id: 1,
            quantity: Quantity::new(dec("10")),
        },
        Position {
            account_id: 1,
            asset_id: 2,
            quantity: Quantity::new(dec("2")),
        },
        Position {
            account_id: 1,
            asset_id: 3,
            quantity: Quantity::new(dec("1")),
        },
    ];

    // Two lots on asset 2: one with 0 DU (as_of) and one bought 252 DU earlier (empty lot.terms falls back to asset.terms)
    let mut start_252 = as_of;
    let mut back = 0;
    while back < 252 {
        start_252 = start_252.yesterday().unwrap();
        if cal.is_business_day(start_252) {
            back += 1;
        }
    }
    let cal_full = BusinessCalendar::br_national(2025, 2027);
    // Recompute start_252 using 2025..2027 calendar
    let mut start_252_exact = as_of;
    let mut count = 0;
    while count < 252 {
        start_252_exact = start_252_exact.yesterday().unwrap();
        if cal_full.is_business_day(start_252_exact) {
            count += 1;
        }
    }
    assert_eq!(cal_full.business_days_between(start_252_exact, as_of), 252);

    let lots = vec![
        mk_lot(1, 2, start_252_exact, dec("1000.00"), json!({})), // falls back to asset.terms PRE 12% -> 1120.00
        mk_lot(
            1,
            2,
            as_of,
            dec("500.00"),
            json!({"indexer": "PRE", "rate": "0.12"}),
        ), // 0 DU -> 500.00
        mk_lot(1, 3, d(2026, 12, 1), dec("1000.00"), json!({})), // CDI missing -> falls back to prior declared
    ];

    // Collected price vs manual price on same date + future price ignored
    let mut manual_price = mk_price(1, 1, as_of, dec("28.50"), Currency::brl(), false);
    manual_price.source = "manual".to_string();
    let collected_price = mk_price(2, 1, as_of, dec("27.00"), Currency::brl(), false);
    let future_price = mk_price(3, 1, d(2026, 12, 8), dec("99.00"), Currency::brl(), false);

    // Voided exact-date valuation ignored; prior declared fallback for asset 3; USD cash without explicit fx_rate
    let mut voided_val = mk_valuation(1, 1, 1, as_of, dec("9999.00"), Currency::brl());
    voided_val.voided_at = Some("2026-12-07T13:00:00Z".to_string());
    let fallback_val = mk_valuation(2, 1, 3, d(2026, 12, 5), dec("1002.00"), Currency::brl());
    let usd_cash_val = mk_valuation(3, 2, 4, d(2026, 12, 5), dec("200.00"), Currency::usd());

    let fx_rates = vec![mk_fx(
        Currency::usd(),
        d(2026, 12, 4),
        dec("5.48"),
        dec("5.50"),
    )];

    let evals = evaluate_positions_with_market(&MarketEvaluationInput {
        positions: &positions,
        holdings: &[],
        lots: &lots,
        valuations: &[voided_val, fallback_val, usd_cash_val],
        prices: &[collected_price, manual_price, future_price],
        fx_rates: &fx_rates,
        indices: &[],
        accounts: &accounts,
        assets: &assets,
        calendar: &cal_full,
        as_of,
    });
    let by_asset: BTreeMap<i64, _> = evals.iter().map(|e| (e.asset_id, e)).collect();

    // Manual price (28.50) beats collected (27.00) on same date; voided valuation & future price ignored
    assert_eq!(by_asset[&1].value_brl, Some(dec("285.00")));
    assert_eq!(by_asset[&1].price_used, Some(dec("28.50")));

    // Multi-lot curve: 1120.00 + 500.00 = 1620.00; unit price_used = 810.00
    assert_eq!(by_asset[&2].method, ValuationMethod::Curve);
    assert_eq!(
        round_output_2(by_asset[&2].value_brl.unwrap()),
        dec("1620.00")
    );
    assert_eq!(
        round_output_2(by_asset[&2].price_used.unwrap()),
        dec("810.00")
    );

    // CDB without CDI falls back to prior declared valuation (Step 3)
    assert_eq!(by_asset[&3].method, ValuationMethod::Declared);
    assert_eq!(by_asset[&3].value_brl, Some(dec("1002.00")));
    assert_eq!(by_asset[&3].freshness, FreshnessStatus::Fresh);

    // Declared-only USD cash converts via PTAX sell (5.50) from Fri Dec 4 -> 1100.00 BRL, oldest date Dec 4
    assert_eq!(by_asset[&4].method, ValuationMethod::Declared);
    assert_eq!(by_asset[&4].value, Some(Money::usd(dec("200.00"))));
    assert_eq!(by_asset[&4].value_brl, Some(dec("1100.00")));
    assert_eq!(by_asset[&4].data_date, Some(d(2026, 12, 4)));
}

#[test]
fn edge_cases_snapshot_leap_year_zero_base_and_empty_history() {
    // Leap year: 2024-03-01 previous month end is 2024-02-29; zero base leaves pct None
    let leap_snaps = vec![
        PortfolioSnapshot {
            date: d(2024, 2, 29),
            net_worth_brl: dec("0"),
            investable_brl: dec("0"),
            daily_flow_brl: dec("0"),
            oldest_data: None,
            missing_count: 0,
            stale_count: 0,
            computed_at: "2024-02-29T22:00:00Z".to_string(),
        },
        PortfolioSnapshot {
            date: d(2024, 3, 1),
            net_worth_brl: dec("1000.00"),
            investable_brl: dec("1000.00"),
            daily_flow_brl: dec("1000.00"),
            oldest_data: Some(d(2024, 3, 1)),
            missing_count: 0,
            stale_count: 0,
            computed_at: "2024-03-01T22:00:00Z".to_string(),
        },
    ];
    let changes = compute_networth_changes(d(2024, 3, 1), dec("1000.00"), &leap_snaps);
    assert_eq!(changes[0].from, Some(d(2024, 2, 29))); // Day
    assert_eq!(changes[0].amount, Some(Money::brl(dec("1000.00"))));
    assert_eq!(changes[0].pct, None); // division by zero avoided
    assert_eq!(changes[1].from, Some(d(2024, 2, 29))); // Month (leap Feb 29)
    assert_eq!(changes[2].from, None); // Year 2023-12-31 absent

    // Contiguous daily history has zero gaps; empty history has zero points and gaps
    let contiguous = aggregate_networth_history(&leap_snaps, HistoryGranularity::Day);
    assert_eq!(contiguous.points.len(), 2);
    assert!(contiguous.gaps.is_empty());

    let empty = aggregate_networth_history(&[], HistoryGranularity::Month);
    assert!(empty.points.is_empty());
    assert!(empty.gaps.is_empty());
}

#[test]
fn edge_cases_calendar_helpers_and_bond_term_aliases() {
    assert_eq!(easter_sunday(2000), d(2000, 4, 23));
    assert_eq!(easter_sunday(2008), d(2008, 3, 23));
    assert_eq!(easter_sunday(2019), d(2019, 4, 21));
    assert_eq!(easter_sunday(2038), d(2038, 4, 25));

    let mut cal = BusinessCalendar::from_dates([d(2026, 5, 1)]);
    cal.add_holiday(d(2026, 5, 4));
    assert_eq!(cal.holidays().len(), 2);
    assert_eq!(cal.business_day_on_or_before(d(2026, 5, 4)), d(2026, 4, 30));
    assert_eq!(
        cal.business_day_on_or_before(d(2026, 4, 30)),
        d(2026, 4, 30)
    );
    assert_eq!(cal.next_business_day(d(2026, 4, 30)), d(2026, 5, 5));

    assert_eq!(
        parse_bond_terms(&json!({"indexer": "CDI+", "spread": "0.015"})),
        Some(BondIndexation::CdiPlus {
            spread_annual: dec("0.015")
        })
    );
    assert_eq!(
        parse_bond_terms(&json!({"indexer": "IPCA+", "spread_annual": "0.055"})),
        Some(BondIndexation::IpcaPlus {
            spread_annual: dec("0.055")
        })
    );
    assert_eq!(
        parse_bond_terms(&json!({"indexer": "FIXED", "annual_rate": "0.11"})),
        Some(BondIndexation::FixedRate {
            annual_rate: dec("0.11")
        })
    );
    assert!(parse_bond_terms(&json!({"indexer": "CDI", "rate": "-0.10"})).is_none());
    assert!(parse_bond_terms(&json!({"indexer": "PRE", "rate": "-1.00"})).is_none());
}
