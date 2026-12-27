//! Bridge from the chain readers, the Coinbase client and the Meu Pluggy client to the
//! application-layer [`ConnectionPort`] (ADR 0018, ADR 0019), like `pfip-market`'s
//! `MarketRefreshAdapter`.
//!
//! Errors keep the Portuguese messages of [`CoinbaseError`] and [`PluggyError`], which never
//! carry a key, a secret, an account, item or investment id, or a response body. Transient
//! failures become `internal`, the code the scheduler retries; the others become
//! `not_supported`, which it does not.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use jiff::Timestamp;
use jiff::civil::Date;
use pfip_app::{
    AppError, ChainReadFailure, CoinbasePermissions, ConnectionPort, PluggyPaymentCheck,
    ProviderBudgetState, ProviderUsageDelta, WalletChainBalance, WalletChainFailure,
    WalletChainOutcome, WalletChainQuery,
};
use serde_json::Value;

use crate::chain::{
    ChainBudget, ChainQuery, ChainReadOutcome, ChainReader, FailureReason, HttpChainReader,
    TokenQuery,
};
use crate::coinbase::{CoinbaseApi, CoinbaseError, build_snapshot};
use crate::network::Network;
use crate::pluggy::{PluggyApi, PluggyError};

/// [`ConnectionPort`] over a [`ChainReader`] and, when their credentials are stored, a
/// [`CoinbaseApi`] and a [`PluggyApi`].
#[derive(Clone)]
pub struct ConnectAdapter {
    chain: Arc<dyn ChainReader>,
    providers: BTreeMap<Network, Option<String>>,
    coinbase: Option<Arc<dyn CoinbaseApi>>,
    pluggy: Option<Arc<dyn PluggyApi>>,
}

impl fmt::Debug for ConnectAdapter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectAdapter")
            .field("providers", &self.providers)
            .field("coinbase_configured", &self.coinbase.is_some())
            .field("pluggy_configured", &self.pluggy.is_some())
            .finish_non_exhaustive()
    }
}

impl ConnectAdapter {
    /// `providers` says which provider serves each network (`None`: not configured). A
    /// network left out counts as not configured.
    pub fn new(
        chain: Arc<dyn ChainReader>,
        providers: BTreeMap<Network, Option<String>>,
        coinbase: Option<Arc<dyn CoinbaseApi>>,
    ) -> Self {
        Self {
            chain,
            providers,
            coinbase,
            pluggy: None,
        }
    }

    /// The Meu Pluggy client, when its credential is stored (`None`: not configured).
    pub fn with_pluggy(mut self, pluggy: Option<Arc<dyn PluggyApi>>) -> Self {
        self.pluggy = pluggy;
        self
    }

    /// The adapter of the service: the HTTP chain reader, with the provider of each network
    /// taken from its configuration, and the Coinbase client when the key is stored.
    pub fn from_http(chain: HttpChainReader, coinbase: Option<Arc<dyn CoinbaseApi>>) -> Self {
        let providers = Network::ALL
            .iter()
            .map(|n| (*n, chain.provider_for(*n).map(str::to_string)))
            .collect();
        Self::new(Arc::new(chain), providers, coinbase)
    }

    fn coinbase(&self) -> Result<&Arc<dyn CoinbaseApi>, AppError> {
        self.coinbase.as_ref().ok_or_else(|| {
            AppError::not_supported(
                None::<&str>,
                "A chave da Coinbase não está guardada.",
                "Guarde uma chave só com a permissão View com `pfip connect coinbase`.",
            )
        })
    }

    fn pluggy(&self) -> Result<&Arc<dyn PluggyApi>, AppError> {
        self.pluggy.as_ref().ok_or_else(|| {
            AppError::not_supported(
                None::<&str>,
                "As credenciais do Meu Pluggy não estão guardadas.",
                "Guarde-as com `pfip connect pluggy`.",
            )
        })
    }
}

/// [`ChainReadFailure`] of a reader failure.
pub fn failure_reason(reason: FailureReason) -> ChainReadFailure {
    match reason {
        FailureReason::NotConfigured => ChainReadFailure::NotConfigured,
        FailureReason::Unavailable => ChainReadFailure::Unavailable,
        FailureReason::RateLimited => ChainReadFailure::RateLimited,
        FailureReason::OutOfRange => ChainReadFailure::OutOfRange,
        FailureReason::Malformed => ChainReadFailure::Malformed,
        FailureReason::BudgetExhausted => ChainReadFailure::BudgetExhausted,
    }
}

/// The reader's queries for the port's queries.
pub fn chain_queries(queries: &[WalletChainQuery]) -> Vec<ChainQuery> {
    queries
        .iter()
        .map(|q| ChainQuery {
            account_id: q.account_id,
            network: q.network,
            address: q.address.clone(),
            native_asset_id: q.native_asset_id,
            tokens: q
                .tokens
                .iter()
                .map(|t| TokenQuery {
                    asset_id: t.asset_id,
                    contract: t.contract.clone(),
                })
                .collect(),
        })
        .collect()
}

/// The reader's budget for the port's budget.
pub fn chain_budget(budget: &[ProviderBudgetState]) -> ChainBudget {
    budget.iter().fold(ChainBudget::unlimited(), |acc, b| {
        acc.with_provider(b.provider.clone(), b.used, b.cap)
    })
}

/// The port's outcome for the reader's outcome.
pub fn wallet_outcome(outcome: ChainReadOutcome) -> WalletChainOutcome {
    WalletChainOutcome {
        balances: outcome
            .balances
            .into_iter()
            .map(|b| WalletChainBalance {
                account_id: b.account_id,
                asset_id: b.asset_id,
                network: b.network,
                quantity: b.quantity,
                block_ref: b.block_ref,
                provider: b.provider,
            })
            .collect(),
        failures: outcome
            .failures
            .into_iter()
            .map(|f| WalletChainFailure {
                account_id: f.account_id,
                asset_id: f.asset_id,
                network: f.network,
                reason: failure_reason(f.reason),
            })
            .collect(),
        usage: outcome
            .usage
            .into_iter()
            .map(|u| ProviderUsageDelta {
                provider: u.provider,
                units: u.units,
                calls: u.calls,
            })
            .collect(),
    }
}

/// [`AppError`] of a Coinbase failure: `internal` when a later attempt may succeed (429,
/// 5xx, transport), `not_supported` otherwise.
pub fn coinbase_app_error(err: &CoinbaseError) -> AppError {
    let message = err.to_string();
    if err.is_retryable() {
        return AppError::internal("coinbase-transient", message);
    }
    let hint = match err {
        CoinbaseError::KeyNotReadOnly { .. } => {
            "Remova a chave com `pfip connect coinbase --remove`, crie uma chave só com a permissão View e guarde-a com `pfip connect coinbase`."
        }
        CoinbaseError::EmptyKeyName
        | CoinbaseError::UnsupportedKey
        | CoinbaseError::Unauthorized { .. } => {
            "Guarde de novo a chave com `pfip connect coinbase`: uma chave ECDSA só com a permissão View."
        }
        CoinbaseError::InvalidBaseUrl | CoinbaseError::HttpClient => {
            "Confira a configuração de [connections.coinbase] e reinicie o serviço."
        }
        CoinbaseError::Http { .. }
        | CoinbaseError::Malformed { .. }
        | CoinbaseError::InvalidAccountId
        | CoinbaseError::RateLimited { .. }
        | CoinbaseError::Transport { .. } => {
            "A sincronização não gravou nada. Rode de novo mais tarde; se o erro continuar, importe o extrato CSV da Coinbase."
        }
    };
    AppError::not_supported(None::<&str>, message, hint)
}

/// [`AppError`] of a Meu Pluggy failure: `internal` when a later attempt may succeed (429,
/// 5xx, transport), `not_supported` otherwise, with what the person can do about it.
pub fn pluggy_app_error(err: &PluggyError) -> AppError {
    let message = err.to_string();
    if err.is_retryable() {
        return AppError::internal("pluggy-transient", message);
    }
    let hint = match err {
        PluggyError::EmptyCredentials | PluggyError::CredentialsRefused { .. } => {
            "Confira o identificador e o segredo do cliente no painel da Pluggy e guarde-os de novo com `pfip connect pluggy`."
        }
        PluggyError::SecretExpired => {
            "Gere outro segredo no painel da Pluggy e rode `pfip connect pluggy`."
        }
        PluggyError::IpNotAllowed => {
            "Confira a lista de IPs permitidos da aplicação no painel da Pluggy, ou rode de uma máquina com um IP da lista."
        }
        PluggyError::ItemNotFound => {
            "Confira no Meu Pluggy o identificador do item. Depois de renovar a autorização ele pode mudar: atualize `external_refs.pluggy.item_id` da conta com `account_upsert`."
        }
        PluggyError::Http { .. }
        | PluggyError::RateLimited { .. }
        | PluggyError::Malformed { .. }
        | PluggyError::OutOfRange { .. }
        | PluggyError::Transport { .. }
        | PluggyError::InvalidId
        | PluggyError::InvalidBaseUrl
        | PluggyError::HttpClient => "A leitura não gravou nada. Rode de novo mais tarde.",
    };
    AppError::not_supported(None::<&str>, message, hint)
}

#[async_trait]
impl ConnectionPort for ConnectAdapter {
    fn chain_providers(&self) -> BTreeMap<String, Option<String>> {
        Network::ALL
            .iter()
            .map(|n| {
                (
                    n.as_str().to_string(),
                    self.providers.get(n).cloned().flatten(),
                )
            })
            .collect()
    }

    async fn read_chain(
        &self,
        queries: &[WalletChainQuery],
        budget: &[ProviderBudgetState],
    ) -> WalletChainOutcome {
        if queries.is_empty() {
            return WalletChainOutcome::default();
        }
        let outcome = self
            .chain
            .read(&chain_queries(queries), &chain_budget(budget))
            .await;
        wallet_outcome(outcome)
    }

    fn coinbase_configured(&self) -> bool {
        self.coinbase.is_some()
    }

    async fn coinbase_permissions(&self) -> Result<CoinbasePermissions, AppError> {
        let permissions = self
            .coinbase()?
            .key_permissions()
            .await
            .map_err(|e| coinbase_app_error(&e))?;
        Ok(CoinbasePermissions {
            can_view: permissions.can_view,
            can_trade: permissions.can_trade,
            can_transfer: permissions.can_transfer,
        })
    }

    async fn coinbase_accounts(&self) -> Result<Vec<Value>, AppError> {
        self.coinbase()?
            .list_accounts()
            .await
            .map_err(|e| coinbase_app_error(&e))
    }

    async fn coinbase_transactions(
        &self,
        account_id: &str,
        since: Option<Date>,
    ) -> Result<Vec<Value>, AppError> {
        self.coinbase()?
            .list_transactions(account_id, since)
            .await
            .map_err(|e| coinbase_app_error(&e))
    }

    fn coinbase_snapshot(
        &self,
        read_at: Timestamp,
        accounts: Vec<Value>,
        transactions: Vec<(String, Value)>,
    ) -> Value {
        build_snapshot(read_at, accounts, transactions)
    }

    fn pluggy_configured(&self) -> bool {
        self.pluggy.is_some()
    }

    async fn pluggy_check(&self) -> Result<PluggyPaymentCheck, AppError> {
        self.pluggy()?
            .check()
            .await
            .map_err(|e| pluggy_app_error(&e))
    }

    async fn pluggy_item(&self, item_id: &str) -> Result<Value, AppError> {
        self.pluggy()?
            .item(item_id)
            .await
            .map_err(|e| pluggy_app_error(&e))
    }

    async fn pluggy_bank_accounts(&self, item_id: &str) -> Result<Vec<Value>, AppError> {
        self.pluggy()?
            .bank_accounts(item_id)
            .await
            .map_err(|e| pluggy_app_error(&e))
    }

    async fn pluggy_investments(&self, item_id: &str) -> Result<Vec<Value>, AppError> {
        self.pluggy()?
            .investments(item_id)
            .await
            .map_err(|e| pluggy_app_error(&e))
    }

    async fn pluggy_investment_transactions(
        &self,
        investment_id: &str,
        date_from: Date,
    ) -> Result<Vec<Value>, AppError> {
        self.pluggy()?
            .investment_transactions(investment_id, date_from)
            .await
            .map_err(|e| pluggy_app_error(&e))
    }

    fn pluggy_calls(&self) -> u64 {
        self.pluggy.as_ref().map_or(0, |pluggy| pluggy.calls())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use pfip_app::{AppErrorCode, WalletTokenQuery};
    use rust_decimal::Decimal;
    use serde_json::json;

    use super::*;
    use crate::chain::{ChainBalance, ChainFailure, ProviderUsage};
    use crate::coinbase::KeyPermissions;

    // Fictitious addresses only.
    const EVM_ADDRESS: &str = "0x00000000000000000000000000000000000000a1";
    const TOKEN_CONTRACT: &str = "0x00000000000000000000000000000000000000b2";

    #[derive(Default)]
    struct FakeChain {
        seen: Mutex<Vec<(Vec<ChainQuery>, ChainBudget)>>,
    }

    #[async_trait]
    impl ChainReader for FakeChain {
        async fn read(&self, queries: &[ChainQuery], budget: &ChainBudget) -> ChainReadOutcome {
            self.seen
                .lock()
                .unwrap()
                .push((queries.to_vec(), budget.clone()));
            ChainReadOutcome {
                balances: vec![ChainBalance {
                    account_id: 7,
                    asset_id: 1,
                    network: Network::Ethereum,
                    quantity: Decimal::new(15, 1),
                    block_ref: Some("100".into()),
                    provider: "alchemy".into(),
                }],
                failures: vec![ChainFailure {
                    account_id: 7,
                    asset_id: 2,
                    network: Network::Ethereum,
                    reason: FailureReason::RateLimited,
                }],
                usage: vec![ProviderUsage {
                    provider: "alchemy".into(),
                    units: 40,
                    calls: 2,
                }],
            }
        }
    }

    struct FakeCoinbase {
        permissions: Result<KeyPermissions, CoinbaseError>,
    }

    #[async_trait]
    impl CoinbaseApi for FakeCoinbase {
        async fn key_permissions(&self) -> Result<KeyPermissions, CoinbaseError> {
            self.permissions.clone()
        }

        async fn list_accounts(&self) -> Result<Vec<Value>, CoinbaseError> {
            Ok(vec![json!({"id": "acc-1", "type": "wallet"})])
        }

        async fn list_transactions(
            &self,
            _account_id: &str,
            _since: Option<Date>,
        ) -> Result<Vec<Value>, CoinbaseError> {
            Err(CoinbaseError::Http {
                status: 503,
                resource: "transações",
            })
        }
    }

    fn query() -> WalletChainQuery {
        WalletChainQuery {
            account_id: 7,
            network: Network::Ethereum,
            address: EVM_ADDRESS.into(),
            native_asset_id: Some(1),
            tokens: vec![WalletTokenQuery {
                asset_id: 2,
                contract: TOKEN_CONTRACT.into(),
            }],
        }
    }

    #[tokio::test]
    async fn read_chain_maps_queries_budget_and_outcome() {
        let chain = Arc::new(FakeChain::default());
        let providers = BTreeMap::from([(Network::Ethereum, Some("alchemy".to_string()))]);
        let adapter = ConnectAdapter::new(chain.clone(), providers, None);
        let budget = [ProviderBudgetState {
            provider: "alchemy".into(),
            used: 10,
            cap: 7_500_000,
        }];
        let outcome = adapter.read_chain(&[query()], &budget).await;

        let seen = chain.seen.lock().unwrap();
        let (queries, sent_budget) = &seen[0];
        assert_eq!(queries.len(), 1);
        assert_eq!(queries[0].address, EVM_ADDRESS);
        assert_eq!(queries[0].native_asset_id, Some(1));
        assert_eq!(queries[0].tokens[0].contract, TOKEN_CONTRACT);
        assert_eq!(
            sent_budget.get("alchemy").map(|b| (b.used, b.cap)),
            Some((10, 7_500_000))
        );

        assert_eq!(outcome.balances.len(), 1);
        assert_eq!(outcome.balances[0].quantity, Decimal::new(15, 1));
        assert_eq!(outcome.balances[0].block_ref.as_deref(), Some("100"));
        assert_eq!(outcome.failures[0].reason, ChainReadFailure::RateLimited);
        assert_eq!(outcome.usage[0].units, 40);
        assert_eq!(outcome.usage[0].calls, 2);
    }

    #[tokio::test]
    async fn empty_read_does_not_call_the_reader() {
        let chain = Arc::new(FakeChain::default());
        let adapter = ConnectAdapter::new(chain.clone(), BTreeMap::new(), None);
        let outcome = adapter.read_chain(&[], &[]).await;
        assert_eq!(outcome, WalletChainOutcome::default());
        assert!(chain.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn providers_cover_every_network() {
        let providers = BTreeMap::from([(Network::Bitcoin, Some("mempool_space".to_string()))]);
        let adapter = ConnectAdapter::new(Arc::new(FakeChain::default()), providers, None);
        let map = adapter.chain_providers();
        assert_eq!(map.len(), Network::ALL.len());
        assert_eq!(map["bitcoin"].as_deref(), Some("mempool_space"));
        assert_eq!(map["ethereum"], None);
    }

    #[test]
    fn every_failure_reason_keeps_its_name() {
        for reason in [
            FailureReason::NotConfigured,
            FailureReason::Unavailable,
            FailureReason::RateLimited,
            FailureReason::OutOfRange,
            FailureReason::Malformed,
            FailureReason::BudgetExhausted,
        ] {
            assert_eq!(failure_reason(reason).as_str(), reason.as_str());
        }
    }

    #[tokio::test]
    async fn coinbase_absent_is_not_supported() {
        let adapter = ConnectAdapter::new(Arc::new(FakeChain::default()), BTreeMap::new(), None);
        assert!(!adapter.coinbase_configured());
        let err = adapter.coinbase_permissions().await.unwrap_err();
        assert_eq!(err.code, AppErrorCode::NotSupported);
        assert!(err.hint.unwrap().contains("pfip connect coinbase"));
    }

    #[tokio::test]
    async fn coinbase_calls_and_error_mapping() {
        let fake = FakeCoinbase {
            permissions: Ok(KeyPermissions {
                can_view: true,
                can_trade: false,
                can_transfer: true,
            }),
        };
        let adapter = ConnectAdapter::new(
            Arc::new(FakeChain::default()),
            BTreeMap::new(),
            Some(Arc::new(fake)),
        );
        assert!(adapter.coinbase_configured());
        let permissions = adapter.coinbase_permissions().await.unwrap();
        assert!(!permissions.is_read_only());
        assert!(permissions.can_transfer);
        assert_eq!(adapter.coinbase_accounts().await.unwrap().len(), 1);
        let err = adapter
            .coinbase_transactions("acc-1", None)
            .await
            .unwrap_err();
        assert_eq!(err.code, AppErrorCode::Internal);
        assert!(!err.message.contains("acc-1"));

        let unauthorized = coinbase_app_error(&CoinbaseError::Unauthorized { status: 401 });
        assert_eq!(unauthorized.code, AppErrorCode::NotSupported);
        let not_read_only = coinbase_app_error(&CoinbaseError::KeyNotReadOnly {
            can_view: true,
            can_trade: true,
            can_transfer: false,
        });
        assert_eq!(not_read_only.code, AppErrorCode::NotSupported);
        assert!(not_read_only.hint.unwrap().contains("--remove"));
        let limited = coinbase_app_error(&CoinbaseError::RateLimited {
            retry_after_secs: Some(5),
        });
        assert_eq!(limited.code, AppErrorCode::Internal);
    }

    #[test]
    fn snapshot_uses_the_document_format() {
        let adapter = ConnectAdapter::new(Arc::new(FakeChain::default()), BTreeMap::new(), None);
        let read_at: Timestamp = "2026-12-10T23:05:00Z".parse().unwrap();
        let doc = adapter.coinbase_snapshot(
            read_at,
            vec![json!({"id": "acc-1"})],
            vec![("acc-1".into(), json!({"id": "tx-1"}))],
        );
        assert_eq!(doc["format"], crate::coinbase::COINBASE_SNAPSHOT_FORMAT);
        assert_eq!(doc["transactions"][0]["account_id"], "acc-1");
        assert_eq!(doc["transactions"][0]["transaction"]["id"], "tx-1");
    }

    #[test]
    fn debug_hides_everything_but_presence() {
        let adapter = ConnectAdapter::new(Arc::new(FakeChain::default()), BTreeMap::new(), None);
        let text = format!("{adapter:?}");
        assert!(text.contains("coinbase_configured: false"));
        assert!(text.contains("pluggy_configured: false"));
    }
}
