//! Phase 6 hand-checked projection, goal and simulation cases
//! (`docs/roadmap/especificacoes/fase-6-risco-e-projecoes.md`, sections 2.8, 2.9 and 2.11).
//!
//! Expected values were computed by hand with 40-digit decimal arithmetic before the code:
//! m = 1.06^(1/12) − 1; 12 months from R$ 100,000 with R$ 1,000 a month; contribution growth;
//! nominal series; required contribution; SplitMix64 outputs; Box-Muller samples.

use std::collections::BTreeMap;

use jiff::civil::Date;
use pfip_domain::allocation::PolicyTargetInput;
use pfip_domain::goal::{
    FiUnavailable, GoalKind, GoalScope, ScopeBasis, fi_target, months_between, validate_goal_target,
};
use pfip_domain::money::round_output_2;
use pfip_domain::projection::{
    Assumptions, Granularity, ProjectionParams, first_month_reaching, monthly_rate,
    portfolio_return, project, required_monthly_contribution, select_points,
};
use pfip_domain::simulation::{
    NormalSampler, SimGoal, SimulationInput, SplitMix64, box_muller, percentile, simulate,
    unit_from_u64,
};
use rust_decimal::Decimal;
use serde_json::json;

fn d(s: &str) -> Decimal {
    Decimal::from_str_exact(s).expect("decimal")
}

fn date(y: i16, m: i8, day: i8) -> Date {
    Date::new(y, m, day).expect("date")
}

fn targets() -> Vec<PolicyTargetInput> {
    let t = |id: i64, code: &str, target: &str| PolicyTargetInput {
        allocation_class_id: id,
        class_code: code.to_string(),
        class_name: code.to_string(),
        target_pct: d(target),
        band_pct: d("5"),
    };
    vec![
        t(1, "acoes_br", "40"),
        t(2, "renda_fixa", "60"),
        t(3, "caixa", "0"),
    ]
}

fn returns(pairs: &[(&str, &str)]) -> BTreeMap<String, Decimal> {
    pairs.iter().map(|(k, v)| (k.to_string(), d(v))).collect()
}

fn params(months: u32, rate: &str, contribution: &str) -> ProjectionParams {
    ProjectionParams {
        start_investable: d("100000"),
        start_goods: Decimal::ZERO,
        months,
        annual_return_pct: d(rate),
        monthly_contribution: d(contribution),
        contribution_growth_pct: Decimal::ZERO,
        goods_growth_pct: Decimal::ZERO,
        inflation_pct: None,
    }
}

// ---------------------------------------------------------------------------
// 2.9 Projection
// ---------------------------------------------------------------------------

#[test]
fn portfolio_return_weights_by_target_and_lists_missing_classes() {
    let t = targets();
    let r = portfolio_return(&t, &returns(&[("acoes_br", "8"), ("renda_fixa", "5")])).unwrap();
    assert_eq!(
        r,
        d("6.2"),
        "0.4 × 8 + 0.6 × 5; the class with target 0 needs no return"
    );
    let missing = portfolio_return(&t, &returns(&[("acoes_br", "8")])).unwrap_err();
    assert_eq!(missing, vec!["renda_fixa".to_string()]);
}

#[test]
fn monthly_rate_is_the_twelfth_root() {
    assert_eq!(monthly_rate(d("6")).round_dp(12), d("0.004867550565"));
    assert_eq!(monthly_rate(Decimal::ZERO), Decimal::ZERO);
    assert_eq!(monthly_rate(d("-100")), d("-1"));
}

#[test]
fn deterministic_projection_matches_the_hand_computation() {
    let mut p = params(24, "6", "1000");
    p.inflation_pct = Some(d("4"));
    let points = project(&p);
    assert_eq!(points.len(), 25);
    assert_eq!(points[0].real, d("100000"));
    assert_eq!(points[0].contributed, Decimal::ZERO);
    let m12 = &points[12];
    assert_eq!(round_output_2(m12.real), d("118326.53"));
    assert_eq!(m12.contributed, d("12000"));
    assert_eq!(round_output_2(m12.earned), d("6326.53"));
    assert_eq!(round_output_2(m12.nominal.unwrap()), d("123059.59"));

    let mut growing = params(24, "6", "1000");
    growing.contribution_growth_pct = d("10");
    let points = project(&growing);
    assert_eq!(round_output_2(points[24].real), d("138985.30"));
    assert_eq!(points[24].contributed, d("25200"), "12 × 1000 + 12 × 1100");
    assert!(
        points[24].nominal.is_none(),
        "no inflation, no nominal series"
    );
}

#[test]
fn goods_grow_apart_from_the_investable_portfolio() {
    let mut p = params(12, "0", "0");
    p.start_goods = d("200000");
    p.goods_growth_pct = d("2");
    let points = project(&p);
    assert_eq!(round_output_2(points[12].goods), d("204000.00"));
    assert_eq!(round_output_2(points[12].investable), d("100000.00"));
    assert_eq!(round_output_2(points[12].real), d("304000.00"));
    assert_eq!(round_output_2(points[12].earned), d("4000.00"));
}

#[test]
fn milestones_and_required_contribution() {
    let points = project(&params(24, "6", "1000"));
    let investable = |p: &pfip_domain::projection::ProjectionPoint| p.investable;
    assert_eq!(
        first_month_reaching(&points, d("110000"), investable),
        Some(7)
    );
    assert_eq!(
        first_month_reaching(&points, d("90000"), investable),
        Some(0)
    );
    assert_eq!(
        first_month_reaching(&points, d("1000000000"), investable),
        None
    );
    let faster = project(&params(24, "6", "2000"));
    assert_eq!(
        first_month_reaching(&faster, d("110000"), investable),
        Some(4)
    );

    let base = params(24, "6", "0");
    let required =
        required_monthly_contribution(&base, 24, d("150000"), &ScopeBasis::Investable).unwrap();
    assert_eq!(round_output_2(required), d("1482.32"));
    let none_needed =
        required_monthly_contribution(&base, 24, d("100000"), &ScopeBasis::Investable).unwrap();
    assert_eq!(none_needed, Decimal::ZERO);
    assert!(
        required_monthly_contribution(&base, 0, d("150000"), &ScopeBasis::Investable).is_none()
    );
}

#[test]
fn more_contribution_never_delays_the_projected_date() {
    for target in ["120000", "150000", "250000", "400000"] {
        let mut last = None::<u32>;
        for contribution in ["0", "250", "1000", "1500", "4000", "9000"] {
            let points = project(&params(600, "4", contribution));
            let month = first_month_reaching(&points, d(target), |p| p.investable);
            if let (Some(previous), Some(now)) = (last, month) {
                assert!(now <= previous, "{contribution} a month delayed {target}");
            }
            if last.is_some() {
                assert!(
                    month.is_some(),
                    "a larger contribution lost a reached target"
                );
            }
            last = month.or(last);
        }
    }
}

#[test]
fn points_follow_the_granularity() {
    let points = project(&params(30, "6", "1000"));
    let yearly: Vec<u32> = select_points(&points, Granularity::Year)
        .iter()
        .map(|p| p.month)
        .collect();
    assert_eq!(yearly, vec![0, 12, 24, 30]);
    assert_eq!(select_points(&points, Granularity::Month).len(), 31);
}

#[test]
fn assumptions_parse_resolve_scenarios_and_overlay() {
    let a = Assumptions::parse(&json!({
        "expected_real_return": {"acoes_br": "6.0", "renda_fixa": "4"},
        "inflation": "4",
        "monthly_contribution": "1500",
        "withdrawal_rate": "4",
        "scenarios": {"pessimistic": {"expected_real_return": {"acoes_br": "3"}, "inflation": "6"}}
    }))
    .unwrap();
    assert_eq!(
        a.scenario_names(),
        vec!["base".to_string(), "pessimistic".to_string()]
    );
    let base = a.resolve("base").unwrap();
    assert_eq!(base.expected_real_return.get("acoes_br"), Some(&d("6.0")));
    let pessimistic = a.resolve("pessimistic").unwrap();
    assert_eq!(
        pessimistic.expected_real_return.get("acoes_br"),
        Some(&d("3"))
    );
    assert_eq!(
        pessimistic.expected_real_return.get("renda_fixa"),
        Some(&d("4")),
        "per class"
    );
    assert_eq!(pessimistic.inflation, Some(d("6")));
    assert_eq!(
        pessimistic.monthly_contribution,
        Some(d("1500")),
        "kept from base"
    );
    assert!(a.resolve("optimistic").is_none());
    assert_eq!(Assumptions::parse(&a.to_value()).unwrap(), a, "round trip");

    let call = Assumptions::parse(&json!({"inflation": "5"})).unwrap();
    let merged = a.overlay(&call);
    assert_eq!(merged.base.inflation, Some(d("5")));
    assert_eq!(merged.base.monthly_contribution, Some(d("1500")));
    assert_eq!(merged.scenarios.len(), 1);

    assert_eq!(
        Assumptions::parse(&json!({})).unwrap(),
        Assumptions::default()
    );
    let bad = [
        json!({"expected_real_return": {"acoes_br": 6}}),
        json!({"expected_real_return": {"acoes_br": "-100"}}),
        json!({"withdrawal_rate": "0"}),
        json!({"monthly_contribution": "-1"}),
        json!({"expected_volatility": {"acoes_br": "-1"}}),
        json!({"colour": "blue"}),
        json!({"scenarios": {"base": {"inflation": "3"}}}),
        json!({"scenarios": {"x": {"scenarios": {}}}}),
        json!({"scenarios": {"Bad Name": {"inflation": "3"}}}),
        json!("text"),
    ];
    for value in bad {
        assert!(
            Assumptions::parse(&value).is_err(),
            "{value} should be refused"
        );
    }
}

// ---------------------------------------------------------------------------
// 2.8 Goals
// ---------------------------------------------------------------------------

#[test]
fn financial_independence_target() {
    let fi = fi_target(&[d("5000"), d("5000"), d("6000")], Some(d("4"))).unwrap();
    assert_eq!(round_output_2(fi.amount), d("1600000.00"));
    assert_eq!(round_output_2(fi.annual_expense), d("64000.00"));
    assert_eq!(fi.months_used, 3);
    assert!(!fi.low_confidence);

    let short = fi_target(&[d("5000"), d("6000")], Some(d("4"))).unwrap();
    assert!(short.low_confidence, "fewer than three months");

    let many: Vec<Decimal> = (0..14)
        .map(|i| if i < 2 { d("100000") } else { d("5000") })
        .collect();
    let fi = fi_target(&many, Some(d("5"))).unwrap();
    assert_eq!(
        fi.months_used, 12,
        "the oldest months beyond twelve are left out"
    );
    assert_eq!(round_output_2(fi.amount), d("1200000.00"));

    assert_eq!(
        fi_target(&[], Some(d("4"))).unwrap_err(),
        FiUnavailable::NoCashflow
    );
    assert_eq!(
        fi_target(&[d("5000")], None).unwrap_err(),
        FiUnavailable::NoWithdrawalRate
    );
}

#[test]
fn goal_scope_and_basis() {
    assert_eq!(GoalScope::parse("net_worth").unwrap(), GoalScope::NetWorth);
    assert_eq!(
        GoalScope::parse("investable").unwrap(),
        GoalScope::Investable
    );
    assert_eq!(
        GoalScope::parse("class:acoes_br").unwrap(),
        GoalScope::Class("acoes_br".to_string())
    );
    assert_eq!(
        GoalScope::Class("acoes_br".to_string()).as_string(),
        "class:acoes_br"
    );
    assert!(GoalScope::parse("class:").is_err());
    assert!(GoalScope::parse("everything").is_err());

    let t = targets();
    assert_eq!(
        GoalScope::Class("acoes_br".to_string())
            .basis(&t, false)
            .unwrap(),
        ScopeBasis::ClassShare(d("0.4"))
    );
    assert!(
        GoalScope::Class("caixa".to_string())
            .basis(&t, false)
            .is_err(),
        "target zero"
    );
    assert!(
        GoalScope::NetWorth.basis(&t, false).is_err(),
        "needs include_goods"
    );
    assert_eq!(
        GoalScope::NetWorth.basis(&t, true).unwrap(),
        ScopeBasis::NetWorth
    );

    assert_eq!(months_between(date(2026, 12, 8), date(2028, 12, 8)), 24);
    assert_eq!(months_between(date(2026, 12, 8), date(2028, 12, 7)), 23);
    assert_eq!(months_between(date(2026, 12, 8), date(2026, 11, 8)), -1);

    assert!(validate_goal_target(GoalKind::Amount, Some(d("1000"))).is_ok());
    assert!(validate_goal_target(GoalKind::Amount, None).is_err());
    assert!(validate_goal_target(GoalKind::Amount, Some(d("0"))).is_err());
    assert!(validate_goal_target(GoalKind::FinancialIndependence, None).is_ok());
    assert!(validate_goal_target(GoalKind::FinancialIndependence, Some(d("1"))).is_err());
}

// ---------------------------------------------------------------------------
// 2.11 Simulation
// ---------------------------------------------------------------------------

#[test]
fn splitmix64_and_box_muller_match_the_reference() {
    let mut rng = SplitMix64::new(1);
    assert_eq!(
        [rng.next_u64(), rng.next_u64(), rng.next_u64()],
        [
            10451216379200822465,
            13757245211066428519,
            17911839290282890590
        ]
    );
    let mut zero = SplitMix64::new(0);
    assert_eq!(zero.next_u64(), 16294208416658607535);

    assert_eq!(
        unit_from_u64(10451216379200822465).round_dp(15),
        d("0.566561575172281")
    );
    assert_eq!(unit_from_u64(u64::MAX), Decimal::ONE);
    assert!(
        unit_from_u64(0) > Decimal::ZERO,
        "never zero, so the logarithm exists"
    );

    let (z0, z1) = box_muller(d("0.5"), d("0.125"));
    assert_eq!(z0.round_dp(10), d("0.8325546112"));
    assert_eq!(z1.round_dp(10), d("0.8325546112"));

    let mut normal = NormalSampler::new(1);
    assert_eq!(normal.next_standard().round_dp(10), d("-0.0282497461"));
}

#[test]
fn normal_samples_have_mean_zero_and_unit_variance() {
    let mut normal = NormalSampler::new(1);
    let xs: Vec<Decimal> = (0..2000).map(|_| normal.next_standard()).collect();
    let n = Decimal::from(xs.len());
    let mean = xs.iter().copied().sum::<Decimal>() / n;
    let var = xs
        .iter()
        .map(|x| (*x - mean) * (*x - mean))
        .sum::<Decimal>()
        / (n - Decimal::ONE);
    assert!(mean.abs() < d("0.1"), "mean {mean}");
    assert!(var > d("0.85") && var < d("1.15"), "variance {var}");
}

#[test]
fn percentiles_use_the_ceiling_rank_without_interpolation() {
    let ten: Vec<Decimal> = (1..=10).map(Decimal::from).collect();
    assert_eq!(percentile(&ten, 10), Decimal::from(1));
    assert_eq!(percentile(&ten, 50), Decimal::from(5));
    assert_eq!(percentile(&ten, 90), Decimal::from(9));
    let seven: Vec<Decimal> = (1..=7).map(Decimal::from).collect();
    assert_eq!(percentile(&seven, 10), Decimal::from(1));
    assert_eq!(percentile(&seven, 50), Decimal::from(4));
    assert_eq!(percentile(&seven, 90), Decimal::from(7));
}

fn sim_params() -> ProjectionParams {
    params(36, "0", "1000")
}

#[test]
fn zero_volatility_reproduces_the_deterministic_projection() {
    let t = targets();
    let r = returns(&[("acoes_br", "8"), ("renda_fixa", "5")]);
    let vol = returns(&[("acoes_br", "0"), ("renda_fixa", "0")]);
    let p = sim_params();
    let mut det_params = sim_params();
    det_params.annual_return_pct = portfolio_return(&t, &r).unwrap();
    let det = project(&det_params);
    let det_month = first_month_reaching(&det, d("130000"), |p| p.investable);
    assert!(det_month.is_some());
    let goals = [
        SimGoal {
            goal_id: 1,
            basis: ScopeBasis::Investable,
            target: d("130000"),
            by_month: Some(36),
        },
        SimGoal {
            goal_id: 2,
            basis: ScopeBasis::Investable,
            target: d("10000000"),
            by_month: Some(36),
        },
    ];
    let out = simulate(&SimulationInput {
        params: &p,
        targets: &t,
        returns: &r,
        volatility: &vol,
        runs: 100,
        seed: 1,
        output_months: &[0, 12, 24, 36],
        goals: &goals,
    })
    .unwrap();
    assert_eq!(out.runs, 100);
    assert_eq!(out.seed, 1);
    for band in &out.bands {
        let expected = det[band.month as usize].real;
        assert_eq!(
            (band.p10, band.p50, band.p90),
            (expected, expected, expected)
        );
    }
    assert_eq!(out.goals[0].reach_share_pct, Some(Decimal::ONE_HUNDRED));
    assert_eq!(out.goals[0].median_month, det_month);
    assert_eq!(out.goals[1].reach_share_pct, Some(Decimal::ZERO));
    assert_eq!(out.goals[1].median_month, None, "fewer than half reach it");
    assert!(
        !out.notes.is_empty(),
        "the independence between classes is stated"
    );
}

#[test]
fn same_seed_same_result_and_bands_are_ordered() {
    let t = targets();
    let r = returns(&[("acoes_br", "8"), ("renda_fixa", "5")]);
    let vol = returns(&[("acoes_br", "18"), ("renda_fixa", "3")]);
    let p = sim_params();
    let run = |seed: u64| {
        simulate(&SimulationInput {
            params: &p,
            targets: &t,
            returns: &r,
            volatility: &vol,
            runs: 200,
            seed,
            output_months: &[0, 12, 24, 36],
            goals: &[],
        })
        .unwrap()
    };
    let a = run(7);
    assert_eq!(a, run(7));
    assert_ne!(a.bands, run(8).bands);
    for band in &a.bands[1..] {
        assert!(band.p10 <= band.p50 && band.p50 <= band.p90);
        assert!(band.p10 < band.p90, "volatility spreads the outcomes");
    }

    let missing = simulate(&SimulationInput {
        params: &p,
        targets: &t,
        returns: &r,
        volatility: &returns(&[("acoes_br", "18")]),
        runs: 100,
        seed: 1,
        output_months: &[0],
        goals: &[],
    })
    .unwrap_err();
    assert_eq!(missing, vec!["renda_fixa".to_string()]);
}

#[test]
fn extreme_assumptions_saturate_instead_of_overflowing() {
    let mut p = params(1200, "1000", "1000");
    p.contribution_growth_pct = d("1000");
    p.inflation_pct = Some(d("1000"));
    let points = project(&p);
    assert_eq!(points[1200].real, Decimal::MAX);
    assert_eq!(points[1200].nominal, Some(Decimal::MAX));
    let t = targets();
    let r = returns(&[("acoes_br", "1000"), ("renda_fixa", "1000")]);
    let v = returns(&[("acoes_br", "500"), ("renda_fixa", "500")]);
    let short = params(240, "0", "1000");
    let out = simulate(&SimulationInput {
        params: &short,
        targets: &t,
        returns: &r,
        volatility: &v,
        runs: 100,
        seed: 1,
        output_months: &[0, 240],
        goals: &[],
    })
    .unwrap();
    assert_eq!(out.bands.len(), 2);
}
