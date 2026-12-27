use jiff::civil::Date;
use rust_decimal::Decimal;
use serde_json::json;

use pfip_domain::{
    AllocationStatus, BandType, CashflowMonthInput, ClassHoldingValue, ContributionLock,
    ContributionRule, ContributionSimParams, Currency, DomainErrorCode, EntrySource, EntryType,
    LedgerEntry, PolicyRules, PolicyTargetInput, RebalanceMode, RebalanceRule, compute_allocation,
    compute_band_bounds, compute_cashflow_month_metrics, compute_cashflow_summary,
    compute_monthly_ledger_flows, simulate_contribution, simulate_rebalance,
    validate_cashflow_month, validate_policy_targets,
};

fn dec(s: &str) -> Decimal {
    Decimal::from_str_exact(s).expect("valid decimal literal")
}

fn d(year: i16, month: i8, day: i8) -> Date {
    Date::new(year, month, day).expect("valid civil date")
}

fn target(id: i64, code: &str, name: &str, pct: &str, band: &str) -> PolicyTargetInput {
    PolicyTargetInput {
        allocation_class_id: id,
        class_code: code.to_string(),
        class_name: name.to_string(),
        target_pct: dec(pct),
        band_pct: dec(band),
    }
}

fn holding(id: i64, code: &str, name: &str, value: &str, sellable: &str) -> ClassHoldingValue {
    ClassHoldingValue {
        allocation_class_id: id,
        class_code: code.to_string(),
        class_name: name.to_string(),
        value_brl: dec(value),
        sellable_value_brl: dec(sellable),
    }
}

fn mk_entry(
    id: i64,
    date: Date,
    entry_type: EntryType,
    net_amount: &str,
    currency: Currency,
    fx_rate: Option<&str>,
    voided: bool,
) -> LedgerEntry {
    LedgerEntry {
        id,
        account_id: 1,
        date,
        settlement_date: None,
        sequence: id,
        entry_type,
        asset_id: Some(10),
        quantity: None,
        unit_price: None,
        gross_amount: Some(dec(net_amount)),
        fees: None,
        tax_withheld: None,
        net_amount: dec(net_amount),
        currency,
        fx_rate: fx_rate.map(dec),
        counterpart_account_id: None,
        related_entry_id: None,
        external_id: None,
        fingerprint: format!("fp-{id}"),
        source: EntrySource::Manual,
        notes: None,
        created_by: "user".to_string(),
        created_at: "2026-12-01T10:00:00Z".to_string(),
        voided_at: voided.then(|| "2026-12-02T10:00:00Z".to_string()),
        voided_by: voided.then(|| "user".to_string()),
        void_reason: voided.then(|| "correção".to_string()),
    }
}

// ============================================================================
// 1. Enums, defaults & serde string serialization
// ============================================================================

#[test]
fn enum_round_trips_and_policy_rules_default() {
    assert_eq!(BandType::Absolute.as_str(), "absolute");
    assert_eq!(BandType::Relative.as_str(), "relative");
    assert_eq!(BandType::parse_str("absolute").unwrap(), BandType::Absolute);
    assert_eq!(BandType::parse_str("relative").unwrap(), BandType::Relative);
    assert_eq!(
        BandType::parse_str("pct").unwrap_err().code,
        DomainErrorCode::ValidationFailed
    );

    assert_eq!(RebalanceRule::BandBreach.as_str(), "band_breach");
    assert_eq!(RebalanceRule::Calendar.as_str(), "calendar");
    assert_eq!(RebalanceRule::Never.as_str(), "never");
    assert_eq!(
        RebalanceRule::parse_str("band_breach").unwrap(),
        RebalanceRule::BandBreach
    );
    assert_eq!(
        RebalanceRule::parse_str("calendar").unwrap(),
        RebalanceRule::Calendar
    );
    assert_eq!(
        RebalanceRule::parse_str("never").unwrap(),
        RebalanceRule::Never
    );
    assert_eq!(
        RebalanceRule::parse_str("monthly").unwrap_err().code,
        DomainErrorCode::ValidationFailed
    );

    assert_eq!(AllocationStatus::WithinBand.as_str(), "within_band");
    assert_eq!(AllocationStatus::Underweight.as_str(), "underweight");
    assert_eq!(AllocationStatus::Overweight.as_str(), "overweight");

    assert_eq!(RebalanceMode::ToTarget.as_str(), "to_target");
    assert_eq!(RebalanceMode::ToBand.as_str(), "to_band");
    assert_eq!(
        RebalanceMode::parse_str("to_target").unwrap(),
        RebalanceMode::ToTarget
    );
    assert_eq!(
        RebalanceMode::parse_str("to_band").unwrap(),
        RebalanceMode::ToBand
    );
    assert_eq!(
        RebalanceMode::parse_str("full").unwrap_err().code,
        DomainErrorCode::ValidationFailed
    );

    let rules = PolicyRules::default();
    assert_eq!(rules.band_type, BandType::Absolute);
    assert_eq!(rules.rebalance_rule, RebalanceRule::BandBreach);
    assert_eq!(rules.assumptions, json!({}));

    let t = target(1, "renda_fixa", "Renda fixa", "40.50", "5.00");
    let serialized = serde_json::to_value(&t).unwrap();
    assert_eq!(serialized["target_pct"], json!("40.50"));
    assert_eq!(serialized["band_pct"], json!("5.00"));
}

// ============================================================================
// 2. Policy target validation
// ============================================================================

#[test]
fn validate_policy_targets_accepts_valid_and_rejects_invalid() {
    let valid = vec![
        target(1, "rf", "Renda fixa", "33.33", "5"),
        target(2, "acoes", "Ações Brasil", "33.33", "5"),
        target(3, "ext", "Exterior", "33.34", "5"),
    ];
    assert!(validate_policy_targets(&valid).is_ok());

    // Empty targets
    let err = validate_policy_targets(&[]).unwrap_err();
    assert_eq!(err.code, DomainErrorCode::ValidationFailed);

    // Duplicate allocation_class_id
    let dup = vec![
        target(1, "rf", "Renda fixa", "50", "5"),
        target(1, "rf", "Renda fixa", "50", "5"),
    ];
    let err = validate_policy_targets(&dup).unwrap_err();
    assert_eq!(err.code, DomainErrorCode::Duplicate);

    // Negative target_pct
    let neg_target = vec![
        target(1, "rf", "Renda fixa", "-10", "5"),
        target(2, "acoes", "Ações", "110", "5"),
    ];
    let err = validate_policy_targets(&neg_target).unwrap_err();
    assert_eq!(err.code, DomainErrorCode::ValidationFailed);
    assert_eq!(err.field.as_deref(), Some("target_pct"));

    // Negative band_pct
    let neg_band = vec![
        target(1, "rf", "Renda fixa", "50", "-1"),
        target(2, "acoes", "Ações", "50", "5"),
    ];
    let err = validate_policy_targets(&neg_band).unwrap_err();
    assert_eq!(err.code, DomainErrorCode::ValidationFailed);
    assert_eq!(err.field.as_deref(), Some("band_pct"));

    // Sum != 100
    let wrong_sum = vec![
        target(1, "rf", "Renda fixa", "50", "5"),
        target(2, "acoes", "Ações", "49.99", "5"),
    ];
    let err = validate_policy_targets(&wrong_sum).unwrap_err();
    assert_eq!(err.code, DomainErrorCode::ValidationFailed);
}

// ============================================================================
// 3. Band bounds (Absolute & Relative)
// ============================================================================

#[test]
fn compute_band_bounds_absolute_and_relative_hand_checked() {
    // From docs/dominio/alocacao.md:
    // Absolute: target 20%, band 5 pp => [15%, 25%]
    assert_eq!(
        compute_band_bounds(dec("20"), dec("5"), BandType::Absolute),
        (dec("15.00"), dec("25.00"))
    );
    // Clamping at 0 and 100
    assert_eq!(
        compute_band_bounds(dec("3"), dec("5"), BandType::Absolute),
        (dec("0.00"), dec("8.00"))
    );
    assert_eq!(
        compute_band_bounds(dec("97"), dec("5"), BandType::Absolute),
        (dec("92.00"), dec("100.00"))
    );

    // Relative: target 20%, band 25% => [15%, 25%]
    assert_eq!(
        compute_band_bounds(dec("20"), dec("25"), BandType::Relative),
        (dec("15.00"), dec("25.00"))
    );
    // Relative: target 4%, band 25% => [3%, 5%]
    assert_eq!(
        compute_band_bounds(dec("4"), dec("25"), BandType::Relative),
        (dec("3.00"), dec("5.00"))
    );
    // Relative clamping at 0 and 100
    assert_eq!(
        compute_band_bounds(dec("90"), dec("20"), BandType::Relative),
        (dec("72.00"), dec("100.00"))
    );
    assert_eq!(
        compute_band_bounds(dec("10"), dec("120"), BandType::Relative),
        (dec("0.00"), dec("22.00"))
    );
}

// ============================================================================
// 4. Current allocation computation
// ============================================================================

#[test]
fn compute_allocation_absolute_vs_relative_and_statuses() {
    let targets = vec![
        target(1, "rf", "Renda fixa", "50", "5"),
        target(2, "acoes", "Ações Brasil", "30", "5"),
        target(3, "ext", "Exterior", "16", "5"),
        target(4, "cripto", "Cripto", "4", "25"),
    ];
    // Total = 100,000
    // rf = 56,000 (56% vs 50% ± 5 => Overweight, dev +6%, +6,000)
    // acoes = 25,000 (25% vs 30% ± 5 => exact lower bound 25% => WithinBand, dev -5%, -5,000)
    // ext = 16,500 (16.5% vs 16% ± 5 => WithinBand, dev +0.5%, +500)
    // cripto = 2,500 (2.5% vs 4%: absolute [0, 29] WithinBand; relative [3, 5] Underweight!)
    let holdings = vec![
        holding(1, "rf", "Renda fixa", "56000", "56000"),
        holding(2, "acoes", "Ações Brasil", "25000", "25000"),
        holding(3, "ext", "Exterior", "16500", "16500"),
        holding(4, "cripto", "Cripto", "2500", "2500"),
    ];

    let abs_res = compute_allocation(&targets, &holdings, BandType::Absolute);
    assert_eq!(abs_res.investable_total_brl, dec("100000.00"));
    assert_eq!(abs_res.classes_out_of_band, 1); // only rf
    // |6.00| + |-5.00| + |0.50| + |-1.50| = 13.00
    assert_eq!(abs_res.total_abs_deviation_pct, dec("13.00"));
    assert_eq!(abs_res.classes[0].status, AllocationStatus::Overweight);
    assert_eq!(abs_res.classes[0].deviation_pct, dec("6.00"));
    assert_eq!(abs_res.classes[0].deviation_amount_brl, dec("6000.00"));
    assert_eq!(abs_res.classes[1].status, AllocationStatus::WithinBand);
    assert_eq!(abs_res.classes[1].deviation_pct, dec("-5.00"));
    assert_eq!(abs_res.classes[1].deviation_amount_brl, dec("-5000.00"));
    assert_eq!(abs_res.classes[3].status, AllocationStatus::WithinBand);

    // With relative bands:
    // rf: 50 * [0.95, 1.05] = [47.50, 52.50] => 56% Overweight
    // acoes: 30 * [0.95, 1.05] = [28.50, 31.50] => 25% Underweight
    // ext: 16 * [0.95, 1.05] = [15.20, 16.80] => 16.5% WithinBand
    // cripto: 4 * [0.75, 1.25] = [3.00, 5.00] => 2.5% Underweight
    let rel_res = compute_allocation(&targets, &holdings, BandType::Relative);
    assert_eq!(rel_res.classes_out_of_band, 3);
    assert_eq!(rel_res.classes[0].status, AllocationStatus::Overweight);
    assert_eq!(rel_res.classes[1].status, AllocationStatus::Underweight);
    assert_eq!(rel_res.classes[2].status, AllocationStatus::WithinBand);
    assert_eq!(rel_res.classes[3].status, AllocationStatus::Underweight);
    assert_eq!(rel_res.classes[3].lower_bound_pct, dec("3.00"));
    assert_eq!(rel_res.classes[3].upper_bound_pct, dec("5.00"));
}

#[test]
fn compute_allocation_empty_portfolio_and_untargeted_holding() {
    let targets = vec![
        target(1, "rf", "Renda fixa", "60", "5"),
        target(2, "acoes", "Ações", "40", "5"),
    ];

    let empty = compute_allocation(&targets, &[], BandType::Absolute);
    assert_eq!(empty.investable_total_brl, dec("0.00"));
    assert_eq!(empty.classes_out_of_band, 0);
    assert_eq!(empty.total_abs_deviation_pct, dec("0.00"));
    assert!(
        empty
            .classes
            .iter()
            .all(|c| c.status == AllocationStatus::WithinBand && c.actual_pct == dec("0"))
    );

    // Extra holding not in targets (id=99) => target 0%, upper 0%, Overweight
    let holdings = vec![
        holding(1, "rf", "Renda fixa", "60000", "60000"),
        holding(2, "acoes", "Ações", "30000", "30000"),
        holding(99, "cripto", "Cripto", "10000", "10000"),
    ];
    let res = compute_allocation(&targets, &holdings, BandType::Absolute);
    assert_eq!(res.investable_total_brl, dec("100000.00"));
    assert_eq!(res.classes.len(), 3);
    let extra = &res.classes[2];
    assert_eq!(extra.class_code, "cripto");
    assert_eq!(extra.actual_pct, dec("10.00"));
    assert_eq!(extra.target_pct, dec("0"));
    assert_eq!(extra.deviation_pct, dec("10.00"));
    assert_eq!(extra.deviation_amount_brl, dec("10000.00"));
    assert_eq!(extra.status, AllocationStatus::Overweight);
}

// ============================================================================
// 5. Contribution simulation
// ============================================================================

#[test]
fn simulate_contribution_proportional_shortfall_hand_checked() {
    let targets = vec![
        target(1, "rf", "Renda fixa", "50", "5"),
        target(2, "acoes", "Ações", "30", "5"),
        target(3, "ext", "Exterior", "20", "5"),
    ];
    let holdings = vec![
        holding(1, "rf", "Renda fixa", "60000", "60000"),
        holding(2, "acoes", "Ações", "25000", "25000"),
        holding(3, "ext", "Exterior", "15000", "15000"),
    ];
    let rules = PolicyRules::default();
    let params = ContributionSimParams {
        amount_brl: dec("10000"),
        exclude_class_codes: vec![],
        locks: vec![],
    };

    // Hand check:
    // V = 100,000, C = 10,000, V + C = 110,000
    // ideal_rf = 55,000 -> shortfall = 0
    // ideal_acoes = 33,000 -> shortfall = 8,000
    // ideal_ext = 22,000 -> shortfall = 7,000
    // total_shortfall = 15,000
    // acoes = 10,000 * 8/15 = 5,333.3333... -> 5,333.33
    // ext = 10,000 * 7/15 = 4,666.6666... -> 4,666.67
    // sum = 10,000.00
    let res = simulate_contribution(&targets, &holdings, &rules, &params).unwrap();
    assert_eq!(res.amount_brl, dec("10000.00"));
    assert_eq!(res.investable_before_brl, dec("100000.00"));
    assert_eq!(res.investable_after_brl, dec("110000.00"));
    assert_eq!(res.classes[0].allocated_amount_brl, dec("0.00"));
    assert_eq!(res.classes[1].allocated_amount_brl, dec("5333.33"));
    assert_eq!(res.classes[2].allocated_amount_brl, dec("4666.67"));

    let sum_alloc: Decimal = res.classes.iter().map(|c| c.allocated_amount_brl).sum();
    assert_eq!(sum_alloc, dec("10000.00"));

    // Before deviation: |10| + |-5| + |-5| = 20.00
    assert_eq!(res.total_abs_deviation_before_pct, dec("20.00"));
    // After: rf = 54.55% (+4.55), acoes = 27.58% (-2.42), ext = 17.88% (-2.12) => 9.09
    assert_eq!(res.classes[0].pct_after, dec("54.55"));
    assert_eq!(res.classes[1].pct_after, dec("27.58"));
    assert_eq!(res.classes[2].pct_after, dec("17.88"));
    assert_eq!(res.total_abs_deviation_after_pct, dec("9.09"));
    assert!(res.total_abs_deviation_after_pct < res.total_abs_deviation_before_pct);
}

#[test]
fn simulate_contribution_large_amount_clears_deficits_and_splits_excess_by_target() {
    let targets = vec![
        target(1, "rf", "Renda fixa", "50", "5"),
        target(2, "acoes", "Ações", "50", "5"),
    ];
    let holdings = vec![
        holding(1, "rf", "Renda fixa", "60000", "60000"),
        holding(2, "acoes", "Ações", "40000", "40000"),
    ];
    let res = simulate_contribution(
        &targets,
        &holdings,
        &PolicyRules::default(),
        &ContributionSimParams {
            amount_brl: dec("40000"),
            exclude_class_codes: vec![],
            locks: vec![],
        },
    )
    .unwrap();

    // V+C = 140,000 => ideal 70,000 each => rf +10,000, acoes +30,000 => 50/50 exact!
    assert_eq!(res.classes[0].allocated_amount_brl, dec("10000.00"));
    assert_eq!(res.classes[1].allocated_amount_brl, dec("30000.00"));
    assert_eq!(res.total_abs_deviation_after_pct, dec("0.00"));
}

#[test]
fn simulate_contribution_centavo_conservation_positive_and_negative_residue() {
    let targets = vec![
        target(1, "a", "A", "33.33", "5"),
        target(2, "b", "B", "33.33", "5"),
        target(3, "c", "C", "33.34", "5"),
    ];

    // Equal shortfalls on empty portfolio with 100.00 (positive centavo residue)
    let res_100 = simulate_contribution(
        &targets,
        &[],
        &PolicyRules::default(),
        &ContributionSimParams {
            amount_brl: dec("100.00"),
            exclude_class_codes: vec![],
            locks: vec![],
        },
    )
    .unwrap();
    let sum_100: Decimal = res_100.classes.iter().map(|c| c.allocated_amount_brl).sum();
    assert_eq!(sum_100, dec("100.00"));

    // 3 identical shortfalls: V=0, targets 50/25/25 with amount 10.00 -> 5/2.5/2.5;
    // Now test 3 classes with identical shortfalls: V=100, targets 30/30/30/10, holdings 0/0/0/100
    let targets_eq = vec![
        target(1, "a", "A", "30", "5"),
        target(2, "b", "B", "30", "5"),
        target(3, "c", "C", "30", "5"),
        target(4, "d", "D", "10", "5"),
    ];
    let holdings_eq = vec![holding(4, "d", "D", "10000", "10000")];

    // C = 100.00 split equally among A, B, C -> 33.3333... each -> 33.34 + 33.33 + 33.33 = 100.00
    let res_pos = simulate_contribution(
        &targets_eq,
        &holdings_eq,
        &PolicyRules::default(),
        &ContributionSimParams {
            amount_brl: dec("100.00"),
            exclude_class_codes: vec![],
            locks: vec![],
        },
    )
    .unwrap();
    assert_eq!(res_pos.classes[0].allocated_amount_brl, dec("33.34"));
    assert_eq!(res_pos.classes[1].allocated_amount_brl, dec("33.33"));
    assert_eq!(res_pos.classes[2].allocated_amount_brl, dec("33.33"));
    assert_eq!(res_pos.classes[3].allocated_amount_brl, dec("0.00"));

    // C = 200.00 split equally among A, B, C -> 66.6666... each -> 66.67 + 66.67 + 66.66 = 200.00
    let res_neg = simulate_contribution(
        &targets_eq,
        &holdings_eq,
        &PolicyRules::default(),
        &ContributionSimParams {
            amount_brl: dec("200.00"),
            exclude_class_codes: vec![],
            locks: vec![],
        },
    )
    .unwrap();
    assert_eq!(res_neg.classes[0].allocated_amount_brl, dec("66.67"));
    assert_eq!(res_neg.classes[1].allocated_amount_brl, dec("66.67"));
    assert_eq!(res_neg.classes[2].allocated_amount_brl, dec("66.66"));
    assert_eq!(res_neg.classes[3].allocated_amount_brl, dec("0.00"));
}

#[test]
fn simulate_contribution_excludes_fallback_to_target_weights_and_locks() {
    let targets = vec![
        target(1, "rf", "Renda fixa", "30", "5"),
        target(2, "acoes", "Ações", "30", "5"),
        target(3, "ext", "Exterior", "40", "5"),
    ];
    let holdings = vec![
        holding(1, "rf", "Renda fixa", "50000", "50000"),
        holding(2, "acoes", "Ações", "40000", "40000"),
        holding(3, "ext", "Exterior", "10000", "10000"),
    ];

    // Exclude 'ext' (the only class with shortfall!):
    // V = 100,000, C = 10,000, V+C = 110,000
    // ideal_rf = 33,000 (shortfall 0), ideal_acoes = 33,000 (shortfall 0).
    // Fallback distributes 10,000 by target weights of rf (30) and acoes (30) => 5,000 each!
    let mut rules = PolicyRules::default();
    rules.contribution_rule.excluded_class_codes = vec!["ext".to_string()];

    let res = simulate_contribution(
        &targets,
        &holdings,
        &rules,
        &ContributionSimParams {
            amount_brl: dec("10000"),
            exclude_class_codes: vec![],
            locks: vec![],
        },
    )
    .unwrap();
    assert_eq!(res.classes[0].allocated_amount_brl, dec("5000.00"));
    assert_eq!(res.classes[1].allocated_amount_brl, dec("5000.00"));
    assert_eq!(res.classes[2].allocated_amount_brl, dec("0.00"));
    assert!(res.classes[2].excluded);
    assert!(!res.classes[0].excluded);

    // Locks: lock rf = 2,000, exclude none, amount = 10,000 -> remaining 8,000 goes to ext (only shortfall!)
    let res_lock = simulate_contribution(
        &targets,
        &holdings,
        &PolicyRules::default(),
        &ContributionSimParams {
            amount_brl: dec("10000"),
            exclude_class_codes: vec![],
            locks: vec![ContributionLock {
                class_code: "rf".to_string(),
                amount_brl: dec("2000"),
            }],
        },
    )
    .unwrap();
    assert_eq!(res_lock.classes[0].allocated_amount_brl, dec("2000.00"));
    assert!(res_lock.classes[0].locked);
    assert_eq!(res_lock.classes[1].allocated_amount_brl, dec("0.00"));
    assert_eq!(res_lock.classes[2].allocated_amount_brl, dec("8000.00"));

    // Validation failures for locks & exclusions
    let err_over_lock = simulate_contribution(
        &targets,
        &holdings,
        &PolicyRules::default(),
        &ContributionSimParams {
            amount_brl: dec("1000"),
            exclude_class_codes: vec![],
            locks: vec![ContributionLock {
                class_code: "rf".to_string(),
                amount_brl: dec("1500"),
            }],
        },
    )
    .unwrap_err();
    assert_eq!(err_over_lock.code, DomainErrorCode::ValidationFailed);

    let err_conflict = simulate_contribution(
        &targets,
        &holdings,
        &PolicyRules::default(),
        &ContributionSimParams {
            amount_brl: dec("1000"),
            exclude_class_codes: vec!["rf".to_string()],
            locks: vec![ContributionLock {
                class_code: "rf".to_string(),
                amount_brl: dec("500"),
            }],
        },
    )
    .unwrap_err();
    assert_eq!(err_conflict.code, DomainErrorCode::ValidationFailed);

    let err_all_excluded = simulate_contribution(
        &targets,
        &holdings,
        &PolicyRules::default(),
        &ContributionSimParams {
            amount_brl: dec("1000"),
            exclude_class_codes: vec!["rf".to_string(), "acoes".to_string(), "ext".to_string()],
            locks: vec![],
        },
    )
    .unwrap_err();
    assert_eq!(err_all_excluded.code, DomainErrorCode::ValidationFailed);
}

#[test]
fn simulate_contribution_iterative_min_amount_per_class() {
    // 3 classes on empty portfolio (V=0), C=1000, min_amount_per_class = 200.
    // Targets: A=70%, B=18%, C=12%.
    // Pass 1: A=700, B=180 (<200), C=120 (<200).
    // Iterative drop removes smallest (C=120) first!
    // Pass 2 (A, B): sum = 88 -> A = 1000*70/88 = 795.4545... -> 795.45, B = 1000*18/88 = 204.5454... -> 204.55 (>= 200!).
    // Both A and B survive!
    let targets = vec![
        target(1, "a", "A", "70", "5"),
        target(2, "b", "B", "18", "5"),
        target(3, "c", "C", "12", "5"),
    ];
    let rules = PolicyRules {
        contribution_rule: ContributionRule {
            min_amount_per_class: Some(dec("200")),
            excluded_class_codes: vec![],
        },
        ..PolicyRules::default()
    };

    let res = simulate_contribution(
        &targets,
        &[],
        &rules,
        &ContributionSimParams {
            amount_brl: dec("1000"),
            exclude_class_codes: vec![],
            locks: vec![],
        },
    )
    .unwrap();

    assert_eq!(res.classes[0].allocated_amount_brl, dec("795.45"));
    assert_eq!(res.classes[1].allocated_amount_brl, dec("204.55"));
    assert_eq!(res.classes[2].allocated_amount_brl, dec("0.00"));
    assert_eq!(
        res.classes
            .iter()
            .map(|c| c.allocated_amount_brl)
            .sum::<Decimal>(),
        dec("1000.00")
    );

    // Tiny contribution smaller than min_amount_per_class still conserves full amount into 1 class.
    let res_tiny = simulate_contribution(
        &targets,
        &[],
        &rules,
        &ContributionSimParams {
            amount_brl: dec("150"),
            exclude_class_codes: vec![],
            locks: vec![],
        },
    )
    .unwrap();
    assert_eq!(res_tiny.classes[0].allocated_amount_brl, dec("150.00"));
    assert_eq!(res_tiny.classes[1].allocated_amount_brl, dec("0.00"));
    assert_eq!(res_tiny.classes[2].allocated_amount_brl, dec("0.00"));
}

// ============================================================================
// 6. Rebalance simulation
// ============================================================================

#[test]
fn simulate_rebalance_to_target_and_to_band_hand_checked() {
    let targets = vec![
        target(1, "rf", "Renda fixa", "50", "5"),
        target(2, "acoes", "Ações", "50", "5"),
    ];
    let holdings = vec![
        holding(1, "rf", "Renda fixa", "60000", "60000"),
        holding(2, "acoes", "Ações", "40000", "40000"),
    ];

    // Mode ToTarget: sell 10,000 rf, buy 10,000 acoes => 50/50 exact.
    // Dilution without selling: C* = 60,000 / 0.50 - 100,000 = 20,000.
    // With avg monthly contribution = 5,000 => 20,000 / 5,000 = 4.00 months.
    let to_target = simulate_rebalance(
        &targets,
        &holdings,
        BandType::Absolute,
        RebalanceMode::ToTarget,
        Some(dec("5000")),
    )
    .unwrap();
    assert_eq!(to_target.mode, RebalanceMode::ToTarget);
    assert_eq!(to_target.total_sell_brl, dec("10000.00"));
    assert_eq!(to_target.total_buy_brl, dec("10000.00"));
    assert_eq!(
        to_target.months_of_contribution_equivalent,
        Some(dec("4.00"))
    );
    assert_eq!(to_target.classes[0].sell_amount_brl, dec("10000.00"));
    assert_eq!(to_target.classes[1].buy_amount_brl, dec("10000.00"));
    assert_eq!(to_target.total_abs_deviation_before_pct, dec("20.00"));
    assert_eq!(to_target.total_abs_deviation_after_pct, dec("0.00"));
    assert!(!to_target.classes[0].non_adjustable_by_sale);

    // Mode ToBand: bands are [45%, 55%].
    // rf sells 60,000 - 55,000 = 5,000 => 55%.
    // acoes buys 45,000 - 40,000 = 5,000 => 45%.
    // Dilution without selling: C* = 60,000 / 0.55 - 100,000 = 9,090.9090...
    // Months at 5,000/mo = 9,090.9090... / 5,000 = 1.8181... => 1.82 months.
    let to_band = simulate_rebalance(
        &targets,
        &holdings,
        BandType::Absolute,
        RebalanceMode::ToBand,
        Some(dec("5000")),
    )
    .unwrap();
    assert_eq!(to_band.mode, RebalanceMode::ToBand);
    assert_eq!(to_band.total_sell_brl, dec("5000.00"));
    assert_eq!(to_band.total_buy_brl, dec("5000.00"));
    assert_eq!(to_band.months_of_contribution_equivalent, Some(dec("1.82")));
    assert_eq!(to_band.classes[0].pct_after, dec("55.00"));
    assert_eq!(to_band.classes[1].pct_after, dec("45.00"));
    assert_eq!(to_band.total_abs_deviation_after_pct, dec("10.00"));
}

#[test]
fn simulate_rebalance_illiquid_and_partially_liquid_sells() {
    let targets = vec![
        target(1, "rf", "Renda fixa", "50", "5"),
        target(2, "acoes", "Ações", "25", "5"),
        target(3, "ext", "Exterior", "25", "5"),
    ];

    // Completely illiquid overweight class (sellable = 0)
    let illiquid = vec![
        holding(1, "rf", "Renda fixa", "60000", "0"),
        holding(2, "acoes", "Ações", "20000", "20000"),
        holding(3, "ext", "Exterior", "20000", "20000"),
    ];
    let res_illiquid = simulate_rebalance(
        &targets,
        &illiquid,
        BandType::Absolute,
        RebalanceMode::ToTarget,
        Some(dec("4000")),
    )
    .unwrap();
    assert!(res_illiquid.classes[0].non_adjustable_by_sale);
    assert_eq!(res_illiquid.total_sell_brl, dec("0.00"));
    assert_eq!(res_illiquid.total_buy_brl, dec("0.00"));
    // Still computes months of contribution equivalent: 20,000 / 4,000 = 5.00 months
    assert_eq!(
        res_illiquid.months_of_contribution_equivalent,
        Some(dec("5.00"))
    );

    // Partially liquid overweight class (sellable = 100.00, split across 3 equal underweight classes -> centavo check)
    let targets_4 = vec![
        target(1, "rf", "Renda fixa", "40", "5"),
        target(2, "a", "A", "20", "5"),
        target(3, "b", "B", "20", "5"),
        target(4, "c", "C", "20", "5"),
    ];
    let partial = vec![
        holding(1, "rf", "Renda fixa", "55000", "100"),
        holding(2, "a", "A", "15000", "15000"),
        holding(3, "b", "B", "15000", "15000"),
        holding(4, "c", "C", "15000", "15000"),
    ];
    let res_partial = simulate_rebalance(
        &targets_4,
        &partial,
        BandType::Absolute,
        RebalanceMode::ToTarget,
        None,
    )
    .unwrap();
    assert!(!res_partial.classes[0].non_adjustable_by_sale);
    assert_eq!(res_partial.total_sell_brl, dec("100.00"));
    assert_eq!(res_partial.total_buy_brl, dec("100.00"));
    assert_eq!(res_partial.classes[1].buy_amount_brl, dec("33.34"));
    assert_eq!(res_partial.classes[2].buy_amount_brl, dec("33.33"));
    assert_eq!(res_partial.classes[3].buy_amount_brl, dec("33.33"));
    assert_eq!(res_partial.months_of_contribution_equivalent, None);
}

#[test]
fn simulate_rebalance_to_band_within_band_and_asymmetric_breaches() {
    let targets = vec![
        target(1, "a", "A", "40", "5"),
        target(2, "b", "B", "30", "5"),
        target(3, "c", "C", "30", "5"),
    ];

    // All within band -> zero moves
    let balanced = vec![
        holding(1, "a", "A", "42000", "42000"),
        holding(2, "b", "B", "29000", "29000"),
        holding(3, "c", "C", "29000", "29000"),
    ];
    let res_none = simulate_rebalance(
        &targets,
        &balanced,
        BandType::Absolute,
        RebalanceMode::ToBand,
        Some(dec("5000")),
    )
    .unwrap();
    assert_eq!(res_none.total_sell_brl, dec("0.00"));
    assert_eq!(res_none.total_buy_brl, dec("0.00"));
    assert_eq!(res_none.months_of_contribution_equivalent, None);

    // Only A overweight (48% > 45%), B and C within band (26% each, below 30% target)
    let only_over = vec![
        holding(1, "a", "A", "48000", "48000"),
        holding(2, "b", "B", "26000", "26000"),
        holding(3, "c", "C", "26000", "26000"),
    ];
    let res_over = simulate_rebalance(
        &targets,
        &only_over,
        BandType::Absolute,
        RebalanceMode::ToBand,
        Some(dec("5000")),
    )
    .unwrap();
    assert_eq!(res_over.classes[0].sell_amount_brl, dec("3000.00"));
    assert_eq!(res_over.classes[1].buy_amount_brl, dec("1500.00"));
    assert_eq!(res_over.classes[2].buy_amount_brl, dec("1500.00"));
    assert_eq!(res_over.total_sell_brl, dec("3000.00"));
    assert_eq!(res_over.total_buy_brl, dec("3000.00"));

    // Only A underweight (32% < 35%), B and C within band (34% each, above 30% target)
    let only_under = vec![
        holding(1, "a", "A", "32000", "32000"),
        holding(2, "b", "B", "34000", "34000"),
        holding(3, "c", "C", "34000", "34000"),
    ];
    let res_under = simulate_rebalance(
        &targets,
        &only_under,
        BandType::Absolute,
        RebalanceMode::ToBand,
        Some(dec("5000")),
    )
    .unwrap();
    assert_eq!(res_under.classes[0].buy_amount_brl, dec("3000.00"));
    assert_eq!(res_under.classes[1].sell_amount_brl, dec("1500.00"));
    assert_eq!(res_under.classes[2].sell_amount_brl, dec("1500.00"));
    assert_eq!(res_under.total_sell_brl, dec("3000.00"));
    assert_eq!(res_under.total_buy_brl, dec("3000.00"));
    // Required contribution to bring A to 35%: (35,000 - 32,000) / (1 - 0.35) = 3,000 / 0.65 = 4,615.3846...
    // Months at 5,000/mo = 0.9230... => 0.92
    assert_eq!(
        res_under.months_of_contribution_equivalent,
        Some(dec("0.92"))
    );
}

// ============================================================================
// 7. Cashflow validation, monthly ledger flows, and 12m summary
// ============================================================================

#[test]
fn validate_cashflow_month_accepts_valid_and_rejects_invalid() {
    let valid = CashflowMonthInput {
        month: "2026-12".to_string(),
        income: dec("15000"),
        expenses: dec("8000"),
        extraordinary_income: dec("2000"),
        extraordinary_expenses: dec("1500"),
        notes: Some("13o salário e viagem".to_string()),
    };
    assert!(validate_cashflow_month(&valid).is_ok());

    for bad_month in [
        "2026-00", "2026-13", "26-12", "2026-1", "abcd-01", "1899-12",
    ] {
        let mut input = valid.clone();
        input.month = bad_month.to_string();
        assert_eq!(
            validate_cashflow_month(&input)
                .unwrap_err()
                .field
                .as_deref(),
            Some("month"),
            "month '{bad_month}' should fail"
        );
    }

    let mut neg_inc = valid.clone();
    neg_inc.income = dec("-1");
    assert_eq!(
        validate_cashflow_month(&neg_inc)
            .unwrap_err()
            .field
            .as_deref(),
        Some("income")
    );

    let mut neg_exp = valid.clone();
    neg_exp.expenses = dec("-1");
    assert_eq!(
        validate_cashflow_month(&neg_exp)
            .unwrap_err()
            .field
            .as_deref(),
        Some("expenses")
    );

    let mut extra_inc_over = valid.clone();
    extra_inc_over.extraordinary_income = dec("15000.01");
    assert_eq!(
        validate_cashflow_month(&extra_inc_over)
            .unwrap_err()
            .field
            .as_deref(),
        Some("extraordinary_income")
    );

    let mut extra_exp_over = valid.clone();
    extra_exp_over.extraordinary_expenses = dec("8000.01");
    assert_eq!(
        validate_cashflow_month(&extra_exp_over)
            .unwrap_err()
            .field
            .as_deref(),
        Some("extraordinary_expenses")
    );
}

#[test]
fn compute_monthly_ledger_flows_handles_fx_voids_and_entry_types() {
    let entries = vec![
        // Active in 2026-11:
        // Buy 3,000 BRL -> +3,000 net_contrib
        mk_entry(
            1,
            d(2026, 11, 5),
            EntryType::Buy,
            "3000",
            Currency::brl(),
            None,
            false,
        ),
        // Subscription 500 BRL -> +500 net_contrib
        mk_entry(
            2,
            d(2026, 11, 6),
            EntryType::Subscription,
            "500",
            Currency::brl(),
            None,
            false,
        ),
        // Deposit 1,000 BRL -> +1,000 net_contrib
        mk_entry(
            3,
            d(2026, 11, 7),
            EntryType::Deposit,
            "1000",
            Currency::brl(),
            None,
            false,
        ),
        // Sell 800 BRL -> -800 net_contrib
        mk_entry(
            4,
            d(2026, 11, 10),
            EntryType::Sell,
            "800",
            Currency::brl(),
            None,
            false,
        ),
        // Withdrawal 200 BRL -> -200 net_contrib
        mk_entry(
            5,
            d(2026, 11, 11),
            EntryType::Withdrawal,
            "200",
            Currency::brl(),
            None,
            false,
        ),
        // Dividend 300 BRL -> +300 passive, -300 net_contrib
        mk_entry(
            6,
            d(2026, 11, 15),
            EntryType::Dividend,
            "300",
            Currency::brl(),
            None,
            false,
        ),
        // FundDistribution 150 BRL -> +150 passive, -150 net_contrib
        mk_entry(
            7,
            d(2026, 11, 16),
            EntryType::FundDistribution,
            "150",
            Currency::brl(),
            None,
            false,
        ),
        // Foreign dividend 100 USD @ 5.50 -> +550 passive, -550 net_contrib
        mk_entry(
            8,
            d(2026, 11, 20),
            EntryType::Dividend,
            "100",
            Currency::usd(),
            Some("5.50"),
            false,
        ),
        // Non-flow entry (TransferIn) -> ignored
        mk_entry(
            9,
            d(2026, 11, 21),
            EntryType::TransferIn,
            "9999",
            Currency::brl(),
            None,
            false,
        ),
        // Voided Buy -> ignored
        mk_entry(
            10,
            d(2026, 11, 22),
            EntryType::Buy,
            "5000",
            Currency::brl(),
            None,
            true,
        ),
        // Different month -> ignored
        mk_entry(
            11,
            d(2026, 10, 25),
            EntryType::Buy,
            "4000",
            Currency::brl(),
            None,
            false,
        ),
    ];

    // Hand check:
    // passive_income = 300 + 150 + 550 = 1,000.00
    // net_contribution = (3000 + 500 + 1000) - (800 + 200) - 1000 = 4500 - 1000 - 1000 = 2,500.00
    let (net_contrib, passive) = compute_monthly_ledger_flows(&entries, "2026-11");
    assert_eq!(net_contrib, dec("2500.00"));
    assert_eq!(passive, dec("1000.00"));
}

#[test]
fn compute_cashflow_summary_low_confidence_and_trailing_12m_window() {
    // 0 months
    let empty = compute_cashflow_summary(&[]);
    assert_eq!(empty.months_recorded, 0);
    assert!(empty.low_confidence_averages);
    assert_eq!(empty.recurring_expenses_12m_avg, None);
    assert_eq!(empty.passive_income_12m_avg, None);
    assert_eq!(empty.expense_coverage_pct, None);
    assert_eq!(empty.avg_monthly_net_contribution_12m, None);

    // 2 months => low_confidence_averages = true
    let m1 = compute_cashflow_month_metrics(
        &CashflowMonthInput {
            month: "2026-01".to_string(),
            income: dec("10000"),
            expenses: dec("6000"),
            extraordinary_income: dec("0"),
            extraordinary_expenses: dec("1000"),
            notes: None,
        },
        dec("3500"),
        dec("500"),
    );
    assert_eq!(m1.savings, dec("4000.00"));
    assert_eq!(m1.savings_rate_pct, Some(dec("40.00")));
    assert_eq!(m1.difference, dec("500.00"));

    let m2 = compute_cashflow_month_metrics(
        &CashflowMonthInput {
            month: "2026-02".to_string(),
            income: dec("10000"),
            expenses: dec("5000"),
            extraordinary_income: dec("0"),
            extraordinary_expenses: dec("0"),
            notes: None,
        },
        dec("4500"),
        dec("1500"),
    );

    let two_summary = compute_cashflow_summary(&[m1.clone(), m2.clone()]);
    assert_eq!(two_summary.months_recorded, 2);
    assert!(two_summary.low_confidence_averages);
    // recurring expenses: (5000 + 5000) / 2 = 5000.00
    assert_eq!(two_summary.recurring_expenses_12m_avg, Some(dec("5000.00")));
    // passive: (500 + 1500) / 2 = 1000.00
    assert_eq!(two_summary.passive_income_12m_avg, Some(dec("1000.00")));
    // coverage: 1000 / 5000 * 100 = 20.00%
    assert_eq!(two_summary.expense_coverage_pct, Some(dec("20.00")));
    // net_contrib: (3500 + 4500) / 2 = 4000.00
    assert_eq!(
        two_summary.avg_monthly_net_contribution_12m,
        Some(dec("4000.00"))
    );

    // 14 months (unsorted): 2 oldest outlier months (2025-11, 2025-12) must be excluded from 12m trailing avg
    let mut fourteen = Vec::new();
    for month in ["2025-11", "2025-12"] {
        fourteen.push(compute_cashflow_month_metrics(
            &CashflowMonthInput {
                month: month.to_string(),
                income: dec("100000"),
                expenses: dec("50000"),
                extraordinary_income: dec("0"),
                extraordinary_expenses: dec("0"),
                notes: None,
            },
            dec("50000"),
            dec("20000"),
        ));
    }
    // 12 months of 2026: recurring expenses = 4,000 (expenses 4,500 - extra 500), passive = 1,000, net_contrib = 3,000
    for m in (1..=12).rev() {
        fourteen.push(compute_cashflow_month_metrics(
            &CashflowMonthInput {
                month: format!("2026-{m:02}"),
                income: dec("10000"),
                expenses: dec("4500"),
                extraordinary_income: dec("0"),
                extraordinary_expenses: dec("500"),
                notes: None,
            },
            dec("3000"),
            dec("1000"),
        ));
    }

    let summary_14 = compute_cashflow_summary(&fourteen);
    assert_eq!(summary_14.months_recorded, 14);
    assert!(!summary_14.low_confidence_averages);
    assert_eq!(summary_14.recurring_expenses_12m_avg, Some(dec("4000.00")));
    assert_eq!(summary_14.passive_income_12m_avg, Some(dec("1000.00")));
    assert_eq!(summary_14.expense_coverage_pct, Some(dec("25.00")));
    assert_eq!(
        summary_14.avg_monthly_net_contribution_12m,
        Some(dec("3000.00"))
    );

    // Zero income -> savings_rate_pct is None; zero recurring expenses -> expense_coverage_pct is None
    let zero_month = compute_cashflow_month_metrics(
        &CashflowMonthInput {
            month: "2026-03".to_string(),
            income: dec("0"),
            expenses: dec("1000"),
            extraordinary_income: dec("0"),
            extraordinary_expenses: dec("1000"),
            notes: None,
        },
        dec("0"),
        dec("200"),
    );
    assert_eq!(zero_month.savings_rate_pct, None);
    let zero_summary = compute_cashflow_summary(&[zero_month]);
    assert_eq!(zero_summary.recurring_expenses_12m_avg, Some(dec("0.00")));
    assert_eq!(zero_summary.expense_coverage_pct, None);
}

#[test]
fn phase3_additional_edge_cases_and_json_schemas() {
    let targets = vec![
        target(1, "rf", "Renda fixa", "60", "5"),
        target(2, "acoes", "Ações", "40", "5"),
    ];

    // 100% locked contribution succeeds even if all other classes are excluded
    let full_lock = simulate_contribution(
        &targets,
        &[],
        &PolicyRules::default(),
        &ContributionSimParams {
            amount_brl: dec("5000"),
            exclude_class_codes: vec!["acoes".to_string()],
            locks: vec![ContributionLock {
                class_code: "rf".to_string(),
                amount_brl: dec("5000"),
            }],
        },
    )
    .unwrap();
    assert_eq!(full_lock.classes[0].allocated_amount_brl, dec("5000.00"));
    assert_eq!(full_lock.classes[1].allocated_amount_brl, dec("0.00"));

    // Invalid contribution amount & lock errors
    assert_eq!(
        simulate_contribution(
            &targets,
            &[],
            &PolicyRules::default(),
            &ContributionSimParams {
                amount_brl: dec("0"),
                exclude_class_codes: vec![],
                locks: vec![],
            },
        )
        .unwrap_err()
        .field
        .as_deref(),
        Some("amount_brl")
    );
    assert_eq!(
        simulate_contribution(
            &targets,
            &[],
            &PolicyRules::default(),
            &ContributionSimParams {
                amount_brl: dec("1000"),
                exclude_class_codes: vec![],
                locks: vec![ContributionLock {
                    class_code: "desconhecida".to_string(),
                    amount_brl: dec("100"),
                }],
            },
        )
        .unwrap_err()
        .code,
        DomainErrorCode::ValidationFailed
    );
    assert_eq!(
        simulate_contribution(
            &targets,
            &[],
            &PolicyRules::default(),
            &ContributionSimParams {
                amount_brl: dec("1000"),
                exclude_class_codes: vec![],
                locks: vec![
                    ContributionLock {
                        class_code: "rf".to_string(),
                        amount_brl: dec("100"),
                    },
                    ContributionLock {
                        class_code: "rf".to_string(),
                        amount_brl: dec("200"),
                    },
                ],
            },
        )
        .unwrap_err()
        .code,
        DomainErrorCode::Duplicate
    );

    // Rebalance empty portfolio & negative avg_monthly_contribution_brl & untargeted class
    let empty_reb = simulate_rebalance(
        &targets,
        &[],
        BandType::Absolute,
        RebalanceMode::ToTarget,
        Some(dec("2000")),
    )
    .unwrap();
    assert_eq!(empty_reb.investable_total_brl, dec("0.00"));
    assert_eq!(empty_reb.total_sell_brl, dec("0.00"));
    assert_eq!(empty_reb.total_buy_brl, dec("0.00"));
    assert_eq!(empty_reb.months_of_contribution_equivalent, None);

    assert_eq!(
        simulate_rebalance(
            &targets,
            &[],
            BandType::Absolute,
            RebalanceMode::ToTarget,
            Some(dec("-1")),
        )
        .unwrap_err()
        .field
        .as_deref(),
        Some("avg_monthly_contribution_brl")
    );

    let untargeted = vec![
        holding(1, "rf", "Renda fixa", "54000", "54000"),
        holding(2, "acoes", "Ações", "36000", "36000"),
        holding(99, "cripto", "Cripto", "10000", "10000"),
    ];
    let reb_untargeted = simulate_rebalance(
        &targets,
        &untargeted,
        BandType::Absolute,
        RebalanceMode::ToTarget,
        Some(dec("5000")),
    )
    .unwrap();
    assert_eq!(reb_untargeted.classes[2].sell_amount_brl, dec("10000.00"));
    assert_eq!(reb_untargeted.classes[0].buy_amount_brl, dec("6000.00"));
    assert_eq!(reb_untargeted.classes[1].buy_amount_brl, dec("4000.00"));
    // Target 0% class cannot be diluted to 0% solely via contributions
    assert_eq!(reb_untargeted.months_of_contribution_equivalent, None);

    // Cashflow Jcp, Interest, Redemption, Amortization, and USD fallback fx_rate=None
    let entries = vec![
        mk_entry(
            1,
            d(2026, 12, 1),
            EntryType::Jcp,
            "200",
            Currency::brl(),
            None,
            false,
        ),
        mk_entry(
            2,
            d(2026, 12, 2),
            EntryType::Interest,
            "100",
            Currency::brl(),
            None,
            false,
        ),
        mk_entry(
            3,
            d(2026, 12, 3),
            EntryType::Redemption,
            "500",
            Currency::brl(),
            None,
            false,
        ),
        mk_entry(
            4,
            d(2026, 12, 4),
            EntryType::Amortization,
            "150",
            Currency::brl(),
            None,
            false,
        ),
        mk_entry(
            5,
            d(2026, 12, 5),
            EntryType::Buy,
            "1000",
            Currency::usd(),
            None,
            false,
        ),
    ];
    // passive = 200 + 100 = 300.00
    // net_contrib = 1000*1 - 500 - 150 - 300 = 50.00
    let (nc, pi) = compute_monthly_ledger_flows(&entries, "2026-12");
    assert_eq!(nc, dec("50.00"));
    assert_eq!(pi, dec("300.00"));

    // Verify serde roundtrip for key structs
    let rules = PolicyRules::default();
    let rules_json = serde_json::to_string(&rules).unwrap();
    let rules_back: PolicyRules = serde_json::from_str(&rules_json).unwrap();
    assert_eq!(rules, rules_back);
}
