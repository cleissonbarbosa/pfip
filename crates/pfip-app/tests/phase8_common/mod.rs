//! Shared setup of the Phase 8 tests (`fase-8-conexoes-automaticas.md`, section 5).
//!
//! A fake [`ConnectionPort`] stands in for the chain providers and the Coinbase API: no test
//! reaches the network. Every address, contract, symbol and amount is fictitious.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use jiff::Timestamp;
use jiff::civil::Date;
use pfip_app::capabilities::account::{AccountUpsert, AccountUpsertInput};
use pfip_app::capabilities::asset::{AssetUpsert, AssetUpsertInput};
use pfip_app::capabilities::entry::{EntryRecord, EntryRecordInput};
use pfip_app::capabilities::institution::{InstitutionUpsert, InstitutionUpsertInput};
use pfip_app::{
    Actor, AppError, AppService, ChainReadFailure, CoinbasePermissions, ConnectionPort, FixedClock,
    ImporterPort, InMemoryStore, PluggyPaymentCheck, ProviderBudgetState, ProviderUsageDelta,
    Store, TokenProfile, WalletChainBalance, WalletChainFailure, WalletChainOutcome,
    WalletChainQuery,
};
use pfip_domain::chain::Network;
use pfip_domain::{
    AccountKind, AccountStatus, AssetKind, Currency, EntrySource, EntryType, InstitutionKind,
    Jurisdiction, NewLedgerEntry, TrackingMode,
};
use pfip_ingest::{COINBASE_API_FORMAT, IngestImporterAdapter};
use rust_decimal::Decimal;
use serde_json::{Value, json};

/// Fictitious public addresses (lowercase: no EIP-55 checksum to match).
pub const WALLET_ADDRESS: &str = "0x00000000000000000000000000000000000000a1";
pub const WALLET_ADDRESS_2: &str = "0x00000000000000000000000000000000000000a2";
/// Fictitious token contract.
pub const TOKEN_CONTRACT: &str = "0x00000000000000000000000000000000000000c1";
/// Units each query spends in the fake, per provider.
pub const UNITS_PER_QUERY: u64 = 10;

pub fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).expect("decimal")
}

pub fn actor() -> Actor {
    Actor::token("claude-phase8-test")
}

// ============================================================================
// Fake connection port
// ============================================================================

/// The Coinbase side of the fake.
#[derive(Debug, Clone)]
pub struct FakeCoinbase {
    pub permissions: Result<CoinbasePermissions, AppError>,
    pub accounts: Result<Vec<Value>, AppError>,
    /// Transactions by Coinbase account id, newest first.
    pub transactions: BTreeMap<String, Vec<Value>>,
    pub transactions_error: Option<AppError>,
}

impl FakeCoinbase {
    pub fn read_only(accounts: Vec<Value>, transactions: BTreeMap<String, Vec<Value>>) -> Self {
        Self {
            permissions: Ok(CoinbasePermissions {
                can_view: true,
                can_trade: false,
                can_transfer: false,
            }),
            accounts: Ok(accounts),
            transactions,
            transactions_error: None,
        }
    }
}

/// The Pluggy side of the fake (Phase 9). Numbers travel as JSON strings, as the real client
/// returns them.
#[derive(Debug, Clone)]
pub struct FakePluggy {
    pub check: Result<PluggyPaymentCheck, AppError>,
    /// Item by id; an item left out answers `not_found`.
    pub items: BTreeMap<String, Result<Value, AppError>>,
    /// Bank accounts (type BANK) by item id.
    pub bank_accounts: BTreeMap<String, Vec<Value>>,
    pub bank_accounts_error: Option<AppError>,
    /// Investments by item id.
    pub investments: BTreeMap<String, Vec<Value>>,
    pub investments_error: Option<AppError>,
    /// Transactions by investment id; the fake keeps those dated on or after `date_from`.
    pub transactions: BTreeMap<String, Vec<Value>>,
    pub transactions_error: Option<AppError>,
}

impl FakePluggy {
    pub fn read_only() -> Self {
        Self {
            check: Ok(PluggyPaymentCheck::PaymentsNotAllowed),
            items: BTreeMap::new(),
            bank_accounts: BTreeMap::new(),
            bank_accounts_error: None,
            investments: BTreeMap::new(),
            investments_error: None,
            transactions: BTreeMap::new(),
            transactions_error: None,
        }
    }
}

#[derive(Debug, Default)]
pub struct FakeState {
    pub providers: BTreeMap<String, Option<String>>,
    /// Balance (or failure) per (asset id, network); an asset left out reads zero.
    pub balances: BTreeMap<(i64, Network), Result<Decimal, ChainReadFailure>>,
    pub chain_calls: usize,
    pub queries: Vec<WalletChainQuery>,
    pub budgets: Vec<Vec<ProviderBudgetState>>,
    pub coinbase: Option<FakeCoinbase>,
    /// `permissions`, `accounts` and `transactions:{id}:{since}`, in call order.
    pub coinbase_calls: Vec<String>,
    pub pluggy: Option<FakePluggy>,
    /// `check`, `item:{id}`, `accounts:{id}`, `investments:{id}` and
    /// `transactions:{investment}:{from}`, in call order.
    pub pluggy_calls: Vec<String>,
}

#[derive(Debug, Default)]
pub struct FakeConnections {
    pub state: Mutex<FakeState>,
}

impl FakeConnections {
    /// Ethereum and Polygon read by `alchemy`, every other network not configured.
    pub fn new() -> Arc<Self> {
        let mut providers: BTreeMap<String, Option<String>> = Network::ALL
            .iter()
            .map(|n| (n.as_str().to_string(), None))
            .collect();
        providers.insert("ethereum".into(), Some("alchemy".into()));
        providers.insert("polygon".into(), Some("alchemy".into()));
        Arc::new(Self {
            state: Mutex::new(FakeState {
                providers,
                ..FakeState::default()
            }),
        })
    }

    pub fn set_provider(&self, network: Network, provider: Option<&str>) {
        self.state
            .lock()
            .unwrap()
            .providers
            .insert(network.as_str().into(), provider.map(str::to_string));
    }

    pub fn set_balance(&self, asset_id: i64, network: Network, value: &str) {
        self.state
            .lock()
            .unwrap()
            .balances
            .insert((asset_id, network), Ok(dec(value)));
    }

    pub fn set_failure(&self, asset_id: i64, network: Network, reason: ChainReadFailure) {
        self.state
            .lock()
            .unwrap()
            .balances
            .insert((asset_id, network), Err(reason));
    }

    pub fn set_coinbase(&self, coinbase: Option<FakeCoinbase>) {
        self.state.lock().unwrap().coinbase = coinbase;
    }

    pub fn with_coinbase(&self, f: impl FnOnce(&mut FakeCoinbase)) {
        let mut state = self.state.lock().unwrap();
        f(state.coinbase.as_mut().expect("coinbase configured"));
    }

    pub fn chain_calls(&self) -> usize {
        self.state.lock().unwrap().chain_calls
    }

    pub fn queries(&self) -> Vec<WalletChainQuery> {
        self.state.lock().unwrap().queries.clone()
    }

    pub fn budgets(&self) -> Vec<Vec<ProviderBudgetState>> {
        self.state.lock().unwrap().budgets.clone()
    }

    pub fn coinbase_calls(&self) -> Vec<String> {
        self.state.lock().unwrap().coinbase_calls.clone()
    }

    pub fn set_pluggy(&self, pluggy: Option<FakePluggy>) {
        self.state.lock().unwrap().pluggy = pluggy;
    }

    pub fn with_pluggy(&self, f: impl FnOnce(&mut FakePluggy)) {
        let mut state = self.state.lock().unwrap();
        f(state.pluggy.as_mut().expect("pluggy configured"));
    }

    pub fn pluggy_call_log(&self) -> Vec<String> {
        self.state.lock().unwrap().pluggy_calls.clone()
    }

    pub fn clear_pluggy_calls(&self) {
        self.state.lock().unwrap().pluggy_calls.clear();
    }

    fn pluggy_call(&self, call: String) -> Option<FakePluggy> {
        let mut state = self.state.lock().unwrap();
        state.pluggy_calls.push(call);
        state.pluggy.clone()
    }

    fn coinbase_call(&self, call: String) -> Option<FakeCoinbase> {
        let mut state = self.state.lock().unwrap();
        state.coinbase_calls.push(call);
        state.coinbase.clone()
    }
}

fn no_key() -> AppError {
    AppError::not_supported(
        None::<&str>,
        "A chave da Coinbase não está guardada.",
        "pfip connect coinbase",
    )
}

fn no_pluggy() -> AppError {
    AppError::not_supported(
        None::<&str>,
        "As credenciais do Meu Pluggy não estão guardadas.",
        "pfip connect pluggy",
    )
}

#[async_trait]
impl ConnectionPort for FakeConnections {
    fn chain_providers(&self) -> BTreeMap<String, Option<String>> {
        self.state.lock().unwrap().providers.clone()
    }

    async fn read_chain(
        &self,
        queries: &[WalletChainQuery],
        budget: &[ProviderBudgetState],
    ) -> WalletChainOutcome {
        let mut state = self.state.lock().unwrap();
        state.chain_calls += 1;
        state.queries.extend(queries.iter().cloned());
        state.budgets.push(budget.to_vec());
        let mut outcome = WalletChainOutcome::default();
        let mut usage: BTreeMap<String, u64> = BTreeMap::new();
        for query in queries {
            let provider = state
                .providers
                .get(query.network.as_str())
                .cloned()
                .flatten()
                .unwrap_or_else(|| "none".into());
            *usage.entry(provider.clone()).or_insert(0) += UNITS_PER_QUERY;
            let assets = query
                .native_asset_id
                .into_iter()
                .chain(query.tokens.iter().map(|t| t.asset_id));
            for asset_id in assets {
                match state
                    .balances
                    .get(&(asset_id, query.network))
                    .cloned()
                    .unwrap_or(Ok(Decimal::ZERO))
                {
                    Ok(quantity) => outcome.balances.push(WalletChainBalance {
                        account_id: query.account_id,
                        asset_id,
                        network: query.network,
                        quantity,
                        block_ref: Some("1000".into()),
                        provider: provider.clone(),
                    }),
                    Err(reason) => outcome.failures.push(WalletChainFailure {
                        account_id: query.account_id,
                        asset_id,
                        network: query.network,
                        reason,
                    }),
                }
            }
        }
        outcome.usage = usage
            .into_iter()
            .map(|(provider, units)| ProviderUsageDelta {
                provider,
                units,
                calls: units / UNITS_PER_QUERY,
            })
            .collect();
        outcome
    }

    fn coinbase_configured(&self) -> bool {
        self.state.lock().unwrap().coinbase.is_some()
    }

    async fn coinbase_permissions(&self) -> Result<CoinbasePermissions, AppError> {
        self.coinbase_call("permissions".into())
            .ok_or_else(no_key)?
            .permissions
    }

    async fn coinbase_accounts(&self) -> Result<Vec<Value>, AppError> {
        self.coinbase_call("accounts".into())
            .ok_or_else(no_key)?
            .accounts
    }

    async fn coinbase_transactions(
        &self,
        account_id: &str,
        since: Option<Date>,
    ) -> Result<Vec<Value>, AppError> {
        let since_text = since.map(|d| d.to_string()).unwrap_or_else(|| "-".into());
        let coinbase = self
            .coinbase_call(format!("transactions:{account_id}:{since_text}"))
            .ok_or_else(no_key)?;
        if let Some(err) = coinbase.transactions_error {
            return Err(err);
        }
        Ok(coinbase
            .transactions
            .get(account_id)
            .cloned()
            .unwrap_or_default())
    }

    fn pluggy_configured(&self) -> bool {
        self.state.lock().unwrap().pluggy.is_some()
    }

    async fn pluggy_check(&self) -> Result<PluggyPaymentCheck, AppError> {
        self.pluggy_call("check".into())
            .ok_or_else(no_pluggy)?
            .check
    }

    async fn pluggy_item(&self, item_id: &str) -> Result<Value, AppError> {
        let pluggy = self
            .pluggy_call(format!("item:{item_id}"))
            .ok_or_else(no_pluggy)?;
        pluggy.items.get(item_id).cloned().unwrap_or_else(|| {
            Err(AppError::not_supported(
                None::<&str>,
                "A conexão não existe no Meu Pluggy.",
                "Confira a conexão no Meu Pluggy.",
            ))
        })
    }

    async fn pluggy_bank_accounts(&self, item_id: &str) -> Result<Vec<Value>, AppError> {
        let pluggy = self
            .pluggy_call(format!("accounts:{item_id}"))
            .ok_or_else(no_pluggy)?;
        if let Some(err) = pluggy.bank_accounts_error {
            return Err(err);
        }
        Ok(pluggy
            .bank_accounts
            .get(item_id)
            .cloned()
            .unwrap_or_default())
    }

    async fn pluggy_investments(&self, item_id: &str) -> Result<Vec<Value>, AppError> {
        let pluggy = self
            .pluggy_call(format!("investments:{item_id}"))
            .ok_or_else(no_pluggy)?;
        if let Some(err) = pluggy.investments_error {
            return Err(err);
        }
        Ok(pluggy.investments.get(item_id).cloned().unwrap_or_default())
    }

    async fn pluggy_investment_transactions(
        &self,
        investment_id: &str,
        date_from: Date,
    ) -> Result<Vec<Value>, AppError> {
        let pluggy = self
            .pluggy_call(format!("transactions:{investment_id}:{date_from}"))
            .ok_or_else(no_pluggy)?;
        if let Some(err) = pluggy.transactions_error {
            return Err(err);
        }
        let from = date_from.to_string();
        Ok(pluggy
            .transactions
            .get(investment_id)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|tx| {
                tx.get("date")
                    .and_then(Value::as_str)
                    .is_some_and(|d| d.get(..10).is_some_and(|day| day >= from.as_str()))
            })
            .collect())
    }

    fn pluggy_calls(&self) -> u64 {
        self.state.lock().unwrap().pluggy_calls.len() as u64
    }

    fn coinbase_snapshot(
        &self,
        read_at: Timestamp,
        accounts: Vec<Value>,
        transactions: Vec<(String, Value)>,
    ) -> Value {
        let read_at = Timestamp::from_second(read_at.as_second()).unwrap_or(read_at);
        json!({
            "format": COINBASE_API_FORMAT,
            "read_at": read_at.to_string(),
            "accounts": accounts,
            "transactions": transactions
                .into_iter()
                .map(|(account_id, tx)| json!({ "account_id": account_id, "transaction": tx }))
                .collect::<Vec<_>>(),
        })
    }
}

// ============================================================================
// Service and registration
// ============================================================================

pub struct Env {
    pub service: Arc<AppService>,
    pub store: Arc<InMemoryStore>,
    pub port: Arc<FakeConnections>,
}

/// A service whose clock stands at `instant` (UTC), with the real importers and the fake port.
pub fn env_at(instant: &str) -> Env {
    env_with_importer(instant, Arc::new(IngestImporterAdapter::new()))
}

/// [`env_at`] with another importer port.
pub fn env_with_importer(instant: &str, importer: Arc<dyn ImporterPort>) -> Env {
    let store = Arc::new(InMemoryStore::new());
    let dyn_store: Arc<dyn Store> = store.clone();
    let clock = Arc::new(FixedClock::new(instant.parse().expect("instant")));
    let port = FakeConnections::new();
    let service = Arc::new(
        AppService::new(dyn_store, clock)
            .with_importer(importer)
            .with_connections(port.clone()),
    );
    Env {
        service,
        store,
        port,
    }
}

/// Another service on the same store and port, with its clock at `instant`: the platform some
/// days later.
pub fn service_at(env: &Env, instant: &str) -> Arc<AppService> {
    let dyn_store: Arc<dyn Store> = env.store.clone();
    let clock = Arc::new(FixedClock::new(instant.parse().expect("instant")));
    Arc::new(
        AppService::new(dyn_store, clock)
            .with_importer(Arc::new(IngestImporterAdapter::new()))
            .with_connections(env.port.clone()),
    )
}

pub async fn institution(service: &AppService, name: &str, kind: InstitutionKind) -> i64 {
    service
        .execute::<InstitutionUpsert>(
            actor(),
            TokenProfile::Full,
            InstitutionUpsertInput {
                id: None,
                name: name.into(),
                kind,
                country: "US".into(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("institution")
        .institution
        .id
}

pub fn account_input(
    institution_id: i64,
    name: &str,
    kind: AccountKind,
    external_refs: Value,
) -> AccountUpsertInput {
    AccountUpsertInput {
        id: None,
        institution_id,
        name: name.into(),
        kind,
        tracking_mode: TrackingMode::Ledger,
        jurisdiction: Jurisdiction::Foreign,
        currency: Currency::brl(),
        status: Some(AccountStatus::Active),
        history_complete_since: None,
        external_refs: Some(external_refs),
        notes: None,
        dry_run: false,
        idempotency_key: None,
    }
}

pub async fn account(
    service: &AppService,
    institution_id: i64,
    name: &str,
    kind: AccountKind,
    external_refs: Value,
) -> i64 {
    service
        .execute::<AccountUpsert>(
            actor(),
            TokenProfile::Full,
            account_input(institution_id, name, kind, external_refs),
        )
        .await
        .expect("account")
        .account
        .id
}

pub fn asset_input(kind: AssetKind, symbol: &str, identifiers: Value) -> AssetUpsertInput {
    AssetUpsertInput {
        id: None,
        kind,
        symbol: Some(symbol.into()),
        name: format!("Ativo {symbol}"),
        currency: Currency::brl(),
        identifiers: Some(identifiers),
        terms: None,
        reserved: None,
        price_source: None,
        status: None,
        risk: None,
        dry_run: false,
        idempotency_key: None,
    }
}

pub async fn asset(service: &AppService, kind: AssetKind, symbol: &str, identifiers: Value) -> i64 {
    service
        .execute::<AssetUpsert>(
            actor(),
            TokenProfile::Full,
            asset_input(kind, symbol, identifiers),
        )
        .await
        .expect("asset")
        .asset
        .id
}

pub async fn buy(service: &AppService, account_id: i64, asset_id: i64, date: Date, qty: &str) {
    let quantity = dec(qty);
    let price = dec("100.00");
    service
        .execute::<EntryRecord>(
            actor(),
            TokenProfile::Full,
            EntryRecordInput {
                entries: vec![NewLedgerEntry {
                    account_id,
                    date,
                    settlement_date: Some(date),
                    entry_type: EntryType::Buy,
                    asset_id: Some(asset_id),
                    quantity: Some(quantity),
                    unit_price: Some(price),
                    gross_amount: Some(quantity * price),
                    fees: Some(Decimal::ZERO),
                    tax_withheld: None,
                    net_amount: quantity * price,
                    fx_rate: None,
                    currency: Currency::brl(),
                    counterpart_account_id: None,
                    related_entry_id: None,
                    external_id: None,
                    source: EntrySource::Manual,
                    notes: None,
                }],
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("buy");
}

/// The wallet registration: one address on Ethereum and on Polygon.
pub fn wallet_refs() -> Value {
    json!({
        "wallet": {
            "addresses": [
                { "network": "ethereum", "address": WALLET_ADDRESS },
                { "network": "polygon", "address": WALLET_ADDRESS }
            ]
        }
    })
}

/// No address, in any case, appears in `text`.
pub fn assert_no_address(text: &str) {
    for address in [WALLET_ADDRESS, WALLET_ADDRESS_2] {
        let body = address.trim_start_matches("0x");
        assert!(
            !text.to_ascii_lowercase().contains(body),
            "address leaked into: {text}"
        );
    }
}
