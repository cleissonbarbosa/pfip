//! Phase 8 hand-checked cases: the network fee paid in a crypto asset marks the period
//! "a conferir" with the reason `crypto_fee_in_kind`, until Q-82 is answered
//! (`docs/roadmap/especificacoes/fase-8-conexoes-automaticas.md`, section 2.5). The fee is
//! not a sale: it never enters the sales total nor the result.
//!
//! Every expected number was worked out by hand, in the comment of each case, before the
//! implementation. Values are fictitious.

mod common;

use common::*;
use jiff::civil::date;
use pfip_tax::review;
use pfip_tax::{
    CategoryAssessment, Month, MonthAssessment, TaxCategory, assess_foreign_years, assess_months,
    assessment_rows,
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

fn crypto(month: &MonthAssessment) -> &CategoryAssessment {
    month.category(TaxCategory::Crypto)
}

fn fee_reason(category: &CategoryAssessment) -> Option<&pfip_tax::ReviewReason> {
    category
        .review_reasons
        .iter()
        .find(|r| r.code == review::CRYPTO_FEE_IN_KIND)
}

/// Self custody: 2 ETH bought for 20,000.00 on 2025-03-03 (entry 1), a fee of 0.01 ETH on
/// 2025-03-05 (entry 2). March: no sale, sales 0, result 0, tax 0, and the crypto category
/// "a conferir" with the reason, referring to Q-82 and to entry 2. February and April
/// have no reason.
#[test]
fn month_with_a_fee_in_kind_needs_review() {
    let mut ledger = Ledger::default();
    ledger.buy(WALLET, date(2025, 3, 3), ETH, "2", "10000.00");
    let fee = ledger.fee_in_kind(WALLET, date(2025, 3, 5), ETH, "0.01");
    assert_eq!(fee, 2);
    let case = Case::new(ledger);
    let months = assess(&case, "2025-04");

    let march = month_of(&months, "2025-03");
    let category = crypto(march);
    assert_eq!(category.sales_total_brl, d("0"));
    assert_eq!(category.result_brl, d("0"));
    assert_eq!(category.tax_brl, d("0"));
    assert!(category.needs_review);
    assert!(march.needs_review);
    let reason = fee_reason(category).expect("crypto_fee_in_kind");
    assert_eq!(
        reason.refers_to,
        vec!["Q-82".to_string(), "entry:2".to_string()]
    );
    assert!(march.operations.is_empty(), "a fee is not a sale");
    assert!(case.gains.is_empty(), "a fee has no realized result");

    for other in ["2025-02", "2025-04"] {
        assert!(fee_reason(crypto(month_of(&months, other))).is_none());
    }
}

/// Fee and sale in the same month, on the exchange in Brazil: 2 ETH at 10,000.00 (cost
/// 20,000.00); fee of 0.01 ETH on 2025-05-06 → 1.99 ETH, cost 19,900.00, average
/// 10,000.00; sale of 1 ETH at 12,000.00 on 2025-05-20 → result 12,000.00 − 10,000.00 =
/// 2,000.00. Sales 12,000.00 ≤ 35,000.00: exempt, tax 0. Only the sale is in the sales
/// total. The row of `tax_assessment` carries the reason.
#[test]
fn fee_in_kind_does_not_enter_sales_or_result() {
    let mut ledger = Ledger::default();
    ledger.buy(CRYPTO_EXCHANGE, date(2025, 5, 2), ETH, "2", "10000.00");
    let fee = ledger.fee_in_kind(CRYPTO_EXCHANGE, date(2025, 5, 6), ETH, "0.01");
    let sale = ledger.sell(CRYPTO_EXCHANGE, date(2025, 5, 20), ETH, "1", "12000.00");
    let case = Case::new(ledger);
    let months = assess(&case, "2025-05");

    let may = month_of(&months, "2025-05");
    let category = crypto(may);
    assert_eq!(category.sales_total_brl, d("12000.00"));
    assert_eq!(category.result_brl, d("2000.00"));
    assert_eq!(category.exempt_gain_brl, d("2000.00"));
    assert_eq!(category.tax_brl, d("0"));
    assert_eq!(may.operations.len(), 1);
    assert_eq!(may.operations[0].entry_id, sale);
    assert_eq!(may.operations[0].cost_brl, d("10000.00"));
    let reason = fee_reason(category).expect("crypto_fee_in_kind");
    assert_eq!(
        reason.refers_to,
        vec!["Q-82".to_string(), format!("entry:{fee}")]
    );

    let rows = assessment_rows(&months);
    let row = rows
        .iter()
        .find(|r| r.period == "2025-05" && r.category == TaxCategory::Crypto)
        .expect("crypto row of May");
    assert!(row.needs_review);
    assert!(
        row.review_reasons
            .iter()
            .any(|r| r.code == review::CRYPTO_FEE_IN_KIND)
    );
}

/// Two fees in the month, in two accounts in Brazil: one reason, with both entries in id
/// order.
#[test]
fn several_fees_in_a_month_make_one_reason() {
    let mut ledger = Ledger::default();
    ledger.buy(WALLET, date(2025, 6, 2), ETH, "1", "10000.00");
    ledger.buy(CRYPTO_EXCHANGE, date(2025, 6, 2), USDT, "100", "5.00");
    let first = ledger.fee_in_kind(WALLET, date(2025, 6, 9), ETH, "0.002");
    let second = ledger.fee_in_kind(CRYPTO_EXCHANGE, date(2025, 6, 3), USDT, "1");
    let case = Case::new(ledger);
    let months = assess(&case, "2025-06");
    let category = crypto(month_of(&months, "2025-06"));
    let reasons: Vec<_> = category
        .review_reasons
        .iter()
        .filter(|r| r.code == review::CRYPTO_FEE_IN_KIND)
        .collect();
    assert_eq!(reasons.len(), 1);
    assert_eq!(
        reasons[0].refers_to,
        vec![
            "Q-82".to_string(),
            format!("entry:{first}"),
            format!("entry:{second}")
        ]
    );
}

/// A fee in money, even in a crypto account, does not mark the month.
#[test]
fn fee_in_money_does_not_mark_the_month() {
    let mut ledger = Ledger::default();
    ledger.buy(CRYPTO_EXCHANGE, date(2025, 7, 2), ETH, "1", "10000.00");
    ledger.cash_fee(CRYPTO_EXCHANGE, date(2025, 7, 10), "15.00");
    let case = Case::new(ledger);
    let months = assess(&case, "2025-07");
    let category = crypto(month_of(&months, "2025-07"));
    assert!(fee_reason(category).is_none());
    assert!(!category.needs_review);
}

/// Abroad: 1 BTC bought in a foreign exchange on 2025-02-03 (USD, PTAX 5.00), a fee of
/// 0.0005 BTC on 2025-08-04. The foreign year 2025 is "a conferir" with the reason; the
/// monthly crypto category of August (custody in Brazil) is not marked. A fee abroad in
/// 2026 marks only 2026.
#[test]
fn fee_in_kind_abroad_marks_the_foreign_year() {
    let mut ledger = Ledger::default();
    ledger.trade_fx(
        FOREIGN_CRYPTO,
        date(2025, 2, 3),
        pfip_domain::EntryType::Buy,
        BTC,
        "1",
        "60000.00",
        "5.00",
    );
    let fee = ledger.fee_in_kind(FOREIGN_CRYPTO, date(2025, 8, 4), BTC, "0.0005");
    let case = Case::new(ledger);

    let years = assess_foreign_years(&case.ctx(), 2026).unwrap();
    let y2025 = years.iter().find(|y| y.year == 2025).unwrap();
    assert!(y2025.needs_review);
    let reason = y2025
        .review_reasons
        .iter()
        .find(|r| r.code == review::CRYPTO_FEE_IN_KIND)
        .expect("crypto_fee_in_kind abroad");
    assert_eq!(
        reason.refers_to,
        vec!["Q-82".to_string(), format!("entry:{fee}")]
    );
    assert_eq!(y2025.sales_total_brl, d("0"));
    assert_eq!(y2025.result_brl, d("0"));
    let y2026 = years.iter().find(|y| y.year == 2026).unwrap();
    assert!(
        !y2026
            .review_reasons
            .iter()
            .any(|r| r.code == review::CRYPTO_FEE_IN_KIND)
    );

    let months = assess(&case, "2025-08");
    assert!(fee_reason(crypto(month_of(&months, "2025-08"))).is_none());
}
