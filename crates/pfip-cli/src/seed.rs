use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use jiff::civil::{Date, date};
use pfip_app::capabilities::routines::{RoutineRun, RoutineRunInput};
use pfip_app::{
    Actor, AppService, Clock, PluggyPaymentCheck, Store, StoreExt, SystemClock, TokenProfile,
    UpsertFxRate, UpsertHoliday, UpsertIndexValue, UpsertPrice,
};
use pfip_connect::{
    ChainBalance, ChainBudget, ChainQuery, ChainReadOutcome, ChainReader, CoinbaseApi,
    CoinbaseError, ConnectAdapter, KeyPermissions, Network, PluggyApi, PluggyError, ProviderUsage,
};
use pfip_domain::{
    BR_CALENDAR, BusinessCalendar, Currency, EntryType, FxRate, LedgerEntry, MarketEvaluationInput,
    br_national_holidays, compute_daily_snapshot, evaluate_positions_with_market, reprocess_ledger,
    resolve_allocation_class, resolve_ptax_sell,
};
use pfip_ingest::IngestImporterAdapter;
use pfip_scheduler::{FerrousHooks, RetryPolicy, RoutineExecutor};
use pfip_store::FerrousStore;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::error::CliError;

/// Embedded synthetic demo portfolio fixture (`fixtures/demo/demo_portfolio.json`).
pub const DEMO_PORTFOLIO_JSON: &str = include_str!("../../../fixtures/demo/demo_portfolio.json");

/// Root schema of `fixtures/demo/demo_portfolio.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DemoPortfolio {
    pub as_of: String,
    pub institutions: Vec<DemoInstitution>,
    pub assets: Vec<DemoAsset>,
    pub accounts: Vec<DemoAccount>,
    pub entries: Vec<DemoEntry>,
    pub valuations: Vec<DemoValuation>,
    #[serde(default)]
    pub tax_payments: Vec<DemoTaxPayment>,
    #[serde(default)]
    pub tax_carryforwards: Vec<DemoTaxCarryforward>,
    /// Phase 8: synthetic answers of the chain provider and of Coinbase, and Phase 9: of the
    /// Meu Pluggy, read once by the connection routines during the seed.
    #[serde(default)]
    pub connections: Option<DemoConnections>,
}

/// Synthetic sources of the read-only connections (Phases 8 and 9). Nothing here reaches a
/// network: the seed runs `wallet_sync`, `coinbase_sync` and `pluggy_sync` once over these
/// answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DemoConnections {
    #[serde(default)]
    pub wallet: Option<DemoWalletConnection>,
    #[serde(default)]
    pub coinbase: Option<DemoCoinbaseConnection>,
    #[serde(default)]
    pub pluggy: Option<DemoPluggyConnection>,
}

/// The Meu Pluggy answers for the linked account (Phase 9), with each number as a JSON string,
/// as the client returns it. The item's `lastUpdatedAt` and `consentExpiresAt` are filled at
/// seed time: an hour ago, and `consent_expires_in_days` ahead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DemoPluggyConnection {
    pub account: String,
    #[serde(default)]
    pub notes: Option<String>,
    pub item: Value,
    pub consent_expires_in_days: i64,
    #[serde(default)]
    pub accounts: Vec<Value>,
    pub investments: Vec<Value>,
    /// Transactions by investment id.
    #[serde(default)]
    pub transactions: BTreeMap<String, Vec<Value>>,
}

/// The balances the chain provider answers for the wallet account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DemoWalletConnection {
    pub account: String,
    pub provider: String,
    #[serde(default)]
    pub notes: Option<String>,
    pub readings: Vec<DemoWalletReading>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DemoWalletReading {
    pub network: String,
    pub asset: String,
    pub quantity: String,
    #[serde(default)]
    pub block_ref: Option<String>,
}

/// The Coinbase API answers (raw JSON, as the API sends it) for the connected account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DemoCoinbaseConnection {
    pub account: String,
    #[serde(default)]
    pub notes: Option<String>,
    pub accounts: Vec<Value>,
    /// Transactions by Coinbase account id.
    #[serde(default)]
    pub transactions: BTreeMap<String, Vec<Value>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DemoInstitution {
    pub key: String,
    pub name: String,
    pub kind: String,
    pub country: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DemoAsset {
    pub key: String,
    pub kind: String,
    pub symbol: Option<String>,
    pub name: String,
    pub currency: String,
    #[serde(default)]
    pub identifiers: Value,
    #[serde(default)]
    pub terms: Value,
    #[serde(default)]
    pub reserved: bool,
    pub price_source: Option<String>,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DemoAccount {
    pub key: String,
    pub institution: String,
    pub name: String,
    pub kind: String,
    pub tracking_mode: String,
    pub jurisdiction: String,
    pub currency: String,
    pub status: String,
    pub history_complete_since: Option<String>,
    pub synthetic_asset: Option<String>,
    #[serde(default)]
    pub external_refs: Value,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DemoEntry {
    pub key: String,
    pub account: String,
    pub date: String,
    pub settlement_date: Option<String>,
    #[serde(rename = "type")]
    pub entry_type: String,
    pub asset: Option<String>,
    pub quantity: Option<String>,
    pub unit_price: Option<String>,
    pub gross_amount: Option<String>,
    pub fees: Option<String>,
    pub tax_withheld: Option<String>,
    pub net_amount: Option<String>,
    pub fx_rate: Option<String>,
    pub currency: String,
    pub counterpart_account: Option<String>,
    pub related_entry: Option<String>,
    pub external_id: Option<String>,
    pub source: String,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DemoValuation {
    pub account: String,
    pub asset: String,
    pub date: String,
    pub amount: String,
    pub currency: String,
    pub fx_rate: Option<String>,
    pub source: String,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DemoTaxPayment {
    pub period: String,
    pub revenue_code: String,
    pub amount: String,
    pub paid_on: String,
    #[serde(default)]
    pub fine: Option<String>,
    #[serde(default)]
    pub interest: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DemoTaxCarryforward {
    pub category: String,
    pub period: String,
    pub loss: String,
    #[serde(default)]
    pub notes: Option<String>,
}

/// Counts of entities inserted into a demo store by `pfip dev seed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeedSummary {
    pub as_of: String,
    pub institutions: usize,
    pub assets: usize,
    pub accounts: usize,
    pub entries: usize,
    pub valuations: usize,
    #[serde(default)]
    pub prices: usize,
    #[serde(default)]
    pub fx_rates: usize,
    #[serde(default)]
    pub index_values: usize,
    #[serde(default)]
    pub holidays: usize,
    #[serde(default)]
    pub snapshots: usize,
    #[serde(default)]
    pub tax_payments: usize,
    #[serde(default)]
    pub tax_carryforwards: usize,
    /// Wallet balance readings stored by the connection routines (Phase 8).
    #[serde(default)]
    pub wallet_readings: usize,
    /// Import batches the connection routines left in review (Phases 8 and 9).
    #[serde(default)]
    pub connection_batches: usize,
}

/// Parses the embedded synthetic `demo_portfolio.json` fixture.
pub fn parse_demo_portfolio() -> Result<DemoPortfolio, CliError> {
    serde_json::from_str(DEMO_PORTFOLIO_JSON).map_err(|err| {
        CliError::Config(format!(
            "Falha ao interpretar fixture `demo_portfolio.json`: {err}"
        ))
    })
}

/// Populates a migrated [`FerrousStore`] with all institutions, assets, accounts, entries,
/// valuations, and derived tables from `portfolio` via [`AppService`].
pub async fn seed_store(
    store: Arc<FerrousStore>,
    portfolio: &DemoPortfolio,
) -> Result<SeedSummary, CliError> {
    let store_ref = Arc::clone(&store);
    let service = AppService::with_system_clock(store as Arc<dyn Store>)
        .with_importer(Arc::new(IngestImporterAdapter::new()));
    let actor = Actor::cli();
    let profile = TokenProfile::Full;

    let synthetic_asset_keys: BTreeSet<&str> = portfolio
        .accounts
        .iter()
        .filter_map(|acc| acc.synthetic_asset.as_deref())
        .collect();
    let asset_specs: BTreeMap<&str, &DemoAsset> = portfolio
        .assets
        .iter()
        .map(|asset| (asset.key.as_str(), asset))
        .collect();

    // 1. Institutions
    let mut institution_ids: BTreeMap<String, i64> = BTreeMap::new();
    for inst in &portfolio.institutions {
        let out = service
            .call_json(
                "institution_upsert",
                actor.clone(),
                profile,
                json!({
                    "name": inst.name,
                    "kind": inst.kind,
                    "country": inst.country,
                }),
            )
            .await?;
        let id = out
            .pointer("/institution/id")
            .and_then(Value::as_i64)
            .ok_or_else(|| {
                CliError::Config(format!(
                    "Resposta inválida ao cadastrar instituição '{}'.",
                    inst.key
                ))
            })?;
        institution_ids.insert(inst.key.clone(), id);
    }

    // 2. Non-synthetic assets (synthetic assets are created by `account_upsert` for `balance`
    //    accounts and then enriched in step 3 so IDs and counts match `demo_portfolio.json`.)
    let mut asset_ids: BTreeMap<String, i64> = BTreeMap::new();
    for asset in &portfolio.assets {
        if synthetic_asset_keys.contains(asset.key.as_str()) {
            continue;
        }
        let out = service
            .call_json(
                "asset_upsert",
                actor.clone(),
                profile,
                build_asset_payload(None, asset),
            )
            .await?;
        let id = out
            .pointer("/asset/id")
            .and_then(Value::as_i64)
            .ok_or_else(|| {
                CliError::Config(format!(
                    "Resposta inválida ao cadastrar ativo '{}'.",
                    asset.key
                ))
            })?;
        asset_ids.insert(asset.key.clone(), id);
    }

    // 3. Accounts (and enrich auto-created synthetic assets for `balance` accounts)
    let mut account_ids: BTreeMap<String, i64> = BTreeMap::new();
    for acc in &portfolio.accounts {
        let institution_id = *institution_ids.get(&acc.institution).ok_or_else(|| {
            CliError::Config(format!(
                "Instituição '{}' referenciada pela conta '{}' não encontrada no fixture.",
                acc.institution, acc.key
            ))
        })?;
        let out = service
            .call_json(
                "account_upsert",
                actor.clone(),
                profile,
                json!({
                    "institution_id": institution_id,
                    "name": acc.name,
                    "kind": acc.kind,
                    "tracking_mode": acc.tracking_mode,
                    "jurisdiction": acc.jurisdiction,
                    "currency": acc.currency,
                    "status": acc.status,
                    "history_complete_since": acc.history_complete_since,
                    "external_refs": acc.external_refs,
                    "notes": acc.notes,
                }),
            )
            .await?;
        let id = out
            .pointer("/account/id")
            .and_then(Value::as_i64)
            .ok_or_else(|| {
                CliError::Config(format!(
                    "Resposta inválida ao cadastrar conta '{}'.",
                    acc.key
                ))
            })?;
        account_ids.insert(acc.key.clone(), id);

        if let Some(synth_key) = acc.synthetic_asset.as_deref() {
            let synth_id = out
                .pointer("/account/synthetic_asset_id")
                .and_then(Value::as_i64)
                .ok_or_else(|| {
                    CliError::Config(format!(
                        "Conta balance '{}' não recebeu `synthetic_asset_id`.",
                        acc.key
                    ))
                })?;
            asset_ids.insert(synth_key.to_string(), synth_id);

            if let Some(asset_spec) = asset_specs.get(synth_key) {
                service
                    .call_json(
                        "asset_upsert",
                        actor.clone(),
                        profile,
                        build_asset_payload(Some(synth_id), asset_spec),
                    )
                    .await?;
            }
        }
    }

    // 4. Ledger entries (recorded sequentially via `entry_record` so `related_entry` links resolve
    //    and derived tables `position`, `holding`, `lot` are built through the domain engine)
    let mut entry_ids: BTreeMap<String, i64> = BTreeMap::new();
    for entry in &portfolio.entries {
        let account_id = *account_ids.get(&entry.account).ok_or_else(|| {
            CliError::Config(format!(
                "Conta '{}' referenciada pelo lançamento '{}' não encontrada no fixture.",
                entry.account, entry.key
            ))
        })?;
        let asset_id = match entry.asset.as_deref() {
            Some(key) => Some(*asset_ids.get(key).ok_or_else(|| {
                CliError::Config(format!(
                    "Ativo '{}' referenciado pelo lançamento '{}' não encontrado no fixture.",
                    key, entry.key
                ))
            })?),
            None => None,
        };
        let counterpart_account_id = match entry.counterpart_account.as_deref() {
            Some(key) => Some(*account_ids.get(key).ok_or_else(|| {
                CliError::Config(format!(
                    "Conta de contrapartida '{}' referenciada por '{}' não encontrada.",
                    key, entry.key
                ))
            })?),
            None => None,
        };
        let related_entry_id = match entry.related_entry.as_deref() {
            Some(key) => Some(*entry_ids.get(key).ok_or_else(|| {
                CliError::Config(format!(
                    "Lançamento relacionado '{}' referenciado por '{}' ainda não foi gravado.",
                    key, entry.key
                ))
            })?),
            None => None,
        };

        let mut payload = json!({
            "account_id": account_id,
            "date": entry.date,
            "type": entry.entry_type,
            "net_amount": entry.net_amount.as_deref().unwrap_or("0"),
            "currency": entry.currency,
            "source": entry.source,
        });
        let map = payload
            .as_object_mut()
            .expect("entry payload must be a JSON object");
        if let Some(v) = &entry.settlement_date {
            map.insert("settlement_date".to_string(), json!(v));
        }
        if let Some(v) = asset_id {
            map.insert("asset_id".to_string(), json!(v));
        }
        if let Some(v) = &entry.quantity {
            map.insert("quantity".to_string(), json!(v));
        }
        if let Some(v) = &entry.unit_price {
            map.insert("unit_price".to_string(), json!(v));
        }
        if let Some(v) = &entry.gross_amount {
            map.insert("gross_amount".to_string(), json!(v));
        }
        if let Some(v) = &entry.fees {
            map.insert("fees".to_string(), json!(v));
        }
        if let Some(v) = &entry.tax_withheld {
            map.insert("tax_withheld".to_string(), json!(v));
        }
        if let Some(v) = &entry.fx_rate {
            map.insert("fx_rate".to_string(), json!(v));
        }
        if let Some(v) = counterpart_account_id {
            map.insert("counterpart_account_id".to_string(), json!(v));
        }
        if let Some(v) = related_entry_id {
            map.insert("related_entry_id".to_string(), json!(v));
        }
        if let Some(v) = &entry.external_id {
            map.insert("external_id".to_string(), json!(v));
        }
        if let Some(v) = &entry.notes {
            map.insert("notes".to_string(), json!(v));
        }

        let out = service
            .call_json(
                "entry_record",
                actor.clone(),
                profile,
                json!({ "entries": [payload] }),
            )
            .await?;
        let created_id = out
            .pointer("/created_ids/0")
            .and_then(Value::as_i64)
            .ok_or_else(|| {
                CliError::Config(format!(
                    "Resposta inválida ao registrar lançamento '{}'.",
                    entry.key
                ))
            })?;
        entry_ids.insert(entry.key.clone(), created_id);
    }

    // 5. Valuations
    for val in &portfolio.valuations {
        let account_id = *account_ids.get(&val.account).ok_or_else(|| {
            CliError::Config(format!(
                "Conta '{}' referenciada por valor declarado não encontrada.",
                val.account
            ))
        })?;
        let asset_id = *asset_ids.get(&val.asset).ok_or_else(|| {
            CliError::Config(format!(
                "Ativo '{}' referenciado por valor declarado não encontrado.",
                val.asset
            ))
        })?;

        let mut payload = json!({
            "account_id": account_id,
            "asset_id": asset_id,
            "date": val.date,
            "amount": val.amount,
            "currency": val.currency,
            "source": val.source,
        });
        let map = payload
            .as_object_mut()
            .expect("valuation payload must be a JSON object");
        if let Some(v) = &val.fx_rate {
            map.insert("fx_rate".to_string(), json!(v));
        }
        if let Some(v) = &val.notes {
            map.insert("notes".to_string(), json!(v));
        }

        service
            .call_json("valuation_record", actor.clone(), profile, payload)
            .await?;
    }

    // 5b. Phase 7 tax carryforwards & payments (recorded via capabilities so audit and derived
    //     tables stay consistent)
    for cf in &portfolio.tax_carryforwards {
        let mut payload = json!({
            "category": cf.category,
            "period": cf.period,
            "loss": cf.loss,
        });
        if let Some(notes) = &cf.notes
            && let Some(map) = payload.as_object_mut()
        {
            map.insert("notes".to_string(), json!(notes));
        }
        service
            .call_json("tax_carryforward_set", actor.clone(), profile, payload)
            .await?;
    }
    for pay in &portfolio.tax_payments {
        let mut payload = json!({
            "period": pay.period,
            "revenue_code": pay.revenue_code,
            "amount": pay.amount,
            "paid_on": pay.paid_on,
        });
        if let Some(map) = payload.as_object_mut() {
            if let Some(fine) = &pay.fine {
                map.insert("fine".to_string(), json!(fine));
            }
            if let Some(interest) = &pay.interest {
                map.insert("interest".to_string(), json!(interest));
            }
            if let Some(notes) = &pay.notes {
                map.insert("notes".to_string(), json!(notes));
            }
        }
        service
            .call_json("tax_payment_record", actor.clone(), profile, payload)
            .await?;
    }

    // 6. Phase 1 synthetic market data: holidays (2024..=2026), PTAX USD/BRL, BCB CDI & IPCA,
    //    asset prices, and historical daily `portfolio_snapshot` rows computed via domain engine.
    let phase1_counts = seed_phase1_market_and_snapshots(&store_ref, &asset_ids).await?;

    // 7. Phase 8 and 9 connections: `wallet_sync`, `coinbase_sync` and `pluggy_sync` run once,
    //    through `routine_run`, over synthetic answers, storing the readings, the
    //    `wallet_mismatch` alert, the `connection_data` documents, the batches in review with
    //    their `batch_review` alerts and the `connection_attention` alert of the consent.
    let phase8_counts = match &portfolio.connections {
        Some(connections) => {
            seed_phase8_connections(&store_ref, connections, &account_ids, &asset_ids).await?
        }
        None => Phase8SeedCounts::default(),
    };

    Ok(SeedSummary {
        as_of: portfolio.as_of.clone(),
        institutions: portfolio.institutions.len(),
        assets: portfolio.assets.len(),
        accounts: portfolio.accounts.len(),
        entries: portfolio.entries.len(),
        valuations: portfolio.valuations.len(),
        prices: phase1_counts.prices,
        fx_rates: phase1_counts.fx_rates,
        index_values: phase1_counts.index_values,
        holidays: phase1_counts.holidays,
        snapshots: phase1_counts.snapshots,
        tax_payments: portfolio.tax_payments.len(),
        tax_carryforwards: portfolio.tax_carryforwards.len(),
        wallet_readings: phase8_counts.wallet_readings,
        connection_batches: phase8_counts.connection_batches,
    })
}

#[derive(Debug, Default)]
struct Phase8SeedCounts {
    wallet_readings: usize,
    connection_batches: usize,
}

/// Authors of the batches the connection routines create.
const CONNECTION_BATCH_AUTHORS: [&str; 2] = ["system:coinbase_sync", "system:pluggy_sync"];

/// Chain provider answering the synthetic balances of the demo wallet.
struct DemoChainReader {
    account_id: i64,
    provider: String,
    balances: BTreeMap<(Network, i64), (Decimal, Option<String>)>,
}

#[async_trait]
impl ChainReader for DemoChainReader {
    async fn read(&self, queries: &[ChainQuery], _budget: &ChainBudget) -> ChainReadOutcome {
        let mut outcome = ChainReadOutcome::default();
        for query in queries.iter().filter(|q| q.account_id == self.account_id) {
            let asset_ids = query
                .native_asset_id
                .into_iter()
                .chain(query.tokens.iter().map(|t| t.asset_id));
            for asset_id in asset_ids {
                let (quantity, block_ref) = self
                    .balances
                    .get(&(query.network, asset_id))
                    .cloned()
                    .unwrap_or((Decimal::ZERO, None));
                outcome.balances.push(ChainBalance {
                    account_id: query.account_id,
                    asset_id,
                    network: query.network,
                    quantity,
                    block_ref,
                    provider: self.provider.clone(),
                });
            }
        }
        // Synthetic answers spend none of the provider's real budget.
        outcome.usage = vec![ProviderUsage {
            provider: self.provider.clone(),
            units: 0,
            calls: 0,
        }];
        outcome
    }
}

/// Coinbase answering the synthetic accounts and transactions of the demo, with a view-only key.
struct DemoCoinbase {
    accounts: Vec<Value>,
    transactions: BTreeMap<String, Vec<Value>>,
}

#[async_trait]
impl CoinbaseApi for DemoCoinbase {
    async fn key_permissions(&self) -> Result<KeyPermissions, CoinbaseError> {
        Ok(KeyPermissions {
            can_view: true,
            can_trade: false,
            can_transfer: false,
        })
    }

    async fn list_accounts(&self) -> Result<Vec<Value>, CoinbaseError> {
        Ok(self.accounts.clone())
    }

    async fn list_transactions(
        &self,
        account_id: &str,
        _since: Option<Date>,
    ) -> Result<Vec<Value>, CoinbaseError> {
        Ok(self
            .transactions
            .get(account_id)
            .cloned()
            .unwrap_or_default())
    }
}

/// Meu Pluggy answering the synthetic item of the demo. The payment check is `no_check`, as the
/// real client answers (no read-only payment query exists). Synthetic answers count no call.
struct DemoPluggy {
    item: Value,
    accounts: Vec<Value>,
    investments: Vec<Value>,
    transactions: BTreeMap<String, Vec<Value>>,
}

#[async_trait]
impl PluggyApi for DemoPluggy {
    async fn check(&self) -> Result<PluggyPaymentCheck, PluggyError> {
        Ok(PluggyPaymentCheck::NoCheck)
    }

    async fn item(&self, item_id: &str) -> Result<Value, PluggyError> {
        if self.item.get("id").and_then(Value::as_str) == Some(item_id) {
            Ok(self.item.clone())
        } else {
            Err(PluggyError::ItemNotFound)
        }
    }

    async fn bank_accounts(&self, _item_id: &str) -> Result<Vec<Value>, PluggyError> {
        Ok(self.accounts.clone())
    }

    async fn investments(&self, _item_id: &str) -> Result<Vec<Value>, PluggyError> {
        Ok(self.investments.clone())
    }

    async fn investment_transactions(
        &self,
        investment_id: &str,
        date_from: Date,
    ) -> Result<Vec<Value>, PluggyError> {
        let from = date_from.to_string();
        Ok(self
            .transactions
            .get(investment_id)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|tx| {
                tx.get("date")
                    .and_then(Value::as_str)
                    .and_then(|d| d.get(..10))
                    .is_some_and(|day| day >= from.as_str())
            })
            .collect())
    }

    fn calls(&self) -> u64 {
        0
    }
}

/// The demo item with its dates set relative to now: refreshed an hour ago, the consent
/// ending `consent_days` ahead (São Paulo noon, so the date is the same in both zones).
fn demo_pluggy_item(template: &Value, consent_days: i64) -> Result<Value, CliError> {
    let now = SystemClock.now_utc();
    let updated = now
        .checked_sub(jiff::SignedDuration::from_hours(1))
        .unwrap_or(now);
    let consent_date = SystemClock
        .today_sao_paulo()
        .checked_add(jiff::Span::new().days(consent_days))
        .map_err(|err| CliError::Config(format!("Data inválida na demonstração: {err}")))?;
    let mut item = template.clone();
    if let Value::Object(map) = &mut item {
        map.insert(
            "lastUpdatedAt".into(),
            json!(
                jiff::Timestamp::from_second(updated.as_second())
                    .unwrap_or(updated)
                    .to_string()
            ),
        );
        map.insert(
            "consentExpiresAt".into(),
            json!(format!("{consent_date}T15:00:00Z")),
        );
    }
    Ok(item)
}

/// Runs the connection routines once over the synthetic answers of `connections`, through
/// `routine_run` like the scheduler, without retries.
async fn seed_phase8_connections(
    store: &Arc<FerrousStore>,
    connections: &DemoConnections,
    account_ids: &BTreeMap<String, i64>,
    asset_ids: &BTreeMap<String, i64>,
) -> Result<Phase8SeedCounts, CliError> {
    let missing = |what: &str, key: &str| {
        CliError::Config(format!(
            "{what} '{key}' referenciado em `connections` não encontrado no fixture."
        ))
    };

    let mut providers: BTreeMap<Network, Option<String>> =
        Network::ALL.iter().map(|n| (*n, None)).collect();
    let reader = match &connections.wallet {
        Some(wallet) => {
            let account_id = *account_ids
                .get(&wallet.account)
                .ok_or_else(|| missing("Conta", &wallet.account))?;
            let mut balances = BTreeMap::new();
            for reading in &wallet.readings {
                let network = Network::parse(&reading.network)
                    .ok_or_else(|| missing("Rede", &reading.network))?;
                let asset_id = *asset_ids
                    .get(&reading.asset)
                    .ok_or_else(|| missing("Ativo", &reading.asset))?;
                let quantity = Decimal::from_str(&reading.quantity).map_err(|_| {
                    CliError::Config(format!(
                        "Quantidade inválida na leitura de '{}' em `connections`.",
                        reading.asset
                    ))
                })?;
                providers.insert(network, Some(wallet.provider.clone()));
                balances.insert((network, asset_id), (quantity, reading.block_ref.clone()));
            }
            DemoChainReader {
                account_id,
                provider: wallet.provider.clone(),
                balances,
            }
        }
        None => DemoChainReader {
            account_id: 0,
            provider: String::new(),
            balances: BTreeMap::new(),
        },
    };
    let coinbase = match &connections.coinbase {
        Some(coinbase) => {
            account_ids
                .get(&coinbase.account)
                .ok_or_else(|| missing("Conta", &coinbase.account))?;
            Some(Arc::new(DemoCoinbase {
                accounts: coinbase.accounts.clone(),
                transactions: coinbase.transactions.clone(),
            }) as Arc<dyn CoinbaseApi>)
        }
        None => None,
    };
    let pluggy = match &connections.pluggy {
        Some(pluggy) => {
            account_ids
                .get(&pluggy.account)
                .ok_or_else(|| missing("Conta", &pluggy.account))?;
            Some(Arc::new(DemoPluggy {
                item: demo_pluggy_item(&pluggy.item, pluggy.consent_expires_in_days)?,
                accounts: pluggy.accounts.clone(),
                investments: pluggy.investments.clone(),
                transactions: pluggy.transactions.clone(),
            }) as Arc<dyn PluggyApi>)
        }
        None => None,
    };

    let service = Arc::new(
        AppService::with_system_clock(Arc::clone(store) as Arc<dyn Store>)
            .with_importer(Arc::new(IngestImporterAdapter::new()))
            .with_connections(Arc::new(
                ConnectAdapter::new(Arc::new(reader), providers, coinbase).with_pluggy(pluggy),
            )),
    );
    let executor = Arc::new(RoutineExecutor::with_retry_policy(
        Arc::clone(&service),
        Arc::new(FerrousHooks::new(Arc::clone(store), None)),
        RetryPolicy {
            max_retries: 0,
            base_delay: Duration::ZERO,
            max_delay: Duration::ZERO,
        },
    ));
    executor.bind_to_service();

    let routines = [
        connections.wallet.as_ref().map(|_| "wallet_sync"),
        connections.coinbase.as_ref().map(|_| "coinbase_sync"),
        connections.pluggy.as_ref().map(|_| "pluggy_sync"),
    ];
    for routine in routines.into_iter().flatten() {
        let out = service
            .execute::<RoutineRun>(
                Actor::cli(),
                TokenProfile::Full,
                RoutineRunInput {
                    routine: routine.to_string(),
                },
            )
            .await?;
        if out.status != "ok" {
            return Err(CliError::Config(format!(
                "A rotina `{routine}` falhou ao popular a demonstração: {}",
                out.error.unwrap_or_else(|| out.status.clone())
            )));
        }
    }

    let (wallet_readings, connection_batches) = store
        .with_read(|r| {
            let readings = r.latest_wallet_readings(None)?.len();
            let batches = r
                .list_import_batches(&Default::default())?
                .into_iter()
                .filter(|b| CONNECTION_BATCH_AUTHORS.contains(&b.created_by.as_str()))
                .count();
            Ok((readings, batches))
        })
        .await?;
    Ok(Phase8SeedCounts {
        wallet_readings,
        connection_batches,
    })
}

struct Phase1SeedCounts {
    prices: usize,
    fx_rates: usize,
    index_values: usize,
    holidays: usize,
    snapshots: usize,
}

fn dec(raw: &str) -> Decimal {
    Decimal::from_str(raw).expect("valid fictional decimal literal")
}

async fn seed_phase1_market_and_snapshots(
    store: &Arc<FerrousStore>,
    asset_ids: &BTreeMap<String, i64>,
) -> Result<Phase1SeedCounts, CliError> {
    let collected_at = SystemClock.now_utc_iso();
    let asset_ids_cloned = asset_ids.clone();

    let counts = store
        .with_write(false, move |tx| {
            // 6a. Brazilian national holidays for 2024..=2026
            let mut holiday_count = 0usize;
            for year in 2024_i16..=2026_i16 {
                for h in br_national_holidays(year) {
                    tx.upsert_holiday(&UpsertHoliday {
                        calendar: h.calendar,
                        date: h.date,
                        name: h.name,
                    })?;
                    holiday_count += 1;
                }
            }

            let mut calendar = BusinessCalendar::br_national(2024, 2026);
            for h in tx.list_holidays(Some(BR_CALENDAR))? {
                calendar.add_holiday(h.date);
            }

            // 6b. PTAX USD/BRL fictional rates (covering 2025-12-31, 2026-11-30, 2026-12-06 fallback, 2026-12-07)
            let fx_rows = [
                (date(2024, 1, 2), "4.8800", "4.8806"),
                (date(2025, 12, 30), "5.3120", "5.3126"),
                (date(2026, 11, 30), "5.3840", "5.3846"),
                (date(2026, 12, 4), "5.4120", "5.4126"),
                (date(2026, 12, 7), "5.4250", "5.4256"),
            ];
            let mut fx_count = 0usize;
            for (d, buy, sell) in fx_rows {
                tx.upsert_fx_rate(&UpsertFxRate {
                    currency: Currency::usd(),
                    date: d,
                    buy: dec(buy),
                    sell: dec(sell),
                    source: "bcb_ptax".to_string(),
                    collected_at: collected_at.clone(),
                })?;
                fx_count += 1;
            }

            // 6c. BCB CDI daily series (business days 2024-01-02..=2026-12-07) + monthly IPCA + SELIC_META
            let mut index_count = 0usize;
            let mut cur = date(2024, 1, 2);
            let end_cdi = date(2026, 12, 7);
            while cur <= end_cdi {
                if calendar.is_business_day(cur) {
                    tx.upsert_index_value(&UpsertIndexValue {
                        index_code: "CDI".to_string(),
                        date: cur,
                        value: dec("0.000437"),
                        source: "bcb_sgs".to_string(),
                        collected_at: collected_at.clone(),
                    })?;
                    index_count += 1;
                }
                cur = cur.tomorrow().expect("valid next calendar day");
            }

            for year in 2024_i16..=2026_i16 {
                let val = match year {
                    2024 => "0.0040",
                    2025 => "0.0038",
                    _ => "0.0036",
                };
                for month in 1_i8..=12_i8 {
                    let d = Date::new(year, month, 1).expect("first day of month");
                    if d <= end_cdi {
                        tx.upsert_index_value(&UpsertIndexValue {
                            index_code: "IPCA".to_string(),
                            date: d,
                            value: dec(val),
                            source: "bcb_sgs".to_string(),
                            collected_at: collected_at.clone(),
                        })?;
                        index_count += 1;
                    }
                }
            }
            for (d, selic_meta) in [
                (date(2025, 12, 30), "0.1175"),
                (date(2026, 11, 30), "0.1200"),
                (date(2026, 12, 7), "0.1200"),
            ] {
                tx.upsert_index_value(&UpsertIndexValue {
                    index_code: "SELIC_META".to_string(),
                    date: d,
                    value: dec(selic_meta),
                    source: "bcb_sgs".to_string(),
                    collected_at: collected_at.clone(),
                })?;
                index_count += 1;
            }

            struct DemoPriceSeries<'a> {
                asset_key: &'a str,
                currency: &'a str,
                source: &'a str,
                points: &'a [(Date, &'a str)],
            }

            // 6d. Fictional market prices for all market-priced and fund-quota demo assets
            //     across `2025-12-30`, `2026-11-30`, `2026-12-04`, (`2026-12-06` crypto), `2026-12-07`.
            let price_specs: &[DemoPriceSeries<'_>] = &[
                DemoPriceSeries {
                    asset_key: "hrzn3",
                    currency: "BRL",
                    source: "brapi",
                    points: &[
                        (date(2025, 12, 30), "26.10"),
                        (date(2026, 11, 30), "27.80"),
                        (date(2026, 12, 4), "28.25"),
                        (date(2026, 12, 7), "28.60"),
                    ],
                },
                DemoPriceSeries {
                    asset_key: "solr4",
                    currency: "BRL",
                    source: "brapi",
                    points: &[
                        (date(2025, 12, 30), "31.40"),
                        (date(2026, 11, 30), "33.90"),
                        (date(2026, 12, 4), "34.50"),
                        (date(2026, 12, 7), "34.85"),
                    ],
                },
                DemoPriceSeries {
                    asset_key: "vert11",
                    currency: "BRL",
                    source: "brapi",
                    points: &[
                        (date(2025, 12, 30), "104.20"),
                        (date(2026, 11, 30), "108.50"),
                        (date(2026, 12, 4), "109.10"),
                        (date(2026, 12, 7), "109.60"),
                    ],
                },
                DemoPriceSeries {
                    asset_key: "brix11",
                    currency: "BRL",
                    source: "brapi",
                    points: &[
                        (date(2025, 12, 30), "118.00"),
                        (date(2026, 11, 30), "124.50"),
                        (date(2026, 12, 4), "125.80"),
                        (date(2026, 12, 7), "126.40"),
                    ],
                },
                DemoPriceSeries {
                    asset_key: "td_selic_2029",
                    currency: "BRL",
                    source: "tesouro_transparente",
                    points: &[
                        (date(2025, 12, 30), "15080.25"),
                        (date(2026, 11, 30), "15398.40"),
                        (date(2026, 12, 4), "15432.89"),
                        (date(2026, 12, 7), "15446.15"),
                    ],
                },
                DemoPriceSeries {
                    asset_key: "fundo_mult_demo",
                    currency: "BRL",
                    source: "cvm",
                    points: &[
                        (date(2025, 12, 30), "13.420000"),
                        (date(2026, 11, 30), "14.480000"),
                        (date(2026, 12, 4), "14.528391"),
                        (date(2026, 12, 7), "14.545000"),
                    ],
                },
                DemoPriceSeries {
                    asset_key: "nord_us",
                    currency: "USD",
                    source: "twelvedata",
                    points: &[
                        (date(2025, 12, 30), "128.50"),
                        (date(2026, 11, 30), "139.80"),
                        (date(2026, 12, 4), "142.35"),
                        (date(2026, 12, 7), "143.10"),
                    ],
                },
                DemoPriceSeries {
                    asset_key: "glbx_us",
                    currency: "USD",
                    source: "twelvedata",
                    points: &[
                        (date(2025, 12, 30), "94.20"),
                        (date(2026, 11, 30), "101.40"),
                        (date(2026, 12, 4), "102.60"),
                        (date(2026, 12, 7), "103.05"),
                    ],
                },
                DemoPriceSeries {
                    asset_key: "btcd",
                    currency: "USD",
                    source: "coingecko",
                    points: &[
                        (date(2025, 12, 30), "74500.00"),
                        (date(2026, 11, 30), "91800.00"),
                        (date(2026, 12, 4), "94800.25"),
                        (date(2026, 12, 6), "95050.00"),
                        (date(2026, 12, 7), "95600.00"),
                    ],
                },
                DemoPriceSeries {
                    asset_key: "ethd",
                    currency: "USD",
                    source: "coingecko",
                    points: &[
                        (date(2025, 12, 30), "2950.00"),
                        (date(2026, 11, 30), "3420.00"),
                        (date(2026, 12, 4), "3510.00"),
                        (date(2026, 12, 6), "3545.00"),
                        (date(2026, 12, 7), "3580.00"),
                    ],
                },
                DemoPriceSeries {
                    asset_key: "usdd",
                    currency: "USD",
                    source: "coingecko",
                    points: &[
                        (date(2025, 12, 30), "1.0000"),
                        (date(2026, 11, 30), "1.0000"),
                        (date(2026, 12, 4), "1.0000"),
                        (date(2026, 12, 6), "1.0000"),
                        (date(2026, 12, 7), "1.0000"),
                    ],
                },
            ];

            let mut price_count = 0usize;
            for spec in price_specs {
                if let Some(&asset_id) = asset_ids_cloned.get(spec.asset_key) {
                    let currency = Currency::new(spec.currency)?;
                    for &(d, close_str) in spec.points {
                        tx.upsert_price(&UpsertPrice {
                            asset_id,
                            date: d,
                            close: dec(close_str),
                            currency: currency.clone(),
                            source: spec.source.to_string(),
                            collected_at: collected_at.clone(),
                            suspect: false,
                        })?;
                        price_count += 1;
                    }
                }
            }

            // 6e. Compute historical daily `portfolio_snapshot` + `snapshot_position` rows
            //     for `2025-12-31`, `2026-11-30`, `2026-12-06`, `2026-12-07`.
            let snapshot_dates = [
                date(2025, 12, 31),
                date(2026, 11, 30),
                date(2026, 12, 6),
                date(2026, 12, 7),
            ];

            let accounts: BTreeMap<i64, _> = tx
                .list_all_accounts()?
                .into_iter()
                .map(|a| (a.id, a))
                .collect();
            let assets: BTreeMap<i64, _> = tx
                .list_all_assets()?
                .into_iter()
                .map(|a| (a.id, a))
                .collect();
            let entries = tx.list_all_active_entries()?;
            let valuations = tx.list_all_active_valuations()?;
            let prices = tx.list_all_prices()?;
            let fx_rates = tx.list_all_fx_rates()?;
            let indices = tx.list_all_index_values()?;

            let allocation_classes: BTreeMap<i64, _> = tx
                .list_allocation_classes(true)?
                .into_iter()
                .map(|c| (c.id, c))
                .collect();
            let asset_kind_classes = tx.list_asset_kind_classes()?;
            let explicit_class_map = tx.get_asset_allocation_class_map()?;

            let mut resolved_asset_class_ids = BTreeMap::new();
            for asset in assets.values() {
                if let Some(class) = resolve_allocation_class(
                    asset,
                    explicit_class_map.get(&asset.id).copied(),
                    &asset_kind_classes,
                    &allocation_classes,
                ) {
                    resolved_asset_class_ids.insert(asset.id, class.id);
                }
            }

            let mut snapshot_count = 0usize;
            for target_date in snapshot_dates {
                let state = reprocess_ledger(&entries, &accounts, &assets, Some(target_date))?;
                let evals = evaluate_positions_with_market(&MarketEvaluationInput {
                    positions: &state.positions,
                    holdings: &state.holdings,
                    lots: &state.lots,
                    valuations: &valuations,
                    prices: &prices,
                    fx_rates: &fx_rates,
                    indices: &indices,
                    accounts: &accounts,
                    assets: &assets,
                    calendar: &calendar,
                    as_of: target_date,
                });
                let daily_flow_brl =
                    compute_seed_daily_flow_brl(&entries, target_date, &fx_rates, &calendar);
                let (snapshot, positions) = compute_daily_snapshot(
                    target_date,
                    &collected_at,
                    &evals,
                    daily_flow_brl,
                    &accounts,
                    &assets,
                    &resolved_asset_class_ids,
                );
                tx.upsert_portfolio_snapshot(&snapshot, &positions)?;
                snapshot_count += 1;
            }

            Ok(Phase1SeedCounts {
                prices: price_count,
                fx_rates: fx_count,
                index_values: index_count,
                holidays: holiday_count,
                snapshots: snapshot_count,
            })
        })
        .await?;

    Ok(counts)
}

fn compute_seed_daily_flow_brl(
    entries: &[LedgerEntry],
    target_date: Date,
    fx_rates: &[FxRate],
    calendar: &BusinessCalendar,
) -> Decimal {
    let mut total = Decimal::ZERO;
    for entry in entries {
        if entry.date != target_date || entry.voided_at.is_some() {
            continue;
        }
        let sign = match entry.entry_type {
            EntryType::Buy | EntryType::Subscription => Decimal::ONE,
            EntryType::Sell
            | EntryType::Redemption
            | EntryType::Dividend
            | EntryType::Jcp
            | EntryType::Interest
            | EntryType::FundDistribution
            | EntryType::LendingFee => -Decimal::ONE,
            _ => continue,
        };
        let amount_abs = entry.net_amount.abs();
        let amount_brl = if entry.currency.is_brl() {
            amount_abs
        } else if let Some(fx) = entry.fx_rate.filter(|r| r.is_sign_positive()) {
            amount_abs * fx
        } else if let Some((ptax, _)) =
            resolve_ptax_sell(&entry.currency, target_date, fx_rates, calendar)
        {
            amount_abs * ptax
        } else {
            continue;
        };
        total += sign * amount_brl;
    }
    total
}

fn build_asset_payload(id: Option<i64>, asset: &DemoAsset) -> Value {
    let mut payload = json!({
        "kind": asset.kind,
        "symbol": asset.symbol,
        "name": asset.name,
        "currency": asset.currency,
        "identifiers": asset.identifiers,
        "terms": asset.terms,
        "reserved": asset.reserved,
        "price_source": asset.price_source,
        "status": asset.status,
    });
    if let Some(existing_id) = id {
        payload
            .as_object_mut()
            .expect("asset payload must be a JSON object")
            .insert("id".to_string(), json!(existing_id));
    }
    payload
}
