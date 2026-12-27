//! Phase 9 hand-checked cases of the comparison by precision between the quantity an
//! institution reports through the Open Finance and the ledger quantity
//! (`docs/roadmap/especificacoes/fase-9-open-finance.md`, section 2.14).
//!
//! Every expected number was worked out by hand before the implementation. All values are
//! fictitious.

use std::collections::{BTreeMap, BTreeSet};

use pfip_domain::{
    ChainReadingInput, QuantityComparison, WalletStatus, institution_is_finer, precision_match,
    reconcile, reconcile_with,
};
use rust_decimal::Decimal;

const BOND: i64 = 70;

fn d(s: &str) -> Decimal {
    Decimal::from_str_exact(s).expect("valid test decimal")
}

fn status(institution: &str, ledger: &str, comparison: QuantityComparison) -> WalletStatus {
    let readings = [ChainReadingInput {
        asset_id: BOND,
        network: "pluggy".to_string(),
        quantity: d(institution),
    }];
    let ledger = BTreeMap::from([(BOND, d(ledger))]);
    let tracked = BTreeSet::from([BOND]);
    let result = reconcile_with(&readings, &[], &ledger, &tracked, Decimal::ZERO, comparison);
    assert_eq!(result.len(), 1);
    result[0].status
}

// --- The table of section 2.14 ---

#[test]
fn rounded_by_the_institution_matches() {
    // 1 and 5 places: |10.5 − 10.49601| = 0.00399 < 0.1.
    assert!(precision_match(d("10.5"), d("10.49601")));
    assert!(!institution_is_finer(d("10.5"), d("10.49601")));
}

#[test]
fn truncated_by_the_institution_matches() {
    // 4 and 8 places: |250.1234 − 250.12346789| = 0.00006789 < 0.0001.
    assert!(precision_match(d("250.1234"), d("250.12346789")));
}

#[test]
fn finer_institution_matches_and_is_finer() {
    // 8 and 2 places: |3.12345678 − 3.12| = 0.00345678 < 0.01.
    assert!(precision_match(d("3.12345678"), d("3.12")));
    assert!(institution_is_finer(d("3.12345678"), d("3.12")));
}

#[test]
fn difference_of_more_than_one_unit_of_the_last_place_does_not_match() {
    // 1 and 2 places: |10.5 − 10.38| = 0.12, not below 0.1.
    assert!(!precision_match(d("10.5"), d("10.38")));
    // 2 and 3 places: |0.35 − 0.361| = 0.011, not below 0.01.
    assert!(!precision_match(d("0.35"), d("0.361")));
}

#[test]
fn same_number_of_places_is_exact() {
    assert!(!precision_match(d("5.25"), d("5.24")));
}

#[test]
fn whole_quantity_on_either_side_is_exact() {
    assert!(!precision_match(d("81"), d("81.4")));
    assert!(!precision_match(d("81.4"), d("81")));
}

// --- Edges worked out by hand ---

#[test]
fn trailing_zeros_do_not_count_as_places() {
    // `12.50` has one place: |12.50 − 12.49601| = 0.00399 < 0.1.
    assert!(precision_match(d("12.50"), d("12.49601")));
    // `81.00` is whole: exact.
    assert!(!precision_match(d("81.00"), d("81.4")));
    // `3.1200` has two places, like the ledger's 3.12: nothing finer.
    assert!(!institution_is_finer(d("3.1200"), d("3.12")));
    // `10.40` is `10.4`, with as many places as `10.5`: exact.
    assert!(!precision_match(d("10.5"), d("10.40")));
}

#[test]
fn difference_just_below_one_unit_matches() {
    // 1 and 3 places: |10.5 − 10.401| = 0.099 < 0.1.
    assert!(precision_match(d("10.5"), d("10.401")));
}

#[test]
fn equal_quantities_are_not_a_precision_match() {
    // Equal quantities need no rule: the exact comparison already matches them.
    assert!(!precision_match(d("3.12"), d("3.12")));
    assert!(!precision_match(d("3.12"), d("3.1200")));
}

// --- The reconciliation ---

#[test]
fn reconciliation_by_precision_marks_match() {
    assert_eq!(
        status("10.5", "10.49601", QuantityComparison::InstitutionPrecision),
        WalletStatus::Match
    );
    assert_eq!(
        status(
            "3.12345678",
            "3.12",
            QuantityComparison::InstitutionPrecision
        ),
        WalletStatus::Match
    );
}

#[test]
fn reconciliation_by_precision_keeps_real_differences() {
    assert_eq!(
        status("10.5", "10.38", QuantityComparison::InstitutionPrecision),
        WalletStatus::Mismatch
    );
    assert_eq!(
        status("5.25", "5.24", QuantityComparison::InstitutionPrecision),
        WalletStatus::Mismatch
    );
    assert_eq!(
        status("81", "81.4", QuantityComparison::InstitutionPrecision),
        WalletStatus::Mismatch
    );
}

#[test]
fn exact_reconciliation_is_unchanged() {
    // Phase 8 (wallets and the Coinbase): the network reports the exact quantity.
    assert_eq!(
        status("10.5", "10.49601", QuantityComparison::Exact),
        WalletStatus::Mismatch
    );
    let readings = [ChainReadingInput {
        asset_id: BOND,
        network: "ethereum".to_string(),
        quantity: d("10.5"),
    }];
    let ledger = BTreeMap::from([(BOND, d("10.49601"))]);
    let tracked = BTreeSet::from([BOND]);
    let result = reconcile(&readings, &[], &ledger, &tracked, Decimal::ZERO);
    assert_eq!(result[0].status, WalletStatus::Mismatch);
}

#[test]
fn not_in_ledger_and_not_on_chain_are_unchanged() {
    // A zero side is whole: the precision rule never turns it into `match`.
    assert_eq!(
        status("0.004", "0", QuantityComparison::InstitutionPrecision),
        WalletStatus::NotInLedger
    );
    assert_eq!(
        status("0", "0.004", QuantityComparison::InstitutionPrecision),
        WalletStatus::NotOnChain
    );
}
