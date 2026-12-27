//! Read-only connections of Phase 8 (`fase-8-conexoes-automaticas.md`, ADR 0018).
//!
//! - the rules of `external_refs.wallet`, `external_refs.coinbase` and `identifiers.chains`,
//!   applied by `account_upsert` and `asset_upsert` (sections 2.1, 2.2 and 2.9);
//! - what to read for each wallet account, the provider budgets and the reconciliation of
//!   the balances read with the ledger positions (sections 2.3, 2.4 and 2.13);
//! - the routines `wallet_sync` (section 2.7) and `coinbase_sync` (sections 2.9 to 2.11).
//!
//! Nothing here reaches the network directly: every external read goes through the
//! [`ConnectionPort`]. Summaries and errors never carry an address, a key name, a quantity,
//! a value or a transaction id.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use base64::Engine as _;
use jiff::civil::Date;
use jiff::tz::{TimeZone, offset};
use jiff::{Span, Timestamp};
use pfip_domain::chain::{Network, same_address, validate_address, validate_contract};
use pfip_domain::{
    Account, AccountKind, AccountStatus, AlertChange, AlertKind, Asset, AssetKind,
    AssetReconciliation, AssetStatus, BatchReviewFacts, ChainReadingInput, NewWalletReading,
    QuantityComparison, ReadingSource, UnreadableInput, WalletMismatchFacts, WalletReading,
    batch_review_condition, batch_review_group_key, reconcile_alerts, reconcile_with,
    reprocess_ledger, wallet_mismatch_changes,
};
use rust_decimal::Decimal;
use serde_json::{Value, json};

use crate::alerts::{
    AlertReconcileSummary, LIVE_STATUSES, apply_alert_changes, config_days, config_decimal,
    routine_config,
};
use crate::capabilities::common::load_domain_maps;
use crate::capabilities::import::{
    DocumentRegister, DocumentRegisterInput, ImportBatchCommit, ImportBatchCommitInput, ImportRun,
    ImportRunInput, load_institution_map,
};
use crate::context::{Actor, TokenProfile};
use crate::error::AppError;
use crate::executor::AppService;
use crate::ports::{
    AlertFilter, AlertRecord, CHAIN_PROVIDER_CAPS, ChainReadFailure, CoinbasePermissions,
    ConnectionPort, DocumentFilter, DocumentKind, DocumentRecord, DocumentWithContent,
    ImportBatchFilter, ImportBatchRecord, ImportBatchStatus, MarketUsageRecord, PROVIDER_COINBASE,
    ProviderBudgetState, ProviderUsageDelta, StoreExt, StoreRead, StoreWrite, WalletChainBalance,
    WalletChainFailure, WalletChainOutcome, WalletChainQuery, WalletTokenQuery,
};

/// Routine that reads the self-custody wallets.
pub const WALLET_SYNC: &str = "wallet_sync";
/// Routine that reads the Coinbase account.
pub const COINBASE_SYNC: &str = "coinbase_sync";
/// `identifiers.chains` value of the network's own coin.
pub const NATIVE_MARKER: &str = "native";
/// `wallet_reading.network` of the Coinbase balances.
pub const COINBASE_NETWORK: &str = "coinbase";
/// Setting written by `coinbase_sync` with the permissions confirmed at each run.
pub const COINBASE_PERMISSIONS_SETTING: &str = "coinbase_key_permissions";
/// Importer of the `connection_data` documents of `coinbase_sync`.
pub const COINBASE_API_IMPORTER: &str = "coinbase_api";
/// Importer of the Coinbase CSV statement, whose entries also date the overlap window.
pub const COINBASE_CSV_IMPORTER: &str = "coinbase_csv";
/// Default `overlap_days` of `coinbase_sync`.
pub const DEFAULT_OVERLAP_DAYS: i64 = 7;
/// Coinbase transaction statuses that will not change any more (section 2.15).
const COINBASE_FINAL_STATUSES: [&str; 4] = ["completed", "canceled", "failed", "expired"];
/// Batch warning that does not block the automatic commit: a line skipped by rule.
pub(crate) const SKIPPED_LINE_WARNING: &str = "skipped_line";
/// Importer warning of a line that could not be interpreted.
pub(crate) const UNPARSED_LINE_WARNING: &str = "unparsed_line";

// ============================================================================
// Registration rules (`account_upsert`, `asset_upsert`)
// ============================================================================

fn accepted_networks() -> String {
    Network::ALL
        .iter()
        .map(|n| n.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

fn refused_network(field: String) -> AppError {
    AppError::validation(
        field,
        format!("Rede não aceita. Use uma destas: {}.", accepted_networks()),
        "A lista de redes é fechada; uma rede nova entra com o leitor dela.",
    )
}

/// Validates `external_refs.wallet` and `external_refs.coinbase` of an account
/// (sections 2.1 and 2.9). Other keys of `external_refs` stay free.
pub fn validate_account_external_refs(kind: AccountKind, refs: &Value) -> Result<(), AppError> {
    let Some(map) = refs.as_object() else {
        return Ok(());
    };
    if let Some(wallet) = map.get("wallet") {
        validate_wallet_refs(kind, wallet)?;
    }
    if let Some(coinbase) = map.get("coinbase") {
        validate_coinbase_refs(kind, coinbase)?;
    }
    Ok(())
}

fn validate_wallet_refs(kind: AccountKind, wallet: &Value) -> Result<(), AppError> {
    const FIELD: &str = "external_refs.wallet";
    if kind != AccountKind::CryptoWallet {
        return Err(AppError::not_supported(
            Some(FIELD),
            "Endereços de carteira (`external_refs.wallet`) só são aceitos em conta do tipo `crypto_wallet`.",
            "Cadastre a carteira de autocustódia numa conta `crypto_wallet`, ou retire `wallet` de `external_refs`.",
        ));
    }
    let hint = "Use {\"addresses\": [{\"network\": \"ethereum\", \"address\": \"0x…\"}]}, um item por rede e endereço.";
    let Some(wallet) = wallet.as_object() else {
        return Err(AppError::validation(
            FIELD,
            "`external_refs.wallet` deve ser um objeto com a lista `addresses`.",
            hint,
        ));
    };
    let Some(items) = wallet.get("addresses").and_then(Value::as_array) else {
        return Err(AppError::validation(
            format!("{FIELD}.addresses"),
            "`external_refs.wallet.addresses` deve ser uma lista de endereços públicos.",
            hint,
        ));
    };
    let mut seen: Vec<(Network, &str)> = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let field = format!("{FIELD}.addresses[{index}]");
        let Some(item) = item.as_object() else {
            return Err(AppError::validation(
                field,
                "Cada endereço é um objeto com `network` e `address`.",
                hint,
            ));
        };
        let Some(raw_network) = item.get("network").and_then(Value::as_str) else {
            return Err(AppError::validation(
                format!("{field}.network"),
                "Informe a rede do endereço, em texto.",
                hint,
            ));
        };
        let Some(network) = Network::parse(raw_network) else {
            return Err(refused_network(format!("{field}.network")));
        };
        let Some(address) = item.get("address").and_then(Value::as_str) else {
            return Err(AppError::validation(
                format!("{field}.address"),
                "Informe o endereço público, em texto.",
                hint,
            ));
        };
        validate_address(network, address).map_err(|err| {
            AppError::validation(
                format!("{field}.address"),
                err.to_string(),
                "Copie de novo o endereço público da carteira para a rede informada.",
            )
        })?;
        if seen
            .iter()
            .any(|(n, a)| *n == network && same_address(network, a, address))
        {
            return Err(AppError::validation(
                format!("{field}.address"),
                format!("Endereço repetido na rede {network}."),
                "Cada endereço aparece uma vez por rede. O mesmo endereço EVM em outra rede é outro item.",
            ));
        }
        seen.push((network, address));
    }
    Ok(())
}

fn validate_coinbase_refs(kind: AccountKind, coinbase: &Value) -> Result<(), AppError> {
    const FIELD: &str = "external_refs.coinbase";
    if kind != AccountKind::CryptoExchange {
        return Err(AppError::not_supported(
            Some(FIELD),
            "A conexão da Coinbase (`external_refs.coinbase`) só é aceita em conta do tipo `crypto_exchange`.",
            "Ligue a conexão na conta da corretora de criptoativos, ou retire `coinbase` de `external_refs`.",
        ));
    }
    let hint = "Use {\"sync\": true, \"auto_commit\": false}.";
    let Some(coinbase) = coinbase.as_object() else {
        return Err(AppError::validation(
            FIELD,
            "`external_refs.coinbase` deve ser um objeto com `sync` e `auto_commit`.",
            hint,
        ));
    };
    for key in ["sync", "auto_commit"] {
        if coinbase.get(key).is_some_and(|v| !v.is_boolean()) {
            return Err(AppError::validation(
                format!("{FIELD}.{key}"),
                format!("`{key}` deve ser verdadeiro ou falso."),
                hint,
            ));
        }
    }
    Ok(())
}

/// The kinds of asset that may carry `identifiers.chains`.
pub fn is_chain_asset_kind(kind: AssetKind) -> bool {
    matches!(kind, AssetKind::Crypto | AssetKind::Stablecoin)
}

/// What an asset is on one network: the network's own coin or a token contract (or mint).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChainRef {
    Native,
    Contract(String),
}

/// Validates `identifiers.chains` of an asset (section 2.2): only on `crypto` and
/// `stablecoin`, networks of the closed list, `native` or a valid contract, one `native` per
/// network and one asset per contract among the active assets. `asset_id` is the asset being
/// updated, left out of the comparison.
pub fn validate_asset_chains(
    store: &dyn StoreRead,
    asset_id: Option<i64>,
    kind: AssetKind,
    status: AssetStatus,
    identifiers: &Value,
) -> Result<(), AppError> {
    const FIELD: &str = "identifiers.chains";
    let Some(chains) = identifiers.as_object().and_then(|m| m.get("chains")) else {
        return Ok(());
    };
    if !is_chain_asset_kind(kind) {
        return Err(AppError::not_supported(
            Some(FIELD),
            "`identifiers.chains` vale só para ativos dos tipos `crypto` e `stablecoin`.",
            "Retire `chains` dos identificadores, ou corrija o tipo do ativo.",
        ));
    }
    let hint = "Use um objeto de rede para \"native\" ou para o contrato do token, como {\"ethereum\": \"native\", \"polygon\": \"0x…\"}.";
    let Some(map) = chains.as_object() else {
        return Err(AppError::validation(
            FIELD,
            "`identifiers.chains` deve ser um objeto de rede para \"native\" ou contrato.",
            hint,
        ));
    };
    let mut parsed: Vec<(Network, ChainRef)> = Vec::with_capacity(map.len());
    for (key, value) in map {
        let field = format!("{FIELD}.{key}");
        let Some(network) = Network::parse(key) else {
            return Err(refused_network(field));
        };
        let Some(raw) = value.as_str() else {
            return Err(AppError::validation(
                field,
                "Use \"native\" ou o contrato do token, em texto.",
                hint,
            ));
        };
        if raw == NATIVE_MARKER {
            parsed.push((network, ChainRef::Native));
            continue;
        }
        validate_contract(network, raw).map_err(|err| {
            AppError::validation(
                field.clone(),
                err.to_string(),
                "Confira o contrato do token (ou o endereço do mint, na Solana) na rede informada.",
            )
        })?;
        parsed.push((network, ChainRef::Contract(raw.to_string())));
    }
    if status != AssetStatus::Active || parsed.is_empty() {
        return Ok(());
    }
    for other in store.list_all_assets()? {
        if Some(other.id) == asset_id
            || other.status != AssetStatus::Active
            || !is_chain_asset_kind(other.kind)
        {
            continue;
        }
        for (other_network, other_ref) in asset_chains(&other) {
            for (network, chain_ref) in &parsed {
                if other_network != *network {
                    continue;
                }
                let message = match (chain_ref, &other_ref) {
                    (ChainRef::Native, ChainRef::Native) => format!(
                        "A rede {network} já tem a moeda própria (`native`) no ativo {} (id={}).",
                        asset_label(&other),
                        other.id
                    ),
                    (ChainRef::Contract(a), ChainRef::Contract(b))
                        if same_address(*network, a, b) =>
                    {
                        format!(
                            "O mesmo contrato na rede {network} já está no ativo {} (id={}).",
                            asset_label(&other),
                            other.id
                        )
                    }
                    _ => continue,
                };
                let mut err = AppError::conflict(
                    message,
                    "Uma rede aceita um só `native` e cada contrato pertence a um só ativo ativo. Corrija o outro ativo ou inative-o antes.",
                );
                err.field = Some(format!("{FIELD}.{network}"));
                return Err(err);
            }
        }
    }
    Ok(())
}

// ============================================================================
// The permissions of the Coinbase key
// ============================================================================

/// Writes the setting `coinbase_key_permissions`: the permissions Coinbase confirmed at
/// `checked_at` (UTC). Operational metadata, without an audit entry. The one writer of the
/// setting, for `coinbase_sync` and `pfip connect coinbase`.
pub fn record_coinbase_permissions(
    tx: &mut dyn StoreWrite,
    permissions: &CoinbasePermissions,
    checked_at: &str,
) -> Result<(), AppError> {
    let value = json!({
        "can_view": permissions.can_view,
        "can_trade": permissions.can_trade,
        "can_transfer": permissions.can_transfer,
        "checked_at": checked_at,
    });
    tx.upsert_setting(COINBASE_PERMISSIONS_SETTING, &value, checked_at)
}

/// Reads the setting written by [`record_coinbase_permissions`]: the permissions and the
/// instant of the check. `None` when there was no check or the value is not in that shape.
pub fn stored_coinbase_permissions(
    store: &dyn StoreRead,
) -> Result<Option<(CoinbasePermissions, String)>, AppError> {
    let Some(setting) = store.get_setting(COINBASE_PERMISSIONS_SETTING)? else {
        return Ok(None);
    };
    let flag = |key: &str| setting.value.get(key).and_then(Value::as_bool);
    let (Some(can_view), Some(can_trade), Some(can_transfer)) =
        (flag("can_view"), flag("can_trade"), flag("can_transfer"))
    else {
        return Ok(None);
    };
    let checked_at = setting
        .value
        .get("checked_at")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or(setting.updated_at);
    Ok(Some((
        CoinbasePermissions {
            can_view,
            can_trade,
            can_transfer,
        },
        checked_at,
    )))
}

// ============================================================================
// Reading the registration
// ============================================================================

/// A public address of a wallet account. `Debug` hides the address.
#[derive(Clone, PartialEq, Eq)]
pub struct WalletAddress {
    pub network: Network,
    pub address: String,
}

impl fmt::Debug for WalletAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WalletAddress")
            .field("network", &self.network)
            .field("address", &"[oculto]")
            .finish()
    }
}

/// The valid addresses of `external_refs.wallet.addresses`, in the registered order.
pub fn wallet_addresses(account: &Account) -> Vec<WalletAddress> {
    account
        .external_refs
        .get("wallet")
        .and_then(|w| w.get("addresses"))
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let network = Network::parse(item.get("network")?.as_str()?)?;
                    let address = item.get("address")?.as_str()?;
                    validate_address(network, address).ok()?;
                    Some(WalletAddress {
                        network,
                        address: address.to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The networks registered in a wallet account, without repetition.
pub fn wallet_networks(account: &Account) -> BTreeSet<Network> {
    wallet_addresses(account)
        .into_iter()
        .map(|a| a.network)
        .collect()
}

/// An active `crypto_wallet` account with at least one address.
pub fn is_wallet_connection(account: &Account) -> bool {
    account.kind == AccountKind::CryptoWallet
        && account.status == AccountStatus::Active
        && !wallet_addresses(account).is_empty()
}

/// `external_refs.coinbase` of a `crypto_exchange` account.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CoinbaseRefs {
    pub sync: bool,
    pub auto_commit: bool,
}

pub fn coinbase_refs(account: &Account) -> Option<CoinbaseRefs> {
    if account.kind != AccountKind::CryptoExchange {
        return None;
    }
    let refs = account.external_refs.get("coinbase")?.as_object()?;
    let flag = |key: &str| refs.get(key).and_then(Value::as_bool).unwrap_or(false);
    Some(CoinbaseRefs {
        sync: flag("sync"),
        auto_commit: flag("auto_commit"),
    })
}

/// An active account with `external_refs.coinbase.sync = true`.
pub fn is_coinbase_connection(account: &Account) -> bool {
    account.status == AccountStatus::Active && coinbase_refs(account).is_some_and(|r| r.sync)
}

/// The valid entries of `identifiers.chains` of an asset.
pub fn asset_chains(asset: &Asset) -> Vec<(Network, ChainRef)> {
    asset
        .identifiers
        .get("chains")
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .filter_map(|(key, value)| {
                    let network = Network::parse(key)?;
                    let raw = value.as_str()?;
                    if raw == NATIVE_MARKER {
                        return Some((network, ChainRef::Native));
                    }
                    validate_contract(network, raw).ok()?;
                    Some((network, ChainRef::Contract(raw.to_string())))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Symbol of an asset, or its name when it has none.
pub fn asset_label(asset: &Asset) -> String {
    asset
        .symbol
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| asset.name.clone())
}

/// What one wallet account asks the chain readers for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WalletPlan {
    pub queries: Vec<WalletChainQuery>,
    /// The active assets with `chains` on some network of the account.
    pub tracked: BTreeSet<i64>,
}

/// Builds the queries of a wallet account (section 2.3): at each address, the native coin
/// when an active asset marks the network `native`, and every active token with a contract
/// on the network, with or without a position in the account.
pub fn wallet_plan(account: &Account, assets: &[Asset]) -> WalletPlan {
    let addresses = wallet_addresses(account);
    let networks: BTreeSet<Network> = addresses.iter().map(|a| a.network).collect();
    let chain_assets: Vec<(i64, Vec<(Network, ChainRef)>)> = assets
        .iter()
        .filter(|a| a.status == AssetStatus::Active && is_chain_asset_kind(a.kind))
        .map(|a| (a.id, asset_chains(a)))
        .filter(|(_, chains)| !chains.is_empty())
        .collect();
    let tracked = chain_assets
        .iter()
        .filter(|(_, chains)| chains.iter().any(|(n, _)| networks.contains(n)))
        .map(|(id, _)| *id)
        .collect();
    let mut queries = Vec::new();
    for address in addresses {
        let native_asset_id = chain_assets
            .iter()
            .find(|(_, chains)| {
                chains
                    .iter()
                    .any(|(n, r)| *n == address.network && *r == ChainRef::Native)
            })
            .map(|(id, _)| *id);
        let tokens: Vec<WalletTokenQuery> = chain_assets
            .iter()
            .flat_map(|(id, chains)| {
                chains
                    .iter()
                    .filter(|(n, _)| *n == address.network)
                    .filter_map(move |(_, r)| match r {
                        ChainRef::Contract(contract) => Some(WalletTokenQuery {
                            asset_id: *id,
                            contract: contract.clone(),
                        }),
                        ChainRef::Native => None,
                    })
            })
            .collect();
        if native_asset_id.is_none() && tokens.is_empty() {
            continue;
        }
        queries.push(WalletChainQuery {
            account_id: account.id,
            network: address.network,
            address: address.address,
            native_asset_id,
            tokens,
        });
    }
    WalletPlan { queries, tracked }
}

/// `AAAA-MM` of a date: the key of `market_usage`.
pub fn usage_month(date: Date) -> String {
    format!("{:04}-{:02}", date.year(), date.month())
}

/// The budget of each chain provider this month (section 2.15).
pub fn chain_budget(usage: &[MarketUsageRecord], month: &str) -> Vec<ProviderBudgetState> {
    CHAIN_PROVIDER_CAPS
        .iter()
        .map(|(provider, cap)| ProviderBudgetState {
            provider: (*provider).to_string(),
            used: usage
                .iter()
                .find(|u| u.source == *provider && u.month == month)
                .and_then(|u| u64::try_from(u.calls).ok())
                .unwrap_or(0),
            cap: *cap,
        })
        .collect()
}

fn query_assets(query: &WalletChainQuery) -> impl Iterator<Item = i64> + '_ {
    query
        .native_asset_id
        .into_iter()
        .chain(query.tokens.iter().map(|t| t.asset_id))
}

/// Reads the balances of `queries`. A network without a configured provider is not sent to
/// the port: its assets come back `not_configured`.
pub async fn read_chain_balances(
    port: &dyn ConnectionPort,
    queries: Vec<WalletChainQuery>,
    budget: &[ProviderBudgetState],
) -> WalletChainOutcome {
    let providers = port.chain_providers();
    let (ready, unconfigured): (Vec<_>, Vec<_>) = queries.into_iter().partition(|q| {
        providers
            .get(q.network.as_str())
            .is_some_and(Option::is_some)
    });
    let mut outcome = if ready.is_empty() {
        WalletChainOutcome::default()
    } else {
        port.read_chain(&ready, budget).await
    };
    for query in &unconfigured {
        for asset_id in query_assets(query) {
            outcome.failures.push(WalletChainFailure {
                account_id: query.account_id,
                asset_id,
                network: query.network,
                reason: ChainReadFailure::NotConfigured,
            });
        }
    }
    outcome
}

// ============================================================================
// Reconciliation
// ============================================================================

/// A balance read, as reconciliation and the tools use it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadingRow {
    pub asset_id: i64,
    pub network: String,
    pub quantity: Decimal,
    pub block_ref: Option<String>,
    pub provider: String,
}

/// An asset that could not be read on a network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnreadableRow {
    pub asset_id: i64,
    pub network: String,
    pub reason: ChainReadFailure,
}

/// One reading of one connected account: what was read, what failed, and which assets the
/// connection follows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountReading {
    pub account_id: i64,
    pub source: ReadingSource,
    /// UTC instant of the reading (`AAAA-MM-DDTHH:MM:SSZ`), `None` when nothing was read yet.
    pub read_at: Option<String>,
    pub readings: Vec<ReadingRow>,
    pub unreadable: Vec<UnreadableRow>,
    pub tracked: BTreeSet<i64>,
    /// The whole source could not be read (the Coinbase account): every asset with a
    /// position comes back `unreadable` with this reason.
    pub unavailable: Option<ChainReadFailure>,
}

impl AccountReading {
    pub fn empty(account_id: i64, source: ReadingSource) -> Self {
        Self {
            account_id,
            source,
            read_at: None,
            readings: Vec::new(),
            unreadable: Vec::new(),
            tracked: BTreeSet::new(),
            unavailable: None,
        }
    }

    /// The reading of a wallet account out of a chain read.
    pub fn from_chain(
        account_id: i64,
        read_at: &str,
        tracked: BTreeSet<i64>,
        outcome: &WalletChainOutcome,
    ) -> Self {
        Self {
            account_id,
            source: ReadingSource::WalletSync,
            read_at: Some(read_at.to_string()),
            readings: outcome
                .balances
                .iter()
                .filter(|b| b.account_id == account_id)
                .map(|b| ReadingRow {
                    asset_id: b.asset_id,
                    network: b.network.as_str().to_string(),
                    quantity: b.quantity,
                    block_ref: b.block_ref.clone(),
                    provider: b.provider.clone(),
                })
                .collect(),
            unreadable: outcome
                .failures
                .iter()
                .filter(|f| f.account_id == account_id)
                .map(|f| UnreadableRow {
                    asset_id: f.asset_id,
                    network: f.network.as_str().to_string(),
                    reason: f.reason,
                })
                .collect(),
            tracked,
            unavailable: None,
        }
    }

    /// The reading of an account out of its stored readings of `source`. `read_at` is the
    /// latest instant among them.
    pub fn from_stored(
        account_id: i64,
        source: ReadingSource,
        tracked: BTreeSet<i64>,
        stored: &[WalletReading],
    ) -> Self {
        let rows: Vec<&WalletReading> = stored
            .iter()
            .filter(|r| r.account_id == account_id && r.source == source)
            .collect();
        Self {
            account_id,
            source,
            read_at: rows.iter().map(|r| r.read_at.clone()).max(),
            readings: rows
                .iter()
                .map(|r| ReadingRow {
                    asset_id: r.asset_id,
                    network: r.network.clone(),
                    quantity: r.quantity,
                    block_ref: r.block_ref.clone(),
                    provider: r.provider.clone(),
                })
                .collect(),
            unreadable: Vec::new(),
            tracked,
            unavailable: None,
        }
    }

    /// Civil date of the reading for the ledger position: in `America/Sao_Paulo` for the
    /// wallet, whose entries the person dates; in UTC for the Coinbase, whose importer dates
    /// the entries and the declared positions in UTC (section 2.10).
    pub fn reading_date(&self) -> Option<Date> {
        let ts: Timestamp = self.read_at.as_deref()?.parse().ok()?;
        let tz = match self.source {
            // The Open Finance reading is dated by `lastUpdatedAt`, in São Paulo (phase 9,
            // section 2.3), like the entries of the institution.
            ReadingSource::WalletSync | ReadingSource::PluggySync => {
                TimeZone::get("America/Sao_Paulo").unwrap_or_else(|_| TimeZone::fixed(offset(-3)))
            }
            ReadingSource::CoinbaseSync => TimeZone::UTC,
        };
        Some(tz.to_datetime(ts).date())
    }

    /// Compares the reading with the ledger quantities of the account (section 2.4), and the
    /// reading of an institution also within its precision (phase 9, section 2.14).
    pub fn reconcile(
        &self,
        ledger: &BTreeMap<i64, Decimal>,
        tolerance: Decimal,
    ) -> Vec<AssetReconciliation> {
        let readings: Vec<ChainReadingInput> = self
            .readings
            .iter()
            .map(|r| ChainReadingInput {
                asset_id: r.asset_id,
                network: r.network.clone(),
                quantity: r.quantity,
            })
            .collect();
        let mut unreadable: Vec<UnreadableInput> = self
            .unreadable
            .iter()
            .map(|u| UnreadableInput {
                asset_id: u.asset_id,
                network: u.network.clone(),
                reason: u.reason.as_str().to_string(),
            })
            .collect();
        let mut tracked = self.tracked.clone();
        if let Some(reason) = self.unavailable {
            for asset_id in ledger.keys() {
                tracked.insert(*asset_id);
                unreadable.push(UnreadableInput {
                    asset_id: *asset_id,
                    network: COINBASE_NETWORK.to_string(),
                    reason: reason.as_str().to_string(),
                });
            }
        }
        // An institution rounds or cuts the quantity it reports (phase 9, section 2.14); a
        // network reports it exactly.
        let comparison = match self.source {
            ReadingSource::PluggySync => QuantityComparison::InstitutionPrecision,
            ReadingSource::WalletSync | ReadingSource::CoinbaseSync => QuantityComparison::Exact,
        };
        reconcile_with(
            &readings,
            &unreadable,
            ledger,
            &tracked,
            tolerance,
            comparison,
        )
    }

    /// The unreadable networks, with the `unavailable` source expanded over `ledger`.
    pub fn unreadable_rows(&self, ledger: &BTreeMap<i64, Decimal>) -> Vec<UnreadableRow> {
        let mut rows = self.unreadable.clone();
        if let Some(reason) = self.unavailable {
            rows.extend(ledger.keys().map(|asset_id| UnreadableRow {
                asset_id: *asset_id,
                network: COINBASE_NETWORK.to_string(),
                reason,
            }));
        }
        rows
    }
}

/// Ledger positions at given dates, reprocessed once per date.
pub struct LedgerAt {
    maps: crate::capabilities::common::DomainMaps,
    entries: Vec<pfip_domain::LedgerEntry>,
    states: BTreeMap<Date, pfip_domain::ReprocessedState>,
}

impl LedgerAt {
    pub fn load(store: &dyn StoreRead) -> Result<Self, AppError> {
        Ok(Self {
            maps: load_domain_maps(store)?,
            entries: store.list_all_active_entries()?,
            states: BTreeMap::new(),
        })
    }

    /// The non-zero quantities of the `crypto` and `stablecoin` assets of `account_id` at
    /// the end of `date`, entries of the day included.
    pub fn quantities(
        &mut self,
        account_id: i64,
        date: Date,
    ) -> Result<BTreeMap<i64, Decimal>, AppError> {
        self.positions(account_id, date, is_chain_asset_kind)
    }

    /// The non-zero quantities of the assets of `account_id` whose kind passes `keep`, at
    /// the end of `date`, entries of the day included.
    pub fn positions(
        &mut self,
        account_id: i64,
        date: Date,
        keep: impl Fn(AssetKind) -> bool,
    ) -> Result<BTreeMap<i64, Decimal>, AppError> {
        if !self.states.contains_key(&date) {
            let state = reprocess_ledger(
                &self.entries,
                &self.maps.accounts,
                &self.maps.assets,
                Some(date),
            )?;
            self.states.insert(date, state);
        }
        let Some(state) = self.states.get(&date) else {
            return Ok(BTreeMap::new());
        };
        Ok(state
            .positions
            .iter()
            .filter(|p| p.account_id == account_id && !p.quantity.is_zero())
            .filter(|p| {
                self.maps
                    .assets
                    .get(&p.asset_id)
                    .is_some_and(|a| keep(a.kind))
            })
            .map(|p| (p.asset_id, p.quantity.value()))
            .collect())
    }

    /// What a reading of `account_id` from `source` is compared with (section 2.9, step 9),
    /// the same in `wallet_sync`, `coinbase_sync` and `wallet_balance_get`:
    ///
    /// - `wallet_sync`: the ledger quantities at the end of `date`;
    /// - `coinbase_sync`: the same, except that, while a batch of the routine for the account
    ///   is in review (the newest when more than one), each asset it reconciles takes the
    ///   batch's expected position, the one the review screen shows;
    /// - `pluggy_sync` (phase 9, section 2.6): like `coinbase_sync`, over every asset kind
    ///   except `cash`, whose balance is declared and never a position.
    pub fn basis(
        &mut self,
        store: &dyn StoreRead,
        account_id: i64,
        source: ReadingSource,
        date: Date,
    ) -> Result<BTreeMap<i64, Decimal>, AppError> {
        let (mut quantities, routine, keep): (_, &str, fn(AssetKind) -> bool) = match source {
            ReadingSource::WalletSync => return self.quantities(account_id, date),
            ReadingSource::CoinbaseSync => (
                self.quantities(account_id, date)?,
                COINBASE_SYNC,
                is_chain_asset_kind,
            ),
            ReadingSource::PluggySync => (
                self.positions(account_id, date, is_institution_asset_kind)?,
                crate::pluggy::PLUGGY_SYNC,
                is_institution_asset_kind,
            ),
        };
        let Some(batch) = live_routine_batch(store, routine, account_id)? else {
            return Ok(quantities);
        };
        for row in &batch.validation.reconciliations {
            if row.account_id != account_id {
                continue;
            }
            let Some(asset_id) = row.asset_id else {
                continue;
            };
            if self
                .maps
                .assets
                .get(&asset_id)
                .is_some_and(|a| keep(a.kind))
            {
                quantities.insert(asset_id, row.expected_quantity);
            }
        }
        Ok(quantities)
    }
}

/// The asset kinds an institution read by the Open Finance holds as positions: every kind
/// except `cash`, whose balance is a declared value (phase 9, section 2.6).
pub fn is_institution_asset_kind(kind: AssetKind) -> bool {
    kind != AssetKind::Cash
}

/// Tolerance of a routine's configuration (`{"tolerance": "0"}`); exact when absent.
pub fn routine_tolerance(store: &dyn StoreRead, routine: &str) -> Result<Decimal, AppError> {
    config_decimal(&routine_config(store, routine)?, "tolerance", Decimal::ZERO)
}

// ============================================================================
// Coinbase balances
// ============================================================================

/// Balances of the Coinbase crypto accounts by currency code (uppercase), `wallet` and
/// `vault` summed (section 2.15). Fiat accounts and `dex_wallet` are left out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CoinbaseBalances {
    pub by_code: BTreeMap<String, Decimal>,
    /// Accounts whose currency or balance could not be read.
    pub unreadable_accounts: usize,
}

pub fn coinbase_balances(accounts: &[Value]) -> CoinbaseBalances {
    let mut out = CoinbaseBalances::default();
    for account in accounts {
        let kind = account.get("type").and_then(Value::as_str).unwrap_or("");
        let (code, currency_kind) = match account.get("currency") {
            Some(Value::Object(c)) => (
                c.get("code").and_then(Value::as_str),
                c.get("type").and_then(Value::as_str),
            ),
            Some(Value::String(code)) => (Some(code.as_str()), None),
            _ => (None, None),
        };
        if kind == "fiat" || currency_kind == Some("fiat") || kind == "dex_wallet" {
            continue;
        }
        if !matches!(kind, "wallet" | "vault") {
            out.unreadable_accounts += 1;
            continue;
        }
        let code = code.map(|c| c.trim().to_ascii_uppercase());
        // A number in JSON may have gone through floating point: only text is accepted.
        let amount = account
            .get("balance")
            .and_then(|b| b.get("amount"))
            .and_then(Value::as_str)
            .and_then(|raw| raw.trim().parse::<Decimal>().ok())
            .filter(|q| !q.is_sign_negative());
        let (Some(code), Some(amount)) = (code.filter(|c| !c.is_empty()), amount) else {
            out.unreadable_accounts += 1;
            continue;
        };
        let slot = out.by_code.entry(code).or_insert(Decimal::ZERO);
        match slot.checked_add(amount) {
            Some(sum) => *slot = sum,
            None => out.unreadable_accounts += 1,
        }
    }
    out
}

/// The active `crypto` or `stablecoin` asset of each currency code, by symbol (the lowest id
/// when more than one has it). Codes without an asset come back apart.
pub fn match_coinbase_assets(
    balances: &CoinbaseBalances,
    assets: &[Asset],
) -> (Vec<(i64, Decimal)>, Vec<String>) {
    let mut matched = Vec::new();
    let mut unmatched = Vec::new();
    for (code, quantity) in &balances.by_code {
        let found = assets
            .iter()
            .filter(|a| a.status == AssetStatus::Active && is_chain_asset_kind(a.kind))
            .filter(|a| {
                a.symbol
                    .as_deref()
                    .is_some_and(|s| s.trim().eq_ignore_ascii_case(code))
            })
            .map(|a| a.id)
            .min();
        match found {
            Some(asset_id) => matched.push((asset_id, *quantity)),
            None => unmatched.push(code.clone()),
        }
    }
    (matched, unmatched)
}

/// The reading of the Coinbase account out of the accounts listed by the API.
pub fn coinbase_reading(
    account_id: i64,
    read_at: &str,
    accounts: &[Value],
    assets: &[Asset],
) -> (AccountReading, CoinbaseReadCounts) {
    let balances = coinbase_balances(accounts);
    let (matched, unmatched) = match_coinbase_assets(&balances, assets);
    let reading = AccountReading {
        account_id,
        source: ReadingSource::CoinbaseSync,
        read_at: Some(read_at.to_string()),
        readings: matched
            .iter()
            .map(|(asset_id, quantity)| ReadingRow {
                asset_id: *asset_id,
                network: COINBASE_NETWORK.to_string(),
                quantity: *quantity,
                block_ref: None,
                provider: PROVIDER_COINBASE.to_string(),
            })
            .collect(),
        unreadable: Vec::new(),
        tracked: matched.iter().map(|(id, _)| *id).collect(),
        unavailable: None,
    };
    let counts = CoinbaseReadCounts {
        currencies: balances.by_code.len(),
        currencies_without_asset: unmatched.len(),
        unreadable_accounts: balances.unreadable_accounts,
    };
    (reading, counts)
}

/// Counts of one read of the Coinbase balances, for the run summary.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CoinbaseReadCounts {
    pub currencies: usize,
    pub currencies_without_asset: usize,
    pub unreadable_accounts: usize,
}

// ============================================================================
// Alerts
// ============================================================================

pub(crate) fn live_alerts_of_kind(
    store: &dyn StoreRead,
    kind: AlertKind,
) -> Result<Vec<AlertRecord>, AppError> {
    store.list_alerts(&AlertFilter {
        statuses: LIVE_STATUSES.to_vec(),
        kind: Some(kind),
        ..AlertFilter::default()
    })
}

pub(crate) fn asset_labels(assets: &[Asset]) -> BTreeMap<i64, String> {
    assets.iter().map(|a| (a.id, asset_label(a))).collect()
}

/// The `wallet_mismatch` changes of one account reading.
pub(crate) fn mismatch_changes(
    account: &Account,
    reading: &AccountReading,
    recons: &[AssetReconciliation],
    labels: &BTreeMap<i64, String>,
    live: &[AlertRecord],
) -> Vec<AlertChange> {
    let facts = WalletMismatchFacts {
        account_id: account.id,
        account_name: account.name.clone(),
        source: reading.source,
        read_at: reading.read_at.clone().unwrap_or_default(),
        asset_labels: labels.clone(),
    };
    let live: Vec<_> = live.iter().map(AlertRecord::to_live).collect();
    wallet_mismatch_changes(&facts, recons, &live)
}

pub(crate) fn skipped(reason: &str) -> Value {
    json!({ "skipped": true, "reason": reason })
}

pub(crate) fn status_counts(recons: &[AssetReconciliation]) -> BTreeMap<&'static str, usize> {
    let mut counts = BTreeMap::new();
    for r in recons {
        *counts.entry(r.status.as_str()).or_insert(0) += 1;
    }
    counts
}

// ============================================================================
// Routine `wallet_sync` (section 2.7)
// ============================================================================

struct WalletSyncPlan {
    wallets: Vec<(Account, WalletPlan)>,
    budget: Vec<ProviderBudgetState>,
    month: String,
}

async fn record_chain_usage(
    service: &AppService,
    month: String,
    usage: Vec<ProviderUsageDelta>,
) -> Result<(), AppError> {
    if usage.iter().all(|u| u.units == 0) {
        return Ok(());
    }
    service
        .store()
        .with_write(false, move |tx| {
            for u in usage.iter().filter(|u| u.units > 0) {
                let delta = i64::try_from(u.units).unwrap_or(i64::MAX);
                tx.increment_market_usage(&u.provider, &month, delta)?;
            }
            Ok(())
        })
        .await
}

/// One balance per account, asset and network: the addresses of a network summed, the
/// highest block kept. `wallet_reading` keeps no address, so two rows of the same network at
/// the same instant could not be told apart. A network where some address failed for the
/// asset gives no row: a partial sum would pass for the whole balance.
fn network_totals(outcome: &WalletChainOutcome) -> Vec<WalletChainBalance> {
    let failed: BTreeSet<(i64, i64, Network)> = outcome
        .failures
        .iter()
        .map(|f| (f.account_id, f.asset_id, f.network))
        .collect();
    let mut totals: BTreeMap<(i64, i64, Network), WalletChainBalance> = BTreeMap::new();
    let mut overflowed: BTreeSet<(i64, i64, Network)> = BTreeSet::new();
    for b in &outcome.balances {
        let key = (b.account_id, b.asset_id, b.network);
        if failed.contains(&key) {
            continue;
        }
        match totals.get_mut(&key) {
            None => {
                totals.insert(key, b.clone());
            }
            Some(total) => {
                match total.quantity.checked_add(b.quantity) {
                    Some(sum) => total.quantity = sum,
                    None => {
                        overflowed.insert(key);
                    }
                }
                total.block_ref = higher_block(total.block_ref.take(), b.block_ref.clone());
            }
        }
    }
    totals
        .into_iter()
        .filter(|(key, _)| !overflowed.contains(key))
        .map(|(_, total)| total)
        .collect()
}

/// The higher of two block numbers (decimal text without leading zeros).
fn higher_block(a: Option<String>, b: Option<String>) -> Option<String> {
    match (a, b) {
        (Some(a), Some(b)) => Some(if (b.len(), &b) > (a.len(), &a) { b } else { a }),
        (a, b) => a.or(b),
    }
}

/// Failures grouped by network and reason, for the summary and the error message.
fn failures_by_network(failures: &[WalletChainFailure]) -> Vec<Value> {
    let mut grouped: BTreeMap<(&'static str, &'static str), usize> = BTreeMap::new();
    for f in failures {
        *grouped
            .entry((f.network.as_str(), f.reason.as_str()))
            .or_insert(0) += 1;
    }
    grouped
        .into_iter()
        .map(|((network, reason), assets)| {
            json!({ "network": network, "reason": reason, "assets": assets })
        })
        .collect()
}

/// Runs `wallet_sync`: reads the balances of every wallet account, writes the readings, the
/// provider usage and the `wallet_mismatch` changes in one transaction, and returns a summary
/// with counts only.
pub async fn run_wallet_sync(service: &AppService) -> Result<Value, AppError> {
    let clock = service.clock().clone();
    let month = usage_month(clock.today_sao_paulo());
    let month_for_read = month.clone();
    let plan = service
        .store()
        .with_read(move |r| {
            let assets = r.list_all_assets()?;
            let wallets = r
                .list_all_accounts()?
                .into_iter()
                .filter(is_wallet_connection)
                .map(|a| {
                    let plan = wallet_plan(&a, &assets);
                    (a, plan)
                })
                .collect();
            let usage = r.list_market_usage(Some(&month_for_read))?;
            Ok(WalletSyncPlan {
                wallets,
                budget: chain_budget(&usage, &month_for_read),
                month: month_for_read,
            })
        })
        .await?;
    if plan.wallets.is_empty() {
        return Ok(skipped(
            "Nenhuma conta crypto_wallet ativa com endereços em external_refs.wallet.addresses.",
        ));
    }

    // No network of any wallet has a provider: nothing could be read, like the Coinbase
    // without a key. With some network configured, the others come back `not_configured`.
    let providers = service.connections().chain_providers();
    let any_provider = plan
        .wallets
        .iter()
        .flat_map(|(account, _)| wallet_networks(account))
        .any(|n| providers.get(n.as_str()).is_some_and(Option::is_some));
    if !any_provider {
        return Ok(skipped(
            "Nenhuma rede das carteiras tem provedor configurado. Guarde a chave do Alchemy com `pfip secret set alchemy` ou configure uma URL por rede em [connections.rpc].",
        ));
    }

    let queries: Vec<WalletChainQuery> = plan
        .wallets
        .iter()
        .flat_map(|(_, p)| p.queries.iter().cloned())
        .collect();
    let read_at = clock.now_utc_iso();
    let outcome = read_chain_balances(service.connections().as_ref(), queries, &plan.budget).await;

    // Total failure: nothing read, and some configured network failed. Networks without a
    // provider alone do not make it an error.
    let configured_failed = outcome
        .failures
        .iter()
        .any(|f| f.reason != ChainReadFailure::NotConfigured);
    if outcome.balances.is_empty() && configured_failed {
        record_chain_usage(service, plan.month.clone(), outcome.usage.clone()).await?;
        let detail = failures_by_network(&outcome.failures)
            .iter()
            .map(|f| {
                format!(
                    "{} ({})",
                    f["network"].as_str().unwrap_or_default(),
                    f["reason"].as_str().unwrap_or_default()
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        return Err(AppError::internal(
            "wallet-sync-all-failed",
            format!("Nenhuma rede foi lida. Falhas por rede: {detail}."),
        ));
    }

    let WalletSyncPlan { wallets, month, .. } = plan;
    service
        .store()
        .with_write(false, move |tx| {
            let assets = tx.list_all_assets()?;
            let labels = asset_labels(&assets);
            let tolerance = routine_tolerance(tx, WALLET_SYNC)?;

            // 1. The readings that succeeded, one per account, asset and network.
            let new_readings: Vec<NewWalletReading> = network_totals(&outcome)
                .into_iter()
                .map(|b| NewWalletReading {
                    account_id: b.account_id,
                    asset_id: b.asset_id,
                    network: b.network.as_str().to_string(),
                    source: ReadingSource::WalletSync,
                    provider: b.provider,
                    quantity: b.quantity,
                    block_ref: b.block_ref,
                    read_at: read_at.clone(),
                })
                .collect();
            tx.insert_wallet_readings(&new_readings)?;

            // 2. The units spent, by provider.
            for u in outcome.usage.iter().filter(|u| u.units > 0) {
                let delta = i64::try_from(u.units).unwrap_or(i64::MAX);
                tx.increment_market_usage(&u.provider, &month, delta)?;
            }

            // 3. Reconciliation and alerts, per account.
            let live = live_alerts_of_kind(tx, AlertKind::WalletMismatch)?;
            let mut ledger = LedgerAt::load(tx)?;
            let mut changes = Vec::new();
            let mut statuses: BTreeMap<&'static str, usize> = BTreeMap::new();
            for (account, wallet) in &wallets {
                let reading = AccountReading::from_chain(
                    account.id,
                    &read_at,
                    wallet.tracked.clone(),
                    &outcome,
                );
                let date = reading
                    .reading_date()
                    .unwrap_or_else(|| fallback_date(&read_at));
                let quantities = ledger.quantities(account.id, date)?;
                let recons = reading.reconcile(&quantities, tolerance);
                for (status, n) in status_counts(&recons) {
                    *statuses.entry(status).or_insert(0) += n;
                }
                changes.extend(mismatch_changes(account, &reading, &recons, &labels, &live));
            }
            let alerts = apply_alert_changes(tx, live, changes, WALLET_SYNC, &read_at)?;

            let networks_read: BTreeSet<(i64, &str)> = outcome
                .balances
                .iter()
                .map(|b| (b.account_id, b.network.as_str()))
                .collect();
            let assets_read: BTreeSet<(i64, i64)> = outcome
                .balances
                .iter()
                .map(|b| (b.account_id, b.asset_id))
                .collect();
            let unreadable: BTreeSet<(i64, i64, &str)> = outcome
                .failures
                .iter()
                .map(|f| (f.account_id, f.asset_id, f.network.as_str()))
                .collect();
            Ok(json!({
                "accounts": wallets.len(),
                "networks_read": networks_read.len(),
                "assets_read": assets_read.len(),
                "readings": new_readings.len(),
                "unreadable": unreadable.len(),
                "partial": !outcome.failures.is_empty(),
                "failures": failures_by_network(&outcome.failures),
                "statuses": statuses,
                "alerts": alerts.to_json(),
            }))
        })
        .await
}

/// Fallback date of a reading whose instant does not parse (never expected): its first ten
/// characters, or the epoch.
fn fallback_date(read_at: &str) -> Date {
    read_at
        .get(..10)
        .and_then(|d| d.parse().ok())
        .unwrap_or(Date::constant(1970, 1, 1))
}

// ============================================================================
// Routine `coinbase_sync` (sections 2.9 to 2.11)
// ============================================================================

/// The account of `coinbase_sync`: exactly one active account with
/// `external_refs.coinbase.sync = true`. `None` when there is none.
pub fn coinbase_target(store: &dyn StoreRead) -> Result<Option<Account>, AppError> {
    let mut targets: Vec<Account> = store
        .list_all_accounts()?
        .into_iter()
        .filter(is_coinbase_connection)
        .collect();
    match targets.len() {
        0 => Ok(None),
        1 => Ok(targets.pop()),
        n => Err(AppError::validation(
            "external_refs.coinbase",
            format!(
                "{n} contas têm external_refs.coinbase.sync = true, e há uma chave da Coinbase só por ambiente."
            ),
            "Deixe `sync: true` em uma conta só, com `account_upsert`.",
        )),
    }
}

/// Transaction id of a ledger or batch `external_id`, without the `:sell`/`:buy` suffix of
/// the legs of a trade.
fn coinbase_tx_id(external_id: &str) -> &str {
    external_id
        .strip_suffix(":sell")
        .or_else(|| external_id.strip_suffix(":buy"))
        .unwrap_or(external_id)
}

/// What the store already knows about the Coinbase account (section 2.9, steps 3 and 5).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CoinbaseKnown {
    /// Date of the latest active entry of the account from `coinbase_csv` or `coinbase_api`.
    pub latest_entry_date: Option<Date>,
    /// Transaction ids in `external_id` of the active entries of the account, of the lines
    /// of its live batches and of the lines of the batches of `coinbase_sync` the person
    /// discarded: a discard is a decision, and its transactions do not come back.
    pub known_ids: BTreeSet<String>,
    /// Transaction ids that came, with a final status, in an earlier `connection_data`
    /// document of the account. Filters only transactions that produce no entry: one that
    /// produces an entry is new until its `external_id` is known, so a document whose
    /// `import_run` failed is read again by the next run.
    pub seen_final_ids: BTreeSet<String>,
}

pub fn coinbase_known(store: &dyn StoreRead, account_id: i64) -> Result<CoinbaseKnown, AppError> {
    let mut known = CoinbaseKnown::default();
    let mut coinbase_entry_ids: BTreeSet<i64> = BTreeSet::new();
    let routine_author = Actor::system(COINBASE_SYNC);
    for batch in store.list_import_batches(&ImportBatchFilter::default())? {
        let from_coinbase = matches!(
            batch.importer.as_deref(),
            Some(COINBASE_API_IMPORTER | COINBASE_CSV_IMPORTER)
        );
        let live = matches!(
            batch.status,
            ImportBatchStatus::Draft | ImportBatchStatus::Validated
        );
        let committed = batch.status == ImportBatchStatus::Committed;
        // Only the routine's own discarded batches: a discarded CSV batch says nothing about
        // what the person wants from the connection.
        let discarded_by_person = batch.status == ImportBatchStatus::Discarded
            && batch.created_by == routine_author.as_str();
        if !live && !discarded_by_person && !(committed && from_coinbase) {
            continue;
        }
        for line in store.list_import_entries(batch.id)? {
            if committed && let Some(id) = line.ledger_entry_id {
                coinbase_entry_ids.insert(id);
            }
            if (live || discarded_by_person)
                && line.payload.get("account_id").and_then(Value::as_i64) == Some(account_id)
                && let Some(external_id) = line.payload.get("external_id").and_then(Value::as_str)
            {
                known
                    .known_ids
                    .insert(coinbase_tx_id(external_id).to_string());
            }
        }
    }
    for entry in store
        .list_all_active_entries()?
        .into_iter()
        .filter(|e| e.account_id == account_id)
    {
        if let Some(external_id) = &entry.external_id {
            known
                .known_ids
                .insert(coinbase_tx_id(external_id).to_string());
        }
        if coinbase_entry_ids.contains(&entry.id) {
            known.latest_entry_date = known.latest_entry_date.max(Some(entry.date));
        }
    }
    let documents = store.list_documents(&DocumentFilter {
        account_id: Some(account_id),
        kind: Some(DocumentKind::ConnectionData),
        ..DocumentFilter::default()
    })?;
    for document in documents {
        let Some(full) = store.get_document_with_content(document.id)? else {
            continue;
        };
        let Ok(content) = serde_json::from_slice::<Value>(&full.content) else {
            continue;
        };
        let transactions = content
            .get("transactions")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        for item in transactions {
            let tx = item.get("transaction").unwrap_or(item);
            let status = tx.get("status").and_then(Value::as_str).unwrap_or("");
            if COINBASE_FINAL_STATUSES.contains(&status)
                && let Some(id) = tx.get("id").and_then(Value::as_str)
            {
                known.seen_final_ids.insert(id.to_string());
            }
        }
    }
    Ok(known)
}

/// The live batch of the account created by `routine`, the newest when more than one.
pub(crate) fn live_routine_batch(
    store: &dyn StoreRead,
    routine: &str,
    account_id: i64,
) -> Result<Option<ImportBatchRecord>, AppError> {
    let author = Actor::system(routine);
    let mut newest: Option<ImportBatchRecord> = None;
    for batch in store.list_import_batches(&ImportBatchFilter::default())? {
        if batch.created_by != author.as_str()
            || !matches!(
                batch.status,
                ImportBatchStatus::Draft | ImportBatchStatus::Validated
            )
            || newest.as_ref().is_some_and(|n| n.id > batch.id)
        {
            continue;
        }
        let document = store.get_document(batch.document_id)?;
        if document.and_then(|d| d.account_id) == Some(account_id) {
            newest = Some(batch);
        }
    }
    Ok(newest)
}

/// Whether the batch may be committed without review (section 2.11): no block and no
/// warning other than lines skipped by rule, on the batch and on its lines.
pub(crate) fn batch_is_clean(
    batch: &ImportBatchRecord,
    lines: &[crate::ports::ImportEntryRecord],
) -> bool {
    batch.status == ImportBatchStatus::Validated
        && batch.validation.valid_for_commit
        && batch.validation.blockers.is_empty()
        && batch
            .validation
            .warnings
            .iter()
            .all(|w| w.code == SKIPPED_LINE_WARNING)
        && lines
            .iter()
            .flat_map(|l| l.issues.iter())
            .all(|i| i.code == SKIPPED_LINE_WARNING)
}

/// What `coinbase_sync` decided about the new transactions.
#[derive(Debug, Clone, Default)]
struct CoinbaseImport {
    document_id: Option<i64>,
    batch: Option<ImportBatchRecord>,
    batch_entries: usize,
    committed: bool,
    skipped_only: bool,
}

/// What the `coinbase_api` importer makes of a document, without writing anything.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct DryParse {
    /// Transaction ids behind the entries (`external_id` without `:sell`/`:buy`).
    entry_tx_ids: BTreeSet<String>,
    entries: usize,
    unparsed: bool,
}

impl DryParse {
    /// Every transaction is skipped by rule: no entry and no unparsed line.
    fn only_skipped(&self) -> bool {
        self.entries == 0 && !self.unparsed
    }
}

fn transaction_id(tx: &Value) -> Option<&str> {
    tx.get("id").and_then(Value::as_str)
}

/// The `connection_data` document of `transactions`, as bytes.
fn snapshot_bytes(
    port: &dyn ConnectionPort,
    read_ts: Timestamp,
    accounts: &[Value],
    transactions: &[(String, Value)],
) -> Result<Vec<u8>, AppError> {
    let snapshot = port.coinbase_snapshot(read_ts, accounts.to_vec(), transactions.to_vec());
    serde_json::to_vec_pretty(&snapshot).map_err(|err| {
        AppError::internal(
            "coinbase-snapshot-serialize",
            format!("Falha ao montar o documento da Coinbase: {err}"),
        )
    })
}

/// Dry parse of a document by the `coinbase_api` importer, on an unregistered copy.
async fn dry_parse(
    service: &AppService,
    account: &Account,
    filename: &str,
    content: &[u8],
    now_iso: &str,
) -> Result<DryParse, AppError> {
    let document = DocumentWithContent {
        record: DocumentRecord {
            id: 0,
            sha256: String::new(),
            filename: filename.to_string(),
            mime: "application/json".to_string(),
            size_bytes: i64::try_from(content.len()).unwrap_or(i64::MAX),
            text: None,
            kind: DocumentKind::ConnectionData,
            account_id: Some(account.id),
            period_start: None,
            period_end: None,
            registered_by: Actor::system(COINBASE_SYNC).as_str().to_string(),
            registered_at: now_iso.to_string(),
        },
        content: content.to_vec(),
    };
    let importer = service.importer().clone();
    service
        .store()
        .with_read(move |r| {
            let accounts = r.list_all_accounts()?;
            let assets = r.list_all_assets()?;
            let institution_map = load_institution_map(r)?;
            let prices = r.list_all_prices()?;
            let fx_rates = r.list_all_fx_rates()?;
            let out = importer.run_importer(
                Some(COINBASE_API_IMPORTER),
                &document,
                &accounts,
                &assets,
                &institution_map,
                &prices,
                &fx_rates,
            )?;
            Ok(DryParse {
                entry_tx_ids: out
                    .entries
                    .iter()
                    .filter_map(|e| e.payload.get("external_id").and_then(Value::as_str))
                    .map(|id| coinbase_tx_id(id).to_string())
                    .collect(),
                entries: out.entries.len(),
                unparsed: out.warnings.iter().any(|w| w.code == UNPARSED_LINE_WARNING),
            })
        })
        .await
}

/// Runs `coinbase_sync`. Every Coinbase call happens before any write except the
/// permission setting; a failed call is an error of the routine, with no document and no
/// batch.
pub async fn run_coinbase_sync(service: &AppService) -> Result<Value, AppError> {
    let clock = service.clock().clone();
    let port = service.connections().clone();
    let actor = Actor::system(COINBASE_SYNC);

    let Some(account) = service.store().with_read(coinbase_target).await? else {
        return Ok(skipped(
            "Nenhuma conta ativa com external_refs.coinbase.sync = true.",
        ));
    };
    if !port.coinbase_configured() {
        return Ok(skipped(
            "A chave da Coinbase não está guardada: use `pfip connect coinbase`.",
        ));
    }
    let refs = coinbase_refs(&account).unwrap_or_default();

    // Step 2: the permissions, checked again at every run and kept for `connection_list`.
    let permissions = port.coinbase_permissions().await?;
    let checked_at = clock.now_utc_iso();
    service
        .store()
        .with_write(false, move |tx| {
            record_coinbase_permissions(tx, &permissions, &checked_at)
        })
        .await?;
    if !permissions.is_read_only() {
        return Err(AppError::not_supported(
            None::<&str>,
            "A chave da Coinbase tem permissão de negociar ou de transferir. A sincronização parou sem ler nada.",
            "Remova a chave com `pfip connect coinbase --remove`, crie na Coinbase uma chave só com a permissão View e guarde-a com `pfip connect coinbase`.",
        ));
    }

    // Step 3: where to start reading.
    let account_id = account.id;
    let (known, overlap_days) = service
        .store()
        .with_read(move |r| {
            let overlap = config_days(
                &routine_config(r, COINBASE_SYNC)?,
                "overlap_days",
                DEFAULT_OVERLAP_DAYS,
            )?;
            Ok((coinbase_known(r, account_id)?, overlap))
        })
        .await?;
    let since = known
        .latest_entry_date
        .and_then(|d| d.checked_sub(Span::new().days(overlap_days)).ok());

    // Step 4: the accounts and the transactions since then.
    let accounts = port.coinbase_accounts().await?;
    let mut transactions: Vec<(String, Value)> = Vec::new();
    for coinbase_account in &accounts {
        let Some(id) = coinbase_account.get("id").and_then(Value::as_str) else {
            continue;
        };
        for tx in port.coinbase_transactions(id, since).await? {
            transactions.push((id.to_string(), tx));
        }
    }
    let read_ts = clock.now_utc();
    let read_ts = Timestamp::from_second(read_ts.as_second()).unwrap_or(read_ts);
    let read_at = read_ts.strftime("%Y-%m-%dT%H:%M:%SZ").to_string();
    let read_date = TimeZone::UTC.to_datetime(read_ts).date();

    // Step 5: only what is new. A transaction whose id is in an entry, a live batch line or
    // a line of a routine batch the person discarded is known. One that came with a final status in an earlier document is dropped only
    // when it produces no entry (skipped by rule or unparsed).
    let read_count = transactions.len();
    let filename = format!("coinbase-{read_date}.json");
    let candidates: Vec<(String, Value)> = transactions
        .into_iter()
        .filter(|(_, tx)| transaction_id(tx).is_none_or(|id| !known.known_ids.contains(id)))
        .collect();
    let any_seen = candidates
        .iter()
        .any(|(_, tx)| transaction_id(tx).is_some_and(|id| known.seen_final_ids.contains(id)));
    let new_transactions: Vec<(String, Value)> = if any_seen {
        let content = snapshot_bytes(port.as_ref(), read_ts, &accounts, &candidates)?;
        let parsed = dry_parse(service, &account, &filename, &content, &read_at).await?;
        candidates
            .into_iter()
            .filter(|(_, tx)| {
                transaction_id(tx).is_none_or(|id| {
                    parsed.entry_tx_ids.contains(id) || !known.seen_final_ids.contains(id)
                })
            })
            .collect()
    } else {
        candidates
    };

    let new_count = new_transactions.len();

    // Steps 6 to 8.
    let mut import = CoinbaseImport::default();
    if !new_transactions.is_empty() {
        let content = snapshot_bytes(port.as_ref(), read_ts, &accounts, &new_transactions)?;
        import.skipped_only = dry_parse(service, &account, &filename, &content, &read_at)
            .await?
            .only_skipped();
        let registered = service
            .execute::<DocumentRegister>(
                actor.clone(),
                TokenProfile::Full,
                DocumentRegisterInput {
                    content_base64: Some(
                        base64::engine::general_purpose::STANDARD.encode(&content),
                    ),
                    filename: Some(filename),
                    mime: Some("application/json".to_string()),
                    kind: Some(DocumentKind::ConnectionData),
                    account_id: Some(account.id),
                    period_start: since,
                    period_end: Some(read_date),
                    ..DocumentRegisterInput::default()
                },
            )
            .await?;
        import.document_id = Some(registered.document.id);
        if !import.skipped_only {
            let run = service
                .execute::<ImportRun>(
                    actor.clone(),
                    TokenProfile::Full,
                    ImportRunInput {
                        document_id: registered.document.id,
                        importer: Some(COINBASE_API_IMPORTER.to_string()),
                        institution_map: None,
                        dry_run: false,
                        idempotency_key: None,
                    },
                )
                .await
                .map_err(|mut err| {
                    err.message = format!(
                        "{} O documento {} da Coinbase foi gravado sem lote; a próxima execução lê de novo as transações que geram lançamento.",
                        err.message, registered.document.id
                    );
                    err
                })?;
            import.batch_entries = run.entries.len();
            let clean = batch_is_clean(&run.batch, &run.entries);
            if refs.auto_commit && clean && !run.entries.is_empty() {
                let committed = service
                    .execute::<ImportBatchCommit>(
                        actor.clone(),
                        TokenProfile::Full,
                        ImportBatchCommitInput {
                            batch_id: run.batch.id,
                            companion_batch_ids: Vec::new(),
                            allow_mismatch: false,
                            reason: Some(
                                "Confirmação automática da rotina coinbase_sync: validação sem bloqueio e sem aviso.".to_string(),
                            ),
                            dry_run: false,
                            idempotency_key: None,
                        },
                    )
                    .await?;
                import.committed = true;
                import.batch = Some(committed.batch);
            } else {
                import.batch = Some(run.batch);
            }
        }
    }

    // Step 9: balances, readings and alerts, in one transaction.
    let summary_import = import.clone();
    let account_for_write = account.clone();
    service
        .store()
        .with_write(false, move |tx| {
            let account = account_for_write;
            let assets = tx.list_all_assets()?;
            let labels = asset_labels(&assets);
            let tolerance = routine_tolerance(tx, COINBASE_SYNC)?;
            let (reading, counts) = coinbase_reading(account.id, &read_at, &accounts, &assets);

            let new_readings: Vec<NewWalletReading> = reading
                .readings
                .iter()
                .map(|r| NewWalletReading {
                    account_id: account.id,
                    asset_id: r.asset_id,
                    network: COINBASE_NETWORK.to_string(),
                    source: ReadingSource::CoinbaseSync,
                    provider: PROVIDER_COINBASE.to_string(),
                    quantity: r.quantity,
                    block_ref: None,
                    read_at: read_at.clone(),
                })
                .collect();
            tx.insert_wallet_readings(&new_readings)?;

            // The position after the batch in review, when there is one (section 2.9, step 9).
            let basis = LedgerAt::load(tx)?.basis(
                tx,
                account.id,
                ReadingSource::CoinbaseSync,
                read_date,
            )?;
            let recons = reading.reconcile(&basis, tolerance);

            let live_mismatch = live_alerts_of_kind(tx, AlertKind::WalletMismatch)?;
            let mut changes =
                mismatch_changes(&account, &reading, &recons, &labels, &live_mismatch);
            let mut known_alerts = live_mismatch;

            let mut in_review = None;
            if let Some(batch) = summary_import
                .batch
                .as_ref()
                .filter(|_| !summary_import.committed)
            {
                let condition = batch_review_condition(&BatchReviewFacts {
                    source: ReadingSource::CoinbaseSync,
                    batch_id: batch.id,
                    account_name: account.name.clone(),
                    entries: u32::try_from(summary_import.batch_entries).unwrap_or(u32::MAX),
                    blocks: u32::try_from(batch.validation.blockers.len()).unwrap_or(u32::MAX),
                    warnings: u32::try_from(batch.validation.warnings.len()).unwrap_or(u32::MAX),
                });
                let key = batch_review_group_key(batch.id);
                let live_review: Vec<AlertRecord> =
                    live_alerts_of_kind(tx, AlertKind::BatchReview)?
                        .into_iter()
                        .filter(|a| a.group_key == key)
                        .collect();
                let live: Vec<_> = live_review.iter().map(AlertRecord::to_live).collect();
                changes.extend(reconcile_alerts(&[condition], &live, Decimal::ZERO));
                known_alerts.extend(live_review);
                in_review = Some(batch.id);
            }
            let alerts: AlertReconcileSummary =
                apply_alert_changes(tx, known_alerts, changes, COINBASE_SYNC, &read_at)?;

            let batch_status = summary_import.batch.as_ref().map(|b| {
                if summary_import.committed {
                    "committed"
                } else {
                    b.status.as_str()
                }
            });
            Ok(json!({
                "transactions_read": read_count,
                "new_transactions": new_count,
                "since": since.map(|d| d.to_string()),
                "document_id": summary_import.document_id,
                "skipped_only": summary_import.skipped_only,
                "batch_id": summary_import.batch.as_ref().map(|b| b.id),
                "batch_status": batch_status,
                "batch_entries": summary_import.batch_entries,
                "auto_commit": refs.auto_commit,
                "auto_committed": summary_import.committed,
                "in_review": in_review,
                "currencies": counts.currencies,
                "currencies_without_asset": counts.currencies_without_asset,
                "unreadable_accounts": counts.unreadable_accounts,
                "readings": new_readings.len(),
                "statuses": status_counts(&recons),
                "alerts": alerts.to_json(),
            }))
        })
        .await
}
