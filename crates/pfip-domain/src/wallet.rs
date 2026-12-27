//! Reconciliation between the balances read from a blockchain (or from the Coinbase API)
//! and the positions computed from the ledger
//! (`docs/roadmap/especificacoes/fase-8-conexoes-automaticas.md`, section 2.4).
//!
//! Pure code: no network, no database. The routines `wallet_sync` and `coinbase_sync` read
//! the balances, compute the ledger positions at the reading date and call [`reconcile`].

use std::collections::{BTreeMap, BTreeSet};

use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::DomainError;

/// Which routine read a balance: the self-custody wallet, the Coinbase account or an
/// institution connected through the Meu Pluggy (phase 9).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[schemars(
    description = "Rotina que leu o saldo: `wallet_sync`, `coinbase_sync` ou `pluggy_sync`."
)]
#[serde(rename_all = "snake_case")]
pub enum ReadingSource {
    WalletSync,
    CoinbaseSync,
    PluggySync,
}

impl ReadingSource {
    pub const ALL: [Self; 3] = [Self::WalletSync, Self::CoinbaseSync, Self::PluggySync];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::WalletSync => "wallet_sync",
            Self::CoinbaseSync => "coinbase_sync",
            Self::PluggySync => "pluggy_sync",
        }
    }

    pub fn parse_str(value: &str) -> Result<Self, DomainError> {
        Self::ALL
            .into_iter()
            .find(|s| s.as_str() == value.trim())
            .ok_or_else(|| {
                DomainError::validation(
                    "source",
                    format!("Origem de leitura inválida: '{value}'."),
                    "Use wallet_sync, coinbase_sync ou pluggy_sync.",
                )
            })
    }
}

/// One balance read successfully: an asset on one network of the account.
///
/// An account may have more than one address on the same network; each one is a reading,
/// and the readings of the same network are summed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainReadingInput {
    pub asset_id: i64,
    pub network: String,
    pub quantity: Decimal,
}

/// A network on which the balance of an asset could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnreadableInput {
    pub asset_id: i64,
    pub network: String,
    /// Short code of the failure (`timeout`, `not_configured`, `out_of_range`...).
    pub reason: String,
}

/// Outcome of the reconciliation of one asset (`fase-8`, section 2.4).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[schemars(
    description = "Situação da conferência: `match`, `mismatch`, `not_in_ledger`, `not_on_chain`, `unreadable` ou `not_tracked`."
)]
#[serde(rename_all = "snake_case")]
pub enum WalletStatus {
    /// Both quantities are equal, within the tolerance.
    Match,
    /// Both are non-zero and differ beyond the tolerance.
    Mismatch,
    /// There is a balance on the network and no position.
    NotInLedger,
    /// There is a position and the network returned zero.
    NotOnChain,
    /// Some network of the asset was not read: no conclusion.
    Unreadable,
    /// There is a position, and the asset has no `chains` for any network of the account.
    NotTracked,
}

impl WalletStatus {
    pub const ALL: [Self; 6] = [
        Self::Match,
        Self::Mismatch,
        Self::NotInLedger,
        Self::NotOnChain,
        Self::Unreadable,
        Self::NotTracked,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Match => "match",
            Self::Mismatch => "mismatch",
            Self::NotInLedger => "not_in_ledger",
            Self::NotOnChain => "not_on_chain",
            Self::Unreadable => "unreadable",
            Self::NotTracked => "not_tracked",
        }
    }

    pub fn parse_str(value: &str) -> Result<Self, DomainError> {
        Self::ALL
            .into_iter()
            .find(|s| s.as_str() == value.trim())
            .ok_or_else(|| {
                DomainError::validation(
                    "status",
                    format!("Situação de conferência inválida: '{value}'."),
                    "Use match, mismatch, not_in_ledger, not_on_chain, unreadable ou not_tracked.",
                )
            })
    }

    /// The statuses that open (or keep open) a `wallet_mismatch` alert.
    pub fn is_divergent(self) -> bool {
        matches!(self, Self::Mismatch | Self::NotInLedger | Self::NotOnChain)
    }

    /// The statuses that say nothing about the alert: it stays as it is.
    pub fn is_inconclusive(self) -> bool {
        matches!(self, Self::Unreadable | Self::NotTracked)
    }
}

/// Quantity read on one network, the readings of its addresses summed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NetworkQuantity {
    pub network: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub quantity: Decimal,
}

/// Reconciliation of one asset of one account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AssetReconciliation {
    pub asset_id: i64,
    /// Sum of the quantities read on every network. `None` when there is no conclusion
    /// (`unreadable`, `not_tracked`).
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub chain_quantity: Option<Decimal>,
    /// Position computed from the ledger entries up to the reading date.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub ledger_quantity: Decimal,
    /// `chain − ledger`. `None` when there is no conclusion.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub difference: Option<Decimal>,
    pub status: WalletStatus,
    /// Networks read successfully, by name.
    pub networks: Vec<NetworkQuantity>,
    /// Networks that could not be read, by name.
    pub unreadable_networks: Vec<String>,
}

#[derive(Default)]
struct AssetAcc {
    /// `None` once a sum overflowed.
    networks: BTreeMap<String, Option<Decimal>>,
    unreadable: BTreeSet<String>,
}

/// Compares the balances read with the ledger positions of one account
/// (`fase-8-conexoes-automaticas.md`, section 2.4).
///
/// - `readings`: every balance read successfully. An asset of `tracked_assets` with no
///   reading and no unreadable network counts as read with zero: the caller puts every
///   failure in `unreadable`.
/// - `ledger`: the quantity of each asset in the account at the reading date.
/// - `tracked_assets`: the assets with `chains` for some network of the account.
/// - `tolerance`: relative to the ledger quantity (`0.001` is 0.1%). Zero is exact.
///
/// The chain quantity is the sum over the networks, and the difference is
/// `chain − ledger`. An asset whose chain and ledger quantities are both zero, with
/// every network read, is left out. A sum that does not fit in a decimal leaves the asset
/// `unreadable`. The result is sorted by asset, and the networks by name.
pub fn reconcile(
    readings: &[ChainReadingInput],
    unreadable: &[UnreadableInput],
    ledger: &BTreeMap<i64, Decimal>,
    tracked_assets: &BTreeSet<i64>,
    tolerance: Decimal,
) -> Vec<AssetReconciliation> {
    reconcile_with(
        readings,
        unreadable,
        ledger,
        tracked_assets,
        tolerance,
        QuantityComparison::Exact,
    )
}

/// How the quantity read is compared with the ledger quantity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuantityComparison {
    /// Exactly, within the relative tolerance (`fase-8-conexoes-automaticas.md`, 2.4). The
    /// network reports the exact quantity.
    Exact,
    /// Also within the precision of the side with fewer decimal places
    /// (`fase-9-open-finance.md`, section 2.14): an institution rounds or cuts the quantity.
    InstitutionPrecision,
}

/// Number of decimal places of a quantity, trailing zeros left out.
fn places(quantity: Decimal) -> u32 {
    quantity.normalize().scale()
}

/// Whether two different quantities agree within the precision of the one with fewer decimal
/// places (`fase-9-open-finance.md`, section 2.14): both have places, not the same number,
/// and the difference is below one unit of the last place of the one with fewer. A whole
/// quantity on either side, or the same number of places, leaves the comparison exact, and
/// the answer is `false`. Equal quantities are `false` too: they need no rule.
pub fn precision_match(institution: Decimal, ledger: Decimal) -> bool {
    let (a, b) = (places(institution), places(ledger));
    if a == b || a == 0 || b == 0 || institution == ledger {
        return false;
    }
    let unit = Decimal::new(1, a.min(b));
    institution
        .checked_sub(ledger)
        .is_some_and(|difference| difference.abs() < unit)
}

/// Whether the institution reports the quantity with more decimal places than the ledger
/// holds, trailing zeros left out (`fase-9-open-finance.md`, section 2.14).
pub fn institution_is_finer(institution: Decimal, ledger: Decimal) -> bool {
    places(institution) > places(ledger)
}

/// [`reconcile`], with the comparison of each quantity chosen by the caller.
pub fn reconcile_with(
    readings: &[ChainReadingInput],
    unreadable: &[UnreadableInput],
    ledger: &BTreeMap<i64, Decimal>,
    tracked_assets: &BTreeSet<i64>,
    tolerance: Decimal,
    comparison: QuantityComparison,
) -> Vec<AssetReconciliation> {
    let mut assets: BTreeMap<i64, AssetAcc> = BTreeMap::new();
    for reading in readings {
        let slot = assets
            .entry(reading.asset_id)
            .or_default()
            .networks
            .entry(reading.network.clone())
            .or_insert(Some(Decimal::ZERO));
        *slot = slot.and_then(|sum| sum.checked_add(reading.quantity));
    }
    for item in unreadable {
        assets
            .entry(item.asset_id)
            .or_default()
            .unreadable
            .insert(item.network.clone());
    }
    for asset_id in ledger.keys() {
        assets.entry(*asset_id).or_default();
    }

    let mut out = Vec::new();
    for (asset_id, acc) in assets {
        let ledger_quantity = ledger.get(&asset_id).copied().unwrap_or(Decimal::ZERO);
        let unreadable_networks: Vec<String> = acc.unreadable.into_iter().collect();
        let overflowed = acc.networks.values().any(Option::is_none);
        let networks: Vec<NetworkQuantity> = acc
            .networks
            .into_iter()
            .filter_map(|(network, quantity)| {
                quantity.map(|quantity| NetworkQuantity { network, quantity })
            })
            .collect();
        let chain = networks
            .iter()
            .try_fold(Decimal::ZERO, |sum, n| sum.checked_add(n.quantity));

        let inconclusive = |status: WalletStatus| AssetReconciliation {
            asset_id,
            chain_quantity: None,
            ledger_quantity,
            difference: None,
            status,
            networks: networks.clone(),
            unreadable_networks: unreadable_networks.clone(),
        };

        if ledger_quantity > Decimal::ZERO && !tracked_assets.contains(&asset_id) {
            out.push(inconclusive(WalletStatus::NotTracked));
            continue;
        }
        let chain = match chain {
            Some(chain) if unreadable_networks.is_empty() && !overflowed => chain,
            _ => {
                out.push(inconclusive(WalletStatus::Unreadable));
                continue;
            }
        };
        if chain.is_zero() && ledger_quantity.is_zero() {
            continue;
        }
        let Some(difference) = chain.checked_sub(ledger_quantity) else {
            out.push(inconclusive(WalletStatus::Unreadable));
            continue;
        };
        let status = if ledger_quantity.is_zero() {
            WalletStatus::NotInLedger
        } else if chain.is_zero() {
            WalletStatus::NotOnChain
        } else if comparison == QuantityComparison::InstitutionPrecision
            && precision_match(chain, ledger_quantity)
        {
            WalletStatus::Match
        } else {
            match tolerance.checked_mul(ledger_quantity) {
                Some(allowed) if difference.abs() <= allowed => WalletStatus::Match,
                Some(_) => WalletStatus::Mismatch,
                // A tolerance that large covers any difference.
                None => WalletStatus::Match,
            }
        };
        out.push(AssetReconciliation {
            asset_id,
            chain_quantity: Some(chain),
            ledger_quantity,
            difference: Some(difference),
            status,
            networks,
            unreadable_networks,
        });
    }
    out
}

/// A balance read by `wallet_sync` or `coinbase_sync`, to be written to `wallet_reading`.
///
/// The address is never stored: the account and the network say where the reading came
/// from (`fase-8`, section 3.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NewWalletReading {
    pub account_id: i64,
    pub asset_id: i64,
    /// Network of the reading (`ethereum`, `bitcoin`...), or `coinbase`.
    pub network: String,
    pub source: ReadingSource,
    /// Who answered: `alchemy`, `mempool_space`, a configured node, `coinbase`.
    pub provider: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub quantity: Decimal,
    /// Block number or slot, when the provider informs it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_ref: Option<String>,
    /// UTC instant of the query (RFC 3339).
    pub read_at: String,
}

/// A stored balance reading (`wallet_reading`, derived).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WalletReading {
    pub id: i64,
    pub account_id: i64,
    pub asset_id: i64,
    pub network: String,
    pub source: ReadingSource,
    pub provider: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub quantity: Decimal,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_ref: Option<String>,
    pub read_at: String,
}
