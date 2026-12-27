//! The `pluggy_sync` routine (`fase-9-open-finance.md`, sections 2.3 to 2.8) and what the
//! tools read of it: the payment check, the date the secret was stored and the last state of
//! each item.
//!
//! Every Pluggy call goes through the [`ConnectionPort`]. Summaries, the settings the tools
//! show and errors carry neither an item id nor a value nor a quantity.

use std::collections::{BTreeMap, BTreeSet};

use base64::Engine as _;
use jiff::Timestamp;
use jiff::civil::Date;
use pfip_domain::{
    Account, AlertCondition, AlertKind, Asset, AssetKind, AssetStatus, BatchReviewFacts,
    ConnectionAttentionRules, ConnectionItemFacts, Currency, EntrySource, EntryType,
    NewLedgerEntry, NewWalletReading, NumberTextError, ReadingSource, ValuationSource,
    WalletStatus, batch_review_condition, batch_review_group_key, connection_attention_changes,
    connection_item_conditions, connection_secret_condition, institution_is_finer, precision_match,
    reconcile_alerts,
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::alerts::{AlertReconcileSummary, apply_alert_changes, config_days, routine_config};
use crate::capabilities::asset::{AssetUpsert, AssetUpsertInput};
use crate::capabilities::import::{
    DocumentRegister, DocumentRegisterInput, ImportBatchAddEntries, ImportBatchAddEntriesInput,
    ImportBatchCommit, ImportBatchCommitInput, ImportBatchCreate, ImportBatchCreateInput,
    ImportRun, ImportRunInput, ProposedImportEntryInput, load_institution_map,
};
use crate::capabilities::valuation::{ValuationRecord, ValuationRecordInput};
use crate::connections::{
    AccountReading, DEFAULT_OVERLAP_DAYS, LedgerAt, ReadingRow, UNPARSED_LINE_WARNING,
    UnreadableRow, asset_labels, batch_is_clean, live_alerts_of_kind, live_routine_batch,
    mismatch_changes, routine_tolerance, skipped, status_counts, usage_month,
};
use crate::context::{Actor, TokenProfile};
use crate::error::AppError;
use crate::executor::AppService;
use crate::pluggy::{
    DEFAULT_CONSENT_WARNING_DAYS, DEFAULT_STALE_DAYS, InstitutionFields, ItemDisposition,
    ItemReadPlan, PLUGGY_API_FORMAT, PLUGGY_API_IMPORTER, PLUGGY_NETWORK,
    PLUGGY_PAYMENT_CHECK_SETTING, PLUGGY_SECRET_REGISTERED_SETTING, PLUGGY_SYNC, PluggyRefs,
    UnresolvedInvestment, bank_balance, build_snapshot, classify_investment, decimal_field,
    importer_map, item_consent_expires_on, item_disposition, item_error_code, item_last_updated_at,
    load_investment_map, object_id, pluggy_refs, reading_start, resolve_investment_asset,
    sao_paulo_date, unresolved_investment,
};
use crate::ports::{
    AlertRecord, ChainReadFailure, ConnectionPort, DocumentFilter, DocumentKind, DocumentRecord,
    DocumentWithContent, ImportBatchFilter, ImportBatchRecord, ImportBatchStatus,
    NewImportDeclaredPosition, PLUGGY_MONTHLY_CALL_CAP, PROVIDER_PLUGGY, PluggyPaymentCheck,
    StoreExt, StoreRead, StoreWrite, ValuationFilter,
};
use crate::text::normalize_pt_text;

/// Setting with the last state of the item of each linked account, as the routine saw it.
/// Operational metadata, without an audit entry, shown by `connection_list` without the item id.
pub const PLUGGY_ITEMS_SETTING: &str = "pluggy_items";

/// Note of the declared values the routine records.
const VALUATION_NOTE: &str =
    "Valor mostrado pela instituição, lido do Open Finance pela rotina pluggy_sync.";

// ============================================================================
// Settings
// ============================================================================

/// Writes the result of the payment check (section 2.1) and when it was made. Operational
/// metadata, without an audit entry; the one writer for `pluggy_sync` and `pfip connect pluggy`.
pub fn record_payment_check(
    tx: &mut dyn StoreWrite,
    check: PluggyPaymentCheck,
    checked_at: &str,
) -> Result<(), AppError> {
    let value = json!({ "result": check.as_str(), "checked_at": checked_at });
    tx.upsert_setting(PLUGGY_PAYMENT_CHECK_SETTING, &value, checked_at)
}

/// The result written by [`record_payment_check`] and its instant.
pub fn stored_payment_check(
    store: &dyn StoreRead,
) -> Result<Option<(PluggyPaymentCheck, String)>, AppError> {
    let Some(setting) = store.get_setting(PLUGGY_PAYMENT_CHECK_SETTING)? else {
        return Ok(None);
    };
    let Some(check) = setting
        .value
        .get("result")
        .and_then(Value::as_str)
        .and_then(PluggyPaymentCheck::parse_str)
    else {
        return Ok(None);
    };
    let checked_at = setting
        .value
        .get("checked_at")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or(setting.updated_at);
    Ok(Some((check, checked_at)))
}

/// Writes the date the credential was stored (`pluggy_secret_registered_on`, section 2.1).
pub fn record_secret_registered(
    tx: &mut dyn StoreWrite,
    registered_on: Date,
    now_iso: &str,
) -> Result<(), AppError> {
    tx.upsert_setting(
        PLUGGY_SECRET_REGISTERED_SETTING,
        &json!(registered_on.to_string()),
        now_iso,
    )
}

/// The date written by [`record_secret_registered`].
pub fn secret_registered_on(store: &dyn StoreRead) -> Result<Option<Date>, AppError> {
    Ok(store
        .get_setting(PLUGGY_SECRET_REGISTERED_SETTING)?
        .and_then(|s| s.value.as_str().and_then(|d| d.trim().parse().ok())))
}

/// The last state of the item of one account, as the routine saw it. No item id.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemState {
    /// `status` of the item; `None` when the item could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    /// `lastUpdatedAt` of the item (`AAAA-MM-DDTHH:MM:SSZ`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_updated_at: Option<String>,
    /// São Paulo date of `consentExpiresAt`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consent_expires_at: Option<String>,
    /// What the run did with the item: `read`, `partial`, `waiting`, `attention`, `error` or
    /// `budget_exhausted`.
    pub outcome: String,
    /// When the routine saw it (`AAAA-MM-DDTHH:MM:SSZ`).
    pub checked_at: String,
    /// Section 2.12: the active investments no asset resolves, from the last reading of the
    /// investments. No quantity, no value.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unresolved_investments: Vec<UnresolvedInvestment>,
    /// Section 2.12: the assets of the account that reading left `unresolved_investment`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unresolved_assets: Vec<i64>,
}

/// What one reading of the investments of an item left without asset (section 2.12).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Unresolved {
    investments: Vec<UnresolvedInvestment>,
    assets: Vec<i64>,
}

/// The states written by the last run, by account id.
pub fn stored_item_states(store: &dyn StoreRead) -> Result<BTreeMap<i64, ItemState>, AppError> {
    let Some(setting) = store.get_setting(PLUGGY_ITEMS_SETTING)? else {
        return Ok(BTreeMap::new());
    };
    let raw: BTreeMap<String, ItemState> =
        serde_json::from_value(setting.value).unwrap_or_default();
    Ok(raw
        .into_iter()
        .filter_map(|(k, v)| k.parse::<i64>().ok().map(|id| (id, v)))
        .collect())
}

fn save_item_states(
    tx: &mut dyn StoreWrite,
    states: &BTreeMap<i64, ItemState>,
    now_iso: &str,
) -> Result<(), AppError> {
    let raw: BTreeMap<String, &ItemState> =
        states.iter().map(|(k, v)| (k.to_string(), v)).collect();
    let value = serde_json::to_value(raw).map_err(|err| {
        AppError::internal(
            "pluggy-items-serialize",
            format!("Falha ao gravar a situação dos itens: {err}"),
        )
    })?;
    tx.upsert_setting(PLUGGY_ITEMS_SETTING, &value, now_iso)
}

fn iso(ts: Timestamp) -> String {
    ts.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()
}

fn whole_second(ts: Timestamp) -> Timestamp {
    Timestamp::from_second(ts.as_second()).unwrap_or(ts)
}

// ============================================================================
// Targets and what is already known (section 2.4, steps 1, 4 and 6)
// ============================================================================

/// The active `ledger` accounts linked to an item, by id.
pub fn pluggy_targets(store: &dyn StoreRead) -> Result<Vec<(Account, PluggyRefs)>, AppError> {
    let mut targets: Vec<(Account, PluggyRefs)> = store
        .list_all_accounts()?
        .into_iter()
        .filter(crate::pluggy::is_pluggy_connection)
        .filter_map(|a| pluggy_refs(&a).map(|r| (a, r)))
        .collect();
    targets.sort_by_key(|(a, _)| a.id);
    Ok(targets)
}

/// What the store already knows about the transactions of one linked account.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PluggyKnown {
    /// Date of the latest active entry of the account from `pluggy_api`.
    pub latest_entry_date: Option<Date>,
    /// Transaction ids in `external_id` of the active entries of the account, of the lines of
    /// its live batches and of the lines of the routine's batches the person discarded.
    pub known_ids: BTreeSet<String>,
    /// Transaction ids of earlier `connection_data` documents of the account. They filter
    /// only transactions that produce no entry: the investment transactions of the Pluggy
    /// carry no status, so every one that came is final.
    pub seen_ids: BTreeSet<String>,
}

pub fn pluggy_known(store: &dyn StoreRead, account_id: i64) -> Result<PluggyKnown, AppError> {
    let mut known = PluggyKnown::default();
    let mut pluggy_entry_ids: BTreeSet<i64> = BTreeSet::new();
    let routine_author = Actor::system(PLUGGY_SYNC);
    for batch in store.list_import_batches(&ImportBatchFilter::default())? {
        let live = matches!(
            batch.status,
            ImportBatchStatus::Draft | ImportBatchStatus::Validated
        );
        let committed = batch.status == ImportBatchStatus::Committed
            && batch.importer.as_deref() == Some(PLUGGY_API_IMPORTER);
        let discarded_by_person = batch.status == ImportBatchStatus::Discarded
            && batch.created_by == routine_author.as_str();
        if !live && !discarded_by_person && !committed {
            continue;
        }
        for line in store.list_import_entries(batch.id)? {
            if committed && let Some(id) = line.ledger_entry_id {
                pluggy_entry_ids.insert(id);
            }
            if (live || discarded_by_person)
                && line.payload.get("account_id").and_then(Value::as_i64) == Some(account_id)
                && let Some(external_id) = line.payload.get("external_id").and_then(Value::as_str)
            {
                known.known_ids.insert(external_id.to_string());
            }
        }
    }
    for entry in store
        .list_all_active_entries()?
        .into_iter()
        .filter(|e| e.account_id == account_id)
    {
        if let Some(external_id) = &entry.external_id {
            known.known_ids.insert(external_id.clone());
        }
        if pluggy_entry_ids.contains(&entry.id) {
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
        if content.get("format").and_then(Value::as_str) != Some(PLUGGY_API_FORMAT) {
            continue;
        }
        for item in content
            .get("transactions")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            let tx = item.get("transaction").unwrap_or(item);
            if let Some(id) = object_id(tx) {
                known.seen_ids.insert(id.to_string());
            }
        }
    }
    Ok(known)
}

// ============================================================================
// Positions and declared values (sections 2.6 and 2.7)
// ============================================================================

/// The asset kinds the institution's positions are compared for: those the importer
/// interprets, except `pension`, which only has a value (section 2.6).
pub fn is_reconciled_kind(kind: AssetKind) -> bool {
    matches!(
        kind,
        AssetKind::Treasury
            | AssetKind::BankBond
            | AssetKind::ExemptBond
            | AssetKind::CorporateBond
            | AssetKind::Fund
            | AssetKind::StockBr
            | AssetKind::Fii
            | AssetKind::EtfBr
            | AssetKind::Bdr
    )
}

/// Fixed income whose gross amount becomes a declared value when its position matches.
fn is_valued_bond(kind: AssetKind) -> bool {
    matches!(
        kind,
        AssetKind::BankBond | AssetKind::ExemptBond | AssetKind::CorporateBond
    )
}

fn failure_of(err: NumberTextError) -> ChainReadFailure {
    match err {
        NumberTextError::Malformed => ChainReadFailure::Malformed,
        NumberTextError::OutOfRange => ChainReadFailure::OutOfRange,
    }
}

/// What the investments of one item are, against the catalog.
#[derive(Debug, Clone, Default)]
struct InvestmentView {
    /// Quantity read by asset, the investments of one asset summed; `Err` when some quantity
    /// could not be read.
    quantities: BTreeMap<i64, Result<Decimal, ChainReadFailure>>,
    /// Gross amount by asset, for the bonds and the pension (section 2.7).
    amounts: BTreeMap<i64, Option<Decimal>>,
    kinds: BTreeMap<i64, AssetKind>,
    investments: usize,
    without_asset: usize,
    uninterpretable: usize,
    /// Section 2.12: the investments without asset and the classes they are.
    unresolved: Vec<UnresolvedInvestment>,
    unresolved_kinds: BTreeSet<AssetKind>,
    /// Section 2.12: what the institution says of each asset the catalog resolves.
    fields: BTreeMap<i64, InstitutionFields>,
}

/// Adds the gross amount of a bond or pension investment to its asset.
fn add_amount(view: &mut InvestmentView, asset_id: i64, inv: &Value) {
    let amount = decimal_field(inv, "amount").ok().flatten();
    let slot = view.amounts.entry(asset_id).or_insert(Some(Decimal::ZERO));
    *slot = match (*slot, amount) {
        (Some(sum), Some(a)) => sum.checked_add(a),
        _ => None,
    };
}

/// Section 2.7, "the pension already in the account": a pension investment the investment map
/// and the ISIN do not resolve is matched to a plan of `account_pensions` (the active pension
/// assets with a declared value in the account) by its name and then, when one investment and
/// one plan are left, to each other. Nothing else is guessed.
fn match_account_pensions(
    view: &mut InvestmentView,
    unresolved: Vec<&Value>,
    assets: &[Asset],
    account_pensions: &BTreeSet<i64>,
) {
    let mut free: Vec<&Asset> = assets
        .iter()
        .filter(|a| account_pensions.contains(&a.id) && !view.kinds.contains_key(&a.id))
        .collect();
    let mut left = Vec::new();
    for inv in unresolved {
        let name = inv
            .get("name")
            .and_then(Value::as_str)
            .map(normalize_pt_text)
            .filter(|n| !n.is_empty());
        let same_name: Vec<usize> = free
            .iter()
            .enumerate()
            .filter(|(_, a)| name.as_deref() == Some(normalize_pt_text(&a.name).as_str()))
            .map(|(i, _)| i)
            .collect();
        if let [index] = same_name.as_slice() {
            let asset = free.remove(*index);
            view.kinds.insert(asset.id, AssetKind::Pension);
            add_amount(view, asset.id, inv);
        } else {
            left.push(inv);
        }
    }
    if let ([inv], [asset]) = (left.as_slice(), free.as_slice()) {
        view.kinds.insert(asset.id, AssetKind::Pension);
        add_amount(view, asset.id, inv);
        left.clear();
    }
    view.without_asset += left.len();
    view.unresolved.extend(
        left.into_iter()
            .filter_map(|inv| unresolved_investment(inv, AssetKind::Pension)),
    );
}

fn view_investments(
    investments: &[Value],
    assets: &[Asset],
    investment_map: &BTreeMap<String, i64>,
    account_pensions: &BTreeSet<i64>,
) -> InvestmentView {
    let mut view = InvestmentView::default();
    let mut unresolved_pensions: Vec<&Value> = Vec::new();
    for inv in investments {
        if inv.get("status").and_then(Value::as_str).map(str::trim) != Some("ACTIVE") {
            continue;
        }
        view.investments += 1;
        let kind_text = inv.get("type").and_then(Value::as_str).unwrap_or("");
        let Ok(kind) = classify_investment(kind_text, inv.get("subtype").and_then(Value::as_str))
        else {
            view.uninterpretable += 1;
            continue;
        };
        let Some((asset_id, _)) = resolve_investment_asset(inv, kind, assets, investment_map)
        else {
            if kind == AssetKind::Pension {
                unresolved_pensions.push(inv);
            } else {
                view.without_asset += 1;
                view.unresolved_kinds.insert(kind);
                view.unresolved.extend(unresolved_investment(inv, kind));
            }
            continue;
        };
        view.kinds.insert(asset_id, kind);
        view.fields.entry(asset_id).or_default().add(inv, kind);
        if is_valued_bond(kind) || kind == AssetKind::Pension {
            add_amount(&mut view, asset_id, inv);
        }
        if kind == AssetKind::Pension {
            continue;
        }
        let quantity = match decimal_field(inv, "quantity") {
            Ok(Some(q)) => Ok(q),
            Ok(None) => Err(ChainReadFailure::Malformed),
            Err(err) => Err(failure_of(err)),
        };
        let slot = view.quantities.entry(asset_id).or_insert(Ok(Decimal::ZERO));
        *slot = match (*slot, quantity) {
            (Ok(sum), Ok(q)) => sum.checked_add(q).ok_or(ChainReadFailure::OutOfRange),
            (Err(e), _) | (_, Err(e)) => Err(e),
        };
    }
    match_account_pensions(&mut view, unresolved_pensions, assets, account_pensions);
    view
}

/// The reading of one account out of the investments of its item: every asset of a
/// reconciled kind the account holds or the item shows is tracked, and one the item does not
/// show reads zero (`not_on_chain`, "Não aparece na instituição"), unless an investment of its
/// class has no asset: then it is `unresolved_investment` (section 2.12).
fn institution_reading(
    account_id: i64,
    read_at: &str,
    view: &InvestmentView,
    basis: &BTreeMap<i64, Decimal>,
    assets: &[Asset],
) -> AccountReading {
    let kind_of = |id: i64| {
        view.kinds
            .get(&id)
            .copied()
            .or_else(|| assets.iter().find(|a| a.id == id).map(|a| a.kind))
    };
    let tracked: BTreeSet<i64> = basis
        .keys()
        .chain(view.quantities.keys())
        .copied()
        .filter(|id| kind_of(*id).is_some_and(is_reconciled_kind))
        .collect();
    let mut readings = Vec::new();
    let mut unreadable = Vec::new();
    for asset_id in &tracked {
        match view.quantities.get(asset_id) {
            Some(Err(reason)) => unreadable.push(UnreadableRow {
                asset_id: *asset_id,
                network: PLUGGY_NETWORK.to_string(),
                reason: *reason,
            }),
            None if kind_of(*asset_id).is_some_and(|k| view.unresolved_kinds.contains(&k)) => {
                unreadable.push(UnreadableRow {
                    asset_id: *asset_id,
                    network: PLUGGY_NETWORK.to_string(),
                    reason: ChainReadFailure::UnresolvedInvestment,
                });
            }
            found => readings.push(ReadingRow {
                asset_id: *asset_id,
                network: PLUGGY_NETWORK.to_string(),
                quantity: match found {
                    Some(Ok(q)) => *q,
                    _ => Decimal::ZERO,
                },
                block_ref: None,
                provider: PROVIDER_PLUGGY.to_string(),
            }),
        }
    }
    AccountReading {
        account_id,
        source: ReadingSource::PluggySync,
        read_at: Some(read_at.to_string()),
        readings,
        unreadable,
        tracked,
        unavailable: None,
    }
}

/// A declared value the routine records.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PlannedValue {
    /// `None` for the account balance, whose `cash` asset is found or created afterwards.
    asset_id: Option<i64>,
    amount: Decimal,
}

/// The `cash` asset in BRL the balances go to: an active, non-synthetic one, `BRL` first.
fn brl_cash_asset(assets: &[Asset]) -> Option<i64> {
    let candidates: Vec<&Asset> = assets
        .iter()
        .filter(|a| {
            a.kind == AssetKind::Cash
                && a.status == AssetStatus::Active
                && a.currency.is_brl()
                && a.identifiers.get("synthetic").and_then(Value::as_bool) != Some(true)
        })
        .collect();
    candidates
        .iter()
        .find(|a| {
            a.symbol
                .as_deref()
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("BRL"))
        })
        .or_else(|| candidates.first())
        .map(|a| a.id)
}

// ============================================================================
// The routine
// ============================================================================

/// One run of one item, without ids or values.
#[derive(Debug, Clone, Default)]
struct ItemRun {
    transactions_read: usize,
    new_transactions: usize,
    document_id: Option<i64>,
    skipped_only: bool,
    batch: Option<ImportBatchRecord>,
    batch_entries: usize,
    committed: bool,
    /// Section 2.14: the adjustments proposed by this run and the batch they went to.
    precision_adjustments: usize,
    adjustment_batch: Option<ImportBatchRecord>,
}

/// What the `pluggy_api` importer makes of a document, without writing anything.
#[derive(Debug, Clone, Default)]
struct DryParse {
    entry_tx_ids: BTreeSet<String>,
    entries: usize,
    unparsed: bool,
}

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
            registered_by: Actor::system(PLUGGY_SYNC).as_str().to_string(),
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
            let map = importer_map(load_institution_map(r)?, &load_investment_map(r)?);
            let prices = r.list_all_prices()?;
            let fx_rates = r.list_all_fx_rates()?;
            let out = importer.run_importer(
                Some(PLUGGY_API_IMPORTER),
                &document,
                &accounts,
                &assets,
                &map,
                &prices,
                &fx_rates,
            )?;
            Ok(DryParse {
                entry_tx_ids: out
                    .entries
                    .iter()
                    .filter_map(|e| e.payload.get("external_id").and_then(Value::as_str))
                    .map(str::to_string)
                    .collect(),
                entries: out.entries.len(),
                unparsed: out.warnings.iter().any(|w| w.code == UNPARSED_LINE_WARNING),
            })
        })
        .await
}

fn snapshot_bytes(
    read_ts: Timestamp,
    item: &Value,
    accounts: &[Value],
    investments: &[Value],
    transactions: &[(String, Value)],
) -> Result<Vec<u8>, AppError> {
    let snapshot = build_snapshot(read_ts, item, accounts, investments, transactions);
    serde_json::to_vec_pretty(&snapshot).map_err(|err| {
        AppError::internal(
            "pluggy-snapshot-serialize",
            format!("Falha ao montar o documento do Open Finance: {err}"),
        )
    })
}

fn transaction_id(tx: &Value) -> Option<&str> {
    object_id(tx)
}

/// Steps 4 to 9 for one item that may be read, then the declared values (section 2.7) and
/// the institution's data of the assets (section 2.12). Returns the summary of the item and,
/// when the investments were read, what they left without asset.
#[allow(clippy::too_many_arguments)]
async fn sync_item(
    service: &AppService,
    port: &dyn ConnectionPort,
    account: &Account,
    refs: &PluggyRefs,
    item: &Value,
    plan: ItemReadPlan,
    overlap_days: i64,
    position: usize,
) -> Result<(Value, Option<Unresolved>), AppError> {
    let actor = Actor::system(PLUGGY_SYNC);
    let clock = service.clock().clone();

    // Step 4: where the transactions start.
    let account_id = account.id;
    let known = service
        .store()
        .with_read(move |r| pluggy_known(r, account_id))
        .await?;
    let start = reading_start(known.latest_entry_date, overlap_days, refs.since);

    // Step 5: the reads. Every call happens before any write of the item.
    let accounts = if plan.accounts {
        port.pluggy_bank_accounts(&refs.item_id).await?
    } else {
        Vec::new()
    };
    let investments = if plan.investments || plan.transactions {
        port.pluggy_investments(&refs.item_id).await?
    } else {
        Vec::new()
    };
    let mut transactions: Vec<(String, Value)> = Vec::new();
    if plan.transactions {
        for inv in &investments {
            let Some(id) = object_id(inv) else {
                continue;
            };
            for tx in port.pluggy_investment_transactions(id, start).await? {
                transactions.push((id.to_string(), tx));
            }
        }
    }
    let read_ts = whole_second(clock.now_utc());
    let now_iso = iso(read_ts);
    let updated_ts = item_last_updated_at(item).map(whole_second);
    let read_at = iso(updated_ts.unwrap_or(read_ts));
    let reading_date = sao_paulo_date(updated_ts.unwrap_or(read_ts));

    // Step 6: only what is new.
    let mut run = ItemRun {
        transactions_read: transactions.len(),
        ..ItemRun::default()
    };
    let filename = format!("pluggy-{reading_date}.json");
    let candidates: Vec<(String, Value)> = transactions
        .into_iter()
        .filter(|(_, tx)| transaction_id(tx).is_none_or(|id| !known.known_ids.contains(id)))
        .collect();
    let any_seen = candidates
        .iter()
        .any(|(_, tx)| transaction_id(tx).is_some_and(|id| known.seen_ids.contains(id)));
    let new_transactions: Vec<(String, Value)> = if any_seen {
        let content = snapshot_bytes(read_ts, item, &accounts, &investments, &candidates)?;
        let parsed = dry_parse(service, account, &filename, &content, &now_iso).await?;
        candidates
            .into_iter()
            .filter(|(_, tx)| {
                transaction_id(tx).is_none_or(|id| {
                    parsed.entry_tx_ids.contains(id) || !known.seen_ids.contains(id)
                })
            })
            .collect()
    } else {
        candidates
    };
    run.new_transactions = new_transactions.len();

    // Steps 7 to 9: document, batch and the automatic commit.
    if !new_transactions.is_empty() {
        let content = snapshot_bytes(read_ts, item, &accounts, &investments, &new_transactions)?;
        let parsed = dry_parse(service, account, &filename, &content, &now_iso).await?;
        run.skipped_only = parsed.entries == 0 && !parsed.unparsed;
        let registered = service
            .execute::<DocumentRegister>(
                actor.clone(),
                TokenProfile::Full,
                DocumentRegisterInput {
                    content_base64: Some(
                        base64::engine::general_purpose::STANDARD.encode(&content),
                    ),
                    filename: Some(filename.clone()),
                    mime: Some("application/json".to_string()),
                    kind: Some(DocumentKind::ConnectionData),
                    account_id: Some(account.id),
                    period_start: Some(start),
                    period_end: Some(reading_date),
                    ..DocumentRegisterInput::default()
                },
            )
            .await?;
        run.document_id = Some(registered.document.id);
        if !run.skipped_only {
            let imported = service
                .execute::<ImportRun>(
                    actor.clone(),
                    TokenProfile::Full,
                    ImportRunInput {
                        document_id: registered.document.id,
                        importer: Some(PLUGGY_API_IMPORTER.to_string()),
                        institution_map: None,
                        dry_run: false,
                        idempotency_key: None,
                    },
                )
                .await
                .map_err(|mut err| {
                    err.message = format!(
                        "{} O documento {} do Open Finance foi gravado sem lote; a próxima execução lê de novo as movimentações que geram lançamento.",
                        err.message, registered.document.id
                    );
                    err
                })?;
            run.batch_entries = imported.entries.len();
            let clean = batch_is_clean(&imported.batch, &imported.entries);
            if refs.auto_commit && clean && !imported.entries.is_empty() {
                let committed = service
                    .execute::<ImportBatchCommit>(
                        actor.clone(),
                        TokenProfile::Full,
                        ImportBatchCommitInput {
                            batch_id: imported.batch.id,
                            companion_batch_ids: Vec::new(),
                            allow_mismatch: false,
                            reason: Some(
                                "Confirmação automática da rotina pluggy_sync: validação sem bloqueio e sem aviso.".to_string(),
                            ),
                            dry_run: false,
                            idempotency_key: None,
                        },
                    )
                    .await?;
                run.committed = true;
                run.batch = Some(committed.batch);
            } else {
                run.batch = Some(imported.batch);
            }
        }
    }

    // Step 10, section 2.14: the institution's finer quantities, as adjustments to review.
    if plan.investments {
        let proposal = precision_proposal(
            service,
            account.id,
            &known.known_ids,
            &investments,
            &read_at,
            reading_date,
        )
        .await?;
        if !proposal.entries.is_empty() {
            let content = snapshot_bytes(read_ts, item, &accounts, &investments, &[])?;
            write_precision_adjustments(
                service,
                account.id,
                proposal,
                &content,
                &filename,
                reading_date,
                &mut run,
            )
            .await?;
        }
    }

    // Steps 10 and the alerts of the batch, in one transaction.
    let summary_run = run.clone();
    let account_for_write = account.clone();
    let investments_for_write = investments.clone();
    let read_positions = plan.investments;
    let read_balance = plan.accounts;
    let balance = bank_balance(&accounts);
    let (summary, planned, unresolved, updates) = service
        .store()
        .with_write(false, move |tx| {
            let account = account_for_write;
            let assets = tx.list_all_assets()?;
            let investment_map = load_investment_map(tx)?;
            let pension_ids: BTreeSet<i64> = assets
                .iter()
                .filter(|a| a.kind == AssetKind::Pension && a.status == AssetStatus::Active)
                .map(|a| a.id)
                .collect();
            let account_pensions: BTreeSet<i64> = if pension_ids.is_empty() {
                BTreeSet::new()
            } else {
                tx.list_valuations(&ValuationFilter {
                    account_id: Some(account.id),
                    ..ValuationFilter::default()
                })?
                .iter()
                .filter(|v| !v.is_voided())
                .map(|v| v.asset_id)
                .filter(|id| pension_ids.contains(id))
                .collect()
            };
            let view = view_investments(
                &investments_for_write,
                &assets,
                &investment_map,
                &account_pensions,
            );
            let mut changes = Vec::new();
            let mut known_alerts: Vec<AlertRecord> = Vec::new();
            let mut statuses = BTreeMap::new();
            let mut readings_written = 0;
            let mut planned: Vec<PlannedValue> = Vec::new();
            let mut unresolved = None;
            let mut updates: Vec<AssetUpsertInput> = Vec::new();

            if read_positions {
                let labels = asset_labels(&assets);
                let tolerance = routine_tolerance(tx, PLUGGY_SYNC)?;
                let basis = LedgerAt::load(tx)?.basis(
                    tx,
                    account.id,
                    ReadingSource::PluggySync,
                    reading_date,
                )?;
                let reading = institution_reading(account.id, &read_at, &view, &basis, &assets);
                unresolved = Some(Unresolved {
                    investments: view.unresolved.clone(),
                    assets: reading
                        .unreadable
                        .iter()
                        .filter(|u| u.reason == ChainReadFailure::UnresolvedInvestment)
                        .map(|u| u.asset_id)
                        .collect(),
                });
                updates = institution_updates(&view, &assets);
                let new_readings: Vec<NewWalletReading> = reading
                    .readings
                    .iter()
                    .map(|r| NewWalletReading {
                        account_id: account.id,
                        asset_id: r.asset_id,
                        network: PLUGGY_NETWORK.to_string(),
                        source: ReadingSource::PluggySync,
                        provider: PROVIDER_PLUGGY.to_string(),
                        quantity: r.quantity,
                        block_ref: None,
                        read_at: read_at.clone(),
                    })
                    .collect();
                tx.insert_wallet_readings(&new_readings)?;
                readings_written = new_readings.len();
                let recons = reading.reconcile(&basis, tolerance);
                statuses = status_counts(&recons)
                    .into_iter()
                    .map(|(k, v)| (k.to_string(), v))
                    .collect();
                let live_mismatch = live_alerts_of_kind(tx, AlertKind::WalletMismatch)?;
                changes.extend(mismatch_changes(
                    &account,
                    &reading,
                    &recons,
                    &labels,
                    &live_mismatch,
                ));
                known_alerts.extend(live_mismatch);

                // Section 2.7: the bonds whose position matches, and the pension already in
                // the account.
                let matched: BTreeSet<i64> = recons
                    .iter()
                    .filter(|r| r.status == WalletStatus::Match)
                    .map(|r| r.asset_id)
                    .collect();
                for (asset_id, amount) in &view.amounts {
                    let Some(amount) = amount.filter(|a| !a.is_sign_negative()) else {
                        continue;
                    };
                    let kind = view.kinds.get(asset_id).copied();
                    let wanted = match kind {
                        Some(k) if is_valued_bond(k) => matched.contains(asset_id),
                        Some(AssetKind::Pension) => {
                            basis.contains_key(asset_id)
                                || !tx
                                    .list_valuations(&ValuationFilter {
                                        account_id: Some(account.id),
                                        asset_id: Some(*asset_id),
                                        limit: 1,
                                        ..ValuationFilter::default()
                                    })?
                                    .is_empty()
                        }
                        _ => false,
                    };
                    if wanted {
                        planned.push(PlannedValue {
                            asset_id: Some(*asset_id),
                            amount,
                        });
                    }
                }
            }
            if read_balance && let Some(total) = balance.total.filter(|t| !t.is_sign_negative()) {
                planned.push(PlannedValue {
                    asset_id: None,
                    amount: total,
                });
            }

            let mut in_review = None;
            // The batch the adjustments went to, or else the batch of the reading left in
            // review.
            let review_batch = summary_run.adjustment_batch.as_ref().or(summary_run
                .batch
                .as_ref()
                .filter(|_| !summary_run.committed));
            if let Some(batch) = review_batch {
                let entries = tx.list_import_entries(batch.id)?.len();
                let condition = batch_review_condition(&BatchReviewFacts {
                    source: ReadingSource::PluggySync,
                    batch_id: batch.id,
                    account_name: account.name.clone(),
                    entries: u32::try_from(entries).unwrap_or(u32::MAX),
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
                apply_alert_changes(tx, known_alerts, changes, PLUGGY_SYNC, &now_iso)?;

            let batch_status = summary_run.batch.as_ref().map(|b| {
                if summary_run.committed {
                    "committed"
                } else {
                    b.status.as_str()
                }
            });
            let summary = json!({
                "position": position,
                "products": {
                    "accounts": plan.accounts,
                    "investments": plan.investments,
                    "transactions": plan.transactions,
                },
                "since": start.to_string(),
                "reading_date": reading_date.to_string(),
                "transactions_read": summary_run.transactions_read,
                "new_transactions": summary_run.new_transactions,
                "document_id": summary_run.document_id,
                "skipped_only": summary_run.skipped_only,
                "batch_id": summary_run.batch.as_ref().map(|b| b.id),
                "batch_status": batch_status,
                "batch_entries": summary_run.batch_entries,
                "auto_commit": refs_auto_commit(&account),
                "auto_committed": summary_run.committed,
                "in_review": in_review,
                "precision_adjustments": summary_run.precision_adjustments,
                "adjustment_batch_id": summary_run.adjustment_batch.as_ref().map(|b| b.id),
                "investments": view.investments,
                "investments_without_asset": view.without_asset,
                "investments_uninterpretable": view.uninterpretable,
                "bank_accounts": balance.accounts,
                "bank_accounts_unreadable": balance.unreadable,
                "readings": readings_written,
                "statuses": statuses,
                "alerts": alerts.to_json(),
            });
            Ok((summary, planned, unresolved, updates))
        })
        .await?;

    // Section 2.7: the declared values, each an audited write `audit_undo` reverts.
    let written = record_values(service, account.id, reading_date, planned).await?;
    // Section 2.12: the institution's data of the assets, each an audited `asset_upsert`.
    let assets_updated = updates.len();
    for input in updates {
        service
            .execute::<AssetUpsert>(actor.clone(), TokenProfile::Full, input)
            .await?;
    }
    let mut summary = summary;
    if let Value::Object(map) = &mut summary {
        map.insert("valuations".into(), json!(written));
        map.insert("assets_updated".into(), json!(assets_updated));
    }
    Ok((summary, unresolved))
}

/// Note of every adjustment of section 2.14.
const PRECISION_NOTE: &str = "Quantidade ajustada à precisão informada pelo Open Finance";

/// What section 2.14 proposes for one reading: the adjustments, the declared positions the
/// batch that takes them still lacks, and that batch, when the routine has one in review for
/// the account.
#[derive(Debug, Default)]
struct PrecisionProposal {
    entries: Vec<ProposedImportEntryInput>,
    declared: Vec<NewImportDeclaredPosition>,
    target: Option<ImportBatchRecord>,
}

/// Section 2.14: compares the reading with the position the comparison of step 10 uses and,
/// for each asset that matches only by precision with more places at the institution, an
/// `adjustment` of the difference, unless its `external_id` is already known (step 6 of
/// section 2.4: in an active entry, a live batch or a batch of the routine the person
/// discarded).
async fn precision_proposal(
    service: &AppService,
    account_id: i64,
    known_ids: &BTreeSet<String>,
    investments: &[Value],
    read_at: &str,
    reading_date: Date,
) -> Result<PrecisionProposal, AppError> {
    let known_ids = known_ids.clone();
    let investments = investments.to_vec();
    let read_at = read_at.to_string();
    service
        .store()
        .with_read(move |r| {
            let assets = r.list_all_assets()?;
            let investment_map = load_investment_map(r)?;
            // The pensions have no quantity: which plan an investment is does not matter here.
            let view = view_investments(&investments, &assets, &investment_map, &BTreeSet::new());
            let tolerance = routine_tolerance(r, PLUGGY_SYNC)?;
            let basis =
                LedgerAt::load(r)?.basis(r, account_id, ReadingSource::PluggySync, reading_date)?;
            let reading = institution_reading(account_id, &read_at, &view, &basis, &assets);
            let target = live_routine_batch(r, PLUGGY_SYNC, account_id)?;
            let declared_in_target: BTreeSet<i64> = target
                .iter()
                .flat_map(|b| &b.validation.reconciliations)
                .filter(|row| row.account_id == account_id)
                .filter_map(|row| row.asset_id)
                .collect();
            let mut proposal = PrecisionProposal::default();
            for rec in reading.reconcile(&basis, tolerance) {
                let Some(read) = rec.chain_quantity else {
                    continue;
                };
                if rec.status != WalletStatus::Match
                    || !precision_match(read, rec.ledger_quantity)
                    || !institution_is_finer(read, rec.ledger_quantity)
                {
                    continue;
                }
                let read = read.normalize();
                let external_id = format!("precision:{}:{read}", rec.asset_id);
                let (Some(asset), Some(difference)) = (
                    assets.iter().find(|a| a.id == rec.asset_id),
                    read.checked_sub(rec.ledger_quantity),
                ) else {
                    continue;
                };
                if known_ids.contains(&external_id) {
                    continue;
                }
                let entry = NewLedgerEntry {
                    account_id,
                    date: reading_date,
                    settlement_date: None,
                    entry_type: EntryType::Adjustment,
                    asset_id: Some(asset.id),
                    quantity: Some(difference.normalize()),
                    unit_price: None,
                    gross_amount: None,
                    fees: None,
                    tax_withheld: None,
                    net_amount: Decimal::ZERO,
                    currency: asset.currency.clone(),
                    fx_rate: None,
                    counterpart_account_id: None,
                    related_entry_id: None,
                    external_id: Some(external_id),
                    source: EntrySource::Import,
                    notes: Some(PRECISION_NOTE.to_string()),
                };
                let payload = serde_json::to_value(&entry).map_err(|err| {
                    AppError::internal(
                        "pluggy-precision-serialize",
                        format!("Falha ao montar o ajuste de precisão: {err}"),
                    )
                })?;
                proposal.entries.push(ProposedImportEntryInput {
                    line_no: None,
                    payload,
                    source_ref: Some("Open Finance: quantidade do investimento".to_string()),
                });
                if !declared_in_target.contains(&asset.id) {
                    proposal.declared.push(NewImportDeclaredPosition {
                        account_id,
                        asset_ref: asset.id.to_string(),
                        date: reading_date,
                        quantity: read,
                    });
                }
            }
            proposal.target = target;
            Ok(proposal)
        })
        .await
}

/// Section 2.14: puts the adjustments in the routine's batch in review for the account, the one
/// the comparison used, or else in a batch of their own on the document of the reading (the
/// run's, or one without transactions). The `adjustment_present` warning leaves either in
/// review.
async fn write_precision_adjustments(
    service: &AppService,
    account_id: i64,
    proposal: PrecisionProposal,
    content: &[u8],
    filename: &str,
    reading_date: Date,
    run: &mut ItemRun,
) -> Result<(), AppError> {
    let actor = Actor::system(PLUGGY_SYNC);
    let adjustments = proposal.entries.len();
    let batch_id = match proposal.target {
        Some(batch) => batch.id,
        None => {
            let document_id = match run.document_id {
                Some(id) => id,
                None => {
                    let registered = service
                        .execute::<DocumentRegister>(
                            actor.clone(),
                            TokenProfile::Full,
                            DocumentRegisterInput {
                                content_base64: Some(
                                    base64::engine::general_purpose::STANDARD.encode(content),
                                ),
                                filename: Some(filename.to_string()),
                                mime: Some("application/json".to_string()),
                                kind: Some(DocumentKind::ConnectionData),
                                account_id: Some(account_id),
                                period_start: Some(reading_date),
                                period_end: Some(reading_date),
                                ..DocumentRegisterInput::default()
                            },
                        )
                        .await?;
                    run.document_id = Some(registered.document.id);
                    registered.document.id
                }
            };
            service
                .execute::<ImportBatchCreate>(
                    actor.clone(),
                    TokenProfile::Full,
                    ImportBatchCreateInput {
                        document_id,
                        account_id: Some(account_id),
                        period_start: Some(reading_date),
                        period_end: Some(reading_date),
                        dry_run: false,
                        idempotency_key: None,
                    },
                )
                .await?
                .batch
                .id
        }
    };
    let added = service
        .execute::<ImportBatchAddEntries>(
            actor,
            TokenProfile::Full,
            ImportBatchAddEntriesInput {
                batch_id,
                entries: proposal.entries,
                new_assets: Vec::new(),
                declared_positions: proposal.declared,
                exclude_entry_ids: Vec::new(),
                include_duplicate_ids: Vec::new(),
                answers: Vec::new(),
                companion_batch_ids: Vec::new(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await?;
    if run.batch.as_ref().is_some_and(|b| b.id == batch_id) {
        run.batch = Some(added.batch.clone());
    }
    run.precision_adjustments = adjustments;
    run.adjustment_batch = Some(added.batch);
    Ok(())
}

/// Section 2.12: one `asset_upsert` for each active asset whose identifiers or terms differ
/// from the institution's. Name, code, class and the rest of the asset stay.
fn institution_updates(view: &InvestmentView, assets: &[Asset]) -> Vec<AssetUpsertInput> {
    view.fields
        .iter()
        .filter_map(|(asset_id, fields)| {
            let asset = assets
                .iter()
                .find(|a| a.id == *asset_id && a.status == AssetStatus::Active)?;
            let (identifiers, terms) = fields.apply(asset)?;
            Some(AssetUpsertInput {
                id: Some(asset.id),
                kind: asset.kind,
                symbol: asset.symbol.clone(),
                name: asset.name.clone(),
                currency: asset.currency.clone(),
                identifiers: Some(identifiers),
                terms: Some(terms),
                reserved: Some(asset.reserved),
                price_source: asset.price_source.clone(),
                status: Some(asset.status),
                risk: None,
                dry_run: false,
                idempotency_key: None,
            })
        })
        .collect()
}

fn refs_auto_commit(account: &Account) -> bool {
    pluggy_refs(account).is_some_and(|r| r.auto_commit)
}

/// Records the planned declared values, skipping one equal to the active value of the same
/// account, asset and date. Returns how many were written.
async fn record_values(
    service: &AppService,
    account_id: i64,
    date: Date,
    planned: Vec<PlannedValue>,
) -> Result<usize, AppError> {
    if planned.is_empty() {
        return Ok(0);
    }
    let actor = Actor::system(PLUGGY_SYNC);
    let needs_cash = planned.iter().any(|p| p.asset_id.is_none());
    let mut cash = if needs_cash {
        service
            .store()
            .with_read(|r| Ok(brl_cash_asset(&r.list_all_assets()?)))
            .await?
    } else {
        None
    };
    if needs_cash && cash.is_none() {
        let input: AssetUpsertInput = serde_json::from_value(json!({
            "kind": "cash",
            "symbol": "BRL",
            "name": "Real (saldo em conta)",
            "currency": "BRL",
        }))
        .map_err(|err| {
            AppError::internal(
                "pluggy-cash-asset",
                format!("Falha ao preparar o ativo de saldo em conta: {err}"),
            )
        })?;
        let created = service
            .execute::<AssetUpsert>(actor.clone(), TokenProfile::Full, input)
            .await?;
        cash = Some(created.asset.id);
    }
    let mut written = 0;
    for value in planned {
        let Some(asset_id) = value.asset_id.or(cash) else {
            continue;
        };
        let same = service
            .store()
            .with_read(move |r| {
                Ok(r.list_valuations(&ValuationFilter {
                    account_id: Some(account_id),
                    asset_id: Some(asset_id),
                    from: Some(date),
                    to: Some(date),
                    ..ValuationFilter::default()
                })?
                .iter()
                .any(|v| v.amount == value.amount && v.currency.is_brl()))
            })
            .await?;
        if same {
            continue;
        }
        service
            .execute::<ValuationRecord>(
                actor.clone(),
                TokenProfile::Full,
                ValuationRecordInput {
                    account_id,
                    asset_id,
                    date,
                    amount: value.amount,
                    currency: Currency::brl(),
                    fx_rate: None,
                    source: ValuationSource::Statement,
                    notes: Some(VALUATION_NOTE.to_string()),
                    dry_run: false,
                    idempotency_key: None,
                },
            )
            .await?;
        written += 1;
    }
    Ok(written)
}

/// The outcome label of an error of one item: transient failures may pass on the next run.
fn error_outcome(err: &AppError) -> &'static str {
    if err.code == crate::error::AppErrorCode::Internal {
        "error_transient"
    } else {
        "error"
    }
}

/// Runs `pluggy_sync` (section 2.4).
pub async fn run_pluggy_sync(service: &AppService) -> Result<Value, AppError> {
    let port = service.connections().clone();
    let calls_before = port.pluggy_calls();
    let month = usage_month(service.clock().today_sao_paulo());
    let result = run_inner(service, port.as_ref(), calls_before, &month).await;
    // Every call counts, also those of a failed run (section 2.3).
    let used = port.pluggy_calls().saturating_sub(calls_before);
    if used > 0 {
        let delta = i64::try_from(used).unwrap_or(i64::MAX);
        let month = month.clone();
        service
            .store()
            .with_write(false, move |tx| {
                tx.increment_market_usage(PROVIDER_PLUGGY, &month, delta)
            })
            .await?;
    }
    result
}

async fn run_inner(
    service: &AppService,
    port: &dyn ConnectionPort,
    calls_before: u64,
    month: &str,
) -> Result<Value, AppError> {
    let clock = service.clock().clone();

    // Step 1: no work.
    let targets = service.store().with_read(pluggy_targets).await?;
    if targets.is_empty() {
        return Ok(skipped(
            "Nenhuma conta ativa de modo `ledger` ligada a um item do Meu Pluggy (`external_refs.pluggy`).",
        ));
    }
    if !port.pluggy_configured() {
        return Ok(skipped(
            "As credenciais do Meu Pluggy não estão guardadas: use `pfip connect pluggy`.",
        ));
    }
    let month_owned = month.to_string();
    let (overlap_days, rules, used_before, registered_on) = service
        .store()
        .with_read(move |r| {
            let config = routine_config(r, PLUGGY_SYNC)?;
            let rules = ConnectionAttentionRules {
                consent_warning_days: config_days(
                    &config,
                    "consent_warning_days",
                    DEFAULT_CONSENT_WARNING_DAYS,
                )?,
                stale_days: config_days(&config, "stale_days", DEFAULT_STALE_DAYS)?,
            };
            let used = r
                .list_market_usage(Some(&month_owned))?
                .iter()
                .find(|u| u.source == PROVIDER_PLUGGY && u.month == month_owned)
                .and_then(|u| u64::try_from(u.calls).ok())
                .unwrap_or(0);
            Ok((
                config_days(&config, "overlap_days", DEFAULT_OVERLAP_DAYS)?,
                rules,
                used,
                secret_registered_on(r)?,
            ))
        })
        .await?;

    // Step 2: authentication and the payment check, before reading anything.
    let check = port.pluggy_check().await?;
    let checked_at = clock.now_utc_iso();
    service
        .store()
        .with_write(false, move |tx| {
            record_payment_check(tx, check, &checked_at)
        })
        .await?;
    if !check.accepts() {
        return Err(AppError::not_supported(
            None::<&str>,
            "A conferência da Pluggy mostrou que a aplicação pode iniciar pagamento. A rotina parou sem ler nada.",
            "Peça ao suporte do Meu Pluggy para retirar a iniciação de pagamento da aplicação, ou apague a credencial com `pfip connect pluggy --remove`.",
        ));
    }

    // Steps 3 to 11, item by item.
    let today = clock.today_sao_paulo();
    let mut items: Vec<Value> = Vec::new();
    let mut conditions: Vec<AlertCondition> = Vec::new();
    let mut keep_accounts: BTreeSet<i64> = BTreeSet::new();
    let mut states: BTreeMap<i64, ItemState> = BTreeMap::new();
    let mut outcomes: BTreeMap<&'static str, usize> = BTreeMap::new();
    // Section 2.12: the accounts whose investments were read; the others keep their list.
    let mut refreshed: BTreeSet<i64> = BTreeSet::new();
    // Items whose products were read, fully or in part: none means the run is an error.
    let mut synced = 0usize;
    for (index, (account, refs)) in targets.iter().enumerate() {
        let position = index + 1;
        let now_iso = clock.now_utc_iso();
        let spent = port.pluggy_calls().saturating_sub(calls_before);
        if used_before.saturating_add(spent) >= PLUGGY_MONTHLY_CALL_CAP {
            keep_accounts.insert(account.id);
            *outcomes.entry("budget_exhausted").or_insert(0) += 1;
            items.push(json!({ "position": position, "outcome": "budget_exhausted" }));
            continue;
        }
        let item = match port.pluggy_item(&refs.item_id).await {
            Ok(item) => item,
            Err(err) => {
                keep_accounts.insert(account.id);
                let outcome = error_outcome(&err);
                *outcomes.entry(outcome).or_insert(0) += 1;
                states.insert(
                    account.id,
                    ItemState {
                        outcome: outcome.to_string(),
                        checked_at: now_iso,
                        ..ItemState::default()
                    },
                );
                items.push(json!({
                    "position": position,
                    "outcome": outcome,
                    "error": err.message,
                }));
                continue;
            }
        };
        let item_status = item
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let facts = ConnectionItemFacts {
            account_id: account.id,
            account_name: account.name.clone(),
            item_status: item_status.clone(),
            error_code: item_error_code(&item),
            consent_expires_on: item_consent_expires_on(&item),
            last_updated_on: item_last_updated_at(&item).map(sao_paulo_date),
        };
        conditions.extend(connection_item_conditions(&facts, rules, today));
        let mut state = ItemState {
            item_status: Some(item_status.clone()).filter(|s| !s.is_empty()),
            execution_status: item
                .get("executionStatus")
                .and_then(Value::as_str)
                .map(str::to_string),
            error_code: facts.error_code.clone(),
            last_updated_at: item_last_updated_at(&item).map(|t| iso(whole_second(t))),
            consent_expires_at: facts.consent_expires_on.map(|d| d.to_string()),
            outcome: String::new(),
            checked_at: now_iso,
            ..ItemState::default()
        };
        let outcome: &'static str = match item_disposition(&item) {
            ItemDisposition::Attention { .. } => {
                items.push(json!({
                    "position": position,
                    "outcome": "attention",
                    "item_status": item_status,
                }));
                "attention"
            }
            ItemDisposition::Wait { .. } => {
                items.push(json!({
                    "position": position,
                    "outcome": "waiting",
                    "item_status": item_status,
                }));
                "waiting"
            }
            ItemDisposition::Read(plan) if !plan.reads_anything() => {
                items.push(json!({ "position": position, "outcome": "partial" }));
                "partial"
            }
            ItemDisposition::Read(plan) => {
                match sync_item(
                    service,
                    port,
                    account,
                    refs,
                    &item,
                    plan,
                    overlap_days,
                    position,
                )
                .await
                {
                    Ok((mut summary, unresolved)) => {
                        synced += 1;
                        if let Some(unresolved) = unresolved {
                            refreshed.insert(account.id);
                            state.unresolved_investments = unresolved.investments;
                            state.unresolved_assets = unresolved.assets;
                        }
                        let outcome = if plan.is_complete() {
                            "read"
                        } else {
                            "partial"
                        };
                        if let Value::Object(map) = &mut summary {
                            map.insert("outcome".into(), json!(outcome));
                        }
                        items.push(summary);
                        outcome
                    }
                    Err(err) => {
                        let outcome = error_outcome(&err);
                        items.push(json!({
                            "position": position,
                            "outcome": outcome,
                            "error": err.message,
                        }));
                        outcome
                    }
                }
            }
        };
        *outcomes.entry(outcome).or_insert(0) += 1;
        state.outcome = outcome.to_string();
        states.insert(account.id, state);
    }

    // Step 12: the attention alerts, and the state of each item for `connection_list`.
    let secret_condition = registered_on.and_then(|d| connection_secret_condition(d, today));
    let keep_secret = registered_on.is_none();
    conditions.extend(secret_condition);
    let now_iso = clock.now_utc_iso();
    let linked: BTreeSet<i64> = targets.iter().map(|(a, _)| a.id).collect();
    let alerts = service
        .store()
        .with_write(false, move |tx| {
            let live = live_alerts_of_kind(tx, AlertKind::ConnectionAttention)?;
            let live_view: Vec<_> = live.iter().map(AlertRecord::to_live).collect();
            let changes =
                connection_attention_changes(&conditions, &keep_accounts, keep_secret, &live_view);
            let summary = apply_alert_changes(tx, live, changes, PLUGGY_SYNC, &now_iso)?;
            let mut stored = stored_item_states(tx)?;
            stored.retain(|id, _| linked.contains(id));
            for (id, mut state) in states {
                if !refreshed.contains(&id)
                    && let Some(previous) = stored.get(&id)
                {
                    state.unresolved_investments = previous.unresolved_investments.clone();
                    state.unresolved_assets = previous.unresolved_assets.clone();
                }
                stored.insert(id, state);
            }
            save_item_states(tx, &stored, &now_iso)?;
            Ok(summary)
        })
        .await?;

    let total = targets.len();
    let read = outcomes.get("read").copied().unwrap_or(0);
    if synced == 0 {
        let transient = outcomes.contains_key("error_transient")
            || outcomes.contains_key("waiting")
            || outcomes.contains_key("partial");
        let message = format!(
            "Nenhum dos {total} itens do Meu Pluggy foi lido. Situações: {}.",
            outcomes
                .iter()
                .map(|(k, v)| format!("{k} = {v}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        return Err(if transient {
            AppError::internal("pluggy-nothing-read", message)
        } else {
            AppError::not_supported(
                None::<&str>,
                message,
                "Veja os alertas `connection_attention` e resolva cada conexão no Meu Pluggy.",
            )
        });
    }
    let result = if read == total { "ok" } else { "partial" };
    Ok(json!({
        "result": result,
        "partial": result == "partial",
        "items": total,
        "outcomes": outcomes,
        "payment_check": check.as_str(),
        "item_runs": items,
        "attention_alerts": alerts.to_json(),
    }))
}
