//! Connection tools of Phase 8 (`fase-8-conexoes-automaticas.md`, section 3.2):
//! `wallet_balance_get` and `connection_list`, with the Open Finance connection of Phase 9
//! (`fase-9-open-finance.md`, section 3.2). Both are reads: neither writes a reading nor
//! touches an alert. Neither output carries an address, a secret or an item id.
//!
//! `pluggy_investment_link` (phase 9, section 2.12) writes the investment map, audited.

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use pfip_domain::chain::Network;
use pfip_domain::{Account, AlertKind, Asset, AssetReconciliation, ReadingSource, WalletStatus};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::alerts::LIVE_STATUSES;
use crate::audit::{AuditEffect, InvestmentMapChange};
use crate::capability::{Capability, Level, PreparedReadFuture, Toolset, WriteOutcome};
use crate::connections::{
    AccountReading, COINBASE_SYNC, LedgerAt, UnreadableRow, WALLET_SYNC, chain_budget,
    coinbase_reading, is_coinbase_connection, is_wallet_connection, read_chain_balances,
    routine_tolerance, stored_coinbase_permissions, usage_month, wallet_networks, wallet_plan,
};
use crate::context::{CallOptions, Ctx};
use crate::error::AppError;
use crate::pluggy::{
    PLUGGY_NETWORK, PLUGGY_SYNC, UnresolvedInvestment, is_pluggy_connection, is_uuid,
    load_investment_map, pluggy_refs, save_investment_map,
};
use crate::pluggy_sync::{secret_registered_on, stored_item_states, stored_payment_check};
use crate::ports::{
    AlertFilter, ChainReadFailure, ConnectionPort, Store, StoreExt, StoreRead, StoreWrite,
    WalletChainQuery,
};

// ============================================================================
// Connected accounts
// ============================================================================

/// Kind of a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionKind {
    /// Carteira de autocustódia, lida pelos endereços públicos.
    Wallet,
    /// Conta da Coinbase, lida pela chave só de leitura.
    Coinbase,
    /// Conta ligada a um item do Meu Pluggy, lida pelo Open Finance.
    Pluggy,
}

impl ConnectionKind {
    fn source(self) -> ReadingSource {
        match self {
            Self::Wallet => ReadingSource::WalletSync,
            Self::Coinbase => ReadingSource::CoinbaseSync,
            Self::Pluggy => ReadingSource::PluggySync,
        }
    }

    fn routine(self) -> &'static str {
        match self {
            Self::Wallet => WALLET_SYNC,
            Self::Coinbase => COINBASE_SYNC,
            Self::Pluggy => PLUGGY_SYNC,
        }
    }
}

fn connection_kind(account: &Account) -> Option<ConnectionKind> {
    if is_wallet_connection(account) {
        Some(ConnectionKind::Wallet)
    } else if is_coinbase_connection(account) {
        Some(ConnectionKind::Coinbase)
    } else if is_pluggy_connection(account) {
        Some(ConnectionKind::Pluggy)
    } else {
        None
    }
}

/// The connected accounts, or the one asked for.
fn connected_accounts(
    store: &dyn StoreRead,
    account_id: Option<i64>,
) -> Result<Vec<(Account, ConnectionKind)>, AppError> {
    let connected: Vec<(Account, ConnectionKind)> = store
        .list_all_accounts()?
        .into_iter()
        .filter_map(|a| connection_kind(&a).map(|k| (a, k)))
        .collect();
    let Some(id) = account_id else {
        return Ok(connected);
    };
    if let Some(found) = connected.iter().find(|(a, _)| a.id == id) {
        return Ok(vec![found.clone()]);
    }
    if store.get_account(id)?.is_none() {
        return Err(AppError::not_found(
            format!("Conta {id} não encontrada."),
            connected
                .iter()
                .map(|(a, _)| format!("{} (id={})", a.name, a.id))
                .collect(),
        ));
    }
    Err(AppError::validation(
        "account_id",
        format!("A conta {id} não tem conexão automática."),
        "Cadastre os endereços em `external_refs.wallet` numa conta `crypto_wallet`, ligue `external_refs.coinbase.sync` na conta da Coinbase, ou ligue a conta a um item do Meu Pluggy em `external_refs.pluggy`, com `account_upsert`. Use `connection_list` para ver as conexões.",
    ))
}

// ============================================================================
// wallet_balance_get
// ============================================================================

/// Entrada de `wallet_balance_get`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WalletBalanceGetInput {
    /// A conta. Sem ela, todas as contas com conexão.
    #[serde(default)]
    pub account_id: Option<i64>,
    /// `false` (padrão): a última leitura gravada pelas rotinas. `true`: lê o provedor agora,
    /// sem gravar e sem mexer em alerta. O endereço da carteira vai ao provedor da rede.
    #[serde(default)]
    pub refresh: bool,
}

/// Quantidade lida numa rede.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WalletNetworkBalance {
    /// Rede (`ethereum`, `bitcoin`…), `coinbase`, ou `pluggy` para a instituição lida pelo Open Finance.
    pub network: String,
    /// Quantidade lida, em texto decimal.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub quantity: Decimal,
    /// Número do bloco ou *slot* da leitura, quando o provedor informa.
    #[serde(default)]
    pub block_ref: Option<String>,
}

/// Conferência de um ativo da conta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WalletAssetBalance {
    pub asset_id: i64,
    #[serde(default)]
    pub symbol: Option<String>,
    pub name: String,
    /// Soma das quantidades lidas nas redes; nula quando não há conclusão.
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub chain_quantity: Option<Decimal>,
    /// Quantidade da posição pelos lançamentos até a data da leitura, inclusive. Na conta da
    /// Coinbase com um lote da rotina `coinbase_sync` em conferência, a posição esperada depois
    /// do lote, a mesma base que a rotina usou.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub ledger_quantity: Decimal,
    /// Na rede menos no registro; nula quando não há conclusão.
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub difference: Option<Decimal>,
    pub status: WalletStatus,
    pub networks: Vec<WalletNetworkBalance>,
    /// Redes do ativo que não foram lidas.
    #[serde(default)]
    pub unreadable_networks: Vec<String>,
}

/// Uma rede em que o saldo de um ativo não foi lido.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WalletUnreadable {
    pub asset_id: i64,
    #[serde(default)]
    pub symbol: Option<String>,
    pub network: String,
    /// Motivo (`not_configured`, `unavailable`, `rate_limited`, `out_of_range`, `malformed`, `budget_exhausted`, `unresolved_investment`).
    pub reason: ChainReadFailure,
    /// O motivo explicado.
    pub message: String,
}

/// Conferência de uma conta conectada.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WalletAccountBalance {
    pub account_id: i64,
    pub account_name: String,
    /// Rotina dona da leitura: `wallet_sync` (carteira), `coinbase_sync` (Coinbase) ou `pluggy_sync` (Open Finance).
    pub source: ReadingSource,
    /// Instante UTC da leitura; nulo quando não há leitura gravada.
    pub read_at: Option<String>,
    pub assets: Vec<WalletAssetBalance>,
    pub unreadable: Vec<WalletUnreadable>,
    /// Próximo passo, quando não há leitura.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
}

/// Conferência na rede por conta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WalletBalanceGetOutput {
    /// Verdadeiro quando os saldos foram lidos agora e não gravados.
    pub refreshed: bool,
    pub accounts: Vec<WalletAccountBalance>,
}

/// The readings of `refresh = true`, taken before the read snapshot.
struct RefreshedReadings(Vec<AccountReading>);

/// What `prepare_read` needs from the store.
struct RefreshPlan {
    accounts: Vec<(Account, ConnectionKind)>,
    wallet_queries: Vec<WalletChainQuery>,
    tracked: BTreeMap<i64, BTreeSet<i64>>,
    budget: Vec<crate::ports::ProviderBudgetState>,
    assets: Vec<Asset>,
}

fn coinbase_failure(err: &AppError) -> ChainReadFailure {
    match err.code {
        crate::error::AppErrorCode::NotSupported => ChainReadFailure::NotConfigured,
        _ => ChainReadFailure::Unavailable,
    }
}

async fn read_coinbase_now(
    port: &dyn ConnectionPort,
    account_id: i64,
    read_at: &str,
    assets: &[Asset],
) -> Result<AccountReading, AppError> {
    let mut unavailable = AccountReading::empty(account_id, ReadingSource::CoinbaseSync);
    unavailable.read_at = Some(read_at.to_string());
    if !port.coinbase_configured() {
        unavailable.unavailable = Some(ChainReadFailure::NotConfigured);
        return Ok(unavailable);
    }
    let permissions = match port.coinbase_permissions().await {
        Ok(p) => p,
        Err(err) => {
            unavailable.unavailable = Some(coinbase_failure(&err));
            return Ok(unavailable);
        }
    };
    if !permissions.is_read_only() {
        return Err(AppError::not_supported(
            Some("refresh"),
            "A chave da Coinbase tem permissão de negociar ou de transferir: a leitura foi recusada.",
            "Remova a chave com `pfip connect coinbase --remove`, crie uma chave só com a permissão View e guarde-a com `pfip connect coinbase`.",
        ));
    }
    match port.coinbase_accounts().await {
        Ok(accounts) => Ok(coinbase_reading(account_id, read_at, &accounts, assets).0),
        Err(err) => {
            unavailable.unavailable = Some(coinbase_failure(&err));
            Ok(unavailable)
        }
    }
}

fn network_views(
    reading: &AccountReading,
    recon: &AssetReconciliation,
) -> Vec<WalletNetworkBalance> {
    recon
        .networks
        .iter()
        .map(|n| {
            // With several addresses on a network, the latest block among their readings.
            let block_ref = reading
                .readings
                .iter()
                .filter(|r| r.asset_id == recon.asset_id && r.network == n.network)
                .filter_map(|r| r.block_ref.clone())
                .max_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));
            // Keep the scale of the token when the network has a single reading.
            let rows: Vec<_> = reading
                .readings
                .iter()
                .filter(|r| r.asset_id == recon.asset_id && r.network == n.network)
                .collect();
            let quantity = match rows.as_slice() {
                [only] => only.quantity,
                _ => n.quantity,
            };
            WalletNetworkBalance {
                network: n.network.clone(),
                quantity,
                block_ref,
            }
        })
        .collect()
}

fn no_reading_suggestion(kind: ConnectionKind) -> String {
    if kind == ConnectionKind::Pluggy {
        return "Nenhuma leitura gravada para esta conta. Rode a rotina pluggy_sync com `routine_run` para gravar a primeira: o item do Meu Pluggy não se lê sob demanda.".to_string();
    }
    format!(
        "Nenhuma leitura gravada para esta conta. Rode a rotina {} com `routine_run` para gravar a primeira, ou chame `wallet_balance_get` com `refresh: true` para ler agora, sem gravar.",
        kind.routine()
    )
}

fn account_view(
    store: &dyn StoreRead,
    account: &Account,
    kind: ConnectionKind,
    reading: &AccountReading,
    ledger: &mut LedgerAt,
    assets: &BTreeMap<i64, Asset>,
    tolerance: Decimal,
) -> Result<WalletAccountBalance, AppError> {
    let base = WalletAccountBalance {
        account_id: account.id,
        account_name: account.name.clone(),
        source: kind.source(),
        read_at: reading.read_at.clone(),
        assets: Vec::new(),
        unreadable: Vec::new(),
        suggestion: None,
    };
    let Some(date) = reading.reading_date() else {
        return Ok(WalletAccountBalance {
            read_at: None,
            suggestion: Some(no_reading_suggestion(kind)),
            ..base
        });
    };
    // The basis of the routine: for the Coinbase, the position after a batch in review.
    let quantities = ledger.basis(store, account.id, kind.source(), date)?;
    let recons = reading.reconcile(&quantities, tolerance);
    let symbol = |id: i64| assets.get(&id).and_then(|a| a.symbol.clone());
    let views = recons
        .iter()
        .map(|r| WalletAssetBalance {
            asset_id: r.asset_id,
            symbol: symbol(r.asset_id),
            name: assets
                .get(&r.asset_id)
                .map(|a| a.name.clone())
                .unwrap_or_else(|| format!("Ativo {}", r.asset_id)),
            chain_quantity: r.chain_quantity,
            ledger_quantity: r.ledger_quantity,
            difference: r.difference,
            status: r.status,
            networks: network_views(reading, r),
            unreadable_networks: r.unreadable_networks.clone(),
        })
        .collect();
    let unreadable = reading
        .unreadable_rows(&quantities)
        .into_iter()
        .map(
            |UnreadableRow {
                 asset_id,
                 network,
                 reason,
             }| WalletUnreadable {
                asset_id,
                symbol: symbol(asset_id),
                network,
                reason,
                message: reason.description().to_string(),
            },
        )
        .collect();
    Ok(WalletAccountBalance {
        assets: views,
        unreadable,
        ..base
    })
}

fn balances_output(
    store: &dyn StoreRead,
    accounts: Vec<(Account, ConnectionKind)>,
    readings: &BTreeMap<i64, AccountReading>,
    refreshed: bool,
) -> Result<WalletBalanceGetOutput, AppError> {
    let assets: BTreeMap<i64, Asset> = store
        .list_all_assets()?
        .into_iter()
        .map(|a| (a.id, a))
        .collect();
    let mut ledger = LedgerAt::load(store)?;
    let mut out = Vec::with_capacity(accounts.len());
    for (account, kind) in accounts {
        let tolerance = routine_tolerance(store, kind.routine())?;
        let empty = AccountReading::empty(account.id, kind.source());
        let reading = readings.get(&account.id).unwrap_or(&empty);
        out.push(account_view(
            store,
            &account,
            kind,
            reading,
            &mut ledger,
            &assets,
            tolerance,
        )?);
    }
    Ok(WalletBalanceGetOutput {
        refreshed,
        accounts: out,
    })
}

fn wallet_tracked(account: &Account, assets: &[Asset]) -> BTreeSet<i64> {
    wallet_plan(account, assets).tracked
}

/// The latest stored reading of an account. The Coinbase and the Open Finance track what
/// their routine read; the routine of the Open Finance writes a zero for an asset the
/// institution stopped showing.
fn stored_reading(
    store: &dyn StoreRead,
    account: &Account,
    kind: ConnectionKind,
    assets: &[Asset],
) -> Result<AccountReading, AppError> {
    let stored = store.latest_wallet_readings(Some(account.id))?;
    let tracked = match kind {
        ConnectionKind::Wallet => wallet_tracked(account, assets),
        ConnectionKind::Coinbase | ConnectionKind::Pluggy => stored
            .iter()
            .filter(|r| r.source == kind.source())
            .map(|r| r.asset_id)
            .collect(),
    };
    let mut reading = AccountReading::from_stored(account.id, kind.source(), tracked, &stored);
    if kind == ConnectionKind::Pluggy {
        // Phase 9, section 2.12: the assets the last reading left `unresolved_investment`.
        let unresolved: BTreeSet<i64> = stored_item_states(store)?
            .get(&account.id)
            .map(|s| s.unresolved_assets.iter().copied().collect())
            .unwrap_or_default();
        reading
            .readings
            .retain(|r| !unresolved.contains(&r.asset_id));
        for asset_id in unresolved {
            reading.tracked.insert(asset_id);
            reading.unreadable.push(UnreadableRow {
                asset_id,
                network: PLUGGY_NETWORK.to_string(),
                reason: ChainReadFailure::UnresolvedInvestment,
            });
        }
    }
    Ok(reading)
}

pub struct WalletBalanceGet;

impl Capability for WalletBalanceGet {
    const NAME: &'static str = "wallet_balance_get";
    const TITLE: &'static str = "Conferir saldos na rede";
    const DESCRIPTION: &'static str = "Conferência na rede por conta conectada e ativo: quantidade na rede (ou na Coinbase) e no registro até a data da leitura, diferença (na rede menos no registro), situação (`match`, `mismatch`, `not_in_ledger`, `not_on_chain`, `unreadable`, `not_tracked`) e quantidades por rede. Aceita também as contas ligadas a um item do Meu Pluggy: a instituição faz o papel da rede (`network = pluggy`), a data da leitura é a da última atualização do item, e um ativo que não aparece na instituição fica `not_on_chain`; previdência e classes não interpretadas ficam `not_tracked`. Na conta da Coinbase ou do Open Finance com um lote da rotina em conferência, o registro é a posição esperada depois do lote. Por padrão, a última leitura gravada pelas rotinas `wallet_sync`, `coinbase_sync` e `pluggy_sync`; sem leitura, `read_at` volta nulo com a sugestão de rodar a rotina. Com `refresh: true`, lê o provedor agora, sem gravar e sem mexer em alerta: o endereço público vai ao provedor da rede, e a pessoa deve saber disso antes; uma rede sem provedor configurado volta em `unreadable` com o motivo `not_configured`, na conta da Coinbase só os saldos são lidos, e a conta do Open Finance mantém a última leitura gravada, porque o item não se lê sob demanda. Nunca mostra endereço, segredo nem identificador do item.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Connections;
    const PHASE: u8 = 8;
    const HTTP: bool = true;
    const OPEN_WORLD_HINT: bool = true;
    const SCENARIO: bool = false;

    type Input = WalletBalanceGetInput;
    type Output = WalletBalanceGetOutput;

    fn prepare_read<'a>(
        ctx: &'a Ctx,
        store: &'a Arc<dyn Store>,
        input: &'a Self::Input,
    ) -> PreparedReadFuture<'a> {
        Box::pin(async move {
            if !input.refresh {
                return Ok(None);
            }
            let account_id = input.account_id;
            let month = usage_month(ctx.clock.today_sao_paulo());
            let plan = store
                .with_read(move |r| {
                    let accounts = connected_accounts(r, account_id)?;
                    let assets = r.list_all_assets()?;
                    let mut wallet_queries = Vec::new();
                    let mut tracked = BTreeMap::new();
                    for (account, kind) in &accounts {
                        if *kind == ConnectionKind::Wallet {
                            let plan = wallet_plan(account, &assets);
                            wallet_queries.extend(plan.queries);
                            tracked.insert(account.id, plan.tracked);
                        }
                    }
                    let usage = r.list_market_usage(Some(&month))?;
                    Ok(RefreshPlan {
                        accounts,
                        wallet_queries,
                        tracked,
                        budget: chain_budget(&usage, &month),
                        assets,
                    })
                })
                .await?;
            let read_at = ctx.clock.now_utc_iso();
            let port = ctx.connections.as_ref();
            let outcome = if plan.wallet_queries.is_empty() {
                Default::default()
            } else {
                read_chain_balances(port, plan.wallet_queries, &plan.budget).await
            };
            let mut readings = Vec::with_capacity(plan.accounts.len());
            for (account, kind) in &plan.accounts {
                let reading = match kind {
                    ConnectionKind::Wallet => AccountReading::from_chain(
                        account.id,
                        &read_at,
                        plan.tracked.get(&account.id).cloned().unwrap_or_default(),
                        &outcome,
                    ),
                    ConnectionKind::Coinbase => {
                        read_coinbase_now(port, account.id, &read_at, &plan.assets).await?
                    }
                    // Filled from the stored reading in `run_read_with_prepared`.
                    ConnectionKind::Pluggy => continue,
                };
                readings.push(reading);
            }
            Ok(Some(
                Box::new(RefreshedReadings(readings)) as Box<dyn Any + Send>
            ))
        })
    }

    fn run_read(
        _ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let accounts = connected_accounts(store, input.account_id)?;
        let assets = store.list_all_assets()?;
        let mut readings = BTreeMap::new();
        for (account, kind) in &accounts {
            readings.insert(account.id, stored_reading(store, account, *kind, &assets)?);
        }
        balances_output(store, accounts, &readings, false)
    }

    fn run_read_with_prepared(
        _ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
        prepared: Box<dyn Any + Send>,
    ) -> Result<Self::Output, AppError> {
        let RefreshedReadings(readings) =
            *prepared.downcast::<RefreshedReadings>().map_err(|_| {
                AppError::internal(
                    "wallet-balance-prepared-type",
                    "Resultado de leitura de saldos inesperado.",
                )
            })?;
        let accounts = connected_accounts(store, input.account_id)?;
        let mut readings: BTreeMap<i64, AccountReading> =
            readings.into_iter().map(|r| (r.account_id, r)).collect();
        // The item of the Open Finance is not read on demand: its account keeps the stored
        // reading.
        let assets = store.list_all_assets()?;
        for (account, kind) in &accounts {
            if *kind == ConnectionKind::Pluggy {
                readings.insert(account.id, stored_reading(store, account, *kind, &assets)?);
            }
        }
        balances_output(store, accounts, &readings, true)
    }
}

// ============================================================================
// connection_list
// ============================================================================

/// Entrada vazia de `connection_list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConnectionListInput {}

/// Rede cadastrada na carteira e o provedor que a lê.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConnectionNetwork {
    pub network: String,
    /// Provedor (`alchemy`, `mempool_space`, `rpc`); nulo quando nenhum está configurado.
    pub provider: Option<String>,
}

/// Permissões da chave da Coinbase confirmadas na última verificação.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConnectionPermissions {
    pub can_view: bool,
    pub can_trade: bool,
    pub can_transfer: bool,
    /// Instante UTC da verificação.
    pub checked_at: String,
}

/// Última execução da rotina da conexão.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConnectionLastRun {
    pub started_at: String,
    #[serde(default)]
    pub finished_at: Option<String>,
    /// `running`, `ok` ou `error`.
    pub status: String,
    /// Resumo, só com contagens.
    pub summary: Value,
}

/// Alertas não resolvidos da conexão.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConnectionOpenAlerts {
    pub wallet_mismatch: usize,
    pub batch_review: usize,
    /// Open Finance: alertas `connection_attention` da conta e do segredo.
    #[serde(default)]
    pub connection_attention: usize,
}

/// Situação do item do Meu Pluggy na última execução de `pluggy_sync`. Sem o identificador do item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PluggyItemView {
    /// `status` do item (`UPDATED`, `UPDATING`, `LOGIN_ERROR`, `OUTDATED`, `WAITING_USER_INPUT`...); nulo quando o item não pôde ser lido.
    #[serde(default)]
    pub item_status: Option<String>,
    /// `executionStatus` do item.
    #[serde(default)]
    pub execution_status: Option<String>,
    /// Código do erro do item, quando há.
    #[serde(default)]
    pub error_code: Option<String>,
    /// Última atualização dos dados pelo Meu Pluggy (instante UTC).
    #[serde(default)]
    pub last_updated_at: Option<String>,
    /// Data de São Paulo em que a autorização vence.
    #[serde(default)]
    pub consent_expires_at: Option<String>,
    /// O que a rotina fez com o item: `read`, `partial`, `waiting`, `attention`, `error`, `error_transient` ou `budget_exhausted`.
    pub outcome: String,
    /// Instante UTC em que a rotina viu o item.
    pub checked_at: String,
    /// Investimentos ativos do item que nenhum ativo do catálogo resolve, da última leitura
    /// dos investimentos, sem quantidade nem valor. Ligue cada um a um ativo com
    /// `pluggy_investment_link`.
    #[serde(default)]
    pub unresolved_investments: Vec<UnresolvedInvestment>,
}

/// Credencial do Meu Pluggy e, para a conta ligada, a situação do item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PluggyConnectionView {
    /// Data em que a credencial foi guardada por `pfip connect pluggy`.
    #[serde(default)]
    pub secret_registered_on: Option<String>,
    /// Dias desde o cadastro da credencial; o segredo vale 180.
    #[serde(default)]
    pub secret_age_days: Option<i64>,
    /// Resultado da última conferência de pagamento: `payments_not_allowed`, `no_check` ou `payments_allowed`.
    #[serde(default)]
    pub payment_check: Option<String>,
    /// Instante UTC da última conferência de pagamento.
    #[serde(default)]
    pub payment_checked_at: Option<String>,
    /// Situação do item da conta na última execução; nula antes da primeira.
    #[serde(default)]
    pub item: Option<PluggyItemView>,
}

/// Uma conexão.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConnectionView {
    /// `wallet`, `coinbase` ou `pluggy`.
    pub kind: ConnectionKind,
    /// Conta ligada; nula na conexão configurada sem conta: a chave da Coinbase guardada sem conta
    /// com `sync: true`, a credencial do Meu Pluggy guardada sem conta ligada, ou a chave do
    /// Alchemy ou um nó em `[connections.rpc]` sem carteira.
    pub account_id: Option<i64>,
    pub account_name: Option<String>,
    /// Se o necessário para ler existe: um provedor para cada rede da carteira, a chave da
    /// Coinbase ou a credencial do Meu Pluggy guardada. Só a presença, nunca o valor.
    pub configured: bool,
    /// Carteira: as redes cadastradas e o provedor de cada uma; sem conta, todas as redes aceitas.
    pub networks: Vec<ConnectionNetwork>,
    /// Coinbase: as permissões da última verificação.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permissions: Option<ConnectionPermissions>,
    /// Coinbase e Open Finance: confirmação automática dos lotes da rotina.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_commit: Option<bool>,
    /// Open Finance: a credencial e a situação do item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pluggy: Option<PluggyConnectionView>,
    #[serde(default)]
    pub last_run: Option<ConnectionLastRun>,
    pub open_alerts: ConnectionOpenAlerts,
}

/// As conexões da plataforma.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConnectionListOutput {
    pub connections: Vec<ConnectionView>,
}

fn last_run(store: &dyn StoreRead, routine: &str) -> Result<Option<ConnectionLastRun>, AppError> {
    Ok(store
        .list_routine_runs(Some(routine), 1)?
        .into_iter()
        .next()
        .map(|r| ConnectionLastRun {
            started_at: r.started_at,
            finished_at: r.finished_at,
            status: r.status,
            summary: r.summary,
        }))
}

fn stored_permissions(store: &dyn StoreRead) -> Result<Option<ConnectionPermissions>, AppError> {
    Ok(
        stored_coinbase_permissions(store)?.map(|(p, checked_at)| ConnectionPermissions {
            can_view: p.can_view,
            can_trade: p.can_trade,
            can_transfer: p.can_transfer,
            checked_at,
        }),
    )
}

/// Providers that exist only because something was configured for the wallet: the Alchemy key
/// (`pfip secret set alchemy`) or a node in `[connections.rpc]`. mempool.space reads Bitcoin
/// with no configuration and does not count.
const CONFIGURED_CHAIN_PROVIDERS: [&str; 2] = ["alchemy", "rpc"];

/// Whether something is configured for the wallet connection, without any wallet account.
fn wallet_configured_without_account(providers: &BTreeMap<String, Option<String>>) -> bool {
    providers
        .values()
        .flatten()
        .any(|p| CONFIGURED_CHAIN_PROVIDERS.contains(&p.as_str()))
}

pub struct ConnectionList;

impl Capability for ConnectionList {
    const NAME: &'static str = "connection_list";
    const TITLE: &'static str = "Listar conexões";
    const DESCRIPTION: &'static str = "Lista as conexões só de leitura: a carteira de autocustódia (`wallet`), a conta da Coinbase (`coinbase`) e as contas ligadas a um item do Meu Pluggy, pelo Open Finance (`pluggy`). Para cada uma: a conta ligada, se está configurada (só a presença do segredo, nunca o valor), as redes cadastradas e o provedor de cada uma (carteira), as permissões da chave confirmadas na última verificação, com a data (Coinbase), a data do cadastro da credencial, a idade do segredo, o resultado da conferência de pagamento e a situação do item na última execução, com a última atualização, o vencimento da autorização e os investimentos sem ativo (Open Finance), a confirmação automática, a última execução da rotina e os alertas `wallet_mismatch`, `batch_review` e `connection_attention` não resolvidos. A falta de configuração aparece na saída, e não como erro. Nunca mostra segredo, endereço nem identificador do item. Configurar é pela linha de comando e, para os endereços, o item e a confirmação automática, por `account_upsert`.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Connections;
    const PHASE: u8 = 8;
    const HTTP: bool = true;
    const SCENARIO: bool = false;

    type Input = ConnectionListInput;
    type Output = ConnectionListOutput;

    fn run_read(
        ctx: &Ctx,
        store: &dyn StoreRead,
        _input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let providers = ctx.connections.chain_providers();
        let live = store.list_alerts(&AlertFilter {
            statuses: LIVE_STATUSES.to_vec(),
            ..AlertFilter::default()
        })?;
        let mismatches_of = |account_id: i64| {
            let prefix = format!("wallet_mismatch:{account_id}:");
            live.iter()
                .filter(|a| a.kind == AlertKind::WalletMismatch && a.group_key.starts_with(&prefix))
                .count()
        };
        // Each live `batch_review` belongs to the routine that created its batch and to the
        // account of the batch's document.
        let mut review_owners: Vec<(String, Option<i64>)> = Vec::new();
        for alert in live.iter().filter(|a| a.kind == AlertKind::BatchReview) {
            let batch = match alert.subject_ref.parse::<i64>() {
                Ok(id) => store.get_import_batch(id)?,
                Err(_) => None,
            };
            let owner = match batch {
                Some(batch) => {
                    let account_id = store
                        .get_document(batch.document_id)?
                        .and_then(|d| d.account_id);
                    (batch.created_by, account_id)
                }
                None => (String::new(), None),
            };
            review_owners.push(owner);
        }
        let reviews_of = |author: &str, account_id: Option<i64>| {
            review_owners
                .iter()
                .filter(|(by, acc)| by == author && (account_id.is_none() || *acc == account_id))
                .count()
        };
        let coinbase_author = format!("system:{COINBASE_SYNC}");
        let pluggy_author = format!("system:{PLUGGY_SYNC}");
        let batch_reviews = reviews_of(&coinbase_author, None);

        let mut connections = Vec::new();
        let accounts = store.list_all_accounts()?;
        let wallet_accounts: Vec<&Account> = accounts
            .iter()
            .filter(|a| is_wallet_connection(a))
            .collect();
        for account in &wallet_accounts {
            let networks: Vec<ConnectionNetwork> = wallet_networks(account)
                .into_iter()
                .map(|n| ConnectionNetwork {
                    network: n.as_str().to_string(),
                    provider: providers.get(n.as_str()).cloned().flatten(),
                })
                .collect();
            connections.push(ConnectionView {
                kind: ConnectionKind::Wallet,
                account_id: Some(account.id),
                account_name: Some(account.name.clone()),
                configured: networks.iter().all(|n| n.provider.is_some()),
                networks,
                permissions: None,
                auto_commit: None,
                pluggy: None,
                last_run: last_run(store, WALLET_SYNC)?,
                open_alerts: ConnectionOpenAlerts {
                    wallet_mismatch: mismatches_of(account.id),
                    batch_review: 0,
                    connection_attention: 0,
                },
            });
        }
        // Configured without an account, as the stored Coinbase key (phase 8, section 2.16).
        if wallet_accounts.is_empty() && wallet_configured_without_account(&providers) {
            let networks: Vec<ConnectionNetwork> = Network::ALL
                .iter()
                .map(|n| ConnectionNetwork {
                    network: n.as_str().to_string(),
                    provider: providers.get(n.as_str()).cloned().flatten(),
                })
                .collect();
            connections.push(ConnectionView {
                kind: ConnectionKind::Wallet,
                account_id: None,
                account_name: None,
                configured: networks.iter().all(|n| n.provider.is_some()),
                networks,
                permissions: None,
                auto_commit: None,
                pluggy: None,
                last_run: last_run(store, WALLET_SYNC)?,
                open_alerts: ConnectionOpenAlerts::default(),
            });
        }
        let coinbase_configured = ctx.connections.coinbase_configured();
        let permissions = stored_permissions(store)?;
        let coinbase_accounts: Vec<&Account> = accounts
            .iter()
            .filter(|a| is_coinbase_connection(a))
            .collect();
        for account in &coinbase_accounts {
            connections.push(ConnectionView {
                kind: ConnectionKind::Coinbase,
                account_id: Some(account.id),
                account_name: Some(account.name.clone()),
                configured: coinbase_configured,
                networks: Vec::new(),
                permissions: permissions.clone(),
                auto_commit: Some(
                    crate::connections::coinbase_refs(account).is_some_and(|r| r.auto_commit),
                ),
                pluggy: None,
                last_run: last_run(store, COINBASE_SYNC)?,
                open_alerts: ConnectionOpenAlerts {
                    wallet_mismatch: mismatches_of(account.id),
                    batch_review: batch_reviews,
                    connection_attention: 0,
                },
            });
        }
        if coinbase_accounts.is_empty() && coinbase_configured {
            connections.push(ConnectionView {
                kind: ConnectionKind::Coinbase,
                account_id: None,
                account_name: None,
                configured: true,
                networks: Vec::new(),
                permissions,
                auto_commit: None,
                pluggy: None,
                last_run: last_run(store, COINBASE_SYNC)?,
                open_alerts: ConnectionOpenAlerts {
                    wallet_mismatch: 0,
                    batch_review: batch_reviews,
                    connection_attention: 0,
                },
            });
        }

        // Phase 9: the Open Finance, one entry per linked account, without the item id.
        let pluggy_configured = ctx.connections.pluggy_configured();
        let registered_on = secret_registered_on(store)?;
        let today = ctx.clock.today_sao_paulo();
        let check = stored_payment_check(store)?;
        let item_states = stored_item_states(store)?;
        let credential = |item: Option<PluggyItemView>| PluggyConnectionView {
            secret_registered_on: registered_on.map(|d| d.to_string()),
            secret_age_days: registered_on
                .and_then(|d| today.since(d).ok())
                .map(|span| i64::from(span.get_days())),
            payment_check: check.as_ref().map(|(c, _)| c.as_str().to_string()),
            payment_checked_at: check.as_ref().map(|(_, at)| at.clone()),
            item,
        };
        let attention_of = |account_id: Option<i64>| {
            let prefix = account_id
                .map(pfip_domain::connection_attention_account_prefix)
                .unwrap_or_default();
            live.iter()
                .filter(|a| a.kind == AlertKind::ConnectionAttention)
                .filter(|a| {
                    a.group_key == pfip_domain::CONNECTION_SECRET_GROUP_KEY
                        || (account_id.is_some() && a.group_key.starts_with(&prefix))
                })
                .count()
        };
        let pluggy_accounts: Vec<&Account> = accounts
            .iter()
            .filter(|a| is_pluggy_connection(a))
            .collect();
        for account in &pluggy_accounts {
            let item = item_states.get(&account.id).map(|s| PluggyItemView {
                item_status: s.item_status.clone(),
                execution_status: s.execution_status.clone(),
                error_code: s.error_code.clone(),
                last_updated_at: s.last_updated_at.clone(),
                consent_expires_at: s.consent_expires_at.clone(),
                outcome: s.outcome.clone(),
                checked_at: s.checked_at.clone(),
                unresolved_investments: s.unresolved_investments.clone(),
            });
            connections.push(ConnectionView {
                kind: ConnectionKind::Pluggy,
                account_id: Some(account.id),
                account_name: Some(account.name.clone()),
                configured: pluggy_configured,
                networks: Vec::new(),
                permissions: None,
                auto_commit: Some(pluggy_refs(account).is_some_and(|r| r.auto_commit)),
                pluggy: Some(credential(item)),
                last_run: last_run(store, PLUGGY_SYNC)?,
                open_alerts: ConnectionOpenAlerts {
                    wallet_mismatch: mismatches_of(account.id),
                    batch_review: reviews_of(&pluggy_author, Some(account.id)),
                    connection_attention: attention_of(Some(account.id)),
                },
            });
        }
        if pluggy_accounts.is_empty() && (pluggy_configured || registered_on.is_some()) {
            connections.push(ConnectionView {
                kind: ConnectionKind::Pluggy,
                account_id: None,
                account_name: None,
                configured: pluggy_configured,
                networks: Vec::new(),
                permissions: None,
                auto_commit: None,
                pluggy: Some(credential(None)),
                last_run: last_run(store, PLUGGY_SYNC)?,
                open_alerts: ConnectionOpenAlerts {
                    wallet_mismatch: 0,
                    batch_review: reviews_of(&pluggy_author, None),
                    connection_attention: attention_of(None),
                },
            });
        }
        Ok(ConnectionListOutput { connections })
    }
}

// ============================================================================
// pluggy_investment_link (phase 9, section 2.12)
// ============================================================================

/// Most pairs one call of `pluggy_investment_link` takes.
const MAX_LINKS: usize = 200;

/// Um investimento do Open Finance e o ativo do catálogo que ele é.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PluggyInvestmentLinkPair {
    /// Identificador do investimento no Meu Pluggy (UUID), como em `connection_list`
    /// (`pluggy.item.unresolved_investments`).
    pub investment_id: String,
    /// Ativo do catálogo, ativo, que o investimento é.
    pub asset_id: i64,
}

/// Entrada de `pluggy_investment_link`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PluggyInvestmentLinkInput {
    /// De 1 a 200 pares, cada investimento uma vez.
    pub links: Vec<PluggyInvestmentLinkPair>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Saída de `pluggy_investment_link`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PluggyInvestmentLinkOutput {
    /// As ligações gravadas, com o ativo que cada investimento tinha antes.
    pub changes: Vec<InvestmentMapChange>,
    /// Pares que já estavam no mapa, sem mudança.
    pub unchanged: usize,
    pub dry_run: bool,
    #[serde(default)]
    pub audit_id: Option<i64>,
}

pub struct PluggyInvestmentLink;

impl Capability for PluggyInvestmentLink {
    const NAME: &'static str = "pluggy_investment_link";
    const TITLE: &'static str = "Ligar investimentos do Open Finance a ativos";
    const DESCRIPTION: &'static str = "Liga investimentos do Open Finance a ativos do catálogo, no mapa de investimentos, sem lote. Os investimentos que a rotina `pluggy_sync` não achou no catálogo estão em `connection_list`, em `pluggy.item.unresolved_investments`, com nome, classe, vencimento e emissor; escolha o ativo de cada um (`asset_search`) e confirme com a pessoa quando houver dúvida. Uma ligação nova troca a anterior. A próxima execução de `pluggy_sync` confere a posição desses ativos e completa os dados deles com os da instituição; para não esperar, `routine_run`. Auditado e desfeito por `audit_undo`.";
    const LEVEL: Level = Level::Reversible;
    const TOOLSET: Toolset = Toolset::Connections;
    const PHASE: u8 = 9;
    const HTTP: bool = false;
    const SCENARIO: bool = false;

    type Input = PluggyInvestmentLinkInput;
    type Output = PluggyInvestmentLinkOutput;

    fn call_options(input: &Self::Input) -> CallOptions {
        CallOptions {
            dry_run: input.dry_run,
            idempotency_key: input.idempotency_key.clone(),
            ..CallOptions::default()
        }
    }

    fn set_write_meta(output: &mut Self::Output, dry_run: bool, audit_id: Option<i64>) {
        output.dry_run = dry_run;
        output.audit_id = audit_id;
    }

    fn run_write(
        ctx: &Ctx,
        store: &mut dyn StoreWrite,
        input: Self::Input,
    ) -> Result<WriteOutcome<Self::Output>, AppError> {
        if input.links.is_empty() || input.links.len() > MAX_LINKS {
            return Err(AppError::validation(
                "links",
                format!(
                    "Informe de 1 a {MAX_LINKS} ligações; vieram {}.",
                    input.links.len()
                ),
                "Os investimentos sem ativo estão em `connection_list`.",
            ));
        }
        let assets: BTreeMap<i64, Asset> = store
            .list_all_assets()?
            .into_iter()
            .map(|a| (a.id, a))
            .collect();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut pairs: Vec<(String, i64)> = Vec::with_capacity(input.links.len());
        for (index, pair) in input.links.iter().enumerate() {
            let raw = pair.investment_id.trim();
            if !is_uuid(raw) {
                return Err(AppError::validation(
                    format!("links[{index}].investment_id"),
                    "O identificador do investimento não é um UUID.",
                    "Use o `investment_id` de `connection_list`, em `pluggy.item.unresolved_investments`.",
                ));
            }
            let investment_id = raw.to_ascii_lowercase();
            if !seen.insert(investment_id.clone()) {
                return Err(AppError::validation(
                    format!("links[{index}].investment_id"),
                    "O mesmo investimento aparece mais de uma vez.",
                    "Ligue cada investimento a um ativo só.",
                ));
            }
            match assets.get(&pair.asset_id) {
                Some(asset) if asset.status == pfip_domain::AssetStatus::Active => {}
                Some(_) => {
                    return Err(AppError::validation(
                        format!("links[{index}].asset_id"),
                        format!("O ativo {} está inativo.", pair.asset_id),
                        "Ligue o investimento a um ativo ativo, ou reative o ativo com `asset_upsert`.",
                    ));
                }
                None => {
                    return Err(AppError::validation(
                        format!("links[{index}].asset_id"),
                        format!("O ativo {} não existe.", pair.asset_id),
                        "Procure o ativo com `asset_search`, ou crie-o com `asset_upsert`.",
                    ));
                }
            }
            pairs.push((investment_id, pair.asset_id));
        }

        let mut map = load_investment_map(store)?;
        let mut changes = Vec::new();
        let mut unchanged = 0usize;
        for (investment_id, asset_id) in pairs {
            let previous = map.get(&investment_id).copied();
            if previous == Some(asset_id) {
                unchanged += 1;
                continue;
            }
            map.insert(investment_id.clone(), asset_id);
            changes.push(InvestmentMapChange {
                investment_id,
                previous_asset_id: previous,
                asset_id,
            });
        }
        if !changes.is_empty() {
            save_investment_map(store, &map, &ctx.clock.now_utc_iso())?;
        }
        Ok(WriteOutcome::new(
            PluggyInvestmentLinkOutput {
                changes: changes.clone(),
                unchanged,
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            AuditEffect::PluggyInvestmentLink { changes },
        ))
    }
}
