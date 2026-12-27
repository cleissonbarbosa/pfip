//! Phase 7 hand-checked cases of the tax estimate of a sale that did not happen
//! (`docs/roadmap/especificacoes/fase-7-impostos.md`, section 2.12).
//!
//! Every expected number was worked out by hand, in the comment of each case, before the
//! implementation. Values are fictitious.

mod common;

use common::*;
use jiff::civil::{Date, date};
use pfip_domain::EntryType;
use pfip_tax::{EstimateRegime, SaleRequest, TaxCategory, TaxError, estimate_sale, estimate_sales};

fn request(account_id: i64, asset_id: i64, qty: &str, price: &str, on: Date) -> SaleRequest {
    SaleRequest {
        asset_id,
        account_id,
        quantity: d(qty),
        unit_price: d(price),
        fx_rate: None,
        date: on,
    }
}

/// A sale that takes the month above the share limit taxes the whole month.
///
/// Already sold in the month: 1,000 at 15.00 = 15,000.00, gain 5,000.00, exempt.
/// Simulated: 500 at 15.00 = 7,500.00, gain 2,500.00. The month goes to 22,500.00: the
/// 7,500.00 of gain are taxed, 1,125.00. The estimate is the whole difference: 1,125.00,
/// 45% of the gain of this sale.
#[test]
fn estimate_that_loses_the_share_exemption() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2026, 1, 5), STOCK_A, "2000", "10.00");
    l.sell(BROKER, date(2026, 2, 3), STOCK_A, "1000", "15.00");
    let case = Case::new(l);
    let estimate = estimate_sale(
        &case.ctx(),
        &request(BROKER, STOCK_A, "500", "15.00", date(2026, 2, 20)),
    )
    .unwrap();
    assert_eq!(estimate.regime, EstimateRegime::Monthly);
    assert_eq!(estimate.category, Some(TaxCategory::ExchangeCommon));
    assert_eq!(estimate.quantity, d("500"));
    assert_eq!(estimate.sale_brl, d("7500.00"));
    assert_eq!(estimate.cost_brl, d("5000.00"));
    assert_eq!(estimate.gain_brl, d("2500.00"));
    assert_eq!(estimate.tax_brl, d("1125.00"));
    assert_eq!(estimate.effective_rate_pct, d("45.00"));
    assert_eq!(estimate.loss_used_brl, d("0"));
    let effect = estimate.month_effect.as_ref().unwrap();
    assert_eq!(effect.limit_brl, d("20000"));
    assert_eq!(effect.sales_before_brl, d("15000.00"));
    assert_eq!(effect.sales_after_brl, d("22500.00"));
    assert!(effect.exemption_lost);

    // Within the limit, the gain stays exempt: 200 at 15.00 = 3,000.00, total 18,000.00.
    let estimate = estimate_sale(
        &case.ctx(),
        &request(BROKER, STOCK_A, "200", "15.00", date(2026, 2, 20)),
    )
    .unwrap();
    assert_eq!(estimate.gain_brl, d("1000.00"));
    assert_eq!(estimate.tax_brl, d("0"));
    assert!(!estimate.month_effect.as_ref().unwrap().exemption_lost);
}

/// A sale that uses a loss balance.
///
/// January: ETF loss of 1,000.00. Simulated in February: 50 at 130.00 = 6,500.00, cost
/// 5,000.00, gain 1,500.00. Uses 1,000.00; base 500.00; tax 75.00, 5% of the gain.
#[test]
fn estimate_that_uses_a_loss() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2026, 1, 5), ETF, "100", "100.00");
    l.sell(BROKER, date(2026, 1, 20), ETF, "50", "80.00");
    let case = Case::new(l);
    let estimate = estimate_sale(
        &case.ctx(),
        &request(BROKER, ETF, "50", "130.00", date(2026, 2, 20)),
    )
    .unwrap();
    assert_eq!(estimate.gain_brl, d("1500.00"));
    assert_eq!(estimate.loss_used_brl, d("1000.00"));
    assert_eq!(estimate.tax_brl, d("75.00"));
    assert_eq!(estimate.effective_rate_pct, d("5.00"));
    assert!(estimate.month_effect.is_none());
}

/// A sale abroad is assessed by year: the gain in reais includes the exchange variation.
///
/// 10 × USD 100.00 at 5.00 = 5,000.00. Simulated: 10 × USD 110.00 at 5.50 = 6,050.00.
/// Gain 1,050.00 × 15% = 157.50.
#[test]
fn estimate_of_a_sale_abroad_is_annual() {
    let mut l = Ledger::default();
    l.trade_fx(
        FOREIGN_BROKER,
        date(2026, 1, 12),
        EntryType::Buy,
        US_STOCK,
        "10",
        "100.00",
        "5.00",
    );
    let case = Case::new(l);
    let mut sale = request(FOREIGN_BROKER, US_STOCK, "10", "110.00", date(2026, 6, 10));
    sale.fx_rate = Some(d("5.50"));
    let estimate = estimate_sale(&case.ctx(), &sale).unwrap();
    assert_eq!(estimate.regime, EstimateRegime::Annual);
    assert_eq!(estimate.category, Some(TaxCategory::Foreign));
    assert_eq!(estimate.sale_brl, d("6050.00"));
    assert_eq!(estimate.gain_brl, d("1050.00"));
    assert_eq!(estimate.tax_brl, d("157.50"));
    assert_eq!(estimate.effective_rate_pct, d("15.00"));
}

/// Crypto: the simulated sale takes the month above the limit.
///
/// 1 BTC at 100,000.00. Simulated: 0.4 at 120,000.00 = 48,000.00, gain 8,000.00, tax
/// 1,200.00.
#[test]
fn estimate_of_a_crypto_sale_above_the_limit() {
    let mut l = Ledger::default();
    l.buy(CRYPTO_EXCHANGE, date(2026, 1, 12), BTC, "1", "100000.00");
    let case = Case::new(l);
    let estimate = estimate_sale(
        &case.ctx(),
        &request(CRYPTO_EXCHANGE, BTC, "0.4", "120000.00", date(2026, 6, 10)),
    )
    .unwrap();
    assert_eq!(estimate.category, Some(TaxCategory::Crypto));
    assert_eq!(estimate.tax_brl, d("1200.00"));
    let effect = estimate.month_effect.as_ref().unwrap();
    assert_eq!(effect.limit_brl, d("35000"));
    assert_eq!(effect.sales_before_brl, d("0"));
    assert_eq!(effect.sales_after_brl, d("48000.00"));
    assert!(effect.exemption_lost);
}

/// Fixed income: the gain of each lot, oldest first, at the rate of its term.
///
/// Four lots of 1 unit at 1,000.00, redeemed at 1,200.00 on 2026-12-01 (gain of 200.00
/// each):
/// - 2024-11-01, 760 days: 15% = 30.00;
/// - 2025-06-01, 548 days: 17.5% = 35.00;
/// - 2026-01-10, 325 days: 20% = 40.00;
/// - 2026-09-01, 91 days: 22.5% = 45.00.
///
/// Total 150.00 on a gain of 800.00: 18.75%. Redeeming only the two oldest: 65.00.
#[test]
fn estimate_of_fixed_income_in_each_term_bracket() {
    let mut l = Ledger::default();
    for on in [
        date(2024, 11, 1),
        date(2025, 6, 1),
        date(2026, 1, 10),
        date(2026, 9, 1),
    ] {
        l.buy(BROKER, on, BANK_BOND, "1", "1000.00");
    }
    let case = Case::new(l);
    let estimate = estimate_sale(
        &case.ctx(),
        &request(BROKER, BANK_BOND, "4", "1200.00", date(2026, 12, 1)),
    )
    .unwrap();
    assert_eq!(estimate.regime, EstimateRegime::Withheld);
    assert_eq!(estimate.category, None);
    assert_eq!(estimate.sale_brl, d("4800.00"));
    assert_eq!(estimate.cost_brl, d("4000.00"));
    assert_eq!(estimate.gain_brl, d("800.00"));
    assert_eq!(estimate.tax_brl, d("150.00"));
    assert_eq!(estimate.effective_rate_pct, d("18.75"));
    assert!(!estimate.notes.iter().any(|n| n.contains("IOF")));

    let estimate = estimate_sale(
        &case.ctx(),
        &request(BROKER, BANK_BOND, "2", "1200.00", date(2026, 12, 1)),
    )
    .unwrap();
    assert_eq!(estimate.gain_brl, d("400.00"));
    assert_eq!(estimate.tax_brl, d("65.00"));
}

/// Treasury bonds use the average price of the platform and the term of each purchase.
///
/// 1 at 1,000.00 on 2024-11-01 and 1 at 1,400.00 on 2026-09-01: average 1,200.00. Sale of
/// 2 at 1,500.00 on 2026-12-01: gain of 300.00 a unit. The oldest, 760 days: 15% = 45.00.
/// The newest, 91 days: 22.5% = 67.50. Total 112.50.
#[test]
fn estimate_of_treasury_by_the_term_of_each_purchase() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2024, 11, 1), TREASURY, "1", "1000.00");
    l.buy(BROKER, date(2026, 9, 1), TREASURY, "1", "1400.00");
    let case = Case::new(l);
    let estimate = estimate_sale(
        &case.ctx(),
        &request(BROKER, TREASURY, "2", "1500.00", date(2026, 12, 1)),
    )
    .unwrap();
    assert_eq!(estimate.regime, EstimateRegime::Withheld);
    assert_eq!(estimate.gain_brl, d("600.00"));
    assert_eq!(estimate.tax_brl, d("112.50"));

    // Only the oldest unit: 300.00 × 15% = 45.00.
    let estimate = estimate_sale(
        &case.ctx(),
        &request(BROKER, TREASURY, "1", "1500.00", date(2026, 12, 1)),
    )
    .unwrap();
    assert_eq!(estimate.tax_brl, d("45.00"));
}

/// A redemption with less than 30 days warns that the IOF is not estimated.
///
/// 1 unit at 1,000.00 on 2026-11-20, redeemed at 1,010.00 on 2026-12-01 (11 days):
/// 10.00 × 22.5% = 2.25.
#[test]
fn estimate_of_a_short_redemption_warns_about_iof() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2026, 11, 20), BANK_BOND, "1", "1000.00");
    let case = Case::new(l);
    let estimate = estimate_sale(
        &case.ctx(),
        &request(BROKER, BANK_BOND, "1", "1010.00", date(2026, 12, 1)),
    )
    .unwrap();
    assert_eq!(estimate.tax_brl, d("2.25"));
    assert!(estimate.notes.iter().any(|n| n.contains("IOF")));
}

/// Exempt bonds pay nothing; funds are not estimated.
#[test]
fn exempt_bond_and_assets_without_estimate() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2026, 1, 10), EXEMPT_BOND, "1", "1000.00");
    l.buy(BROKER, date(2026, 1, 10), FUND, "10", "100.00");
    let case = Case::new(l);
    let exempt = estimate_sale(
        &case.ctx(),
        &request(BROKER, EXEMPT_BOND, "1", "1100.00", date(2026, 12, 1)),
    )
    .unwrap();
    assert_eq!(exempt.regime, EstimateRegime::Exempt);
    assert_eq!(exempt.gain_brl, d("100.00"));
    assert_eq!(exempt.tax_brl, d("0"));

    let fund = estimate_sale(
        &case.ctx(),
        &request(BROKER, FUND, "5", "120.00", date(2026, 12, 1)),
    )
    .unwrap();
    assert_eq!(fund.regime, EstimateRegime::NotEstimated);
    assert_eq!(fund.tax_brl, d("0"));
    assert_eq!(fund.sale_brl, d("600.00"));
    assert!(!fund.notes.is_empty());
}

/// The estimate of a sale of nothing is zero, and a sale of more than the position is
/// refused.
#[test]
fn estimate_of_zero_and_of_more_than_the_position() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2026, 1, 5), ETF, "100", "100.00");
    let case = Case::new(l);
    let estimate = estimate_sale(
        &case.ctx(),
        &request(BROKER, ETF, "0", "130.00", date(2026, 2, 20)),
    )
    .unwrap();
    assert_eq!(estimate.sale_brl, d("0"));
    assert_eq!(estimate.gain_brl, d("0"));
    assert_eq!(estimate.tax_brl, d("0"));
    assert_eq!(estimate.effective_rate_pct, d("0"));

    let err = estimate_sale(
        &case.ctx(),
        &request(BROKER, ETF, "101", "130.00", date(2026, 2, 20)),
    )
    .unwrap_err();
    assert!(matches!(err, TaxError::Domain(_)));
}

/// Several sales together: the tax is the difference with all of them, and it is shared
/// among them.
///
/// Two shares, each sold for 12,000.00 with a gain of 6,000.00. Alone, each sale stays
/// within the R$ 20,000.00 limit and pays nothing. Together they are 24,000.00: the
/// 12,000.00 of gain pay 1,800.00. With no tax alone, the share of each is by sale value:
/// 900.00.
///
/// With an ETF sale of 2,000.00 and gain of 1,000.00 (150.00 alone) and one share sale
/// (nothing alone): total 150.00, all of it of the ETF. The fund is not estimated.
#[test]
fn joint_estimate_of_several_sales() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2026, 1, 5), STOCK_A, "600", "10.00");
    l.buy(BROKER, date(2026, 1, 5), STOCK_B, "600", "10.00");
    l.buy(BROKER, date(2026, 1, 5), ETF, "10", "100.00");
    l.buy(BROKER, date(2026, 1, 5), FUND, "10", "100.00");
    let case = Case::new(l);
    let on = date(2026, 2, 20);

    let joint = estimate_sales(
        &case.ctx(),
        &[
            request(BROKER, STOCK_A, "600", "20.00", on),
            request(BROKER, STOCK_B, "600", "20.00", on),
        ],
    )
    .unwrap();
    assert_eq!(joint.total_tax_brl, d("1800.00"));
    assert!(!joint.partial);
    assert_eq!(joint.items.len(), 2);
    assert_eq!(joint.items[0].estimate.tax_brl, d("0"));
    assert_eq!(joint.items[0].apportioned_tax_brl, d("900.00"));
    assert_eq!(joint.items[1].apportioned_tax_brl, d("900.00"));

    let joint = estimate_sales(
        &case.ctx(),
        &[
            request(BROKER, ETF, "10", "200.00", on),
            request(BROKER, STOCK_A, "600", "20.00", on),
            request(BROKER, FUND, "5", "120.00", on),
        ],
    )
    .unwrap();
    assert_eq!(joint.total_tax_brl, d("150.00"));
    assert!(joint.partial);
    assert_eq!(joint.items[0].apportioned_tax_brl, d("150.00"));
    assert_eq!(joint.items[1].apportioned_tax_brl, d("0"));
    assert_eq!(joint.items[2].estimate.regime, EstimateRegime::NotEstimated);
    assert_eq!(joint.items[2].apportioned_tax_brl, d("0"));

    let empty = estimate_sales(&case.ctx(), &[]).unwrap();
    assert_eq!(empty.total_tax_brl, d("0"));
    assert!(empty.items.is_empty());
}
