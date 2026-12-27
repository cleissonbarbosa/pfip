//! Wallet balance readers behind the [`ChainReader`] port (spec section 2.3).
//!
//! Each reader speaks the standard protocol of its family (EVM JSON-RPC,
//! Solana JSON-RPC, the mempool.space REST API), so any node can replace the
//! default provider. One network failing never stops the others; every queried
//! asset ends up either in `balances` or in `failures`.

pub mod bitcoin;
pub mod evm;
mod rpc;
pub mod solana;

use std::collections::BTreeMap;
use std::fmt;

use async_trait::async_trait;
use reqwest::Client;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::address::validate_address;
use crate::http::{build_client, normalize_base_url};
use crate::network::{Network, NetworkFamily};
use crate::secret::SecretString;

/// Provider name of the Alchemy endpoints built from the `alchemy` secret.
pub const PROVIDER_ALCHEMY: &str = "alchemy";

/// Provider name of a node URL configured in `[connections.rpc]`.
pub const PROVIDER_RPC: &str = "rpc";

/// Provider name of the default Bitcoin reader.
pub const PROVIDER_MEMPOOL_SPACE: &str = "mempool_space";

/// Default mempool.space REST base URL.
pub const DEFAULT_MEMPOOL_BASE_URL: &str = "https://mempool.space";

/// Units charged per call, by provider. Alchemy counts compute units (CU),
/// from <https://www.alchemy.com/docs/reference/compute-unit-costs>, checked
/// on 2026-12-10. Other providers count one unit per call.
pub mod costs {
    pub const ALCHEMY_ETH_GET_BALANCE: u64 = 20;
    pub const ALCHEMY_ETH_CALL: u64 = 26;
    pub const ALCHEMY_ETH_BLOCK_NUMBER: u64 = 10;
    pub const ALCHEMY_SOLANA_GET_BALANCE: u64 = 10;
    pub const ALCHEMY_SOLANA_GET_TOKEN_ACCOUNTS_BY_OWNER: u64 = 10;
    /// mempool.space and configured RPC nodes: one unit per call.
    pub const PER_CALL: u64 = 1;
}

/// Alchemy network slug used in `https://{slug}.g.alchemy.com/v2/{key}`.
/// Bitcoin is not read through Alchemy.
pub const fn alchemy_slug(network: Network) -> Option<&'static str> {
    match network {
        Network::Ethereum => Some("eth-mainnet"),
        Network::Arbitrum => Some("arb-mainnet"),
        Network::Optimism => Some("opt-mainnet"),
        Network::Base => Some("base-mainnet"),
        Network::Polygon => Some("polygon-mainnet"),
        Network::Bnb => Some("bnb-mainnet"),
        Network::Solana => Some("solana-mainnet"),
        Network::Bitcoin => None,
    }
}

/// A token to read on one network: the asset and its contract (EVM) or mint (Solana).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenQuery {
    pub asset_id: i64,
    pub contract: String,
}

/// What to read for one address of one account on one network.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainQuery {
    pub account_id: i64,
    pub network: Network,
    pub address: String,
    /// The asset marked `native` on this network, if any.
    pub native_asset_id: Option<i64>,
    pub tokens: Vec<TokenQuery>,
}

impl fmt::Debug for ChainQuery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChainQuery")
            .field("account_id", &self.account_id)
            .field("network", &self.network)
            .field("address", &"[REDACTED]")
            .field("native_asset_id", &self.native_asset_id)
            .field("tokens", &self.tokens)
            .finish()
    }
}

/// A balance read from the network, already converted to an exact decimal.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainBalance {
    pub account_id: i64,
    pub asset_id: i64,
    pub network: Network,
    pub quantity: Decimal,
    /// Block number (EVM) or slot (Solana), as decimal text, when the provider informs it.
    pub block_ref: Option<String>,
    pub provider: String,
}

impl fmt::Debug for ChainBalance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChainBalance")
            .field("account_id", &self.account_id)
            .field("asset_id", &self.asset_id)
            .field("network", &self.network)
            .field("quantity", &"[REDACTED]")
            .field("block_ref", &self.block_ref)
            .field("provider", &self.provider)
            .finish()
    }
}

/// Why an asset could not be read on a network.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureReason {
    /// No provider for the network: no `alchemy` secret and no configured URL.
    NotConfigured,
    /// Transport failure, timeout or an HTTP error status.
    Unavailable,
    /// HTTP 429 or a JSON-RPC rate-limit error. Not retried here.
    RateLimited,
    /// The integer does not fit an exact decimal.
    OutOfRange,
    /// The response, the address or the contract could not be interpreted.
    Malformed,
    /// The monthly unit cap of the provider would be exceeded.
    BudgetExhausted,
}

impl FailureReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            FailureReason::NotConfigured => "not_configured",
            FailureReason::Unavailable => "unavailable",
            FailureReason::RateLimited => "rate_limited",
            FailureReason::OutOfRange => "out_of_range",
            FailureReason::Malformed => "malformed",
            FailureReason::BudgetExhausted => "budget_exhausted",
        }
    }

    /// Short Portuguese description, for people and for the model.
    pub const fn description(self) -> &'static str {
        match self {
            FailureReason::NotConfigured => {
                "Nenhum provedor configurado para a rede: guarde o segredo alchemy ou configure uma URL em [connections.rpc]."
            }
            FailureReason::Unavailable => "O provedor da rede não respondeu ou respondeu com erro.",
            FailureReason::RateLimited => "O provedor da rede limitou as chamadas (HTTP 429).",
            FailureReason::OutOfRange => {
                "O saldo lido não cabe em decimal exato (mais de 28 dígitos significativos)."
            }
            FailureReason::Malformed => {
                "A resposta do provedor, o endereço ou o contrato não pôde ser interpretado."
            }
            FailureReason::BudgetExhausted => "O orçamento mensal do provedor acabou.",
        }
    }
}

impl fmt::Display for FailureReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// An asset that could not be read on one network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainFailure {
    pub account_id: i64,
    pub asset_id: i64,
    pub network: Network,
    pub reason: FailureReason,
}

/// Units and calls spent on one provider during a read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderUsage {
    pub provider: String,
    pub units: u64,
    pub calls: u64,
}

/// Result of a read: every queried asset is in `balances` or in `failures`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainReadOutcome {
    pub balances: Vec<ChainBalance>,
    pub failures: Vec<ChainFailure>,
    pub usage: Vec<ProviderUsage>,
}

impl ChainReadOutcome {
    /// Nothing was read and something failed: the routine treats it as an error.
    pub fn all_failed(&self) -> bool {
        self.balances.is_empty() && !self.failures.is_empty()
    }
}

/// Units already used this month and the monthly cap of one provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderBudget {
    pub used: u64,
    pub cap: u64,
}

/// Monthly unit budget per provider name. A provider without an entry is not
/// capped.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainBudget {
    providers: BTreeMap<String, ProviderBudget>,
}

impl ChainBudget {
    /// No caps at all.
    pub fn unlimited() -> Self {
        Self::default()
    }

    pub fn with_provider(mut self, provider: impl Into<String>, used: u64, cap: u64) -> Self {
        self.set(provider, used, cap);
        self
    }

    pub fn set(&mut self, provider: impl Into<String>, used: u64, cap: u64) {
        self.providers
            .insert(provider.into(), ProviderBudget { used, cap });
    }

    pub fn get(&self, provider: &str) -> Option<ProviderBudget> {
        self.providers.get(provider).copied()
    }
}

/// The port the routines and tools read balances through.
#[async_trait]
pub trait ChainReader: Send + Sync {
    async fn read(&self, queries: &[ChainQuery], budget: &ChainBudget) -> ChainReadOutcome;
}

/// Provider configuration of [`HttpChainReader`].
///
/// URL resolution per network: a configured override URL, then Alchemy (when
/// the key exists), then `not_configured`. Bitcoin uses mempool.space unless
/// overridden. `Debug` hides the key and the URLs.
#[derive(Clone)]
pub struct ChainProviderConfig {
    pub alchemy_api_key: Option<SecretString>,
    /// Keyless node URLs from `[connections.rpc]`, per network.
    pub rpc_overrides: BTreeMap<Network, String>,
    /// Tests only: replaces `https://{slug}.g.alchemy.com` by `{override}/{slug}`.
    pub alchemy_base_url_override: Option<String>,
    pub mempool_base_url: String,
}

impl Default for ChainProviderConfig {
    fn default() -> Self {
        Self {
            alchemy_api_key: None,
            rpc_overrides: BTreeMap::new(),
            alchemy_base_url_override: None,
            mempool_base_url: DEFAULT_MEMPOOL_BASE_URL.to_string(),
        }
    }
}

impl fmt::Debug for ChainProviderConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let overridden: Vec<Network> = self.rpc_overrides.keys().copied().collect();
        f.debug_struct("ChainProviderConfig")
            .field("alchemy_api_key", &self.alchemy_api_key)
            .field("rpc_overrides", &overridden)
            .field(
                "alchemy_base_url_override",
                &self
                    .alchemy_base_url_override
                    .as_ref()
                    .map(|_| "[REDACTED]"),
            )
            .field("mempool_base_url", &"[REDACTED]")
            .finish()
    }
}

impl ChainProviderConfig {
    /// The provider that would serve `network`, or `None` when it is not configured.
    pub fn provider_for(&self, network: Network) -> Option<&'static str> {
        self.endpoint(network).map(|endpoint| endpoint.provider)
    }

    fn alchemy_key(&self) -> Option<&SecretString> {
        self.alchemy_api_key.as_ref().filter(|key| !key.is_empty())
    }

    fn endpoint(&self, network: Network) -> Option<Endpoint> {
        if let Some(url) = self.rpc_overrides.get(&network) {
            return Some(Endpoint {
                provider: PROVIDER_RPC,
                url: normalize_base_url(url.as_str()),
            });
        }
        if network == Network::Bitcoin {
            return Some(Endpoint {
                provider: PROVIDER_MEMPOOL_SPACE,
                url: normalize_base_url(self.mempool_base_url.as_str()),
            });
        }
        let key = self.alchemy_key()?;
        let slug = alchemy_slug(network)?;
        let url = match &self.alchemy_base_url_override {
            Some(base) => format!(
                "{}/{slug}/v2/{}",
                normalize_base_url(base.as_str()),
                key.expose()
            ),
            None => format!("https://{slug}.g.alchemy.com/v2/{}", key.expose()),
        };
        Some(Endpoint {
            provider: PROVIDER_ALCHEMY,
            url,
        })
    }
}

/// A resolved provider URL. It may carry the Alchemy key, so `Debug` hides it.
pub(crate) struct Endpoint {
    pub(crate) provider: &'static str,
    pub(crate) url: String,
}

impl fmt::Debug for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Endpoint")
            .field("provider", &self.provider)
            .field("url", &"[REDACTED]")
            .finish()
    }
}

/// Failure to build the HTTP client of a reader.
#[derive(Debug, thiserror::Error)]
pub enum ChainSetupError {
    #[error("Falha ao preparar o cliente HTTP das conexões.")]
    HttpClient,
}

/// [`ChainReader`] over HTTP: EVM and Solana JSON-RPC, mempool.space REST.
///
/// Networks are read one after the other, so the unit budget is checked before
/// every call without races.
pub struct HttpChainReader {
    http: Client,
    config: ChainProviderConfig,
}

impl fmt::Debug for HttpChainReader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpChainReader")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl HttpChainReader {
    pub fn new(config: ChainProviderConfig) -> Result<Self, ChainSetupError> {
        let http = build_client().map_err(|_| ChainSetupError::HttpClient)?;
        Ok(Self { http, config })
    }

    /// The provider that would serve `network`, or `None` when it is not configured.
    pub fn provider_for(&self, network: Network) -> Option<&'static str> {
        self.config.provider_for(network)
    }

    async fn read_query(
        &self,
        query: &ChainQuery,
        tracker: &mut UsageTracker<'_>,
        outcome: &mut ChainReadOutcome,
    ) {
        let endpoint = self.config.endpoint(query.network);
        let provider = endpoint.as_ref().map_or("", |e| e.provider);
        let mut sink = QuerySink::new(outcome, query, provider);
        if sink.is_empty() {
            return;
        }

        if validate_address(query.network, &query.address).is_err() {
            tracing::warn!(
                network = query.network.as_str(),
                "Wallet address failed validation; nothing was sent"
            );
            sink.fail_pending(FailureReason::Malformed);
            return;
        }

        let Some(endpoint) = endpoint else {
            tracing::info!(
                network = query.network.as_str(),
                "No provider configured for network"
            );
            sink.fail_pending(FailureReason::NotConfigured);
            return;
        };

        let mut ctx = rpc::CallContext {
            http: &self.http,
            endpoint: &endpoint,
            network: query.network,
            tracker,
        };
        match query.network.family() {
            NetworkFamily::Evm => evm::read(&mut ctx, query, &mut sink).await,
            NetworkFamily::Solana => solana::read(&mut ctx, query, &mut sink).await,
            NetworkFamily::Bitcoin => bitcoin::read(&mut ctx, query, &mut sink).await,
        }

        sink.finish();
    }
}

#[async_trait]
impl ChainReader for HttpChainReader {
    async fn read(&self, queries: &[ChainQuery], budget: &ChainBudget) -> ChainReadOutcome {
        let mut tracker = UsageTracker::new(budget);
        let mut outcome = ChainReadOutcome::default();
        for query in queries {
            self.read_query(query, &mut tracker, &mut outcome).await;
        }
        outcome.usage = tracker.into_usage();
        tracing::debug!(
            queries = queries.len(),
            balances = outcome.balances.len(),
            failures = outcome.failures.len(),
            "Chain read finished"
        );
        outcome
    }
}

/// Units spent per provider during one read, checked against the budget.
pub(crate) struct UsageTracker<'b> {
    budget: &'b ChainBudget,
    spent: BTreeMap<&'static str, (u64, u64)>,
}

impl<'b> UsageTracker<'b> {
    fn new(budget: &'b ChainBudget) -> Self {
        Self {
            budget,
            spent: BTreeMap::new(),
        }
    }

    /// Charges `cost` units to `provider` if the cap allows; returns `false`
    /// (and charges nothing) when `used + spent + cost` would exceed the cap.
    pub(crate) fn try_charge(&mut self, provider: &'static str, cost: u64) -> bool {
        let entry = self.spent.entry(provider).or_insert((0, 0));
        if let Some(limit) = self.budget.get(provider) {
            let would_use = limit.used.saturating_add(entry.0).saturating_add(cost);
            if would_use > limit.cap {
                return false;
            }
        }
        entry.0 = entry.0.saturating_add(cost);
        entry.1 = entry.1.saturating_add(1);
        true
    }

    fn into_usage(self) -> Vec<ProviderUsage> {
        self.spent
            .into_iter()
            .filter(|(_, (_, calls))| *calls > 0)
            .map(|(provider, (units, calls))| ProviderUsage {
                provider: provider.to_string(),
                units,
                calls,
            })
            .collect()
    }
}

/// Collects the result of one query and guarantees that every queried asset
/// ends up as a balance or a failure.
pub(crate) struct QuerySink<'o> {
    outcome: &'o mut ChainReadOutcome,
    account_id: i64,
    network: Network,
    provider: &'static str,
    pending: Vec<i64>,
}

impl<'o> QuerySink<'o> {
    fn new(outcome: &'o mut ChainReadOutcome, query: &ChainQuery, provider: &'static str) -> Self {
        let pending = query
            .native_asset_id
            .into_iter()
            .chain(query.tokens.iter().map(|token| token.asset_id))
            .collect();
        Self {
            outcome,
            account_id: query.account_id,
            network: query.network,
            provider,
            pending,
        }
    }

    fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    fn take(&mut self, asset_id: i64) -> bool {
        match self.pending.iter().position(|id| *id == asset_id) {
            Some(index) => {
                self.pending.remove(index);
                true
            }
            None => false,
        }
    }

    pub(crate) fn balance(&mut self, asset_id: i64, quantity: Decimal, block_ref: Option<String>) {
        if self.take(asset_id) {
            self.outcome.balances.push(ChainBalance {
                account_id: self.account_id,
                asset_id,
                network: self.network,
                quantity,
                block_ref,
                provider: self.provider.to_string(),
            });
        }
    }

    pub(crate) fn fail(&mut self, asset_id: i64, reason: FailureReason) {
        if self.take(asset_id) {
            tracing::warn!(
                network = self.network.as_str(),
                provider = self.provider,
                reason = reason.as_str(),
                "Asset could not be read on network"
            );
            self.push_failure(asset_id, reason);
        }
    }

    /// Fails every asset of the query not read yet.
    pub(crate) fn fail_pending(&mut self, reason: FailureReason) {
        if self.pending.is_empty() {
            return;
        }
        tracing::warn!(
            network = self.network.as_str(),
            provider = self.provider,
            reason = reason.as_str(),
            assets = self.pending.len(),
            "Network read failed"
        );
        for asset_id in std::mem::take(&mut self.pending) {
            self.push_failure(asset_id, reason);
        }
    }

    fn push_failure(&mut self, asset_id: i64, reason: FailureReason) {
        self.outcome.failures.push(ChainFailure {
            account_id: self.account_id,
            asset_id,
            network: self.network,
            reason,
        });
    }

    /// Nothing may vanish: an asset a reader left unresolved is reported as malformed.
    fn finish(mut self) {
        if !self.pending.is_empty() {
            tracing::error!(
                network = self.network.as_str(),
                assets = self.pending.len(),
                "Chain reader left assets unresolved"
            );
        }
        self.fail_pending(FailureReason::Malformed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_resolution_order() {
        let mut config = ChainProviderConfig::default();
        assert_eq!(config.provider_for(Network::Ethereum), None);
        assert_eq!(config.provider_for(Network::Solana), None);
        assert_eq!(
            config.provider_for(Network::Bitcoin),
            Some(PROVIDER_MEMPOOL_SPACE)
        );

        config.alchemy_api_key = Some(SecretString::new("   "));
        assert_eq!(config.provider_for(Network::Ethereum), None);

        config.alchemy_api_key = Some(SecretString::new("fake-key"));
        for network in Network::ALL {
            let expected = if network == Network::Bitcoin {
                PROVIDER_MEMPOOL_SPACE
            } else {
                PROVIDER_ALCHEMY
            };
            assert_eq!(config.provider_for(network), Some(expected));
        }
        let endpoint = config.endpoint(Network::Base).unwrap();
        assert_eq!(
            endpoint.url,
            "https://base-mainnet.g.alchemy.com/v2/fake-key"
        );

        config
            .rpc_overrides
            .insert(Network::Bnb, "https://bnb.example.test/".to_string());
        config
            .rpc_overrides
            .insert(Network::Bitcoin, "https://esplora.example.test".to_string());
        assert_eq!(config.provider_for(Network::Bnb), Some(PROVIDER_RPC));
        assert_eq!(config.provider_for(Network::Bitcoin), Some(PROVIDER_RPC));
        assert_eq!(
            config.endpoint(Network::Bnb).unwrap().url,
            "https://bnb.example.test"
        );

        config.alchemy_base_url_override = Some("http://127.0.0.1:9/".to_string());
        assert_eq!(
            config.endpoint(Network::Solana).unwrap().url,
            "http://127.0.0.1:9/solana-mainnet/v2/fake-key"
        );
    }

    #[test]
    fn debug_hides_key_urls_and_addresses() {
        let mut config = ChainProviderConfig {
            alchemy_api_key: Some(SecretString::new("fake-key-xyz")),
            ..ChainProviderConfig::default()
        };
        config
            .rpc_overrides
            .insert(Network::Bnb, "https://bnb.example.test".to_string());
        let text = format!("{config:?}");
        assert!(!text.contains("fake-key-xyz"));
        assert!(!text.contains("example.test"));
        assert!(!text.contains("mempool.space"));
        assert!(text.contains("Bnb"));

        let endpoint = config.endpoint(Network::Ethereum).unwrap();
        assert!(!format!("{endpoint:?}").contains("fake-key-xyz"));

        let query = ChainQuery {
            account_id: 1,
            network: Network::Ethereum,
            address: "0x00000000000000000000000000000000000000a1".to_string(),
            native_asset_id: Some(2),
            tokens: vec![],
        };
        assert!(!format!("{query:?}").contains("00a1"));

        let balance = ChainBalance {
            account_id: 1,
            asset_id: 2,
            network: Network::Ethereum,
            quantity: Decimal::new(123_456_789, 8),
            block_ref: Some("10".to_string()),
            provider: PROVIDER_ALCHEMY.to_string(),
        };
        assert!(!format!("{balance:?}").contains("1.23456789"));
    }

    #[test]
    fn tracker_respects_cap_and_reports_usage() {
        let budget = ChainBudget::unlimited().with_provider(PROVIDER_ALCHEMY, 90, 120);
        let mut tracker = UsageTracker::new(&budget);
        assert!(tracker.try_charge(PROVIDER_ALCHEMY, 10)); // 100
        assert!(tracker.try_charge(PROVIDER_ALCHEMY, 20)); // 120, exactly the cap
        assert!(!tracker.try_charge(PROVIDER_ALCHEMY, 10)); // 130 > 120
        assert!(tracker.try_charge(PROVIDER_MEMPOOL_SPACE, 1)); // not capped
        let usage = tracker.into_usage();
        assert_eq!(
            usage,
            vec![
                ProviderUsage {
                    provider: PROVIDER_ALCHEMY.to_string(),
                    units: 30,
                    calls: 2
                },
                ProviderUsage {
                    provider: PROVIDER_MEMPOOL_SPACE.to_string(),
                    units: 1,
                    calls: 1
                },
            ]
        );
    }

    #[test]
    fn failure_reason_wire_names() {
        for (reason, name) in [
            (FailureReason::NotConfigured, "not_configured"),
            (FailureReason::Unavailable, "unavailable"),
            (FailureReason::RateLimited, "rate_limited"),
            (FailureReason::OutOfRange, "out_of_range"),
            (FailureReason::Malformed, "malformed"),
            (FailureReason::BudgetExhausted, "budget_exhausted"),
        ] {
            assert_eq!(reason.as_str(), name);
            assert_eq!(
                serde_json::to_string(&reason).unwrap(),
                format!("\"{name}\"")
            );
            assert!(!reason.description().is_empty());
        }
    }

    #[test]
    fn slugs() {
        assert_eq!(alchemy_slug(Network::Ethereum), Some("eth-mainnet"));
        assert_eq!(alchemy_slug(Network::Arbitrum), Some("arb-mainnet"));
        assert_eq!(alchemy_slug(Network::Optimism), Some("opt-mainnet"));
        assert_eq!(alchemy_slug(Network::Base), Some("base-mainnet"));
        assert_eq!(alchemy_slug(Network::Polygon), Some("polygon-mainnet"));
        assert_eq!(alchemy_slug(Network::Bnb), Some("bnb-mainnet"));
        assert_eq!(alchemy_slug(Network::Solana), Some("solana-mainnet"));
        assert_eq!(alchemy_slug(Network::Bitcoin), None);
    }
}
