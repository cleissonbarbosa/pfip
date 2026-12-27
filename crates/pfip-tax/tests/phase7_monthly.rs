//! Phase 7 hand-checked cases of the monthly assessment: Brazilian exchange, crypto assets
//! under Brazilian custody, loss balances, IRRF and DARFs
//! (`docs/roadmap/especificacoes/fase-7-impostos.md`, sections 2.4 to 2.7 and 2.10).
//!
//! Every expected number was worked out by hand, in the comment of each case, before the
//! implementation. Values are fictitious.

mod common;

use common::*;
use jiff::civil::date;
use pfip_domain::{AccountKind, EntryType};
use pfip_tax::review;
use pfip_tax::{
    CategoryAssessment, Darf, DarfStatus, DarfTax, ExchangeLine, LossCarryforward, Month,
    MonthAssessment, Period, TaxCategory, TaxError, TaxPayment, assess_months, darf_due_date,
    derive_darfs, tax_rules_for_month,
};

fn m(text: &str) -> Month {
    Month::parse(text).unwrap()
}

fn assess(case: &Case, through: &str) -> Vec<MonthAssessment> {
    assess_months(&case.ctx(), m(through)).unwrap()
}

fn month_of<'a>(months: &'a [MonthAssessment], text: &str) -> &'a MonthAssessment {
    months
        .iter()
        .find(|a| a.month == m(text))
        .expect("month was assessed")
}

fn cat(month: &MonthAssessment, category: TaxCategory) -> &CategoryAssessment {
    month.category(category)
}

fn has_reason(category: &CategoryAssessment, code: &str) -> bool {
    category.review_reasons.iter().any(|r| r.code == code)
}

fn darfs(case: &Case, through: &str, today: jiff::civil::Date) -> Vec<Darf> {
    let months = assess(case, through);
    derive_darfs(&case.ctx(), &months, &case.calendar, today)
}

// ---------------------------------------------------------------------------------------
// Shares: the R$ 20,000.00 exemption
// ---------------------------------------------------------------------------------------

/// Sales of 15,000.00 in the month, gain of 5,000.00: exempt, no tax.
#[test]
fn stock_sales_within_the_limit_are_exempt() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2025, 2, 10), STOCK_A, "1000", "10.00");
    l.sell(BROKER, date(2025, 3, 12), STOCK_A, "1000", "15.00");
    let case = Case::new(l);
    let months = assess(&case, "2025-03");
    let march = month_of(&months, "2025-03");
    let common = cat(march, TaxCategory::ExchangeCommon);

    assert_eq!(common.sales_total_brl, d("15000.00"));
    assert_eq!(common.result_brl, d("5000.00"));
    assert_eq!(common.exempt_gain_brl, d("5000.00"));
    assert_eq!(common.tax_base_brl, d("0"));
    assert_eq!(common.tax_brl, d("0"));
    assert_eq!(common.loss_after_brl, d("0"));
    let exemption = common.exemption.as_ref().unwrap();
    assert_eq!(exemption.limit_brl, d("20000"));
    assert_eq!(exemption.sales_total_brl, d("15000.00"));
    assert!(exemption.applied);
    let stocks = &common.lines[0];
    assert_eq!(stocks.line, ExchangeLine::Stocks);
    assert_eq!(stocks.result_brl, d("5000.00"));
    assert!(stocks.exempt);
    assert_eq!(march.exchange_tax_due_brl, d("0"));
    assert_eq!(march.rule_set_id, "br-2024-01");
}

/// Sales of exactly 20,000.00: still exempt.
#[test]
fn stock_sales_equal_to_the_limit_are_exempt() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2025, 2, 10), STOCK_A, "1000", "10.00");
    l.sell(BROKER, date(2025, 3, 12), STOCK_A, "1000", "20.00");
    let case = Case::new(l);
    let months = assess(&case, "2025-03");
    let common = cat(month_of(&months, "2025-03"), TaxCategory::ExchangeCommon);
    assert!(common.exemption.as_ref().unwrap().applied);
    assert_eq!(common.exempt_gain_brl, d("10000.00"));
    assert_eq!(common.tax_brl, d("0"));
}

/// Sales of 20,010.00: one cent a share above the limit. Gain 10,010.00 × 15% = 1,501.50.
#[test]
fn stock_sales_above_the_limit_are_taxed() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2025, 2, 10), STOCK_A, "1000", "10.00");
    l.sell(BROKER, date(2025, 3, 12), STOCK_A, "1000", "20.01");
    let case = Case::new(l);
    let months = assess(&case, "2025-03");
    let march = month_of(&months, "2025-03");
    let common = cat(march, TaxCategory::ExchangeCommon);
    assert!(!common.exemption.as_ref().unwrap().applied);
    assert_eq!(common.exempt_gain_brl, d("0"));
    assert_eq!(common.tax_base_brl, d("10010.00"));
    assert_eq!(common.rate_pct, d("15"));
    assert_eq!(common.tax_brl, d("1501.50"));
    assert_eq!(march.exchange_tax_due_brl, d("1501.50"));
}

/// The limit sums the sales of every institution: 10,500.00 at each of two brokers is
/// 21,000.00, above the limit. Average price 10.00; gain 5,500.00 at each; 11,000.00 × 15%
/// = 1,650.00.
#[test]
fn the_limit_sums_every_institution() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2025, 2, 10), STOCK_A, "500", "10.00");
    l.buy(BROKER_2, date(2025, 2, 10), STOCK_A, "500", "10.00");
    l.sell(BROKER, date(2025, 3, 12), STOCK_A, "500", "21.00");
    l.sell(BROKER_2, date(2025, 3, 13), STOCK_A, "500", "21.00");
    let case = Case::new(l);
    let months = assess(&case, "2025-03");
    let common = cat(month_of(&months, "2025-03"), TaxCategory::ExchangeCommon);
    assert_eq!(
        common.exemption.as_ref().unwrap().sales_total_brl,
        d("21000.00")
    );
    assert_eq!(common.tax_brl, d("1650.00"));
}

/// An exempt gain does not consume the loss balance, and a loss in a month within the
/// limit adds to it.
///
/// - January: loss of 1,000.00 on sales of 4,000.00. Balance 1,000.00.
/// - February: gain of 2,000.00 on sales of 3,000.00, exempt. Balance stays 1,000.00.
/// - March: gain of 15,000.00 on sales of 25,000.00. Uses 1,000.00; base 14,000.00;
///   tax 2,100.00. Balance 0.
#[test]
fn exempt_gain_keeps_the_loss_balance_and_exempt_month_loss_adds_to_it() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2025, 1, 5), STOCK_B, "100", "50.00");
    l.sell(BROKER, date(2025, 1, 20), STOCK_B, "100", "40.00");
    l.buy(BROKER, date(2025, 2, 3), STOCK_A, "100", "10.00");
    l.sell(BROKER, date(2025, 2, 15), STOCK_A, "100", "30.00");
    l.buy(BROKER, date(2025, 3, 3), STOCK_A, "1000", "10.00");
    l.sell(BROKER, date(2025, 3, 20), STOCK_A, "1000", "25.00");
    let case = Case::new(l);
    let months = assess(&case, "2025-03");

    let january = cat(month_of(&months, "2025-01"), TaxCategory::ExchangeCommon);
    assert_eq!(january.result_brl, d("-1000.00"));
    assert_eq!(january.exempt_gain_brl, d("0"));
    assert!(!january.exemption.as_ref().unwrap().applied);
    assert_eq!(january.loss_before_brl, d("0"));
    assert_eq!(january.loss_after_brl, d("1000.00"));
    assert_eq!(january.tax_brl, d("0"));

    let february = cat(month_of(&months, "2025-02"), TaxCategory::ExchangeCommon);
    assert_eq!(february.exempt_gain_brl, d("2000.00"));
    assert_eq!(february.loss_before_brl, d("1000.00"));
    assert_eq!(february.loss_used_brl, d("0"));
    assert_eq!(february.loss_after_brl, d("1000.00"));
    assert_eq!(february.tax_brl, d("0"));

    let march = cat(month_of(&months, "2025-03"), TaxCategory::ExchangeCommon);
    assert_eq!(march.loss_used_brl, d("1000.00"));
    assert_eq!(march.tax_base_brl, d("14000.00"));
    assert_eq!(march.tax_brl, d("2100.00"));
    assert_eq!(march.loss_after_brl, d("0"));
}

// ---------------------------------------------------------------------------------------
// ETFs and BDRs
// ---------------------------------------------------------------------------------------

/// ETFs have no exemption and share the category with shares.
///
/// ETF: gain of 500.00 on sales of 1,500.00. Shares: loss of 200.00 on sales of 800.00.
/// Category result: 300.00 × 15% = 45.00.
#[test]
fn etf_has_no_exemption_and_adds_to_shares() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2025, 4, 1), ETF, "10", "100.00");
    l.buy(BROKER, date(2025, 4, 2), STOCK_A, "100", "10.00");
    l.sell(BROKER, date(2025, 4, 10), ETF, "10", "150.00");
    l.sell(BROKER, date(2025, 4, 11), STOCK_A, "100", "8.00");
    let case = Case::new(l);
    let months = assess(&case, "2025-04");
    let april = month_of(&months, "2025-04");
    let common = cat(april, TaxCategory::ExchangeCommon);

    assert_eq!(common.sales_total_brl, d("2300.00"));
    assert_eq!(common.result_brl, d("300.00"));
    assert_eq!(common.exempt_gain_brl, d("0"));
    assert_eq!(common.tax_base_brl, d("300.00"));
    assert_eq!(common.tax_brl, d("45.00"));
    let stocks = common
        .lines
        .iter()
        .find(|l| l.line == ExchangeLine::Stocks)
        .unwrap();
    let etf = common
        .lines
        .iter()
        .find(|l| l.line == ExchangeLine::EtfBdr)
        .unwrap();
    assert_eq!(stocks.sales_total_brl, d("800.00"));
    assert_eq!(stocks.result_brl, d("-200.00"));
    assert!(!stocks.exempt);
    assert_eq!(etf.sales_total_brl, d("1500.00"));
    assert_eq!(etf.result_brl, d("500.00"));
    // 0.005% of 2,300.00 is 0.115, below the R$ 1.00 waiver: no IRRF is expected.
    assert_eq!(april.irrf.expected_brl, d("0"));
    assert!(!has_reason(common, review::IRRF_NOT_RECORDED));
    assert_eq!(april.operations.len(), 2);
}

/// A BDR gain is taxed even when the share gain of the month is exempt.
///
/// Shares: gain of 200.00 on sales of 1,200.00, exempt. BDR: gain of 500.00 × 15% = 75.00.
#[test]
fn bdr_is_taxed_while_the_share_gain_is_exempt() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2025, 4, 1), BDR, "10", "100.00");
    l.buy(BROKER, date(2025, 4, 2), STOCK_A, "100", "10.00");
    l.sell(BROKER, date(2025, 4, 10), BDR, "10", "150.00");
    l.sell(BROKER, date(2025, 4, 11), STOCK_A, "100", "12.00");
    let case = Case::new(l);
    let months = assess(&case, "2025-04");
    let common = cat(month_of(&months, "2025-04"), TaxCategory::ExchangeCommon);
    assert_eq!(common.result_brl, d("700.00"));
    assert_eq!(common.exempt_gain_brl, d("200.00"));
    assert_eq!(common.tax_base_brl, d("500.00"));
    assert_eq!(common.tax_brl, d("75.00"));
}

// ---------------------------------------------------------------------------------------
// Loss balances
// ---------------------------------------------------------------------------------------

/// A loss is used in part, then in full, and one category does not offset another.
///
/// - May: ETF loss of 1,000.00. Balance 1,000.00.
/// - June: ETF gain of 400.00, all offset; balance 600.00. FII gain of 500.00 × 20% =
///   100.00, not offset by the ETF loss.
/// - July: ETF gain of 900.00. Uses 600.00; base 300.00; tax 45.00. Balance 0.
#[test]
fn loss_is_used_over_the_months_and_categories_do_not_mix() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2025, 5, 2), ETF, "10", "300.00");
    l.sell(BROKER, date(2025, 5, 20), ETF, "10", "200.00");
    l.buy(BROKER, date(2025, 6, 2), ETF, "10", "100.00");
    l.buy(BROKER, date(2025, 6, 3), FII, "10", "100.00");
    l.sell(BROKER, date(2025, 6, 20), ETF, "10", "140.00");
    l.sell(BROKER, date(2025, 6, 21), FII, "10", "150.00");
    l.buy(BROKER, date(2025, 7, 1), ETF, "10", "100.00");
    l.sell(BROKER, date(2025, 7, 15), ETF, "10", "190.00");
    let case = Case::new(l);
    let months = assess(&case, "2025-07");

    let may = cat(month_of(&months, "2025-05"), TaxCategory::ExchangeCommon);
    assert_eq!(may.result_brl, d("-1000.00"));
    assert_eq!(may.loss_after_brl, d("1000.00"));

    let june = month_of(&months, "2025-06");
    let june_common = cat(june, TaxCategory::ExchangeCommon);
    assert_eq!(june_common.loss_before_brl, d("1000.00"));
    assert_eq!(june_common.loss_used_brl, d("400.00"));
    assert_eq!(june_common.tax_base_brl, d("0"));
    assert_eq!(june_common.tax_brl, d("0"));
    assert_eq!(june_common.loss_after_brl, d("600.00"));
    let june_fii = cat(june, TaxCategory::FiiFiagro);
    assert_eq!(june_fii.loss_before_brl, d("0"));
    assert_eq!(june_fii.result_brl, d("500.00"));
    assert_eq!(june_fii.rate_pct, d("20"));
    assert_eq!(june_fii.tax_brl, d("100.00"));
    assert!(!has_reason(june_fii, review::RULE_UNVERIFIED));
    assert_eq!(june.exchange_tax_due_brl, d("100.00"));

    let july = cat(month_of(&months, "2025-07"), TaxCategory::ExchangeCommon);
    assert_eq!(july.loss_used_brl, d("600.00"));
    assert_eq!(july.tax_base_brl, d("300.00"));
    assert_eq!(july.tax_brl, d("45.00"));
    assert_eq!(july.loss_after_brl, d("0"));
}

/// An opening loss balance replaces what came before its period.
///
/// Balance of 5,000.00 at the start of January; ETF gain of 2,000.00 in January: all
/// offset, balance 3,000.00. With a balance of 500.00 instead: base 1,500.00, tax 225.00.
#[test]
fn opening_loss_balance_is_the_starting_point() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2025, 1, 2), ETF, "10", "100.00");
    l.sell(BROKER, date(2025, 1, 20), ETF, "10", "300.00");
    let mut case = Case::new(l);
    case.carryforwards = vec![LossCarryforward {
        category: TaxCategory::ExchangeCommon,
        period: Period::Month(m("2025-01")),
        loss: d("5000.00"),
    }];
    let months = assess(&case, "2025-01");
    let january = cat(month_of(&months, "2025-01"), TaxCategory::ExchangeCommon);
    assert_eq!(january.loss_before_brl, d("5000.00"));
    assert_eq!(january.loss_used_brl, d("2000.00"));
    assert_eq!(january.tax_base_brl, d("0"));
    assert_eq!(january.loss_after_brl, d("3000.00"));

    case.carryforwards[0].loss = d("500.00");
    let months = assess(&case, "2025-01");
    let january = cat(month_of(&months, "2025-01"), TaxCategory::ExchangeCommon);
    assert_eq!(january.loss_used_brl, d("500.00"));
    assert_eq!(january.tax_base_brl, d("1500.00"));
    assert_eq!(january.tax_brl, d("225.00"));
    assert_eq!(january.loss_after_brl, d("0"));
}

/// Results before the period of an opening balance are already inside it.
///
/// January: ETF loss of 1,000.00. Opening balance of 200.00 at the start of March.
/// March: ETF gain of 900.00. Uses 200.00 (not 1,000.00); base 700.00; tax 105.00.
#[test]
fn opening_loss_balance_ignores_earlier_results() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2025, 1, 2), ETF, "10", "300.00");
    l.sell(BROKER, date(2025, 1, 20), ETF, "10", "200.00");
    l.buy(BROKER, date(2025, 3, 3), ETF, "10", "100.00");
    l.sell(BROKER, date(2025, 3, 20), ETF, "10", "190.00");
    let mut case = Case::new(l);
    case.carryforwards = vec![LossCarryforward {
        category: TaxCategory::ExchangeCommon,
        period: Period::Month(m("2025-03")),
        loss: d("200.00"),
    }];
    let months = assess(&case, "2025-03");
    assert_eq!(
        cat(month_of(&months, "2025-02"), TaxCategory::ExchangeCommon).loss_before_brl,
        d("1000.00")
    );
    let march = cat(month_of(&months, "2025-03"), TaxCategory::ExchangeCommon);
    assert_eq!(march.loss_before_brl, d("200.00"));
    assert_eq!(march.loss_used_brl, d("200.00"));
    assert_eq!(march.tax_base_brl, d("700.00"));
    assert_eq!(march.tax_brl, d("105.00"));
}

/// A sale of the category before the first rule set, with no opening balance, marks the
/// category: the loss carried from that time is unknown.
#[test]
fn sales_before_the_rules_without_opening_balance_are_flagged() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2023, 5, 2), ETF, "10", "100.00");
    l.sell(BROKER, date(2023, 6, 2), ETF, "10", "90.00");
    l.buy(BROKER, date(2025, 1, 2), ETF, "10", "100.00");
    l.sell(BROKER, date(2025, 1, 20), ETF, "10", "150.00");
    let mut case = Case::new(l);
    let months = assess(&case, "2025-01");
    let january = month_of(&months, "2025-01");
    assert!(has_reason(
        cat(january, TaxCategory::ExchangeCommon),
        review::LOSS_BEFORE_RULES_UNKNOWN
    ));
    assert!(!has_reason(
        cat(january, TaxCategory::DayTrade),
        review::LOSS_BEFORE_RULES_UNKNOWN
    ));
    assert!(january.needs_review);
    // The loss of 2023 is not carried: the category starts from zero.
    assert_eq!(
        cat(january, TaxCategory::ExchangeCommon).loss_before_brl,
        d("0")
    );

    case.carryforwards = vec![LossCarryforward {
        category: TaxCategory::ExchangeCommon,
        period: Period::Month(m("2024-01")),
        loss: d("100.00"),
    }];
    let months = assess(&case, "2025-01");
    let january = cat(month_of(&months, "2025-01"), TaxCategory::ExchangeCommon);
    assert!(!has_reason(january, review::LOSS_BEFORE_RULES_UNKNOWN));
    assert_eq!(january.loss_before_brl, d("100.00"));
}

// ---------------------------------------------------------------------------------------
// Day trade
// ---------------------------------------------------------------------------------------

/// Pure day trade: result 98.00 × 20% = 19.60. Expected IRRF: 1% of 98.00 = 0.98.
#[test]
fn day_trade_is_taxed_at_twenty_percent() {
    let mut l = Ledger::default();
    l.buy_with_fees(BROKER, date(2025, 8, 5), STOCK_A, "100", "20.00", "1.00");
    l.sell_with_fees(BROKER, date(2025, 8, 5), STOCK_A, "100", "21.00", "1.00");
    let case = Case::new(l);
    let months = assess(&case, "2025-08");
    let august = month_of(&months, "2025-08");
    let day_trade = cat(august, TaxCategory::DayTrade);
    assert_eq!(day_trade.sales_total_brl, d("2100.00"));
    assert_eq!(day_trade.result_brl, d("98.00"));
    assert_eq!(day_trade.rate_pct, d("20"));
    assert_eq!(day_trade.tax_brl, d("19.60"));
    let common = cat(august, TaxCategory::ExchangeCommon);
    assert_eq!(common.sales_total_brl, d("0"));
    assert_eq!(common.exempt_gain_brl, d("0"));
    assert_eq!(august.irrf.expected_brl, d("0.98"));
    assert_eq!(august.exchange_tax_due_brl, d("19.60"));
    assert_eq!(august.operations.len(), 1);
    assert!(august.operations[0].day_trade);
    assert_eq!(august.operations[0].category, TaxCategory::DayTrade);
}

/// The example of the specification. Position of 100 at 8.00; on the day, buy 50 at 10.00
/// and sell 80 at 11.00.
///
/// - Day trade: 50.00 × 20% = 10.00.
/// - Common: 90.00 on sales of 330.00. Share sales of the month: 880.00, within the limit:
///   exempt.
#[test]
fn day_trade_with_previous_position() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2025, 8, 1), STOCK_A, "100", "8.00");
    l.buy(BROKER, date(2025, 9, 10), STOCK_A, "50", "10.00");
    l.sell(BROKER, date(2025, 9, 10), STOCK_A, "80", "11.00");
    let case = Case::new(l);
    let months = assess(&case, "2025-09");
    let september = month_of(&months, "2025-09");
    let day_trade = cat(september, TaxCategory::DayTrade);
    assert_eq!(day_trade.result_brl, d("50.00"));
    assert_eq!(day_trade.tax_brl, d("10.00"));
    let common = cat(september, TaxCategory::ExchangeCommon);
    assert_eq!(common.sales_total_brl, d("330.00"));
    assert_eq!(common.exempt_gain_brl, d("90.00"));
    assert_eq!(
        common.exemption.as_ref().unwrap().sales_total_brl,
        d("880.00")
    );
    assert_eq!(common.tax_brl, d("0"));
    assert_eq!(september.exchange_tax_due_brl, d("10.00"));
    assert_eq!(september.operations.len(), 2);
}

/// Day-trade sales count for the R$ 20,000.00 limit, and the case is flagged when that
/// changes the result.
///
/// Common share sales: 15,000.00 (gain 3,000.00). Day-trade share sales: 6,000.00 (result
/// 100.00). Total 21,000.00, above the limit: 3,000.00 × 15% = 450.00, plus 100.00 × 20% =
/// 20.00.
#[test]
fn day_trade_sales_count_for_the_share_limit() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2025, 8, 11), STOCK_A, "1000", "12.00");
    l.sell(BROKER, date(2025, 9, 10), STOCK_A, "1000", "15.00");
    l.buy(BROKER, date(2025, 9, 15), STOCK_B, "100", "59.00");
    l.sell(BROKER, date(2025, 9, 15), STOCK_B, "100", "60.00");
    let case = Case::new(l);
    let months = assess(&case, "2025-09");
    let september = month_of(&months, "2025-09");
    let common = cat(september, TaxCategory::ExchangeCommon);
    assert_eq!(
        common.exemption.as_ref().unwrap().sales_total_brl,
        d("21000.00")
    );
    assert!(!common.exemption.as_ref().unwrap().applied);
    assert_eq!(common.tax_brl, d("450.00"));
    assert!(has_reason(common, review::STOCK_LIMIT_DAY_TRADE));
    assert_eq!(cat(september, TaxCategory::DayTrade).tax_brl, d("20.00"));
    assert_eq!(september.exchange_tax_due_brl, d("470.00"));
}

// ---------------------------------------------------------------------------------------
// FIIs and Fiagros
// ---------------------------------------------------------------------------------------

/// FIIs and Fiagros pay 20%, and their day trade stays in the same category.
///
/// FII: common gain of 300.00 on sales of 1,300.00. Fiagro: day trade of 50.00 on sales of
/// 550.00. Category: 350.00 × 20% = 70.00. One kind offsetting the other is not confirmed
/// (Q-71): the month is flagged.
#[test]
fn fii_and_fiagro_share_one_category_at_twenty_percent() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2025, 9, 1), FII, "10", "100.00");
    l.sell(BROKER, date(2025, 10, 10), FII, "10", "130.00");
    l.buy(BROKER, date(2025, 10, 15), FIAGRO, "10", "50.00");
    l.sell(BROKER, date(2025, 10, 15), FIAGRO, "10", "55.00");
    let case = Case::new(l);
    let months = assess(&case, "2025-10");
    let october = month_of(&months, "2025-10");
    let fii = cat(october, TaxCategory::FiiFiagro);
    assert_eq!(fii.sales_total_brl, d("1850.00"));
    assert_eq!(fii.result_brl, d("350.00"));
    assert_eq!(fii.tax_brl, d("70.00"));
    assert_eq!(cat(october, TaxCategory::DayTrade).sales_total_brl, d("0"));
    let unverified = fii
        .review_reasons
        .iter()
        .find(|r| r.code == review::RULE_UNVERIFIED)
        .expect("FII and Fiagro in one balance is flagged");
    assert_eq!(unverified.refers_to, ["Q-71"]);
}

/// The redemption of a FII is taxed at source and is not assessed: the month is flagged.
#[test]
fn redemption_of_an_exchange_asset_is_not_assessed() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2025, 1, 10), FII, "10", "100.00");
    l.redeem(BROKER, date(2025, 2, 10), FII, "10", "120.00");
    let case = Case::new(l);
    let months = assess(&case, "2025-02");
    let february = month_of(&months, "2025-02");
    let fii = cat(february, TaxCategory::FiiFiagro);
    assert_eq!(fii.sales_total_brl, d("0"));
    assert_eq!(fii.tax_brl, d("0"));
    assert!(has_reason(fii, review::REDEMPTION_NOT_ASSESSED));
    assert!(february.operations.is_empty());
}

// ---------------------------------------------------------------------------------------
// Cents
// ---------------------------------------------------------------------------------------

/// Fractions of a cent are dropped, not rounded.
///
/// - 15,837.37 × 15% = 2,375.6055 -> 2,375.60.
/// - 33.39 × 15% = 5.0085 -> 5.00 (rounding would give 5.01).
#[test]
fn fractions_of_a_cent_are_dropped() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2025, 11, 3), ETF, "1", "100.00");
    l.sell(BROKER, date(2025, 11, 20), ETF, "1", "15937.37");
    l.buy(BROKER, date(2025, 12, 1), ETF, "1", "100.00");
    l.sell(BROKER, date(2025, 12, 10), ETF, "1", "133.39");
    let case = Case::new(l);
    let months = assess(&case, "2025-12");
    assert_eq!(
        cat(month_of(&months, "2025-11"), TaxCategory::ExchangeCommon).tax_brl,
        d("2375.60")
    );
    assert_eq!(
        cat(month_of(&months, "2025-12"), TaxCategory::ExchangeCommon).tax_brl,
        d("5.00")
    );
}

// ---------------------------------------------------------------------------------------
// IRRF
// ---------------------------------------------------------------------------------------

/// Recorded IRRF offsets the tax, and what is left passes to the next month.
///
/// - November: gain 1,000.00, tax 150.00. IRRF recorded 160.00: uses 150.00, leaves 10.00.
///   Nothing to pay.
/// - December: gain 100.00, tax 15.00. Uses the 10.00 left. To pay: 5.00.
#[test]
fn recorded_irrf_offsets_the_tax_and_the_rest_passes_on() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2025, 10, 1), ETF, "100", "100.00");
    l.sell_with_irrf(BROKER, date(2025, 11, 10), ETF, "50", "120.00", "160.00");
    l.sell(BROKER, date(2025, 12, 10), ETF, "50", "102.00");
    let case = Case::new(l);
    let months = assess(&case, "2025-12");

    let november = month_of(&months, "2025-11");
    assert_eq!(
        cat(november, TaxCategory::ExchangeCommon).tax_brl,
        d("150.00")
    );
    assert_eq!(november.irrf.recorded_brl, d("160.00"));
    assert_eq!(november.irrf.balance_before_brl, d("0"));
    assert_eq!(november.irrf.used_brl, d("150.00"));
    assert_eq!(november.irrf.balance_after_brl, d("10.00"));
    assert_eq!(november.exchange_tax_due_brl, d("0"));

    let december = month_of(&months, "2025-12");
    assert_eq!(
        cat(december, TaxCategory::ExchangeCommon).tax_brl,
        d("15.00")
    );
    assert_eq!(december.irrf.recorded_brl, d("0"));
    assert_eq!(december.irrf.balance_before_brl, d("10.00"));
    assert_eq!(december.irrf.used_brl, d("10.00"));
    assert_eq!(december.irrf.balance_after_brl, d("0"));
    assert_eq!(december.exchange_tax_due_brl, d("5.00"));
}

/// The IRRF left in December does not pass to January.
///
/// December: tax 15.00, IRRF 20.00: leaves 5.00. January: tax 75.00, nothing to offset.
#[test]
fn irrf_left_in_december_stops_there() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2025, 11, 3), ETF, "100", "100.00");
    l.sell_with_irrf(BROKER, date(2025, 12, 10), ETF, "50", "102.00", "20.00");
    l.sell(BROKER, date(2026, 1, 15), ETF, "50", "110.00");
    let case = Case::new(l);
    let months = assess(&case, "2026-01");
    let december = month_of(&months, "2025-12");
    assert_eq!(december.irrf.used_brl, d("15.00"));
    assert_eq!(december.irrf.balance_after_brl, d("5.00"));
    let january = month_of(&months, "2026-01");
    assert_eq!(january.irrf.balance_before_brl, d("0"));
    assert_eq!(january.irrf.used_brl, d("0"));
    assert_eq!(january.exchange_tax_due_brl, d("75.00"));
}

/// Expected IRRF of common operations: 0.005% of the sales, waived up to R$ 1.00.
///
/// Sales of 30,000.00: 1.50, above the waiver. Nothing recorded: the month is flagged.
#[test]
fn expected_irrf_without_a_recorded_one_is_flagged() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2025, 1, 10), ETF, "100", "200.00");
    l.sell(BROKER, date(2025, 2, 10), ETF, "100", "300.00");
    let case = Case::new(l);
    let months = assess(&case, "2025-02");
    let february = month_of(&months, "2025-02");
    assert_eq!(february.irrf.expected_brl, d("1.50"));
    assert_eq!(february.irrf.recorded_brl, d("0"));
    assert!(
        february
            .review_reasons
            .iter()
            .any(|r| r.code == review::IRRF_NOT_RECORDED)
    );
    assert!(february.needs_review);
}

// ---------------------------------------------------------------------------------------
// DARFs
// ---------------------------------------------------------------------------------------

/// A DARF below R$ 10.00 is waived and adds to the next one of the same tax.
///
/// - February: gain 40.00, tax 6.00: waived.
/// - April: gain 30.00, tax 4.50. With the 6.00 carried: 10.50, to pay by 2025-05-30.
/// - A payment of 5.00 leaves 5.50; another of 5.50 settles it.
#[test]
fn darf_below_the_minimum_accumulates() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2025, 1, 2), ETF, "100", "100.00");
    l.sell(BROKER, date(2025, 2, 10), ETF, "1", "140.00");
    l.sell(BROKER, date(2025, 4, 10), ETF, "1", "130.00");
    let mut case = Case::new(l);

    let list = darfs(&case, "2025-04", date(2025, 4, 20));
    assert_eq!(list.len(), 2);
    let february = &list[0];
    assert_eq!(february.period, m("2025-02"));
    assert_eq!(february.tax, DarfTax::Exchange);
    assert_eq!(february.revenue_code, "6015");
    assert_eq!(february.amount_brl, d("6.00"));
    assert_eq!(february.carried_in_brl, d("0"));
    assert_eq!(february.total_brl, d("6.00"));
    assert_eq!(february.status, DarfStatus::Waived);
    assert_eq!(february.balance_brl, d("0"));
    assert_eq!(february.due_date, date(2025, 3, 31));
    assert!(!february.overdue);

    let april = &list[1];
    assert_eq!(april.amount_brl, d("4.50"));
    assert_eq!(april.carried_in_brl, d("6.00"));
    assert_eq!(april.total_brl, d("10.50"));
    assert_eq!(april.paid_brl, d("0"));
    assert_eq!(april.balance_brl, d("10.50"));
    assert_eq!(april.status, DarfStatus::Due);
    assert_eq!(april.due_date, date(2025, 5, 30));
    assert!(!april.overdue);

    // After the due date, with a balance: overdue.
    let list = darfs(&case, "2025-04", date(2025, 6, 2));
    assert!(list[1].overdue);
    assert!(!list[0].overdue);

    case.payments.push(TaxPayment {
        id: 1,
        period: m("2025-04"),
        tax: DarfTax::Exchange,
        revenue_code: "6015".to_string(),
        amount: d("5.00"),
        paid_on: date(2025, 5, 20),
    });
    let list = darfs(&case, "2025-04", date(2025, 6, 2));
    assert_eq!(list[1].paid_brl, d("5.00"));
    assert_eq!(list[1].balance_brl, d("5.50"));
    assert_eq!(list[1].status, DarfStatus::Due);
    assert_eq!(list[1].payments.len(), 1);

    case.payments.push(TaxPayment {
        id: 2,
        period: m("2025-04"),
        tax: DarfTax::Exchange,
        revenue_code: "6015".to_string(),
        amount: d("5.50"),
        paid_on: date(2025, 5, 30),
    });
    let list = darfs(&case, "2025-04", date(2025, 6, 2));
    assert_eq!(list[1].paid_brl, d("10.50"));
    assert_eq!(list[1].balance_brl, d("0"));
    assert_eq!(list[1].status, DarfStatus::Paid);
    assert!(!list[1].overdue);
}

/// Due date: the last business day of the month after the period. In December the last
/// business day of the year does not count.
///
/// - Period 2024-02: Good Friday on 2024-03-29, so 2024-03-28.
/// - Period 2024-11: 2024-12-31 is a Tuesday and does not count, so 2024-12-30.
/// - Period 2025-11: 2025-12-31 is a Wednesday and does not count, so 2025-12-30.
/// - Period 2025-12: 2026-01-31 is a Saturday, so 2026-01-30.
#[test]
fn darf_due_dates() {
    let case = Case::new(Ledger::default());
    let due = |text: &str| {
        let month = m(text);
        darf_due_date(month, tax_rules_for_month(month).unwrap(), &case.calendar)
    };
    assert_eq!(due("2024-02"), date(2024, 3, 28));
    assert_eq!(due("2024-11"), date(2024, 12, 30));
    assert_eq!(due("2025-04"), date(2025, 5, 30));
    assert_eq!(due("2025-11"), date(2025, 12, 30));
    assert_eq!(due("2025-12"), date(2026, 1, 30));
}

// ---------------------------------------------------------------------------------------
// Crypto assets under Brazilian custody
// ---------------------------------------------------------------------------------------

/// Sales of 33,000.00 in the month: the gain of 3,000.00 is exempt.
/// Sales of 48,000.00 in another month: gain 8,000.00 × 15% = 1,200.00, DARF 4600.
#[test]
fn crypto_sales_below_and_above_the_limit() {
    let mut l = Ledger::default();
    l.buy(CRYPTO_EXCHANGE, date(2025, 1, 10), BTC, "1", "100000.00");
    l.sell(CRYPTO_EXCHANGE, date(2025, 2, 10), BTC, "0.3", "110000.00");
    l.sell(CRYPTO_EXCHANGE, date(2025, 3, 10), BTC, "0.4", "120000.00");
    let case = Case::new(l);
    let months = assess(&case, "2025-03");

    let february = cat(month_of(&months, "2025-02"), TaxCategory::Crypto);
    assert_eq!(february.sales_total_brl, d("33000.00"));
    assert_eq!(february.result_brl, d("3000.00"));
    assert_eq!(february.exempt_gain_brl, d("3000.00"));
    assert_eq!(february.tax_brl, d("0"));
    let exemption = february.exemption.as_ref().unwrap();
    assert_eq!(exemption.limit_brl, d("35000"));
    assert!(exemption.applied);

    let march = month_of(&months, "2025-03");
    let crypto = cat(march, TaxCategory::Crypto);
    assert_eq!(crypto.sales_total_brl, d("48000.00"));
    assert_eq!(crypto.exempt_gain_brl, d("0"));
    assert_eq!(crypto.tax_base_brl, d("8000.00"));
    assert_eq!(crypto.rate_pct, d("15"));
    assert_eq!(crypto.tax_brl, d("1200.00"));
    assert_eq!(march.crypto_tax_due_brl, d("1200.00"));
    assert_eq!(march.exchange_tax_due_brl, d("0"));

    let list = derive_darfs(&case.ctx(), &months, &case.calendar, date(2025, 3, 31));
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].tax, DarfTax::Crypto);
    assert_eq!(list[0].revenue_code, "4600");
    assert_eq!(list[0].total_brl, d("1200.00"));
    assert_eq!(list[0].due_date, date(2025, 4, 30));
}

/// Sales of exactly 35,000.00: exempt.
#[test]
fn crypto_sales_equal_to_the_limit_are_exempt() {
    let mut l = Ledger::default();
    l.buy(CRYPTO_EXCHANGE, date(2025, 1, 10), BTC, "1", "90000.00");
    l.sell(CRYPTO_EXCHANGE, date(2025, 2, 10), BTC, "0.35", "100000.00");
    let case = Case::new(l);
    let months = assess(&case, "2025-02");
    let crypto = cat(month_of(&months, "2025-02"), TaxCategory::Crypto);
    assert_eq!(crypto.sales_total_brl, d("35000.00"));
    assert_eq!(crypto.exempt_gain_brl, d("3500.00"));
    assert_eq!(crypto.tax_brl, d("0"));
}

/// Each sale is assessed alone: a loss does not offset a gain, and there is no balance.
///
/// ETH: loss of 2,000.00 on a sale of 28,000.00. BTC: gain of 8,000.00 on a sale of
/// 28,000.00. Sales 56,000.00, above the limit. Base 8,000.00 (not 6,000.00); tax 1,200.00.
#[test]
fn crypto_loss_does_not_offset_a_gain() {
    let mut l = Ledger::default();
    l.buy(CRYPTO_EXCHANGE, date(2025, 1, 10), BTC, "0.3", "100000.00");
    l.buy(CRYPTO_EXCHANGE, date(2025, 4, 2), ETH, "10", "3000.00");
    l.sell(CRYPTO_EXCHANGE, date(2025, 4, 10), ETH, "10", "2800.00");
    l.sell(CRYPTO_EXCHANGE, date(2025, 4, 11), BTC, "0.2", "140000.00");
    let case = Case::new(l);
    let months = assess(&case, "2025-05");
    let crypto = cat(month_of(&months, "2025-04"), TaxCategory::Crypto);
    assert_eq!(crypto.sales_total_brl, d("56000.00"));
    assert_eq!(crypto.result_brl, d("6000.00"));
    assert_eq!(crypto.tax_base_brl, d("8000.00"));
    assert_eq!(crypto.tax_brl, d("1200.00"));
    assert_eq!(crypto.loss_after_brl, d("0"));
    assert_eq!(
        cat(month_of(&months, "2025-05"), TaxCategory::Crypto).loss_before_brl,
        d("0")
    );
}

/// Swapping one crypto asset for another is a sale at market value.
///
/// 0.4 BTC (cost 40,000.00) swapped for ETH worth 44,000.00: sale of 44,000.00, above the
/// limit; gain 4,000.00 × 15% = 600.00.
#[test]
fn crypto_swap_is_a_sale() {
    let mut l = Ledger::default();
    l.buy(CRYPTO_EXCHANGE, date(2025, 1, 10), BTC, "1", "100000.00");
    l.sell(CRYPTO_EXCHANGE, date(2025, 5, 5), BTC, "0.4", "110000.00");
    l.buy(CRYPTO_EXCHANGE, date(2025, 5, 5), ETH, "11", "4000.00");
    let case = Case::new(l);
    let months = assess(&case, "2025-05");
    let crypto = cat(month_of(&months, "2025-05"), TaxCategory::Crypto);
    assert_eq!(crypto.sales_total_brl, d("44000.00"));
    assert_eq!(crypto.tax_brl, d("600.00"));
}

/// The revenue code of the crypto DARF: 4600 up to the February 2026 period, 1897 from the
/// March 2026 period. An old DARF still open shows the code in force today.
///
/// Each month: sale of 0.4 BTC at 120,000.00 = 48,000.00; gain 8,000.00; tax 1,200.00.
#[test]
fn crypto_darf_revenue_code_changes_in_2026() {
    let mut l = Ledger::default();
    l.buy(CRYPTO_EXCHANGE, date(2026, 1, 10), BTC, "1", "100000.00");
    l.sell(CRYPTO_EXCHANGE, date(2026, 2, 10), BTC, "0.4", "120000.00");
    l.sell(CRYPTO_EXCHANGE, date(2026, 3, 10), BTC, "0.4", "120000.00");
    let mut case = Case::new(l);
    case.payments.push(TaxPayment {
        id: 1,
        period: m("2026-02"),
        tax: DarfTax::Crypto,
        revenue_code: "4600".to_string(),
        amount: d("1200.00"),
        paid_on: date(2026, 3, 31),
    });
    let list = darfs(&case, "2026-03", date(2026, 4, 10));
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].period, m("2026-02"));
    assert_eq!(list[0].status, DarfStatus::Paid);
    assert_eq!(list[0].revenue_code, "4600");
    assert_eq!(list[0].due_date, date(2026, 3, 31));
    assert_eq!(list[1].period, m("2026-03"));
    assert_eq!(list[1].status, DarfStatus::Due);
    assert_eq!(list[1].revenue_code, "1897");
    assert_eq!(list[1].due_date, date(2026, 4, 30));

    // Unpaid, the February DARF is paid today with the code in force today. A payment made
    // with the new code settles the old period: 4600 and 1897 are the same tax.
    case.payments.clear();
    let list = darfs(&case, "2026-03", date(2026, 12, 9));
    assert_eq!(list[0].status, DarfStatus::Due);
    assert!(list[0].overdue);
    assert_eq!(list[0].revenue_code, "1897");
    case.payments.push(TaxPayment {
        id: 2,
        period: m("2026-02"),
        tax: DarfTax::Crypto,
        revenue_code: "1897".to_string(),
        amount: d("1200.00"),
        paid_on: date(2026, 12, 9),
    });
    let list = darfs(&case, "2026-03", date(2026, 12, 9));
    assert_eq!(list[0].status, DarfStatus::Paid);
    assert_eq!(list[0].payments[0].revenue_code, "1897");
}

/// Sales abroad may count for the limit: flagged when they would change the exemption.
///
/// In Brazil: 30,000.00, within the limit. Abroad: USD 2,000.00 at 5.00 = 10,000.00.
/// Together 40,000.00, above it.
#[test]
fn crypto_limit_with_sales_abroad_is_flagged() {
    let mut l = Ledger::default();
    l.buy(CRYPTO_EXCHANGE, date(2025, 1, 10), BTC, "1", "90000.00");
    l.trade_fx(
        FOREIGN_CRYPTO,
        date(2025, 1, 10),
        EntryType::Buy,
        ETH,
        "1",
        "1500.00",
        "5.00",
    );
    l.sell(CRYPTO_EXCHANGE, date(2025, 2, 10), BTC, "0.3", "100000.00");
    l.trade_fx(
        FOREIGN_CRYPTO,
        date(2025, 2, 11),
        EntryType::Sell,
        ETH,
        "1",
        "2000.00",
        "5.00",
    );
    let case = Case::new(l);
    let months = assess(&case, "2025-02");
    let crypto = cat(month_of(&months, "2025-02"), TaxCategory::Crypto);
    assert_eq!(crypto.sales_total_brl, d("30000.00"));
    assert_eq!(crypto.exempt_gain_brl, d("3000.00"));
    assert_eq!(crypto.tax_brl, d("0"));
    assert!(has_reason(crypto, review::CRYPTO_LIMIT_FOREIGN_SALES));
}

/// A reward is not assessed as income: the month is flagged.
#[test]
fn crypto_reward_is_flagged() {
    let mut l = Ledger::default();
    l.reward(CRYPTO_EXCHANGE, date(2025, 2, 10), ETH, "0.1", "300.00");
    let case = Case::new(l);
    let months = assess(&case, "2025-02");
    let crypto = cat(month_of(&months, "2025-02"), TaxCategory::Crypto);
    assert!(has_reason(crypto, review::REWARD_NOT_ASSESSED));
}

/// Monthly reporting to the Receita: operations in self custody and at foreign exchanges.
///
/// Self custody: purchase of 20,000.00 and sale of 12,000.00 = 32,000.00 in the month.
/// In May 2026 the limit is 30,000.00: exceeded. In August 2026 it is 35,000.00: not.
#[test]
fn crypto_monthly_reporting_hint() {
    for (month, exceeded) in [("2026-05", true), ("2026-08", false)] {
        let on = m(month).first_day();
        let mut l = Ledger::default();
        l.buy(WALLET, on, BTC, "0.2", "100000.00");
        l.sell(WALLET, on.tomorrow().unwrap(), BTC, "0.12", "100000.00");
        // A purchase at a Brazilian exchange does not count.
        l.buy(CRYPTO_EXCHANGE, on, BTC, "1", "100000.00");
        let case = Case::new(l);
        let months = assess(&case, month);
        let crypto = cat(month_of(&months, month), TaxCategory::Crypto);
        let reporting = crypto.reporting.as_ref().unwrap();
        assert_eq!(reporting.operations_total_brl, d("32000.00"));
        assert_eq!(reporting.exceeded, exceeded);
    }
}

/// Only the first bracket is calculated. A gain above R$ 5,000,000.00 is flagged.
///
/// 100 BTC bought at 100,000.00 and sold at 160,000.00: gain 6,000,000.00 × 15% =
/// 900,000.00, flagged `higher_bracket`.
#[test]
fn crypto_gain_above_the_first_bracket_is_flagged() {
    let mut l = Ledger::default();
    l.buy(CRYPTO_EXCHANGE, date(2025, 1, 10), BTC, "100", "100000.00");
    l.sell(CRYPTO_EXCHANGE, date(2025, 2, 10), BTC, "100", "160000.00");
    let case = Case::new(l);
    let months = assess(&case, "2025-02");
    let crypto = cat(month_of(&months, "2025-02"), TaxCategory::Crypto);
    assert_eq!(crypto.tax_brl, d("900000.00"));
    assert!(has_reason(crypto, review::HIGHER_BRACKET));
}

// ---------------------------------------------------------------------------------------
// Rule sets and review marks
// ---------------------------------------------------------------------------------------

/// Before 2024 there is no rule set; after the last verified year the newest set is used
/// and the result is flagged.
#[test]
fn months_without_rules_and_months_not_reverified() {
    let case = Case::new(Ledger::default());
    let err = assess_months(&case.ctx(), m("2023-12")).unwrap_err();
    assert!(matches!(err, TaxError::RulesUnavailable { .. }));

    let months = assess(&case, "2027-01");
    assert_eq!(months.first().unwrap().month, m("2024-01"));
    assert_eq!(month_of(&months, "2025-12").rule_set_id, "br-2024-01");
    assert_eq!(month_of(&months, "2026-01").rule_set_id, "br-2026-01");
    assert_eq!(month_of(&months, "2026-03").rule_set_id, "br-2026-03");
    assert_eq!(month_of(&months, "2026-07").rule_set_id, "br-2026-07");
    let december = month_of(&months, "2026-12");
    assert!(!december.needs_review);
    let january = month_of(&months, "2027-01");
    assert_eq!(january.rule_set_id, "br-2026-07");
    assert!(
        january
            .review_reasons
            .iter()
            .any(|r| r.code == review::RULES_NOT_REVERIFIED)
    );
    assert!(january.needs_review);
}

/// An account whose history is not complete since before the period marks the category,
/// with the name of the account.
#[test]
fn incomplete_history_is_flagged_with_the_account() {
    let build = |since| {
        let mut world = World::default();
        world
            .accounts
            .get_mut(&BROKER)
            .unwrap()
            .history_complete_since = since;
        let mut l = Ledger::default();
        l.buy(BROKER, date(2025, 2, 10), ETF, "10", "100.00");
        l.sell(BROKER, date(2025, 3, 12), ETF, "5", "110.00");
        l.sell(BROKER, date(2025, 7, 12), ETF, "5", "110.00");
        Case::in_world(world, l)
    };

    let case = build(None);
    let months = assess(&case, "2025-03");
    let common = cat(month_of(&months, "2025-03"), TaxCategory::ExchangeCommon);
    let reason = common
        .review_reasons
        .iter()
        .find(|r| r.code == review::INCOMPLETE_HISTORY)
        .expect("incomplete history is flagged");
    assert_eq!(reason.refers_to, ["Corretora Alfa"]);

    // Complete since June: March is flagged, July is not.
    let case = build(Some(date(2025, 6, 1)));
    let months = assess(&case, "2025-07");
    assert!(has_reason(
        cat(month_of(&months, "2025-03"), TaxCategory::ExchangeCommon),
        review::INCOMPLETE_HISTORY
    ));
    assert!(!has_reason(
        cat(month_of(&months, "2025-07"), TaxCategory::ExchangeCommon),
        review::INCOMPLETE_HISTORY
    ));

    // The crypto wallet has no entries: it never flags the crypto category.
    let mut world = World::default();
    world
        .accounts
        .get_mut(&WALLET)
        .unwrap()
        .history_complete_since = None;
    world.accounts.get_mut(&WALLET).unwrap().kind = AccountKind::CryptoWallet;
    let mut l = Ledger::default();
    l.buy(CRYPTO_EXCHANGE, date(2025, 1, 10), BTC, "1", "100000.00");
    l.sell(CRYPTO_EXCHANGE, date(2025, 2, 10), BTC, "0.1", "110000.00");
    let case = Case::in_world(world, l);
    let months = assess(&case, "2025-02");
    assert!(!has_reason(
        cat(month_of(&months, "2025-02"), TaxCategory::Crypto),
        review::INCOMPLETE_HISTORY
    ));
}

/// A sale settled in the month after the trade date is flagged: the Receita's program
/// assesses by the trade date, and one of its answers counts the term from the settlement.
#[test]
fn sale_settled_in_the_next_month_is_flagged() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2025, 2, 10), ETF, "10", "100.00");
    l.sell(BROKER, date(2025, 3, 31), ETF, "10", "110.00");
    l.last_mut().settlement_date = Some(date(2025, 4, 2));
    let case = Case::new(l);
    let months = assess(&case, "2025-04");
    let march = cat(month_of(&months, "2025-03"), TaxCategory::ExchangeCommon);
    // The sale is assessed in the month of the trade date.
    assert_eq!(march.tax_brl, d("15.00"));
    assert!(has_reason(march, review::SETTLEMENT_NEXT_MONTH));
    let april = cat(month_of(&months, "2025-04"), TaxCategory::ExchangeCommon);
    assert_eq!(april.sales_total_brl, d("0"));
}

/// Assessing again gives the same result, and the operations of a month add up to the
/// results of its categories.
#[test]
fn assessment_is_repeatable_and_operations_add_up() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2025, 8, 11), STOCK_A, "1000", "12.00");
    l.buy(BROKER, date(2025, 9, 1), FII, "10", "100.00");
    l.sell(BROKER, date(2025, 9, 10), STOCK_A, "700", "15.00");
    l.buy(BROKER, date(2025, 9, 15), STOCK_B, "100", "59.00");
    l.sell(BROKER, date(2025, 9, 15), STOCK_B, "100", "60.00");
    l.sell(BROKER, date(2025, 9, 16), FII, "10", "90.00");
    let case = Case::new(l);
    let first = assess(&case, "2025-09");
    let second = assess(&case, "2025-09");
    assert_eq!(first, second);

    let september = month_of(&first, "2025-09");
    for category in TaxCategory::MONTHLY {
        let from_operations: rust_decimal::Decimal = september
            .operations
            .iter()
            .filter(|op| op.category == category)
            .map(|op| op.result_brl)
            .sum();
        assert_eq!(from_operations, cat(september, category).result_brl);
    }
}
