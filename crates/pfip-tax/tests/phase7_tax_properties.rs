//! Phase 7 property tests of the tax assessment
//! (`docs/roadmap/especificacoes/fase-7-impostos.md`, section 5).

mod common;

use common::*;
use jiff::civil::{Date, date};
use pfip_tax::{
    DarfStatus, Month, SaleRequest, TaxCategory, assess_months, derive_darfs, estimate_sale,
    truncate_cents,
};
use proptest::prelude::*;
use rust_decimal::Decimal;

/// One generated operation: month and day of 2025, asset, buy or sell, quantity and price
/// in cents.
#[derive(Debug, Clone)]
struct Op {
    month: i8,
    day: i8,
    asset: i64,
    buy: bool,
    quantity: u32,
    price_cents: u32,
}

fn op_strategy() -> impl Strategy<Value = Op> {
    (
        1i8..=12,
        1i8..=28,
        prop::sample::select(vec![STOCK_A, STOCK_B, ETF, FII, FIAGRO, BTC]),
        any::<bool>(),
        1u32..=400,
        100u32..=30_000,
    )
        .prop_map(|(month, day, asset, buy, quantity, price_cents)| Op {
            month,
            day,
            asset,
            buy,
            quantity,
            price_cents,
        })
}

/// Turns the generated operations into a ledger that never sells more than it holds.
fn ledger_of(ops: &[Op]) -> Ledger {
    let mut ordered: Vec<&Op> = ops.iter().collect();
    // Purchases first within a day, as the ledger orders them.
    ordered.sort_by_key(|op| (op.month, op.day, !op.buy));
    let mut held: std::collections::BTreeMap<i64, u32> = std::collections::BTreeMap::new();
    let mut ledger = Ledger::default();
    for op in ordered {
        let account = if op.asset == BTC {
            CRYPTO_EXCHANGE
        } else {
            BROKER
        };
        let on = date(2025, op.month, op.day);
        let price = Decimal::new(i64::from(op.price_cents), 2).to_string();
        let position = held.entry(op.asset).or_default();
        if op.buy {
            *position += op.quantity;
            ledger.buy(account, on, op.asset, &op.quantity.to_string(), &price);
        } else {
            let quantity = op.quantity.min(*position);
            if quantity == 0 {
                continue;
            }
            *position -= quantity;
            ledger.sell(account, on, op.asset, &quantity.to_string(), &price);
        }
    }
    ledger
}

fn december() -> Month {
    Month::parse("2025-12").unwrap()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Assessing again gives the same result, whatever the order the entries are stored in.
    #[test]
    fn prop_reassessing_gives_the_same_result(ops in prop::collection::vec(op_strategy(), 0..40)) {
        let case = Case::new(ledger_of(&ops));
        let first = assess_months(&case.ctx(), december()).unwrap();
        let second = assess_months(&case.ctx(), december()).unwrap();
        prop_assert_eq!(&first, &second);

        let mut reversed = ledger_of(&ops);
        reversed.entries.reverse();
        let reversed_case = Case::new(reversed);
        let third = assess_months(&reversed_case.ctx(), december()).unwrap();
        prop_assert_eq!(&first, &third);
    }

    /// The loss balance is never negative, the base is never negative, and the tax is the
    /// base times the rate with the fractions of a cent dropped.
    #[test]
    fn prop_loss_balance_and_tax_are_consistent(ops in prop::collection::vec(op_strategy(), 0..40)) {
        let case = Case::new(ledger_of(&ops));
        let months = assess_months(&case.ctx(), december()).unwrap();
        for pair in months.windows(2) {
            for category in TaxCategory::EXCHANGE {
                // What a month leaves is what the next one starts with.
                prop_assert_eq!(
                    pair[0].category(category).loss_after_brl,
                    pair[1].category(category).loss_before_brl
                );
            }
        }
        for month in &months {
            for category in &month.categories {
                prop_assert!(category.loss_before_brl >= Decimal::ZERO);
                prop_assert!(category.loss_after_brl >= Decimal::ZERO);
                prop_assert!(category.loss_used_brl >= Decimal::ZERO);
                prop_assert!(category.loss_used_brl <= category.loss_before_brl);
                prop_assert!(category.tax_base_brl >= Decimal::ZERO);
                prop_assert!(category.exempt_gain_brl >= Decimal::ZERO);
                let exact = category.tax_base_brl * category.rate_pct / Decimal::ONE_HUNDRED;
                prop_assert_eq!(category.tax_brl, truncate_cents(exact));
            }
            prop_assert!(month.irrf.balance_after_brl >= Decimal::ZERO);
            prop_assert!(month.exchange_tax_due_brl >= Decimal::ZERO);
        }
    }

    /// The day-trade result plus the result of the common operations is the total result
    /// of the sales: nothing is lost or counted twice when a sale is split.
    #[test]
    fn prop_day_trade_plus_common_is_the_total_of_the_sales(ops in prop::collection::vec(op_strategy(), 0..40)) {
        let case = Case::new(ledger_of(&ops));
        let months = assess_months(&case.ctx(), december()).unwrap();
        let from_categories: Decimal = months
            .iter()
            .flat_map(|m| m.categories.iter())
            .map(|c| c.result_brl)
            .sum();
        let from_operations: Decimal = months
            .iter()
            .flat_map(|m| m.operations.iter())
            .map(|op| op.result_brl)
            .sum();
        let from_gains: Decimal = case.gains.iter().map(|g| g.amount_brl).sum();
        // An average price can have more digits than a decimal holds, so the order of the
        // sums changes the last digits: compare far above that and far below a cent.
        let tolerance = Decimal::new(1, 9);
        prop_assert!((from_categories - from_operations).abs() < tolerance);
        prop_assert!((from_operations - from_gains).abs() < tolerance);

        let sold: Decimal = months
            .iter()
            .flat_map(|m| m.operations.iter())
            .map(|op| op.sale_brl)
            .sum();
        let sold_in_ledger: Decimal = case
            .entries
            .iter()
            .filter(|e| e.entry_type == pfip_domain::EntryType::Sell)
            .map(|e| e.gross_amount.unwrap())
            .sum();
        prop_assert_eq!(sold, sold_in_ledger);
    }

    /// DARFs: the total is the tax of the period plus what was carried, a DARF below the
    /// minimum is waived, and the tax of the year is either in a DARF to pay or still
    /// being carried.
    #[test]
    fn prop_darfs_carry_every_cent(ops in prop::collection::vec(op_strategy(), 0..40)) {
        let case = Case::new(ledger_of(&ops));
        let months = assess_months(&case.ctx(), december()).unwrap();
        let darfs = derive_darfs(&case.ctx(), &months, &case.calendar, date(2026, 6, 1));
        let minimum = Decimal::new(1000, 2);
        let mut due = Decimal::ZERO;
        for darf in &darfs {
            prop_assert_eq!(darf.total_brl, darf.amount_brl + darf.carried_in_brl);
            prop_assert!(darf.paid_brl.is_zero());
            match darf.status {
                DarfStatus::Waived => prop_assert!(darf.total_brl < minimum),
                DarfStatus::Due => {
                    prop_assert!(darf.total_brl >= minimum);
                    prop_assert_eq!(darf.balance_brl, darf.total_brl);
                    prop_assert!(darf.overdue);
                    due += darf.total_brl;
                }
                DarfStatus::Paid => prop_assert!(false, "nothing was paid"),
            }
        }
        let assessed: Decimal = months
            .iter()
            .map(|m| m.exchange_tax_due_brl + m.crypto_tax_due_brl)
            .sum();
        // What is not in a DARF to pay is below the minimum of each of the two taxes.
        prop_assert!(due <= assessed);
        prop_assert!(assessed - due < minimum * Decimal::TWO);
    }

    /// The estimate of a sale of nothing is zero, whatever the ledger.
    #[test]
    fn prop_estimate_of_nothing_is_zero(ops in prop::collection::vec(op_strategy(), 0..25), price_cents in 100u32..=30_000) {
        let case = Case::new(ledger_of(&ops));
        let on: Date = date(2025, 12, 30);
        for (account, asset) in [(BROKER, STOCK_A), (BROKER, ETF), (BROKER, FII), (CRYPTO_EXCHANGE, BTC)] {
            let estimate = estimate_sale(
                &case.ctx(),
                &SaleRequest {
                    asset_id: asset,
                    account_id: account,
                    quantity: Decimal::ZERO,
                    unit_price: Decimal::new(i64::from(price_cents), 2),
                    fx_rate: None,
                    date: on,
                },
            )
            .unwrap();
            prop_assert!(estimate.tax_brl.is_zero());
            prop_assert!(estimate.gain_brl.is_zero());
            prop_assert!(estimate.sale_brl.is_zero());
            prop_assert!(estimate.loss_used_brl.is_zero());
        }
    }
}
