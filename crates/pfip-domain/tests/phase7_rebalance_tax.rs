//! Phase 7 hand-checked cases (written before the implementation): the estimated tax in the
//! rebalance simulation (`docs/dominio/alocacao.md`, "Simulação de rebalanceamento";
//! `docs/roadmap/especificacoes/fase-7-impostos.md`, section 2.12).
//!
//! The purchases shrink in proportion so that what is bought is what is sold less the tax.

use std::collections::BTreeMap;

use rust_decimal::Decimal;

use pfip_domain::{
    BandType, ClassHoldingValue, PolicyTargetInput, RebalanceMode, apply_rebalance_tax,
    simulate_rebalance, split_class_sale,
};

fn dec(s: &str) -> Decimal {
    Decimal::from_str_exact(s).expect("valid decimal literal")
}

/// Estimated tax by allocation class.
fn taxes(items: &[(i64, &str)]) -> BTreeMap<i64, Decimal> {
    items.iter().map(|(id, tax)| (*id, dec(tax))).collect()
}

fn target(id: i64, code: &str, pct: &str) -> PolicyTargetInput {
    PolicyTargetInput {
        allocation_class_id: id,
        class_code: code.to_string(),
        class_name: code.to_string(),
        target_pct: dec(pct),
        band_pct: dec("5"),
    }
}

fn holding(id: i64, code: &str, value: &str) -> ClassHoldingValue {
    ClassHoldingValue {
        allocation_class_id: id,
        class_code: code.to_string(),
        class_name: code.to_string(),
        value_brl: dec(value),
        sellable_value_brl: dec(value),
    }
}

#[test]
fn the_tax_comes_out_of_the_purchase() {
    // 6.000 / 4.000 with a 50/50 target: sell 1.000 of A and buy 1.000 of B.
    let mut sim = simulate_rebalance(
        &[target(1, "a", "50"), target(2, "b", "50")],
        &[holding(1, "a", "6000"), holding(2, "b", "4000")],
        BandType::Absolute,
        RebalanceMode::ToTarget,
        None,
    )
    .unwrap();
    assert_eq!(sim.total_sell_brl, dec("1000.00"));
    assert_eq!(sim.total_buy_brl, dec("1000.00"));

    // Tax of 150: 1.000 - 150 = 850 to buy.
    // After: A = 5.000, B = 4.850, total = 9.850.
    // A = 5.000 / 9.850 = 50,7614% -> 50,76 (+0,76); B = 49,2386% -> 49,24 (-0,76).
    apply_rebalance_tax(&mut sim, &taxes(&[(1, "150")]));
    assert_eq!(sim.estimated_tax_brl, dec("150.00"));
    assert_eq!(sim.classes[0].estimated_tax_brl, dec("150.00"));
    assert_eq!(sim.classes[1].estimated_tax_brl, dec("0.00"));
    assert_eq!(sim.total_sell_brl, dec("1000.00"));
    assert_eq!(sim.total_buy_brl, dec("850.00"));
    assert_eq!(sim.classes[0].sell_amount_brl, dec("1000.00"));
    assert_eq!(sim.classes[1].buy_amount_brl, dec("850.00"));
    assert_eq!(sim.classes[0].pct_after, dec("50.76"));
    assert_eq!(sim.classes[1].pct_after, dec("49.24"));
    assert_eq!(sim.classes[0].deviation_after_pct, dec("0.76"));
    assert_eq!(sim.classes[1].deviation_after_pct, dec("-0.76"));
    assert_eq!(sim.total_abs_deviation_after_pct, dec("1.52"));
    // What came before the trade does not change.
    assert_eq!(sim.investable_total_brl, dec("10000.00"));
    assert_eq!(sim.total_abs_deviation_before_pct, dec("20.00"));
}

#[test]
fn the_purchases_shrink_in_proportion() {
    // 7.000 / 2.000 / 1.000 with targets 40 / 40 / 20: sell 3.000 of A, buy 2.000 of B
    // and 1.000 of C.
    let mut sim = simulate_rebalance(
        &[
            target(1, "a", "40"),
            target(2, "b", "40"),
            target(3, "c", "20"),
        ],
        &[
            holding(1, "a", "7000"),
            holding(2, "b", "2000"),
            holding(3, "c", "1000"),
        ],
        BandType::Absolute,
        RebalanceMode::ToTarget,
        None,
    )
    .unwrap();
    assert_eq!(sim.classes[1].buy_amount_brl, dec("2000.00"));
    assert_eq!(sim.classes[2].buy_amount_brl, dec("1000.00"));

    // Tax of 300: 2.700 to buy, two thirds in B (1.800) and one third in C (900).
    // After: A = 4.000, B = 3.800, C = 1.900, total = 9.700.
    // A = 41,2371% -> 41,24 (+1,24); B = 39,1753% -> 39,18 (-0,82); C = 19,5876% -> 19,59 (-0,41).
    apply_rebalance_tax(&mut sim, &taxes(&[(1, "300")]));
    assert_eq!(sim.estimated_tax_brl, dec("300.00"));
    assert_eq!(sim.total_buy_brl, dec("2700.00"));
    assert_eq!(sim.classes[1].buy_amount_brl, dec("1800.00"));
    assert_eq!(sim.classes[2].buy_amount_brl, dec("900.00"));
    assert_eq!(sim.classes[0].pct_after, dec("41.24"));
    assert_eq!(sim.classes[1].pct_after, dec("39.18"));
    assert_eq!(sim.classes[2].pct_after, dec("19.59"));
    assert_eq!(sim.classes[0].deviation_after_pct, dec("1.24"));
    assert_eq!(sim.classes[1].deviation_after_pct, dec("-0.82"));
    assert_eq!(sim.classes[2].deviation_after_pct, dec("-0.41"));
    assert_eq!(sim.total_abs_deviation_after_pct, dec("2.47"));
}

#[test]
fn no_tax_changes_nothing() {
    let simulate = || {
        simulate_rebalance(
            &[target(1, "a", "50"), target(2, "b", "50")],
            &[holding(1, "a", "6000"), holding(2, "b", "4000")],
            BandType::Absolute,
            RebalanceMode::ToTarget,
            None,
        )
        .unwrap()
    };
    let mut sim = simulate();
    apply_rebalance_tax(&mut sim, &BTreeMap::new());
    assert_eq!(sim, simulate());
    apply_rebalance_tax(&mut sim, &taxes(&[(1, "0")]));
    assert_eq!(sim, simulate());

    // Nothing to sell: nothing to tax.
    let balanced = || {
        simulate_rebalance(
            &[target(1, "a", "50"), target(2, "b", "50")],
            &[holding(1, "a", "5000"), holding(2, "b", "5000")],
            BandType::Absolute,
            RebalanceMode::ToTarget,
            None,
        )
        .unwrap()
    };
    let mut sim = balanced();
    apply_rebalance_tax(&mut sim, &taxes(&[(1, "10")]));
    assert_eq!(sim, balanced());
}

#[test]
fn a_tax_above_the_sale_leaves_nothing_to_buy() {
    let mut sim = simulate_rebalance(
        &[target(1, "a", "50"), target(2, "b", "50")],
        &[holding(1, "a", "6000"), holding(2, "b", "4000")],
        BandType::Absolute,
        RebalanceMode::ToTarget,
        None,
    )
    .unwrap();
    // Sale of 1.000 with a tax of 1.200: nothing is bought, and never a negative purchase.
    apply_rebalance_tax(&mut sim, &taxes(&[(1, "1200")]));
    assert_eq!(sim.estimated_tax_brl, dec("1200.00"));
    assert_eq!(sim.total_buy_brl, dec("0.00"));
    assert_eq!(sim.classes[1].buy_amount_brl, dec("0.00"));
}

#[test]
fn the_class_taxes_add_up_to_the_total_to_the_cent() {
    // 5.000 / 4.000 / 1.000 with targets 30 / 30 / 40: sell 2.000 of A and 1.000 of B, buy
    // 3.000 of C.
    let mut sim = simulate_rebalance(
        &[
            target(1, "a", "30"),
            target(2, "b", "30"),
            target(3, "c", "40"),
        ],
        &[
            holding(1, "a", "5000"),
            holding(2, "b", "4000"),
            holding(3, "c", "1000"),
        ],
        BandType::Absolute,
        RebalanceMode::ToTarget,
        None,
    )
    .unwrap();
    assert_eq!(sim.total_sell_brl, dec("3000.00"));

    // 10,005 + 20,005 = 30,01. Half-even gives 10,00 and 20,00, which add up to 30,00. The
    // cent that is left goes to the larger remainder and, on a tie, to the larger tax: B.
    apply_rebalance_tax(&mut sim, &taxes(&[(1, "10.005"), (2, "20.005")]));
    assert_eq!(sim.estimated_tax_brl, dec("30.01"));
    assert_eq!(sim.classes[0].estimated_tax_brl, dec("10.00"));
    assert_eq!(sim.classes[1].estimated_tax_brl, dec("20.01"));
    assert_eq!(sim.classes[2].estimated_tax_brl, dec("0.00"));
    // 3.000 - 30,01 = 2.969,99 to buy.
    assert_eq!(sim.total_buy_brl, dec("2969.99"));
    assert_eq!(sim.classes[2].buy_amount_brl, dec("2969.99"));
}

#[test]
fn a_class_sale_is_split_by_the_value_of_each_position() {
    // 1.000 to sell among positions worth 3.000 and 1.000: three quarters and one quarter.
    assert_eq!(
        split_class_sale(dec("1000"), &[dec("3000"), dec("1000")]),
        vec![dec("750.00"), dec("250.00")]
    );
    // 100 among three equal positions: 33,33 each and one cent left, to the first.
    assert_eq!(
        split_class_sale(dec("100"), &[dec("500"), dec("500"), dec("500")]),
        vec![dec("33.34"), dec("33.33"), dec("33.33")]
    );
    // A position without value takes nothing; nothing to sell gives zeros.
    assert_eq!(
        split_class_sale(dec("100"), &[dec("0"), dec("400")]),
        vec![dec("0.00"), dec("100.00")]
    );
    assert_eq!(
        split_class_sale(dec("0"), &[dec("300"), dec("400")]),
        vec![dec("0.00"), dec("0.00")]
    );
    assert_eq!(split_class_sale(dec("100"), &[]), Vec::<Decimal>::new());
}
