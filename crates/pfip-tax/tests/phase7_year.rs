//! Phase 7 hand-checked cases of what is assessed by year: investments abroad, income
//! and its withholding, and the annual report
//! (`docs/roadmap/especificacoes/fase-7-impostos.md`, sections 2.8, 2.9 and 2.13).
//!
//! Every expected number was worked out by hand, in the comment of each case, before the
//! implementation. Values are fictitious.

mod common;

use std::collections::BTreeMap;

use common::*;
use jiff::civil::date;
use pfip_domain::EntryType;
use pfip_tax::review;
use pfip_tax::rules::CodeStatus;
use pfip_tax::{
    AnnualExtras, AssetItem, DarfTax, DeclaredValue, IncomeBlockKind, LossCarryforward, Month,
    Period, TaxCategory, TaxError, TaxPayment, annual_report, assess_foreign_years,
    balance_account_result, classify_income,
};

fn has_code(reasons: &[pfip_tax::ReviewReason], code: &str) -> bool {
    reasons.iter().any(|r| r.code == code)
}

// ---------------------------------------------------------------------------------------
// Investments abroad
// ---------------------------------------------------------------------------------------

/// The gain in reais includes the exchange variation of the principal, and the tax paid
/// abroad is limited, income by income, to 15% of its gross value.
///
/// - Purchase: 10 × USD 100.00 at 5.00 = 5,000.00. Sale: 10 × USD 110.00 at 5.50 =
///   6,050.00. Gain: 1,050.00 (550.00 of price and 500.00 of exchange variation).
/// - Dividend A: USD 100.00 at 5.20 = 520.00; withheld USD 30.00 at the buy rate of 5.19 =
///   155.70; limit 15% of 520.00 = 78.00. Credit 78.00.
/// - Dividend B: USD 200.00 at 5.00 = 1,000.00; withheld USD 20.00 at 4.99 = 99.80; limit
///   150.00. Credit 99.80.
/// - Year: 1,520.00 + 1,050.00 = 2,570.00 × 15% = 385.50. Credit 177.80. Tax 207.70.
#[test]
fn foreign_gain_includes_exchange_variation_and_credit_is_limited() {
    let mut l = Ledger::default();
    l.trade_fx(
        FOREIGN_BROKER,
        date(2025, 1, 10),
        EntryType::Buy,
        US_STOCK,
        "10",
        "100.00",
        "5.00",
    );
    l.trade_fx(
        FOREIGN_BROKER,
        date(2025, 1, 10),
        EntryType::Buy,
        US_ETF,
        "1",
        "50.00",
        "5.00",
    );
    l.income_fx(
        FOREIGN_BROKER,
        date(2025, 3, 10),
        EntryType::Dividend,
        US_STOCK,
        "100.00",
        "30.00",
        "5.20",
    );
    l.trade_fx(
        FOREIGN_BROKER,
        date(2025, 6, 10),
        EntryType::Sell,
        US_STOCK,
        "10",
        "110.00",
        "5.50",
    );
    l.income_fx(
        FOREIGN_BROKER,
        date(2025, 9, 10),
        EntryType::Dividend,
        US_ETF,
        "200.00",
        "20.00",
        "5.00",
    );
    let mut case = Case::new(l);
    case.fx_rates = vec![
        usd_rate(date(2025, 3, 10), "5.19", "5.20"),
        usd_rate(date(2025, 9, 10), "4.99", "5.00"),
    ];
    let years = assess_foreign_years(&case.ctx(), 2025).unwrap();
    assert_eq!(years.len(), 2);
    assert_eq!(years[0].year, 2024);
    assert_eq!(years[0].tax_brl, d("0"));
    let year = &years[1];
    assert_eq!(year.year, 2025);
    assert_eq!(year.rule_set_id, "br-2024-01");
    assert_eq!(year.sales_total_brl, d("6050.00"));
    assert_eq!(year.income_brl, d("1520.00"));
    assert_eq!(year.gains_brl, d("1050.00"));
    assert_eq!(year.losses_brl, d("0"));
    assert_eq!(year.result_brl, d("2570.00"));
    assert_eq!(year.tax_base_brl, d("2570.00"));
    assert_eq!(year.rate_pct, d("15"));
    assert_eq!(year.tax_before_credit_brl, d("385.50"));
    assert_eq!(year.foreign_tax_paid_brl, d("255.50"));
    assert_eq!(year.foreign_tax_credit_brl, d("177.80"));
    assert_eq!(year.tax_brl, d("207.70"));
    assert_eq!(year.credits.len(), 2);
    assert_eq!(year.credits[0].withheld_brl, d("155.70"));
    assert_eq!(year.credits[0].limit_brl, d("78.00"));
    assert_eq!(year.credits[0].credit_brl, d("78.00"));
    assert_eq!(year.credits[1].credit_brl, d("99.80"));
    assert!(has_code(&year.review_reasons, review::FOREIGN_TAX_CREDIT));
    assert!(!has_code(&year.review_reasons, review::FX_BUY_RATE_MISSING));
    assert!(year.needs_review);
}

/// A loss becomes the balance of the next year, and the credit never exceeds the tax.
///
/// - 2025: loss of 2,000.00 on the sale; dividend of 520.00 with USD 30.00 withheld.
///   Result -1,480.00: no tax, no credit, balance 1,480.00.
/// - 2026: gain of 2,000.00. Uses 1,480.00; base 520.00 × 15% = 78.00.
#[test]
fn foreign_loss_is_carried_to_the_next_year() {
    let mut l = Ledger::default();
    l.trade_fx(
        FOREIGN_BROKER,
        date(2025, 1, 10),
        EntryType::Buy,
        US_STOCK,
        "10",
        "100.00",
        "5.00",
    );
    l.income_fx(
        FOREIGN_BROKER,
        date(2025, 3, 10),
        EntryType::Dividend,
        US_STOCK,
        "100.00",
        "30.00",
        "5.20",
    );
    l.trade_fx(
        FOREIGN_BROKER,
        date(2025, 6, 10),
        EntryType::Sell,
        US_STOCK,
        "10",
        "60.00",
        "5.00",
    );
    l.trade_fx(
        FOREIGN_BROKER,
        date(2026, 1, 12),
        EntryType::Buy,
        US_STOCK,
        "10",
        "100.00",
        "5.00",
    );
    l.trade_fx(
        FOREIGN_BROKER,
        date(2026, 6, 10),
        EntryType::Sell,
        US_STOCK,
        "10",
        "140.00",
        "5.00",
    );
    let mut case = Case::new(l);
    case.fx_rates = vec![usd_rate(date(2025, 3, 10), "5.19", "5.20")];
    let years = assess_foreign_years(&case.ctx(), 2026).unwrap();
    let y2025 = years.iter().find(|y| y.year == 2025).unwrap();
    assert_eq!(y2025.income_brl, d("520.00"));
    assert_eq!(y2025.losses_brl, d("2000.00"));
    assert_eq!(y2025.result_brl, d("-1480.00"));
    assert_eq!(y2025.tax_before_credit_brl, d("0"));
    assert_eq!(y2025.foreign_tax_paid_brl, d("155.70"));
    assert_eq!(y2025.foreign_tax_credit_brl, d("0"));
    assert_eq!(y2025.tax_brl, d("0"));
    assert_eq!(y2025.loss_after_brl, d("1480.00"));

    let y2026 = years.iter().find(|y| y.year == 2026).unwrap();
    assert_eq!(y2026.rule_set_id, "br-2026-07");
    assert_eq!(y2026.loss_before_brl, d("1480.00"));
    assert_eq!(y2026.loss_used_brl, d("1480.00"));
    assert_eq!(y2026.tax_base_brl, d("520.00"));
    assert_eq!(y2026.tax_brl, d("78.00"));
    assert_eq!(y2026.loss_after_brl, d("0"));
}

/// An opening loss balance of the year, and a dividend on a day without the buy rate.
///
/// - Opening balance of 2025: 300.00.
/// - Gain 1,050.00; dividend USD 100.00 at 5.20 = 520.00. Result 1,570.00; uses 300.00;
///   base 1,270.00 × 15% = 190.50.
/// - Withheld USD 10.00, without the buy rate of the day: the rate of the entry, 5.20, gives
///   52.00, within the limit of 78.00. Tax 138.50, flagged.
#[test]
fn foreign_opening_loss_and_missing_buy_rate() {
    let mut l = Ledger::default();
    l.trade_fx(
        FOREIGN_BROKER,
        date(2025, 1, 10),
        EntryType::Buy,
        US_STOCK,
        "10",
        "100.00",
        "5.00",
    );
    l.income_fx(
        FOREIGN_BROKER,
        date(2025, 3, 10),
        EntryType::Dividend,
        US_STOCK,
        "100.00",
        "10.00",
        "5.20",
    );
    l.trade_fx(
        FOREIGN_BROKER,
        date(2025, 6, 10),
        EntryType::Sell,
        US_STOCK,
        "10",
        "110.00",
        "5.50",
    );
    let mut case = Case::new(l);
    case.carryforwards = vec![LossCarryforward {
        category: TaxCategory::Foreign,
        period: Period::Year(2025),
        loss: d("300.00"),
    }];
    let years = assess_foreign_years(&case.ctx(), 2025).unwrap();
    let year = years.last().unwrap();
    assert_eq!(year.loss_before_brl, d("300.00"));
    assert_eq!(year.loss_used_brl, d("300.00"));
    assert_eq!(year.tax_base_brl, d("1270.00"));
    assert_eq!(year.tax_before_credit_brl, d("190.50"));
    assert_eq!(year.foreign_tax_credit_brl, d("52.00"));
    assert_eq!(year.tax_brl, d("138.50"));
    assert!(year.credits[0].fx_buy_rate_missing);
    assert!(has_code(&year.review_reasons, review::FX_BUY_RATE_MISSING));
}

/// There is no rule set before 2024.
#[test]
fn foreign_years_before_the_rules_are_refused() {
    let case = Case::new(Ledger::default());
    let err = assess_foreign_years(&case.ctx(), 2023).unwrap_err();
    assert!(matches!(err, TaxError::RulesUnavailable { .. }));
}

// ---------------------------------------------------------------------------------------
// Income and withholding
// ---------------------------------------------------------------------------------------

/// JCP: 15% withheld until 2025, 17.5% from 2026. Declared by the net value.
///
/// - 2025: gross 1,000.00, withheld 150.00: as expected.
/// - 2026: gross 1,000.00, withheld 150.00: expected 175.00, difference 25.00.
/// - 2026: gross 400.00, withheld 70.00: as expected.
#[test]
fn jcp_withholding_by_year() {
    let mut l = Ledger::default();
    l.income(
        BROKER,
        date(2025, 5, 10),
        EntryType::Jcp,
        STOCK_A,
        "1000.00",
        "150.00",
    );
    let wrong = l.income(
        BROKER,
        date(2026, 5, 10),
        EntryType::Jcp,
        STOCK_A,
        "1000.00",
        "150.00",
    );
    l.income(
        BROKER,
        date(2026, 8, 10),
        EntryType::Jcp,
        STOCK_A,
        "400.00",
        "70.00",
    );
    let case = Case::new(l);

    let y2025 = classify_income(&case.ctx(), 2025).unwrap();
    assert_eq!(y2025.items.len(), 1);
    assert_eq!(y2025.items[0].block, IncomeBlockKind::Exclusive);
    assert_eq!(y2025.items[0].line, "jcp");
    assert_eq!(y2025.items[0].gross_brl, d("1000.00"));
    assert_eq!(y2025.items[0].withheld_brl, d("150.00"));
    assert_eq!(y2025.items[0].net_brl, d("850.00"));
    assert!(y2025.withholding_checks.is_empty());

    let y2026 = classify_income(&case.ctx(), 2026).unwrap();
    assert_eq!(y2026.items.len(), 2);
    assert_eq!(y2026.withholding_checks.len(), 1);
    let check = &y2026.withholding_checks[0];
    assert_eq!(check.kind, "jcp");
    assert_eq!(check.entry_ids, [wrong]);
    assert_eq!(check.expected_brl, d("175.00"));
    assert_eq!(check.recorded_brl, d("150.00"));
    assert_eq!(check.difference_brl, d("25.00"));
}

/// Dividends: exempt. From 2026, more than R$ 50,000.00 in a month from the same company
/// asks for 10% of the total withheld.
///
/// - 2025: 60,000.00 in a month: no rule.
/// - 2026-03: 30,000.00 + 25,000.00 of the same share = 55,000.00: expected 5,500.00,
///   nothing recorded.
/// - 2026-03: 50,000.00 of another share: exactly the limit, nothing expected.
#[test]
fn dividends_above_the_monthly_threshold_from_2026() {
    let mut l = Ledger::default();
    l.income(
        BROKER,
        date(2025, 3, 5),
        EntryType::Dividend,
        STOCK_A,
        "60000.00",
        "0",
    );
    let first = l.income(
        BROKER,
        date(2026, 3, 5),
        EntryType::Dividend,
        STOCK_A,
        "30000.00",
        "0",
    );
    let second = l.income(
        BROKER_2,
        date(2026, 3, 20),
        EntryType::Dividend,
        STOCK_A,
        "25000.00",
        "0",
    );
    l.income(
        BROKER,
        date(2026, 3, 21),
        EntryType::Dividend,
        STOCK_B,
        "50000.00",
        "0",
    );
    let case = Case::new(l);

    let y2025 = classify_income(&case.ctx(), 2025).unwrap();
    assert!(y2025.withholding_checks.is_empty());
    assert_eq!(y2025.items[0].block, IncomeBlockKind::Exempt);
    assert_eq!(y2025.items[0].line, "stock_dividends");

    let y2026 = classify_income(&case.ctx(), 2026).unwrap();
    assert_eq!(y2026.withholding_checks.len(), 1);
    let check = &y2026.withholding_checks[0];
    assert_eq!(check.kind, "dividend_threshold");
    assert_eq!(check.entry_ids, [first, second]);
    assert_eq!(check.expected_brl, d("5500.00"));
    assert_eq!(check.recorded_brl, d("0"));
    assert_eq!(check.difference_brl, d("5500.00"));
}

/// The block of each kind of income.
///
/// - FII distribution of 100.00: exempt.
/// - ETF distribution of 200.00 with 30.00 withheld (15%): exclusive, net 170.00.
/// - ETF distribution of 100.00 with nothing withheld: expected 15.00.
/// - BDR dividend of 50.00: to be checked (Q-70).
/// - Lending fee of 10.00: exclusive and to be checked (Q-81).
/// - Come-cotas of 0.5 quota: listed.
/// - A dividend in a foreign account stays out: it belongs to the annual assessment abroad.
#[test]
fn income_goes_to_the_block_of_its_kind() {
    let mut l = Ledger::default();
    l.income(
        BROKER,
        date(2025, 2, 10),
        EntryType::FundDistribution,
        FII,
        "100.00",
        "0",
    );
    l.income(
        BROKER,
        date(2025, 2, 11),
        EntryType::FundDistribution,
        ETF,
        "200.00",
        "30.00",
    );
    let etf_unwithheld = l.income(
        BROKER,
        date(2025, 2, 12),
        EntryType::FundDistribution,
        ETF,
        "100.00",
        "0",
    );
    l.income(
        BROKER,
        date(2025, 2, 13),
        EntryType::Dividend,
        BDR,
        "50.00",
        "0",
    );
    l.income(
        BROKER,
        date(2025, 2, 14),
        EntryType::LendingFee,
        STOCK_A,
        "10.00",
        "0",
    );
    l.buy(BROKER, date(2025, 1, 10), FUND, "10", "100.00");
    l.income(
        BROKER,
        date(2025, 5, 30),
        EntryType::ComeCotas,
        FUND,
        "0",
        "0",
    );
    l.last_mut().quantity = Some(d("0.5"));
    l.income_fx(
        FOREIGN_BROKER,
        date(2025, 3, 10),
        EntryType::Dividend,
        US_STOCK,
        "100.00",
        "30.00",
        "5.20",
    );
    let case = Case::new(l);
    let income = classify_income(&case.ctx(), 2025).unwrap();

    let by_line: BTreeMap<&str, Vec<&pfip_tax::IncomeItem>> =
        income.items.iter().fold(BTreeMap::new(), |mut map, item| {
            map.entry(item.line.as_str()).or_default().push(item);
            map
        });
    assert_eq!(
        by_line["fii_distributions"][0].block,
        IncomeBlockKind::Exempt
    );
    assert!(by_line["fii_distributions"][0].note.is_some());
    assert_eq!(by_line["etf_distributions"].len(), 2);
    assert_eq!(
        by_line["etf_distributions"][0].block,
        IncomeBlockKind::Exclusive
    );
    assert_eq!(by_line["etf_distributions"][0].net_brl, d("170.00"));
    assert_eq!(by_line["bdr_dividends"][0].block, IncomeBlockKind::Review);
    assert_eq!(
        by_line["stock_lending"][0].block,
        IncomeBlockKind::Exclusive
    );
    assert!(by_line["stock_lending"][0].needs_review);
    assert_eq!(income.items.len(), 5);

    assert_eq!(income.withholding_checks.len(), 1);
    assert_eq!(income.withholding_checks[0].kind, "etf_distribution");
    assert_eq!(income.withholding_checks[0].entry_ids, [etf_unwithheld]);
    assert_eq!(income.withholding_checks[0].expected_brl, d("15.00"));

    assert_eq!(income.come_cotas.len(), 1);
    assert_eq!(income.come_cotas[0].quantity, d("0.5"));

    let questions: Vec<&str> = income
        .review_reasons
        .iter()
        .filter(|r| r.code == review::RULE_UNVERIFIED)
        .flat_map(|r| r.refers_to.iter().map(String::as_str))
        .collect();
    assert_eq!(questions, ["Q-70", "Q-81"]);
}

/// Fixed income: the gain of a redemption is taxed at source by the term of each lot.
///
/// - CDB: 1 unit bought at 1,000.00 on 2025-01-10, redeemed at 1,100.00 on 2025-05-10
///   (120 days): gain 100.00 × 22.5% = 22.50. Recorded 20.00: difference 2.50.
/// - LCI: gain of 50.00, exempt.
#[test]
fn fixed_income_redemption_by_the_term_of_the_lot() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2025, 1, 10), BANK_BOND, "1", "1000.00");
    l.buy(BROKER, date(2025, 1, 10), EXEMPT_BOND, "1", "1000.00");
    let cdb = l.redeem(BROKER, date(2025, 5, 10), BANK_BOND, "1", "1100.00");
    l.last_mut().tax_withheld = Some(d("20.00"));
    l.last_mut().net_amount = d("1080.00");
    l.redeem(BROKER, date(2025, 5, 12), EXEMPT_BOND, "1", "1050.00");
    let case = Case::new(l);
    let income = classify_income(&case.ctx(), 2025).unwrap();

    let fixed = income
        .items
        .iter()
        .find(|i| i.line == "fixed_income")
        .unwrap();
    assert_eq!(fixed.block, IncomeBlockKind::Exclusive);
    assert_eq!(fixed.gross_brl, d("100.00"));
    assert_eq!(fixed.withheld_brl, d("20.00"));
    assert_eq!(fixed.net_brl, d("80.00"));
    let exempt = income
        .items
        .iter()
        .find(|i| i.line == "exempt_bonds")
        .unwrap();
    assert_eq!(exempt.block, IncomeBlockKind::Exempt);
    assert_eq!(exempt.gross_brl, d("50.00"));

    assert_eq!(income.withholding_checks.len(), 1);
    let check = &income.withholding_checks[0];
    assert_eq!(check.kind, "fixed_income");
    assert_eq!(check.entry_ids, [cdb]);
    assert_eq!(check.expected_brl, d("22.50"));
    assert_eq!(check.recorded_brl, d("20.00"));
    assert_eq!(check.difference_brl, d("2.50"));
}

// ---------------------------------------------------------------------------------------
// Annual report
// ---------------------------------------------------------------------------------------

fn item(items: &[AssetItem], account: i64, asset: i64) -> &AssetItem {
    items
        .iter()
        .find(|i| i.account_id == account && i.asset_id == asset)
        .expect("asset item is listed")
}

fn extras() -> AnnualExtras {
    AnnualExtras {
        institutions: BTreeMap::from([
            (10, "Corretora Alfa S.A.".to_string()),
            (20, "Corretora Beta S.A.".to_string()),
        ]),
        ..AnnualExtras::default()
    }
}

/// "Bens e Direitos": one item per account and asset with a position on December 31 of
/// the year or of the year before, by acquisition cost.
///
/// - Share A: 100 at 10.00 at broker Alfa in 2024; 100 at 20.00 at broker Beta in 2025.
///   End of 2024: Alfa 100, cost 1,000.00. End of 2025: average price 15.00, so 1,500.00
///   in each account.
/// - Share B: 50 at 10.00 in 2024, all sold in 2025: only the first date, 500.00.
/// - ETF: 10 at 100.00 in 2025: only the second date, 1,000.00.
/// - Share abroad: 10 × USD 100.00 at 5.00 = 5,000.00.
/// - BTC: 0.5 at 100,000.00 = 50,000.00, group 08, code 01. ETH: code 02.
#[test]
fn assets_on_both_dates_on_one_date_and_in_two_accounts() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2024, 5, 10), STOCK_A, "100", "10.00");
    l.buy(BROKER, date(2024, 2, 1), STOCK_B, "50", "10.00");
    l.sell(BROKER, date(2025, 2, 10), STOCK_B, "50", "12.00");
    l.buy(BROKER_2, date(2025, 3, 10), STOCK_A, "100", "20.00");
    l.buy(BROKER, date(2025, 6, 2), ETF, "10", "100.00");
    l.trade_fx(
        FOREIGN_BROKER,
        date(2025, 1, 10),
        EntryType::Buy,
        US_STOCK,
        "10",
        "100.00",
        "5.00",
    );
    l.buy(CRYPTO_EXCHANGE, date(2025, 4, 1), BTC, "0.5", "100000.00");
    l.buy(CRYPTO_EXCHANGE, date(2025, 4, 1), ETH, "2", "10000.00");
    let case = Case::new(l);
    let report = annual_report(
        &case.ctx(),
        2025,
        &case.calendar,
        date(2026, 3, 1),
        &extras(),
    )
    .unwrap();
    assert_eq!(report.year, 2025);
    assert_eq!(report.assets.len(), 7);

    let alfa = item(&report.assets, BROKER, STOCK_A);
    assert_eq!(alfa.group, "03");
    assert_eq!(alfa.code, "01");
    assert_eq!(alfa.code_status, CodeStatus::SecondarySource);
    assert_eq!(alfa.institution, "Corretora Alfa S.A.");
    assert_eq!(alfa.quantity_start, d("100"));
    assert_eq!(alfa.cost_start_brl, d("1000.00"));
    assert_eq!(alfa.quantity_end, d("100"));
    assert_eq!(alfa.cost_end_brl, d("1500.00"));
    assert!(has_code(&alfa.review_reasons, review::CODE_UNVERIFIED));
    assert!(!has_code(
        &alfa.review_reasons,
        review::RULES_NOT_REVERIFIED
    ));

    let beta = item(&report.assets, BROKER_2, STOCK_A);
    assert_eq!(beta.quantity_start, d("0"));
    assert_eq!(beta.cost_start_brl, d("0"));
    assert_eq!(beta.quantity_end, d("100"));
    assert_eq!(beta.cost_end_brl, d("1500.00"));

    let sold = item(&report.assets, BROKER, STOCK_B);
    assert_eq!(sold.quantity_start, d("50"));
    assert_eq!(sold.cost_start_brl, d("500.00"));
    assert_eq!(sold.quantity_end, d("0"));
    assert_eq!(sold.cost_end_brl, d("0"));

    let etf = item(&report.assets, BROKER, ETF);
    assert_eq!((etf.group.as_str(), etf.code.as_str()), ("07", "06"));
    assert_eq!(etf.quantity_start, d("0"));
    assert_eq!(etf.cost_end_brl, d("1000.00"));

    let abroad = item(&report.assets, FOREIGN_BROKER, US_STOCK);
    assert_eq!((abroad.group.as_str(), abroad.code.as_str()), ("04", "99"));
    assert_eq!(abroad.code_status, CodeStatus::Divergent);
    assert_eq!(abroad.cost_end_brl, d("5000.00"));
    assert!(has_code(&abroad.review_reasons, review::CODE_UNVERIFIED));

    let btc = item(&report.assets, CRYPTO_EXCHANGE, BTC);
    assert_eq!((btc.group.as_str(), btc.code.as_str()), ("08", "01"));
    assert_eq!(btc.code_status, CodeStatus::Confirmed);
    assert_eq!(btc.cost_end_brl, d("50000.00"));
    assert!(btc.review_reasons.is_empty());
    let eth = item(&report.assets, CRYPTO_EXCHANGE, ETH);
    assert_eq!((eth.group.as_str(), eth.code.as_str()), ("08", "02"));

    // The codes of the 2027 program were not published: every code of 2026 is flagged.
    let report = annual_report(
        &case.ctx(),
        2026,
        &case.calendar,
        date(2026, 12, 9),
        &extras(),
    )
    .unwrap();
    let btc = item(&report.assets, CRYPTO_EXCHANGE, BTC);
    assert!(has_code(&btc.review_reasons, review::RULES_NOT_REVERIFIED));
    assert_eq!(btc.quantity_start, d("0.5"));
    assert_eq!(btc.quantity_end, d("0.5"));
}

/// Cash and a VGBL pension come with declared values.
///
/// - Cash: 2,000.00 and 3,500.00, group 06, code 01, confirmed.
/// - Pension (balance account): premiums of 10,000.00 in 2024 and 5,000.00 in 2025.
///   12/31/2024: 10,000.00. 12/31/2025: 15,000.00. Group 99, code 06.
#[test]
fn cash_and_pension_come_from_declared_values() {
    let mut l = Ledger::default();
    for (on, amount) in [
        (date(2024, 3, 1), "10000.00"),
        (date(2025, 3, 1), "5000.00"),
    ] {
        let id = l.income(PENSION, on, EntryType::Deposit, FUND, amount, "0");
        let entry = l.entries.iter_mut().find(|e| e.id == id).unwrap();
        entry.asset_id = None;
        entry.gross_amount = None;
        entry.tax_withheld = None;
    }
    let case = Case::new(l);
    let mut extras = extras();
    extras.declared = vec![DeclaredValue {
        account_id: BROKER,
        asset_id: FUND,
        kind: pfip_domain::AssetKind::Cash,
        asset: "Saldo em conta".to_string(),
        value_start_brl: Some(d("2000.00")),
        value_end_brl: Some(d("3500.00")),
    }];
    extras.pension_accounts = vec![PENSION];
    let report =
        annual_report(&case.ctx(), 2025, &case.calendar, date(2026, 3, 1), &extras).unwrap();
    assert_eq!(report.assets.len(), 2);
    let cash = item(&report.assets, BROKER, FUND);
    assert_eq!((cash.group.as_str(), cash.code.as_str()), ("06", "01"));
    assert_eq!(cash.cost_start_brl, d("2000.00"));
    assert_eq!(cash.cost_end_brl, d("3500.00"));
    assert!(cash.review_reasons.is_empty());

    let pension = report
        .assets
        .iter()
        .find(|i| i.account_id == PENSION)
        .unwrap();
    assert_eq!(
        (pension.group.as_str(), pension.code.as_str()),
        ("99", "06")
    );
    assert_eq!(pension.cost_start_brl, d("10000.00"));
    assert_eq!(pension.cost_end_brl, d("15000.00"));
    assert!(pension.note.as_deref().unwrap().contains("VGBL"));
}

/// The blocks of a year add up.
///
/// - January: share sale of 15,000.00 with gain of 5,000.00: exempt.
/// - February: ETF loss of 1,000.00.
/// - March: ETF gain of 3,000.00. Uses 1,000.00; base 2,000.00; tax 300.00. IRRF recorded
///   0.50 abates it: 299.50 to pay, paid in April.
/// - June: crypto sale of 48,000.00 with gain of 8,000.00: tax 1,200.00, not paid.
/// - November: FII loss of 400.00: balance to offset on December 31.
/// - Dividends of 300.00 (exempt); JCP of 1,000.00 gross with 150.00 withheld (exclusive,
///   850.00 net).
///
/// Exempt income: 300.00 + 5,000.00 = 5,300.00. Exclusive: 850.00.
#[test]
fn blocks_of_the_year_add_up() {
    let mut l = Ledger::default();
    l.buy(BROKER, date(2024, 12, 2), STOCK_A, "1000", "10.00");
    l.buy(BROKER, date(2024, 12, 2), ETF, "100", "100.00");
    l.buy(BROKER, date(2024, 12, 2), FII, "10", "100.00");
    l.buy(CRYPTO_EXCHANGE, date(2024, 12, 2), BTC, "1", "100000.00");
    l.sell(BROKER, date(2025, 1, 15), STOCK_A, "1000", "15.00");
    l.sell(BROKER, date(2025, 2, 10), ETF, "50", "80.00");
    l.sell_with_irrf(BROKER, date(2025, 3, 10), ETF, "50", "160.00", "0.50");
    l.sell(CRYPTO_EXCHANGE, date(2025, 6, 10), BTC, "0.4", "120000.00");
    l.sell(BROKER, date(2025, 11, 10), FII, "10", "60.00");
    l.income(
        BROKER,
        date(2025, 4, 10),
        EntryType::Dividend,
        STOCK_A,
        "300.00",
        "0",
    );
    l.income(
        BROKER,
        date(2025, 5, 10),
        EntryType::Jcp,
        STOCK_A,
        "1000.00",
        "150.00",
    );
    let mut case = Case::new(l);
    case.payments = vec![TaxPayment {
        id: 1,
        period: Month::parse("2025-03").unwrap(),
        tax: DarfTax::Exchange,
        revenue_code: "6015".to_string(),
        amount: d("299.50"),
        paid_on: date(2025, 4, 30),
    }];
    let report = annual_report(
        &case.ctx(),
        2025,
        &case.calendar,
        date(2026, 3, 1),
        &extras(),
    )
    .unwrap();

    assert_eq!(report.rule_set_id, "br-2024-01");
    assert_eq!(report.exempt_income.total_brl, d("5300.00"));
    let exempt_lines: Vec<(&str, rust_decimal::Decimal)> = report
        .exempt_income
        .items
        .iter()
        .map(|i| (i.line.as_str(), i.amount_brl))
        .collect();
    assert_eq!(
        exempt_lines,
        [
            ("stock_dividends", d("300.00")),
            ("stock_gains_exempt", d("5000.00")),
        ]
    );
    assert_eq!(report.exclusive_income.total_brl, d("850.00"));
    assert_eq!(report.exclusive_income.items[0].line, "jcp");
    assert_eq!(report.exclusive_income.items[0].withheld_brl, d("150.00"));
    assert!(report.review_income.items.is_empty());

    assert_eq!(report.variable_income.len(), 12);
    let march = &report.variable_income[2];
    assert_eq!(march.month, Month::parse("2025-03").unwrap());
    let common = march
        .categories
        .iter()
        .find(|c| c.category == TaxCategory::ExchangeCommon)
        .unwrap();
    assert_eq!(common.result_brl, d("3000.00"));
    assert_eq!(common.loss_used_brl, d("1000.00"));
    assert_eq!(common.tax_base_brl, d("2000.00"));
    assert_eq!(common.tax_brl, d("300.00"));
    assert_eq!(march.irrf_recorded_brl, d("0.50"));
    assert_eq!(march.irrf_used_brl, d("0.50"));
    assert_eq!(march.tax_due_brl, d("299.50"));
    assert_eq!(march.paid_brl, d("299.50"));

    assert_eq!(report.crypto.len(), 12);
    let june = &report.crypto[5];
    assert_eq!(june.sales_total_brl, d("48000.00"));
    assert_eq!(june.tax_brl, d("1200.00"));
    assert_eq!(june.paid_brl, d("0"));

    let balances: Vec<(TaxCategory, rust_decimal::Decimal)> = report
        .loss_balances
        .iter()
        .map(|b| (b.category, b.loss_brl))
        .collect();
    assert_eq!(
        balances,
        [
            (TaxCategory::ExchangeCommon, d("0")),
            (TaxCategory::DayTrade, d("0")),
            (TaxCategory::FiiFiagro, d("400.00")),
            (TaxCategory::Foreign, d("0")),
        ]
    );
    assert_eq!(report.irrf_unused_brl, d("0"));
    assert_eq!(report.foreign.year, 2025);
    assert_eq!(report.foreign.tax_brl, d("0"));

    // Components of the minimum tax, without calculation: dividends 300.00, JCP 1,000.00,
    // net result of the exchange 5,000.00 - 1,000.00 + 3,000.00 - 400.00 = 6,600.00.
    let minimum = &report.minimum_tax_components;
    assert_eq!(minimum.dividends_brl, d("300.00"));
    assert_eq!(minimum.jcp_brl, d("1000.00"));
    assert_eq!(minimum.exchange_net_result_brl, d("6600.00"));
    assert_eq!(minimum.foreign_result_brl, d("0"));
    assert_eq!(minimum.dividend_tax_withheld_brl, d("0"));
}

/// A year before the first rule set is refused.
#[test]
fn annual_report_before_the_rules_is_refused() {
    let case = Case::new(Ledger::default());
    let err = annual_report(
        &case.ctx(),
        2023,
        &case.calendar,
        date(2026, 3, 1),
        &extras(),
    )
    .unwrap_err();
    assert!(matches!(err, TaxError::RulesUnavailable { .. }));
}

/// Declared result of a balance-tracked account: what it gained beyond the deposits.
///
/// From 10,000.00 to 12,500.00 with net deposits of 1,500.00: result 1,000.00.
/// From 10,000.00 to 9,000.00 with net withdrawals of 500.00: result -500.00.
#[test]
fn declared_result_of_a_balance_account() {
    assert_eq!(
        balance_account_result(d("10000.00"), d("12500.00"), d("1500.00")),
        d("1000.00")
    );
    assert_eq!(
        balance_account_result(d("10000.00"), d("9000.00"), d("-500.00")),
        d("-500.00")
    );
}
