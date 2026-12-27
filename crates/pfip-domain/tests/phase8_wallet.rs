//! Phase 8 hand-checked cases of the reconciliation between the balances read from the
//! network and the ledger positions
//! (`docs/roadmap/especificacoes/fase-8-conexoes-automaticas.md`, section 2.4).
//!
//! Every expected number was worked out by hand before the implementation. All values are
//! fictitious.

use std::collections::{BTreeMap, BTreeSet};

use pfip_domain::{
    AssetReconciliation, ChainReadingInput, NetworkQuantity, UnreadableInput, WalletStatus,
    reconcile,
};
use proptest::prelude::*;
use rust_decimal::Decimal;

const ETH: i64 = 40;
const USDC: i64 = 41;
const BTC: i64 = 42;
const SOL: i64 = 43;
const OLD: i64 = 44;

fn d(s: &str) -> Decimal {
    Decimal::from_str_exact(s).expect("valid test decimal")
}

fn read(asset_id: i64, network: &str, quantity: &str) -> ChainReadingInput {
    ChainReadingInput {
        asset_id,
        network: network.to_string(),
        quantity: d(quantity),
    }
}

fn failed(asset_id: i64, network: &str) -> UnreadableInput {
    UnreadableInput {
        asset_id,
        network: network.to_string(),
        reason: "timeout".to_string(),
    }
}

fn ledger(items: &[(i64, &str)]) -> BTreeMap<i64, Decimal> {
    items.iter().map(|(id, q)| (*id, d(q))).collect()
}

fn tracked(ids: &[i64]) -> BTreeSet<i64> {
    ids.iter().copied().collect()
}

fn one(result: &[AssetReconciliation], asset_id: i64) -> &AssetReconciliation {
    result
        .iter()
        .find(|r| r.asset_id == asset_id)
        .unwrap_or_else(|| panic!("asset {asset_id} reconciled"))
}

#[test]
fn equal_quantities_match() {
    let result = reconcile(
        &[read(BTC, "bitcoin", "0.50000000")],
        &[],
        &ledger(&[(BTC, "0.5")]),
        &tracked(&[BTC]),
        Decimal::ZERO,
    );
    assert_eq!(result.len(), 1);
    let btc = one(&result, BTC);
    assert_eq!(btc.status, WalletStatus::Match);
    assert_eq!(btc.chain_quantity, Some(d("0.5")));
    assert_eq!(btc.ledger_quantity, d("0.5"));
    assert_eq!(btc.difference, Some(Decimal::ZERO));
    assert!(btc.unreadable_networks.is_empty());
}

/// ETH on three networks: 1.0 + 0.25 + 0.0005 = 1.2505 on the network; 1.2491 in the
/// ledger; difference 1.2505 − 1.2491 = 0.0014.
#[test]
fn eth_on_three_networks_is_summed_and_compared_exactly() {
    let result = reconcile(
        &[
            read(ETH, "ethereum", "1.000000000000000000"),
            read(ETH, "arbitrum", "0.250000000000000000"),
            read(ETH, "base", "0.000500000000000000"),
        ],
        &[],
        &ledger(&[(ETH, "1.2491")]),
        &tracked(&[ETH]),
        Decimal::ZERO,
    );
    let eth = one(&result, ETH);
    assert_eq!(eth.status, WalletStatus::Mismatch);
    assert_eq!(eth.chain_quantity, Some(d("1.2505")));
    assert_eq!(eth.ledger_quantity, d("1.2491"));
    assert_eq!(eth.difference, Some(d("0.0014")));
    // Networks sorted by name.
    assert_eq!(
        eth.networks,
        vec![
            NetworkQuantity {
                network: "arbitrum".to_string(),
                quantity: d("0.25"),
            },
            NetworkQuantity {
                network: "base".to_string(),
                quantity: d("0.0005"),
            },
            NetworkQuantity {
                network: "ethereum".to_string(),
                quantity: d("1"),
            },
        ]
    );
}

/// Two Bitcoin addresses: 0.3 + 0.2 = 0.5 on the single network `bitcoin`.
#[test]
fn two_addresses_on_one_network_are_one_network_quantity() {
    let result = reconcile(
        &[read(BTC, "bitcoin", "0.3"), read(BTC, "bitcoin", "0.2")],
        &[],
        &ledger(&[(BTC, "0.5")]),
        &tracked(&[BTC]),
        Decimal::ZERO,
    );
    let btc = one(&result, BTC);
    assert_eq!(btc.status, WalletStatus::Match);
    assert_eq!(btc.networks.len(), 1);
    assert_eq!(btc.networks[0].quantity, d("0.5"));
}

/// Tolerance 0.001 (0.1%) of a ledger of 2 ETH: 0.002 allowed.
/// Read 2.0015 → difference 0.0015 ≤ 0.002 → match.
/// Read 2.0021 → difference 0.0021 > 0.002 → mismatch.
/// Read 1.998 → difference −0.002, |−0.002| = 0.002 ≤ 0.002 → match (the limit is inside).
#[test]
fn relative_tolerance_on_the_ledger_quantity() {
    let tolerance = d("0.001");
    let case = |chain: &str| {
        reconcile(
            &[read(ETH, "ethereum", chain)],
            &[],
            &ledger(&[(ETH, "2")]),
            &tracked(&[ETH]),
            tolerance,
        )
        .remove(0)
    };

    let inside = case("2.0015");
    assert_eq!(inside.status, WalletStatus::Match);
    assert_eq!(inside.difference, Some(d("0.0015")));

    let outside = case("2.0021");
    assert_eq!(outside.status, WalletStatus::Mismatch);
    assert_eq!(outside.difference, Some(d("0.0021")));

    let at_limit = case("1.998");
    assert_eq!(at_limit.status, WalletStatus::Match);
    assert_eq!(at_limit.difference, Some(d("-0.002")));
}

/// Tolerance zero: one wei of difference is a mismatch.
#[test]
fn zero_tolerance_is_exact() {
    let result = reconcile(
        &[read(ETH, "ethereum", "2.000000000000000001")],
        &[],
        &ledger(&[(ETH, "2")]),
        &tracked(&[ETH]),
        Decimal::ZERO,
    );
    let eth = one(&result, ETH);
    assert_eq!(eth.status, WalletStatus::Mismatch);
    assert_eq!(eth.difference, Some(d("0.000000000000000001")));
}

/// A token that arrived without an entry: 150 USDC on the network, no position.
/// Even with a tolerance, a zero ledger allows no difference.
#[test]
fn balance_without_position_is_not_in_ledger() {
    let result = reconcile(
        &[read(USDC, "polygon", "150")],
        &[],
        &BTreeMap::new(),
        &tracked(&[USDC]),
        d("0.01"),
    );
    let usdc = one(&result, USDC);
    assert_eq!(usdc.status, WalletStatus::NotInLedger);
    assert_eq!(usdc.chain_quantity, Some(d("150")));
    assert_eq!(usdc.ledger_quantity, Decimal::ZERO);
    assert_eq!(usdc.difference, Some(d("150")));
}

/// Position of 3 SOL, the network returned zero: difference 0 − 3 = −3.
#[test]
fn position_with_zero_on_the_network_is_not_on_chain() {
    let result = reconcile(
        &[read(SOL, "solana", "0")],
        &[],
        &ledger(&[(SOL, "3")]),
        &tracked(&[SOL]),
        Decimal::ZERO,
    );
    let sol = one(&result, SOL);
    assert_eq!(sol.status, WalletStatus::NotOnChain);
    assert_eq!(sol.chain_quantity, Some(Decimal::ZERO));
    assert_eq!(sol.difference, Some(d("-3")));
}

/// A tracked asset with no reading and no failure counts as read with zero.
#[test]
fn tracked_asset_without_reading_counts_as_zero() {
    let result = reconcile(
        &[],
        &[],
        &ledger(&[(SOL, "3")]),
        &tracked(&[SOL]),
        Decimal::ZERO,
    );
    assert_eq!(one(&result, SOL).status, WalletStatus::NotOnChain);
}

/// Arbitrum failed: ETH has no conclusion, even though Ethereum was read.
#[test]
fn one_unreadable_network_leaves_the_asset_without_conclusion() {
    let result = reconcile(
        &[read(ETH, "ethereum", "1")],
        &[failed(ETH, "arbitrum")],
        &ledger(&[(ETH, "1.25")]),
        &tracked(&[ETH]),
        Decimal::ZERO,
    );
    let eth = one(&result, ETH);
    assert_eq!(eth.status, WalletStatus::Unreadable);
    assert_eq!(eth.chain_quantity, None);
    assert_eq!(eth.difference, None);
    assert_eq!(eth.ledger_quantity, d("1.25"));
    assert_eq!(eth.networks.len(), 1);
    assert_eq!(eth.unreadable_networks, vec!["arbitrum".to_string()]);
}

/// Unreadable even when the ledger is zero: no conclusion is not the same as "nothing".
#[test]
fn unreadable_asset_without_position_is_kept() {
    let result = reconcile(
        &[],
        &[failed(USDC, "polygon")],
        &BTreeMap::new(),
        &tracked(&[USDC]),
        Decimal::ZERO,
    );
    assert_eq!(result.len(), 1);
    assert_eq!(one(&result, USDC).status, WalletStatus::Unreadable);
}

/// A position in an asset with no `chains` on the account's networks.
#[test]
fn position_in_an_asset_not_read_is_not_tracked() {
    let result = reconcile(
        &[read(ETH, "ethereum", "1")],
        &[],
        &ledger(&[(ETH, "1"), (OLD, "10")]),
        &tracked(&[ETH]),
        Decimal::ZERO,
    );
    assert_eq!(result.len(), 2);
    let old = one(&result, OLD);
    assert_eq!(old.status, WalletStatus::NotTracked);
    assert_eq!(old.chain_quantity, None);
    assert_eq!(old.difference, None);
    assert_eq!(old.ledger_quantity, d("10"));
    assert_eq!(one(&result, ETH).status, WalletStatus::Match);
}

/// Zero on the network and no position: nothing to say, left out. Output sorted by asset.
#[test]
fn zero_everywhere_is_left_out_and_output_is_sorted() {
    let result = reconcile(
        &[
            read(USDC, "polygon", "0"),
            read(ETH, "ethereum", "1"),
            read(BTC, "bitcoin", "0.1"),
        ],
        &[],
        &ledger(&[(BTC, "0.1"), (ETH, "1")]),
        &tracked(&[ETH, USDC, BTC]),
        Decimal::ZERO,
    );
    let ids: Vec<i64> = result.iter().map(|r| r.asset_id).collect();
    assert_eq!(ids, vec![ETH, BTC]);
}

/// The difference is `chain − ledger`: negative when the network has less.
#[test]
fn difference_is_chain_minus_ledger() {
    let result = reconcile(
        &[read(ETH, "ethereum", "1.2491")],
        &[],
        &ledger(&[(ETH, "1.25")]),
        &tracked(&[ETH]),
        Decimal::ZERO,
    );
    assert_eq!(one(&result, ETH).difference, Some(d("-0.0009")));
}

/// A sum that does not fit in a decimal leaves the asset without conclusion, no panic.
#[test]
fn overflowing_sum_is_unreadable() {
    let result = reconcile(
        &[
            read(ETH, "ethereum", "79228162514264337593543950335"),
            read(ETH, "arbitrum", "79228162514264337593543950335"),
        ],
        &[],
        &ledger(&[(ETH, "1")]),
        &tracked(&[ETH]),
        Decimal::ZERO,
    );
    let eth = one(&result, ETH);
    assert_eq!(eth.status, WalletStatus::Unreadable);
    assert_eq!(eth.chain_quantity, None);
}

#[test]
fn status_strings_round_trip() {
    for status in WalletStatus::ALL {
        assert_eq!(WalletStatus::parse_str(status.as_str()).unwrap(), status);
        let json = serde_json::to_value(status).unwrap();
        assert_eq!(json, serde_json::json!(status.as_str()));
    }
    assert!(WalletStatus::parse_str("unknown").is_err());
}

// ---------------------------------------------------------------------------
// Properties
// ---------------------------------------------------------------------------

const NETWORKS: [&str; 4] = ["arbitrum", "base", "ethereum", "polygon"];

fn reading_strategy() -> impl Strategy<Value = ChainReadingInput> {
    (
        40_i64..44,
        0_usize..NETWORKS.len(),
        0_i64..1_000_000_000,
        0_u32..19,
    )
        .prop_map(|(asset_id, network, units, scale)| ChainReadingInput {
            asset_id,
            network: NETWORKS[network].to_string(),
            quantity: Decimal::new(units, scale),
        })
}

fn ledger_strategy() -> impl Strategy<Value = BTreeMap<i64, Decimal>> {
    prop::collection::btree_map(40_i64..45, (0_i64..1_000_000_000, 0_u32..19), 0..5).prop_map(
        |items| {
            items
                .into_iter()
                .map(|(id, (units, scale))| (id, Decimal::new(units, scale)))
                .collect()
        },
    )
}

proptest! {
    /// The reconciliation is the same in any order of the readings.
    #[test]
    fn result_does_not_depend_on_reading_order(
        readings in prop::collection::vec(reading_strategy(), 0..12),
        ledger in ledger_strategy(),
        failed_asset in prop::option::of(40_i64..44),
        tolerance_units in 0_i64..50,
        seed in any::<u64>(),
    ) {
        let unreadable: Vec<UnreadableInput> = failed_asset
            .map(|id| vec![failed(id, "ethereum")])
            .unwrap_or_default();
        let tracked = tracked(&[40, 41, 42, 43]);
        let tolerance = Decimal::new(tolerance_units, 3);
        let expected = reconcile(&readings, &unreadable, &ledger, &tracked, tolerance);

        let mut shuffled = readings.clone();
        shuffled.reverse();
        if !shuffled.is_empty() {
            let len = shuffled.len();
            shuffled.rotate_left((seed % len as u64) as usize);
        }
        let again = reconcile(&shuffled, &unreadable, &ledger, &tracked, tolerance);
        prop_assert_eq!(expected, again);
    }

    /// When there is a conclusion, the sum of the quantities per network is the quantity on
    /// the network, and the difference is chain − ledger.
    #[test]
    fn network_quantities_sum_to_the_chain_quantity(
        readings in prop::collection::vec(reading_strategy(), 0..12),
        ledger in ledger_strategy(),
    ) {
        let tracked = tracked(&[40, 41, 42, 43]);
        let result = reconcile(&readings, &[], &ledger, &tracked, Decimal::ZERO);
        for item in &result {
            let per_network: Decimal = item.networks.iter().map(|n| n.quantity).sum();
            if let Some(chain) = item.chain_quantity {
                prop_assert_eq!(per_network, chain);
                prop_assert_eq!(item.difference, Some(chain - item.ledger_quantity));
            }
            let read_total: Decimal = readings
                .iter()
                .filter(|r| r.asset_id == item.asset_id)
                .map(|r| r.quantity)
                .sum();
            prop_assert_eq!(per_network, read_total);
            let names: Vec<&str> = item.networks.iter().map(|n| n.network.as_str()).collect();
            let mut sorted = names.clone();
            sorted.sort_unstable();
            sorted.dedup();
            prop_assert_eq!(names, sorted);
        }
        let ids: Vec<i64> = result.iter().map(|r| r.asset_id).collect();
        let mut sorted_ids = ids.clone();
        sorted_ids.sort_unstable();
        sorted_ids.dedup();
        prop_assert_eq!(ids, sorted_ids);
    }
}
