//! Phase 7: dated tax rule sets (`fase-7-impostos.md`, section 2.1).

use jiff::ToSpan;
use jiff::civil::date;
use pfip_tax::{
    DarfTax, Month, first_rules_date, known_revenue_codes, tax_of_revenue_code, tax_rule_sets,
    tax_rules_for, tax_rules_for_month, tax_rules_for_year,
};
use rust_decimal::Decimal;

fn d(s: &str) -> Decimal {
    Decimal::from_str_exact(s).unwrap()
}

fn month(text: &str) -> Month {
    Month::parse(text).unwrap()
}

#[test]
fn four_rule_sets_cover_every_day_since_2024_without_gaps() {
    let sets = tax_rule_sets();
    let ids: Vec<&str> = sets.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(
        ids,
        ["br-2024-01", "br-2026-01", "br-2026-03", "br-2026-07"]
    );
    assert_eq!(first_rules_date(), date(2024, 1, 1));
    for pair in sets.windows(2) {
        let end = pair[0].valid_to.expect("only the last set is open");
        assert_eq!(end.checked_add(1.day()).unwrap(), pair[1].valid_from);
    }
    assert!(sets.last().unwrap().valid_to.is_none());
    for set in sets {
        assert_eq!(set.verified_on, date(2026, 12, 9));
        assert_eq!(set.verified_through, 2026);
        assert!(!set.sources.is_empty());
    }
}

#[test]
fn a_month_uses_the_set_in_force_on_its_last_day() {
    let id = |text: &str| tax_rules_for_month(month(text)).map(|s| s.id.as_str());
    assert_eq!(id("2023-12"), None);
    assert_eq!(id("2024-01"), Some("br-2024-01"));
    assert_eq!(id("2025-12"), Some("br-2024-01"));
    assert_eq!(id("2026-01"), Some("br-2026-01"));
    assert_eq!(id("2026-02"), Some("br-2026-01"));
    assert_eq!(id("2026-03"), Some("br-2026-03"));
    assert_eq!(id("2026-06"), Some("br-2026-03"));
    assert_eq!(id("2026-07"), Some("br-2026-07"));
    assert_eq!(id("2027-05"), Some("br-2026-07"));

    assert!(tax_rules_for(date(2023, 12, 31)).is_none());
    assert_eq!(tax_rules_for_year(2025).unwrap().id, "br-2024-01");
    assert_eq!(tax_rules_for_year(2026).unwrap().id, "br-2026-07");
}

#[test]
fn values_that_change_between_sets() {
    let set = |text: &str| tax_rules_for_month(month(text)).unwrap();

    // JCP: 15% until 2025, 17.5% from 2026.
    assert_eq!(set("2025-12").income.jcp_rate_pct, d("15"));
    assert_eq!(set("2026-01").income.jcp_rate_pct, d("17.5"));

    // Dividends: no withholding until 2025; 10% above R$ 50,000.00 a month from 2026.
    assert!(set("2025-12").income.dividend_withholding.is_none());
    let withholding = set("2026-01").income.dividend_withholding.clone().unwrap();
    assert_eq!(withholding.monthly_threshold, d("50000"));
    assert_eq!(withholding.rate_pct, d("10"));

    // Crypto DARF: 4600 until the February 2026 period, 1897 from March 2026.
    assert_eq!(set("2026-02").crypto.darf_code, "4600");
    assert_eq!(set("2026-03").crypto.darf_code, "1897");

    // Monthly crypto reporting: R$ 30,000.00 until June 2026, R$ 35,000.00 from July.
    assert_eq!(set("2026-06").crypto.reporting_limit, d("30000"));
    assert_eq!(set("2026-07").crypto.reporting_limit, d("35000"));
}

#[test]
fn values_common_to_every_set() {
    for set in tax_rule_sets() {
        assert_eq!(set.exchange.common_rate_pct, d("15"));
        assert_eq!(set.exchange.day_trade_rate_pct, d("20"));
        assert_eq!(set.exchange.fii_rate_pct, d("20"));
        assert_eq!(set.exchange.stock_exemption_limit, d("20000"));
        assert_eq!(set.exchange.irrf_common_rate_pct, d("0.005"));
        assert_eq!(set.exchange.irrf_common_waiver, d("1.00"));
        assert_eq!(set.exchange.irrf_day_trade_rate_pct, d("1"));
        assert_eq!(set.exchange.darf_code, "6015");
        assert_eq!(set.darf.minimum, d("10.00"));
        assert!(set.darf.skip_last_business_day_of_year);
        assert_eq!(set.crypto.exemption_limit, d("35000"));
        assert_eq!(set.crypto.brackets.len(), 4);
        assert_eq!(set.crypto_first_bracket().unwrap().rate_pct, d("15"));
        assert_eq!(
            set.crypto_first_bracket().unwrap().up_to,
            Some(d("5000000"))
        );
        assert_eq!(set.foreign.rate_pct, d("15"));
        assert_eq!(set.income.etf_distribution_rate_pct, d("15"));
        assert_eq!(set.fixed_income_iof_days, 30);
    }
}

#[test]
fn regressive_fixed_income_table() {
    let set = tax_rules_for(date(2026, 12, 9)).unwrap();
    assert_eq!(set.fixed_income_rate_pct(1), d("22.5"));
    assert_eq!(set.fixed_income_rate_pct(180), d("22.5"));
    assert_eq!(set.fixed_income_rate_pct(181), d("20"));
    assert_eq!(set.fixed_income_rate_pct(360), d("20"));
    assert_eq!(set.fixed_income_rate_pct(361), d("17.5"));
    assert_eq!(set.fixed_income_rate_pct(720), d("17.5"));
    assert_eq!(set.fixed_income_rate_pct(721), d("15"));
    assert_eq!(set.fixed_income_rate_pct(5000), d("15"));
}

#[test]
fn revenue_codes_map_to_their_tax() {
    assert_eq!(tax_of_revenue_code("6015"), Some(DarfTax::Exchange));
    assert_eq!(tax_of_revenue_code("4600"), Some(DarfTax::Crypto));
    assert_eq!(tax_of_revenue_code("1897"), Some(DarfTax::Crypto));
    assert_eq!(tax_of_revenue_code("0000"), None);
    assert_eq!(known_revenue_codes(), ["6015", "4600", "1897"]);
}

#[test]
fn unverified_items_point_to_the_open_questions() {
    let set = tax_rules_for(date(2026, 12, 9)).unwrap();
    let questions: Vec<&str> = set.unverified.iter().map(|i| i.question.as_str()).collect();
    assert_eq!(questions, ["Q-70", "Q-71", "Q-76", "Q-81"]);
    assert_eq!(
        set.unverified_item(pfip_tax::rules::UNVERIFIED_FII_FIAGRO_LOSS)
            .unwrap()
            .question,
        "Q-71"
    );
}
