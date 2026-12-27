//! Phase 9 `pluggy_sync` tests (`docs/roadmap/especificacoes/fase-9-open-finance.md`,
//! sections 2.2 to 2.9 and 5), with the real `pluggy_api` importer and a fake Meu Pluggy:
//!
//! - skipped without a linked account or without the credential; a credential that can start
//!   a payment stops the run before any read;
//! - batch in review with `batch_review`; automatic commit when clean; known and discarded
//!   transactions do not come back; the same operation from the B3 file is a duplicate;
//! - positions read on network `pluggy` and compared with the position after the batch; an
//!   asset the institution no longer shows is `not_on_chain`;
//! - declared values: the bank balance, the bonds in `match`, undone by `audit_undo`;
//! - `connection_attention`: item in error, consent expiring, stale data; resolved when the
//!   item recovers;
//! - `ok`, `partial` and `error` results; `account_upsert` validation; `connection_list` and
//!   the summaries never carry the item id;
//! - section 2.12: investments without asset listed, `unresolved_investment` instead of
//!   `not_on_chain`, `pluggy_investment_link`, and the institution's data completing the
//!   catalog.
//!
//! Fictitious item ids, CNPJs, codes and amounts only.

mod phase8_common;

use std::collections::BTreeMap;

use pfip_app::capabilities::account::AccountUpsert;
use pfip_app::capabilities::asset::{AssetUpsert, AssetUpsertInput};
use pfip_app::capabilities::audit::{AuditUndo, AuditUndoInput};
use pfip_app::capabilities::connections::{
    ConnectionKind, ConnectionList, ConnectionListInput, PluggyInvestmentLink,
    PluggyInvestmentLinkInput, PluggyInvestmentLinkOutput, WalletBalanceGet, WalletBalanceGetInput,
};
use pfip_app::capabilities::entry::{EntryRecord, EntryRecordInput};
use pfip_app::capabilities::import::{
    ImportBatchCommit, ImportBatchCommitInput, ImportBatchDiscard, ImportBatchDiscardInput,
};
use pfip_app::capabilities::valuation::{ValuationRecord, ValuationRecordInput};
use pfip_app::pluggy::{
    PLUGGY_INVESTMENT_MAP_SETTING, PLUGGY_PAYMENT_CHECK_SETTING, UnresolvedInvestment,
};
use pfip_app::pluggy_sync::{run_pluggy_sync, stored_item_states};
use pfip_app::{
    AlertFilter, AlertRecord, AppError, AppErrorCode, ChainReadFailure, DocumentFilter,
    DocumentKind, ImportBatchFilter, ImportBatchRecord, ImportBatchStatus, ImportEntryStatus,
    PluggyPaymentCheck, StoreExt, TokenProfile, ValuationFilter,
};
use pfip_domain::{
    AccountKind, AlertKind, AlertSeverity, AlertStatus, AssetKind, Currency, EntrySource,
    EntryType, InstitutionKind, Jurisdiction, NewLedgerEntry, ReadingSource, Valuation,
    ValuationSource, WalletStatus,
};
use rust_decimal::Decimal;
use serde_json::{Value, json};

use phase8_common::*;

/// Thursday 2026-12-10 23:15 UTC, 20:15 in São Paulo.
const RUN_AT: &str = "2026-12-10T23:15:00Z";
/// When the Meu Pluggy last refreshed the item: 09:00 in São Paulo, the reading date.
const UPDATED_AT: &str = "2026-12-10T12:00:00Z";
const ITEM: &str = "7c4f0b6e-0000-4000-8000-000000000001";
const ITEM_2: &str = "7c4f0b6e-0000-4000-8000-000000000002";
const ISSUER_CNPJ: &str = "00.000.000/0001-91";

// ============================================================================
// Fixtures
// ============================================================================

fn item_with(status: &str, execution: &str, updated_at: &str, consent: &str) -> Value {
    json!({
        "id": ITEM,
        "status": status,
        "executionStatus": execution,
        "lastUpdatedAt": updated_at,
        "consentExpiresAt": consent,
        "connector": { "name": "Banco Fictício" }
    })
}

fn item(status: &str) -> Value {
    item_with(status, "SUCCESS", UPDATED_AT, "2027-12-01T00:00:00Z")
}

fn bank_account(balance: &str) -> Value {
    json!({
        "id": "conta-1",
        "type": "BANK",
        "subtype": "CHECKING_ACCOUNT",
        "balance": balance,
        "currencyCode": "BRL"
    })
}

fn stock(quantity: &str) -> Value {
    json!({
        "id": "inv-acao",
        "type": "EQUITY",
        "subtype": "STOCK",
        "code": "FICT3",
        "name": "Fictícia ON",
        "quantity": quantity,
        "value": "100",
        "amount": "1000.00",
        "currencyCode": "BRL",
        "status": "ACTIVE"
    })
}

fn cdb(amount: &str) -> Value {
    json!({
        "id": "inv-cdb",
        "type": "FIXED_INCOME",
        "subtype": "CDB",
        "name": "CDB Banco Fictício",
        "issuer": "Banco Fictício S.A.",
        "issuerCNPJ": ISSUER_CNPJ,
        "quantity": "1",
        "amount": amount,
        "dueDate": "2028-01-15T00:00:00Z",
        "rateType": "CDI",
        "rate": "110",
        "currencyCode": "BRL",
        "status": "ACTIVE"
    })
}

fn stock_buy(id: &str, date: &str) -> Value {
    json!({
        "id": id,
        "type": "BUY",
        "date": format!("{date}T00:00:00Z"),
        "quantity": "10",
        "value": "100",
        "amount": "1000.00",
        "netAmount": "1000.00"
    })
}

struct Linked {
    env: Env,
    account_id: i64,
    stock: i64,
    cdb: i64,
}

fn refs(item_id: &str, auto_commit: bool) -> Value {
    json!({ "pluggy": { "item_id": item_id, "since": "2026-12-01", "auto_commit": auto_commit } })
}

fn date(raw: &str) -> jiff::civil::Date {
    raw.parse().expect("date")
}

/// An account linked to [`ITEM`] with the stock and the CDB already in the catalog, and the
/// CDB bought before `since` (the history came from the files).
async fn linked(auto_commit: bool) -> Linked {
    let env = env_at(RUN_AT);
    let inst = institution(&env.service, "Banco Fictício", InstitutionKind::Broker).await;
    let mut input = account_input(
        inst,
        "Banco Fictício",
        AccountKind::Brokerage,
        refs(ITEM, auto_commit),
    );
    input.jurisdiction = Jurisdiction::Br;
    let account_id = env
        .service
        .execute::<AccountUpsert>(actor(), TokenProfile::Full, input)
        .await
        .expect("account")
        .account
        .id;
    let stock = asset(&env.service, AssetKind::StockBr, "FICT3", json!({})).await;
    let mut cdb_input: AssetUpsertInput = asset_input(AssetKind::BankBond, "CDBFICT", json!({}));
    cdb_input.terms = Some(json!({
        "issuer": "Banco Fictício S.A.",
        "issuer_cnpj": "00000000000191",
        "maturity_date": "2028-01-15",
        "indexer": "CDI",
        "rate": "1.1"
    }));
    let cdb = env
        .service
        .execute::<AssetUpsert>(actor(), TokenProfile::Full, cdb_input)
        .await
        .expect("cdb")
        .asset
        .id;
    buy(&env.service, account_id, cdb, date("2026-11-20"), "1").await;
    Linked {
        env,
        account_id,
        stock,
        cdb,
    }
}

/// The fake answers [`ITEM`] with `item`, one bank account, the stock and the CDB, and the
/// given transactions of the stock.
fn serve(env: &Env, item: Value, stock_qty: &str, stock_txs: Vec<Value>) {
    let mut pluggy = FakePluggy::read_only();
    pluggy.items.insert(ITEM.into(), Ok(item));
    pluggy
        .bank_accounts
        .insert(ITEM.into(), vec![bank_account("1520.35")]);
    pluggy
        .investments
        .insert(ITEM.into(), vec![stock(stock_qty), cdb("10432.18")]);
    pluggy.transactions.insert("inv-acao".into(), stock_txs);
    env.port.set_pluggy(Some(pluggy));
}

async fn batches(env: &Env) -> Vec<ImportBatchRecord> {
    env.store
        .with_read(|r| r.list_import_batches(&ImportBatchFilter::default()))
        .await
        .unwrap()
}

async fn alerts(env: &Env, kind: AlertKind) -> Vec<AlertRecord> {
    env.store
        .with_read(move |r| {
            r.list_alerts(&AlertFilter {
                kind: Some(kind),
                ..AlertFilter::default()
            })
        })
        .await
        .unwrap()
}

async fn documents(env: &Env, account_id: i64) -> Vec<String> {
    env.store
        .with_read(move |r| {
            r.list_documents(&DocumentFilter {
                account_id: Some(account_id),
                kind: Some(DocumentKind::ConnectionData),
                ..DocumentFilter::default()
            })
        })
        .await
        .unwrap()
        .into_iter()
        .map(|d| d.filename)
        .collect()
}

async fn valuations(env: &Env, account_id: i64) -> Vec<Valuation> {
    env.store
        .with_read(move |r| {
            r.list_valuations(&ValuationFilter {
                account_id: Some(account_id),
                include_voided: true,
                limit: 100,
                ..ValuationFilter::default()
            })
        })
        .await
        .unwrap()
}

async fn wallet_balance(
    l: &Linked,
    refresh: bool,
) -> pfip_app::capabilities::connections::WalletBalanceGetOutput {
    l.env
        .service
        .execute::<WalletBalanceGet>(
            actor(),
            TokenProfile::ReadOnly,
            WalletBalanceGetInput {
                account_id: Some(l.account_id),
                refresh,
            },
        )
        .await
        .expect("wallet_balance_get")
}

async fn latest_audit(env: &Env, capability: &'static str) -> i64 {
    env.store
        .with_read(|r| r.list_audit_entries(&Default::default()))
        .await
        .unwrap()
        .into_iter()
        .filter(|a| a.capability == capability)
        .map(|a| a.id)
        .max()
        .expect("audit entry")
}

async fn undo(env: &Env, audit_id: i64) {
    env.service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id,
                confirm: true,
                reason: Some("Teste".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("undo");
}

/// No item id and no investment, account or transaction id in `value`.
fn assert_no_ids(value: &impl serde::Serialize) {
    let text = serde_json::to_string(value).unwrap();
    for id in [ITEM, ITEM_2, "inv-acao", "inv-cdb", "conta-1", "tx-"] {
        assert!(!text.contains(id), "{id} leaked into: {text}");
    }
}

// ============================================================================
// Skips and the payment check
// ============================================================================

#[tokio::test]
async fn pluggy_sync_is_skipped_without_linked_account_or_credential() {
    let env = env_at(RUN_AT);
    env.port.set_pluggy(Some(FakePluggy::read_only()));
    let summary = run_pluggy_sync(&env.service).await.expect("skipped");
    assert_eq!(summary["skipped"], true);
    assert!(
        summary["reason"]
            .as_str()
            .unwrap()
            .contains("external_refs.pluggy")
    );

    let l = linked(false).await;
    let summary = run_pluggy_sync(&l.env.service).await.expect("skipped");
    assert_eq!(summary["skipped"], true);
    assert!(
        summary["reason"]
            .as_str()
            .unwrap()
            .contains("pfip connect pluggy")
    );
    assert!(l.env.port.pluggy_call_log().is_empty());
}

#[tokio::test]
async fn a_credential_that_can_start_a_payment_stops_the_run_before_any_read() {
    let l = linked(false).await;
    serve(
        &l.env,
        item("UPDATED"),
        "10",
        vec![stock_buy("tx-1", "2026-12-08")],
    );
    l.env
        .port
        .with_pluggy(|p| p.check = Ok(PluggyPaymentCheck::PaymentsAllowed));
    let err = run_pluggy_sync(&l.env.service).await.unwrap_err();
    assert_eq!(err.code, AppErrorCode::NotSupported, "not retried");
    assert!(err.message.contains("pagamento"));
    assert_eq!(l.env.port.pluggy_call_log(), vec!["check"]);
    assert!(documents(&l.env, l.account_id).await.is_empty());
    let setting = l
        .env
        .store
        .with_read(|r| r.get_setting(PLUGGY_PAYMENT_CHECK_SETTING))
        .await
        .unwrap()
        .expect("check recorded");
    assert_eq!(setting.value["result"], "payments_allowed");

    // The call counts in the usage of provider `pluggy`.
    let usage = l
        .env
        .store
        .with_read(|r| r.list_market_usage(None))
        .await
        .unwrap();
    assert!(usage.iter().any(|u| u.source == "pluggy" && u.calls == 1));
}

#[tokio::test]
async fn a_failed_authentication_is_an_error_that_reads_nothing() {
    let l = linked(false).await;
    serve(&l.env, item("UPDATED"), "10", Vec::new());
    l.env.port.with_pluggy(|p| {
        p.check = Err(AppError::internal(
            "pluggy-transient",
            "A Pluggy respondeu HTTP 503 ao autenticar.",
        ))
    });
    let err = run_pluggy_sync(&l.env.service).await.unwrap_err();
    assert_eq!(err.code, AppErrorCode::Internal, "retried by the scheduler");
    assert_eq!(l.env.port.pluggy_call_log(), vec!["check"]);
}

// ============================================================================
// Batch, reconciliation and declared values
// ============================================================================

#[tokio::test]
async fn a_new_transaction_makes_a_batch_in_review_and_the_position_matches_after_it() {
    let l = linked(false).await;
    serve(
        &l.env,
        item("UPDATED"),
        "10",
        vec![stock_buy("tx-1", "2026-12-08")],
    );
    let summary = run_pluggy_sync(&l.env.service).await.expect("pluggy_sync");
    assert_eq!(summary["result"], "ok", "{summary}");
    assert_eq!(summary["partial"], false);
    assert_eq!(summary["outcomes"]["read"], 1);
    assert_eq!(summary["payment_check"], "payments_not_allowed");
    assert_no_ids(&summary);
    let run = &summary["item_runs"][0];
    assert_eq!(run["reading_date"], "2026-12-10");
    assert_eq!(run["since"], "2026-12-01");
    assert_eq!(run["new_transactions"], 1);
    assert_eq!(run["batch_status"], "validated", "{run}");

    // The reads: item, accounts, investments and the transactions of each, from `since`.
    assert_eq!(
        l.env.port.pluggy_call_log(),
        vec![
            "check".to_string(),
            format!("item:{ITEM}"),
            format!("accounts:{ITEM}"),
            format!("investments:{ITEM}"),
            "transactions:inv-acao:2026-12-01".to_string(),
            "transactions:inv-cdb:2026-12-01".to_string(),
        ]
    );

    assert_eq!(
        documents(&l.env, l.account_id).await,
        vec!["pluggy-2026-12-10.json".to_string()]
    );
    let batch = batches(&l.env).await.pop().expect("batch");
    assert_eq!(batch.status, ImportBatchStatus::Validated);
    assert_eq!(batch.created_by, "system:pluggy_sync");
    let review = alerts(&l.env, AlertKind::BatchReview).await;
    assert_eq!(review.len(), 1);
    assert_eq!(review[0].status, AlertStatus::Open);
    assert!(
        review[0].title.contains("Open Finance"),
        "{}",
        review[0].title
    );
    // `connection_list` counts the batch on this account's line only.
    let listed = l
        .env
        .service
        .execute::<ConnectionList>(actor(), TokenProfile::ReadOnly, ConnectionListInput {})
        .await
        .unwrap();
    let line = listed
        .connections
        .iter()
        .find(|c| c.kind == ConnectionKind::Pluggy)
        .unwrap();
    assert_eq!(line.open_alerts.batch_review, 1);

    // Readings on `pluggy` at the item's refresh; the stock matches the position after the
    // batch, the CDB the ledger.
    assert!(alerts(&l.env, AlertKind::WalletMismatch).await.is_empty());
    let out = wallet_balance(&l, false).await;
    let account = &out.accounts[0];
    assert_eq!(account.source, ReadingSource::PluggySync);
    assert_eq!(account.read_at.as_deref(), Some(UPDATED_AT));
    let by_asset: BTreeMap<i64, _> = account.assets.iter().map(|a| (a.asset_id, a)).collect();
    assert_eq!(by_asset[&l.stock].status, WalletStatus::Match);
    assert_eq!(by_asset[&l.stock].chain_quantity, Some(dec("10")));
    assert_eq!(by_asset[&l.stock].networks[0].network, "pluggy");
    assert_eq!(by_asset[&l.cdb].status, WalletStatus::Match);

    // Refresh keeps the stored reading: the item is not read on demand.
    l.env.port.clear_pluggy_calls();
    let refreshed = wallet_balance(&l, true).await;
    assert_eq!(refreshed.accounts[0].read_at.as_deref(), Some(UPDATED_AT));
    assert!(l.env.port.pluggy_call_log().is_empty());

    // Declared values: the bank balance in a BRL cash asset, and the CDB in `match`.
    let values = valuations(&l.env, l.account_id).await;
    let amounts: Vec<(i64, Decimal)> = values.iter().map(|v| (v.asset_id, v.amount)).collect();
    assert!(amounts.contains(&(l.cdb, dec("10432.18"))), "{amounts:?}");
    assert!(
        amounts.iter().any(|(_, a)| *a == dec("1520.35")),
        "{amounts:?}"
    );
    assert!(values.iter().all(|v| v.date == date("2026-12-10")));
    assert!(values.iter().all(|v| v.created_by == "system:pluggy_sync"));
    assert!(
        !amounts.iter().any(|(id, _)| *id == l.stock),
        "stock not valued"
    );

    // A second run finds nothing new and writes no value again.
    let summary = run_pluggy_sync(&l.env.service).await.expect("second run");
    assert_eq!(summary["item_runs"][0]["new_transactions"], 0);
    assert_eq!(summary["item_runs"][0]["document_id"], Value::Null);
    assert_eq!(summary["item_runs"][0]["valuations"], 0);
    assert_eq!(batches(&l.env).await.len(), 1);
    assert_eq!(valuations(&l.env, l.account_id).await.len(), values.len());

    // Committing resolves the alert and saves the investment map.
    l.env
        .service
        .execute::<ImportBatchCommit>(
            actor(),
            TokenProfile::Full,
            ImportBatchCommitInput {
                batch_id: batch.id,
                companion_batch_ids: Vec::new(),
                allow_mismatch: false,
                reason: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("commit");
    let review = alerts(&l.env, AlertKind::BatchReview).await;
    assert_eq!(review[0].status, AlertStatus::Resolved);
    let map = l
        .env
        .store
        .with_read(|r| r.get_setting(PLUGGY_INVESTMENT_MAP_SETTING))
        .await
        .unwrap()
        .expect("map saved");
    assert_eq!(map.value["inv-acao"], json!(l.stock));

    // Undoing the commit takes the map entry back.
    undo(&l.env, latest_audit(&l.env, "import_batch_commit").await).await;
    let map = l
        .env
        .store
        .with_read(|r| r.get_setting(PLUGGY_INVESTMENT_MAP_SETTING))
        .await
        .unwrap();
    assert!(map.is_none_or(|m| m.value.get("inv-acao").is_none()));
}

#[tokio::test]
async fn auto_commit_confirms_a_clean_batch_and_audit_undo_reverts_a_value() {
    let l = linked(true).await;
    serve(
        &l.env,
        item("UPDATED"),
        "10",
        vec![stock_buy("tx-1", "2026-12-08")],
    );
    let summary = run_pluggy_sync(&l.env.service).await.expect("pluggy_sync");
    let run = &summary["item_runs"][0];
    assert_eq!(run["auto_committed"], true, "{run}");
    assert_eq!(run["batch_status"], "committed");
    let batch = batches(&l.env).await.pop().unwrap();
    assert_eq!(batch.status, ImportBatchStatus::Committed);
    assert!(alerts(&l.env, AlertKind::BatchReview).await.is_empty());
    let position = l
        .env
        .store
        .with_read(|r| r.list_positions())
        .await
        .unwrap()
        .into_iter()
        .find(|p| p.account_id == l.account_id && p.asset_id == l.stock)
        .map(|p| p.quantity.value());
    assert_eq!(position, Some(dec("10")));

    // The last value written is an audited write that `audit_undo` voids.
    let audit_id = l
        .env
        .store
        .with_read(|r| r.list_audit_entries(&Default::default()))
        .await
        .unwrap()
        .into_iter()
        .filter(|a| a.capability == "valuation_record" && a.actor == "system:pluggy_sync")
        .map(|a| a.id)
        .max()
        .expect("audit of a value");
    let before: Vec<i64> = valuations(&l.env, l.account_id)
        .await
        .into_iter()
        .filter(|v| !v.is_voided())
        .map(|v| v.id)
        .collect();
    undo(&l.env, audit_id).await;
    let after: Vec<i64> = valuations(&l.env, l.account_id)
        .await
        .into_iter()
        .filter(|v| !v.is_voided())
        .map(|v| v.id)
        .collect();
    assert_eq!(after.len() + 1, before.len());
}

#[tokio::test]
async fn a_new_asset_leaves_the_batch_in_review_even_with_auto_commit() {
    let l = linked(true).await;
    let mut pluggy = FakePluggy::read_only();
    pluggy.items.insert(ITEM.into(), Ok(item("UPDATED")));
    let mut fii = stock("10");
    fii["id"] = json!("inv-fii");
    fii["subtype"] = json!("REAL_ESTATE_FUND");
    fii["code"] = json!("FICT11");
    pluggy.investments.insert(ITEM.into(), vec![fii]);
    pluggy
        .transactions
        .insert("inv-fii".into(), vec![stock_buy("tx-9", "2026-12-08")]);
    l.env.port.set_pluggy(Some(pluggy));
    let summary = run_pluggy_sync(&l.env.service).await.expect("pluggy_sync");
    let run = &summary["item_runs"][0];
    assert_eq!(run["auto_committed"], false, "{run}");
    assert_ne!(run["batch_status"], "committed");
    assert_eq!(alerts(&l.env, AlertKind::BatchReview).await.len(), 1);
}

#[tokio::test]
async fn a_discarded_batch_does_not_come_back() {
    let l = linked(false).await;
    serve(
        &l.env,
        item("UPDATED"),
        "0",
        vec![stock_buy("tx-1", "2026-12-08")],
    );
    run_pluggy_sync(&l.env.service).await.expect("first run");
    let batch = batches(&l.env).await.pop().unwrap();
    l.env
        .service
        .execute::<ImportBatchDiscard>(
            actor(),
            TokenProfile::Full,
            ImportBatchDiscardInput {
                batch_id: batch.id,
                confirm: true,
                reason: Some("Teste".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("discard");
    let summary = run_pluggy_sync(&l.env.service).await.expect("second run");
    assert_eq!(summary["item_runs"][0]["new_transactions"], 0);
    assert_eq!(batches(&l.env).await.len(), 1);
    assert_eq!(documents(&l.env, l.account_id).await.len(), 1);
}

#[tokio::test]
async fn the_reading_starts_overlap_days_before_the_latest_entry_and_never_before_since() {
    let l = linked(true).await;
    serve(
        &l.env,
        item("UPDATED"),
        "10",
        vec![stock_buy("tx-1", "2026-12-09")],
    );
    run_pluggy_sync(&l.env.service).await.expect("first run");
    l.env.port.clear_pluggy_calls();
    run_pluggy_sync(&l.env.service).await.expect("second run");
    // Latest entry 2026-12-09 minus 7 days is 2026-12-02, after `since` (2026-12-01).
    assert!(
        l.env
            .port
            .pluggy_call_log()
            .contains(&"transactions:inv-acao:2026-12-02".to_string()),
        "{:?}",
        l.env.port.pluggy_call_log()
    );
}

#[tokio::test]
async fn the_same_operation_from_the_b3_file_is_a_duplicate() {
    let l = linked(false).await;
    // The B3 trade, already in the ledger from the file: same date, asset, quantity and value.
    l.env
        .service
        .execute::<EntryRecord>(
            actor(),
            TokenProfile::Full,
            EntryRecordInput {
                entries: vec![NewLedgerEntry {
                    account_id: l.account_id,
                    date: date("2026-12-08"),
                    settlement_date: Some(date("2026-12-10")),
                    entry_type: EntryType::Buy,
                    asset_id: Some(l.stock),
                    quantity: Some(dec("10")),
                    unit_price: Some(dec("100")),
                    gross_amount: Some(dec("1000.00")),
                    // A B3 row without costs has no `fees`, as the API line without expenses.
                    fees: None,
                    tax_withheld: None,
                    net_amount: dec("1000.00"),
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
        .expect("b3 entry");
    serve(
        &l.env,
        item("UPDATED"),
        "10",
        vec![stock_buy("tx-1", "2026-12-08")],
    );
    run_pluggy_sync(&l.env.service).await.expect("pluggy_sync");
    let batch = batches(&l.env).await.pop().unwrap();
    let entries = l
        .env
        .store
        .with_read(move |r| r.list_import_entries(batch.id))
        .await
        .unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].status, ImportEntryStatus::Duplicate);
}

#[tokio::test]
async fn an_asset_the_institution_no_longer_shows_is_not_on_chain() {
    let l = linked(false).await;
    let mut pluggy = FakePluggy::read_only();
    pluggy.items.insert(ITEM.into(), Ok(item("UPDATED")));
    pluggy.investments.insert(ITEM.into(), vec![stock("0")]);
    l.env.port.set_pluggy(Some(pluggy));
    run_pluggy_sync(&l.env.service).await.expect("pluggy_sync");
    let mismatch = alerts(&l.env, AlertKind::WalletMismatch).await;
    assert_eq!(mismatch.len(), 1, "the CDB is gone from the institution");
    assert_eq!(mismatch[0].created_by, "system:pluggy_sync");
    let out = wallet_balance(&l, false).await;
    let cdb = out.accounts[0]
        .assets
        .iter()
        .find(|a| a.asset_id == l.cdb)
        .unwrap();
    assert_eq!(cdb.status, WalletStatus::NotOnChain);
    // No value for a bond outside `match`.
    assert!(
        !valuations(&l.env, l.account_id)
            .await
            .iter()
            .any(|v| v.asset_id == l.cdb)
    );
}

// ============================================================================
// Item situations and `connection_attention`
// ============================================================================

#[tokio::test]
async fn an_item_in_error_opens_connection_attention_and_recovering_resolves_it() {
    let l = linked(false).await;
    let mut broken = item("LOGIN_ERROR");
    broken["error"] = json!({
        "code": "USER_AUTHORIZATION_EXPIRED",
        "message": "mensagem do provedor"
    });
    serve(&l.env, broken, "10", Vec::new());
    let err = run_pluggy_sync(&l.env.service).await.unwrap_err();
    assert_eq!(err.code, AppErrorCode::NotSupported, "nothing was read");
    assert!(!err.message.contains(ITEM));
    // Only the item was read.
    assert_eq!(
        l.env.port.pluggy_call_log(),
        vec!["check".to_string(), format!("item:{ITEM}")]
    );
    let attention = alerts(&l.env, AlertKind::ConnectionAttention).await;
    assert_eq!(attention.len(), 1);
    assert_eq!(
        attention[0].group_key,
        format!("connection_attention:{}:item_error", l.account_id)
    );
    assert_eq!(
        attention[0].data["error_code"],
        "USER_AUTHORIZATION_EXPIRED"
    );
    assert_no_ids(&attention[0]);
    assert!(
        !serde_json::to_string(&attention[0])
            .unwrap()
            .contains("mensagem do provedor")
    );

    // The state of the item shows in `connection_list`, without the id.
    let states = l.env.store.with_read(stored_item_states).await.unwrap();
    assert_eq!(states[&l.account_id].outcome, "attention");
    let out = l
        .env
        .service
        .execute::<ConnectionList>(actor(), TokenProfile::ReadOnly, ConnectionListInput {})
        .await
        .unwrap();
    let pluggy = out
        .connections
        .iter()
        .find(|c| c.kind == ConnectionKind::Pluggy)
        .expect("pluggy line");
    assert_eq!(pluggy.account_id, Some(l.account_id));
    assert!(pluggy.configured);
    assert_eq!(pluggy.auto_commit, Some(false));
    assert_eq!(pluggy.open_alerts.connection_attention, 1);
    let item_view = pluggy.pluggy.as_ref().unwrap().item.as_ref().unwrap();
    assert_eq!(item_view.item_status.as_deref(), Some("LOGIN_ERROR"));
    assert_eq!(
        item_view.error_code.as_deref(),
        Some("USER_AUTHORIZATION_EXPIRED")
    );
    assert_no_ids(&out);

    // The item recovers: read, and the alert resolves.
    l.env.port.with_pluggy(|p| {
        p.items.insert(ITEM.into(), Ok(item("UPDATED")));
    });
    let summary = run_pluggy_sync(&l.env.service).await.expect("recovered");
    assert_eq!(summary["result"], "ok");
    let attention = alerts(&l.env, AlertKind::ConnectionAttention).await;
    assert_eq!(attention[0].status, AlertStatus::Resolved);
}

#[tokio::test]
async fn consent_expiring_and_stale_data_open_their_alerts_and_the_item_is_still_read() {
    let l = linked(false).await;
    serve(
        &l.env,
        item_with(
            "UPDATED",
            "SUCCESS",
            "2026-12-05T12:00:00Z",
            "2026-12-15T00:00:00Z",
        ),
        "0",
        Vec::new(),
    );
    let summary = run_pluggy_sync(&l.env.service).await.expect("read");
    assert_eq!(summary["result"], "ok");
    let attention = alerts(&l.env, AlertKind::ConnectionAttention).await;
    let by_key: BTreeMap<String, &AlertRecord> =
        attention.iter().map(|a| (a.group_key.clone(), a)).collect();
    let consent = by_key[&format!("connection_attention:{}:consent_expiring", l.account_id)];
    // 2026-12-15T00:00Z is still 2026-12-14 in São Paulo: 4 days left.
    assert_eq!(consent.severity, AlertSeverity::Urgent, "4 days left");
    assert_eq!(consent.data["consent_expires_at"], "2026-12-14");
    assert!(by_key.contains_key(&format!("connection_attention:{}:stale_item", l.account_id)));
    // The reading date is the item's refresh, not the run.
    assert_eq!(summary["item_runs"][0]["reading_date"], "2026-12-05");
}

#[tokio::test]
async fn an_updating_item_makes_the_run_partial_and_alone_it_is_a_transient_error() {
    let l = linked(false).await;
    // A second account on another item, still updating.
    let inst = institution(&l.env.service, "Outro Banco", InstitutionKind::Bank).await;
    let mut input = account_input(inst, "Outro Banco", AccountKind::Bank, refs(ITEM_2, false));
    input.jurisdiction = Jurisdiction::Br;
    l.env
        .service
        .execute::<AccountUpsert>(actor(), TokenProfile::Full, input)
        .await
        .expect("second account");
    serve(&l.env, item("UPDATED"), "0", Vec::new());
    l.env.port.with_pluggy(|p| {
        let mut updating = item("UPDATING");
        updating["id"] = json!(ITEM_2);
        p.items.insert(ITEM_2.into(), Ok(updating));
    });
    let summary = run_pluggy_sync(&l.env.service).await.expect("partial");
    assert_eq!(summary["result"], "partial");
    assert_eq!(summary["partial"], true);
    assert_eq!(summary["outcomes"]["read"], 1);
    assert_eq!(summary["outcomes"]["waiting"], 1);
    assert_no_ids(&summary);

    // Only updating items: nothing read, retried.
    l.env.port.with_pluggy(|p| {
        p.items.insert(ITEM.into(), Ok(item("UPDATING")));
    });
    let err = run_pluggy_sync(&l.env.service).await.unwrap_err();
    assert_eq!(err.code, AppErrorCode::Internal);
}

#[tokio::test]
async fn a_partial_item_reads_only_the_updated_products() {
    let l = linked(false).await;
    let mut partial = item_with(
        "UPDATED",
        "PARTIAL_SUCCESS",
        UPDATED_AT,
        "2027-12-01T00:00:00Z",
    );
    partial["statusDetail"] = json!({
        "accounts": { "isUpdated": true },
        "investments": { "isUpdated": false },
        "investmentTransactions": { "isUpdated": false }
    });
    serve(&l.env, partial, "10", vec![stock_buy("tx-1", "2026-12-08")]);
    let summary = run_pluggy_sync(&l.env.service).await.expect("partial item");
    assert_eq!(summary["result"], "partial");
    assert_eq!(summary["outcomes"]["partial"], 1);
    assert_eq!(
        l.env.port.pluggy_call_log(),
        vec![
            "check".to_string(),
            format!("item:{ITEM}"),
            format!("accounts:{ITEM}")
        ]
    );
    assert!(batches(&l.env).await.is_empty());
}

#[tokio::test]
async fn a_missing_item_is_a_permanent_error() {
    let l = linked(false).await;
    let mut pluggy = FakePluggy::read_only();
    pluggy.items.insert(
        ITEM.into(),
        Err(AppError::not_supported(
            None::<&str>,
            "A conexão não existe no Meu Pluggy.",
            "Atualize `external_refs.pluggy.item_id`.",
        )),
    );
    l.env.port.set_pluggy(Some(pluggy));
    let err = run_pluggy_sync(&l.env.service).await.unwrap_err();
    assert_eq!(err.code, AppErrorCode::NotSupported);
    let states = l.env.store.with_read(stored_item_states).await.unwrap();
    assert_eq!(states[&l.account_id].outcome, "error");
}

// ============================================================================
// Registration
// ============================================================================

#[tokio::test]
async fn account_upsert_validates_the_item_and_never_echoes_it() {
    let l = linked(false).await;
    let inst = institution(&l.env.service, "Outro", InstitutionKind::Bank).await;

    for refs in [
        json!({ "pluggy": { "item_id": "nao-e-uuid" } }),
        refs(ITEM, false),
    ] {
        let mut input = account_input(inst, "Outra conta", AccountKind::Bank, refs);
        input.jurisdiction = Jurisdiction::Br;
        let err = l
            .env
            .service
            .execute::<AccountUpsert>(actor(), TokenProfile::Full, input)
            .await
            .unwrap_err();
        assert_eq!(err.code, AppErrorCode::ValidationFailed, "{err:?}");
        assert_eq!(err.field.as_deref(), Some("external_refs.pluggy.item_id"));
        assert!(!err.message.contains(ITEM) && !err.message.contains("nao-e-uuid"));
    }

    // `since` defaults to the São Paulo date of the registration.
    let mut input = account_input(
        inst,
        "Terceira conta",
        AccountKind::Bank,
        json!({ "pluggy": { "item_id": ITEM_2 } }),
    );
    input.jurisdiction = Jurisdiction::Br;
    let account = l
        .env
        .service
        .execute::<AccountUpsert>(actor(), TokenProfile::Full, input)
        .await
        .expect("linked")
        .account;
    assert_eq!(account.external_refs["pluggy"]["since"], "2026-12-10");
    assert_eq!(account.external_refs["pluggy"]["auto_commit"], false);
}

/// A pension plan of the account, valued by hand before the link.
async fn pension_plan(l: &Linked, symbol: &str, name: &str) -> i64 {
    let mut input = asset_input(AssetKind::Pension, symbol, json!({}));
    input.name = name.to_string();
    let id = l
        .env
        .service
        .execute::<AssetUpsert>(actor(), TokenProfile::Full, input)
        .await
        .expect("pension asset")
        .asset
        .id;
    l.env
        .service
        .execute::<ValuationRecord>(
            actor(),
            TokenProfile::Full,
            ValuationRecordInput {
                account_id: l.account_id,
                asset_id: id,
                date: date("2026-11-30"),
                amount: dec("1000.00"),
                currency: Currency::brl(),
                fx_rate: None,
                source: ValuationSource::Manual,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("pension value");
    id
}

fn pension(id: &str, name: &str, amount: &str) -> Value {
    json!({
        "id": id,
        "type": "SECURITY",
        "subtype": "VGBL",
        "name": name,
        "amount": amount,
        "currencyCode": "BRL",
        "status": "ACTIVE"
    })
}

/// The value the routine wrote for `asset_id` on the reading date, if any.
async fn routine_value(l: &Linked, asset_id: i64) -> Option<Decimal> {
    valuations(&l.env, l.account_id)
        .await
        .into_iter()
        .find(|v| {
            v.asset_id == asset_id
                && v.date == date("2026-12-10")
                && v.source == ValuationSource::Statement
                && !v.is_voided()
        })
        .map(|v| v.amount)
}

/// Section 2.7: the pension already in the account gets the value the institution shows,
/// even without an ISIN. A plan is matched by its name and, when one plan and one
/// investment are left, to each other.
#[tokio::test]
async fn a_pension_already_in_the_account_gets_the_institution_value() {
    // Two plans, matched by name, in the order the institution does not follow.
    let l = linked(false).await;
    let first = pension_plan(&l, "PREVA", "Plano Fictício Alfa VGBL").await;
    let second = pension_plan(&l, "PREVB", "Plano Fictício Beta VGBL").await;
    let mut pluggy = FakePluggy::read_only();
    pluggy.items.insert(ITEM.into(), Ok(item("UPDATED")));
    pluggy.investments.insert(
        ITEM.into(),
        vec![
            stock("0"),
            pension("inv-prev-b", "PLANO FICTICIO BETA VGBL", "2500.10"),
            pension("inv-prev-a", "Plano Fictício Alfa VGBL", "1200.55"),
        ],
    );
    l.env.port.set_pluggy(Some(pluggy));
    run_pluggy_sync(&l.env.service).await.expect("pluggy_sync");
    assert_eq!(routine_value(&l, first).await, Some(dec("1200.55")));
    assert_eq!(routine_value(&l, second).await, Some(dec("2500.10")));

    // One plan and one investment with another name: matched to each other.
    let l = linked(false).await;
    let only = pension_plan(&l, "PREVC", "Previdência da Corretora").await;
    let mut pluggy = FakePluggy::read_only();
    pluggy.items.insert(ITEM.into(), Ok(item("UPDATED")));
    pluggy.investments.insert(
        ITEM.into(),
        vec![pension("inv-prev-c", "VGBL Renda Fictícia", "3100.00")],
    );
    l.env.port.set_pluggy(Some(pluggy));
    let summary = run_pluggy_sync(&l.env.service).await.expect("pluggy_sync");
    assert_eq!(routine_value(&l, only).await, Some(dec("3100.00")));
    assert_eq!(summary["item_runs"][0]["investments_without_asset"], 0);

    // Two plans and two investments with other names: nothing is guessed.
    let l = linked(false).await;
    let a = pension_plan(&l, "PREVD", "Plano D").await;
    let b = pension_plan(&l, "PREVE", "Plano E").await;
    let mut pluggy = FakePluggy::read_only();
    pluggy.items.insert(ITEM.into(), Ok(item("UPDATED")));
    pluggy.investments.insert(
        ITEM.into(),
        vec![
            pension("inv-prev-x", "Plano X", "10.00"),
            pension("inv-prev-y", "Plano Y", "20.00"),
        ],
    );
    l.env.port.set_pluggy(Some(pluggy));
    let summary = run_pluggy_sync(&l.env.service).await.expect("pluggy_sync");
    assert_eq!(routine_value(&l, a).await, None);
    assert_eq!(routine_value(&l, b).await, None);
    assert_eq!(summary["item_runs"][0]["investments_without_asset"], 2);
}

// ============================================================================
// Section 2.12: investments without asset
// ============================================================================

/// Fictitious Pluggy investment ids, in the UUID form `pluggy_investment_link` asks for.
const INV_TREASURY: &str = "7c4f0b6e-0000-4000-8000-0000000000a1";
const INV_BOND: &str = "7c4f0b6e-0000-4000-8000-0000000000a2";
const INV_BOND_2: &str = "7c4f0b6e-0000-4000-8000-0000000000a3";

fn treasury(id: &str, quantity: &str) -> Value {
    json!({
        "id": id,
        "type": "FIXED_INCOME",
        "subtype": "TREASURY",
        "name": "Tesouro IPCA+ 2029",
        "isin": "BRFICTTESO01",
        "issuer": "Tesouro Nacional",
        "issuerCNPJ": "00.000.000/0002-72",
        "quantity": quantity,
        "amount": "9000.00",
        "dueDate": "2029-05-15T00:00:00Z",
        "currencyCode": "BRL",
        "status": "ACTIVE"
    })
}

/// A bank bond the catalog cannot find by its terms, with the given maturity.
fn other_bond(id: &str, due: &str) -> Value {
    json!({
        "id": id,
        "type": "FIXED_INCOME",
        "subtype": "CDB",
        "name": "CDB Banco Fictício Dois",
        "code": "CDBFICT2",
        "issuer": "Banco Fictício Dois S.A.",
        "issuerCNPJ": "00.000.000/0003-53",
        "quantity": "1",
        "amount": "5000.00",
        "dueDate": format!("{due}T00:00:00Z"),
        "rateType": "CDI",
        "rate": "105",
        "currencyCode": "BRL",
        "status": "ACTIVE"
    })
}

/// A treasury bond of the account, imported from the B3 position without terms.
async fn bare_treasury(l: &Linked) -> i64 {
    let mut input = asset_input(AssetKind::Treasury, "TD-IPCA+-2029", json!({}));
    input.name = "Tesouro IPCA+ 2029".to_string();
    let id = l
        .env
        .service
        .execute::<AssetUpsert>(actor(), TokenProfile::Full, input)
        .await
        .expect("treasury")
        .asset
        .id;
    buy(&l.env.service, l.account_id, id, date("2026-11-20"), "2.5").await;
    id
}

fn serve_investments(l: &Linked, investments: Vec<Value>) {
    let mut pluggy = FakePluggy::read_only();
    pluggy.items.insert(ITEM.into(), Ok(item("UPDATED")));
    pluggy.investments.insert(ITEM.into(), investments);
    l.env.port.set_pluggy(Some(pluggy));
}

async fn link(
    l: &Linked,
    links: Value,
    dry_run: bool,
) -> Result<PluggyInvestmentLinkOutput, AppError> {
    let input: PluggyInvestmentLinkInput =
        serde_json::from_value(json!({ "links": links, "dry_run": dry_run })).expect("input");
    l.env
        .service
        .execute::<PluggyInvestmentLink>(actor(), TokenProfile::Full, input)
        .await
}

async fn investment_map(env: &Env) -> BTreeMap<String, i64> {
    env.store
        .with_read(|r| r.get_setting(PLUGGY_INVESTMENT_MAP_SETTING))
        .await
        .unwrap()
        .map(|s| serde_json::from_value(s.value).unwrap())
        .unwrap_or_default()
}

async fn unresolved(l: &Linked) -> Vec<UnresolvedInvestment> {
    let out = l
        .env
        .service
        .execute::<ConnectionList>(actor(), TokenProfile::ReadOnly, ConnectionListInput {})
        .await
        .expect("connection_list");
    let line = out
        .connections
        .iter()
        .find(|c| c.kind == ConnectionKind::Pluggy && c.account_id == Some(l.account_id))
        .expect("pluggy line");
    line.pluggy
        .as_ref()
        .and_then(|p| p.item.as_ref())
        .expect("item")
        .unresolved_investments
        .clone()
}

async fn asset_record(env: &Env, id: i64) -> pfip_domain::Asset {
    env.store
        .with_read(move |r| r.get_asset(id))
        .await
        .unwrap()
        .expect("asset")
}

/// Section 2.12: an investment the catalog does not find is listed without quantity or
/// value, and the asset of its class in the account reads `unresolved_investment` instead of
/// `not_on_chain`, without an alert. Once linked, the next reading matches it and completes
/// the asset with the institution's data.
#[tokio::test]
async fn an_investment_without_asset_is_listed_linked_and_completes_the_catalog() {
    let l = linked(false).await;
    let td = bare_treasury(&l).await;
    serve_investments(&l, vec![cdb("10432.18"), treasury(INV_TREASURY, "2.5")]);
    let summary = run_pluggy_sync(&l.env.service).await.expect("pluggy_sync");
    let run = &summary["item_runs"][0];
    assert_eq!(run["investments_without_asset"], 1);
    assert_eq!(run["statuses"]["unreadable"], 1);
    let text = serde_json::to_string(&summary).unwrap();
    assert!(
        !text.contains(INV_TREASURY),
        "no investment id in the summary"
    );
    assert!(
        !text.contains("Tesouro IPCA+"),
        "no investment name in the summary"
    );

    let list = unresolved(&l).await;
    assert_eq!(list.len(), 1);
    let only = &list[0];
    assert_eq!(only.investment_id, INV_TREASURY);
    assert_eq!(only.kind, AssetKind::Treasury);
    assert_eq!(only.name.as_deref(), Some("Tesouro IPCA+ 2029"));
    assert_eq!(only.isin.as_deref(), Some("BRFICTTESO01"));
    assert_eq!(only.maturity_date.as_deref(), Some("2029-05-15"));
    assert_eq!(only.issuer.as_deref(), Some("Tesouro Nacional"));
    let listed = serde_json::to_string(only).unwrap();
    for leaked in ["quantity", "amount", "9000", "2.5"] {
        assert!(!listed.contains(leaked), "{leaked} leaked into: {listed}");
    }

    let out = wallet_balance(&l, false).await;
    let row = out.accounts[0]
        .assets
        .iter()
        .find(|a| a.asset_id == td)
        .unwrap();
    assert_eq!(row.status, WalletStatus::Unreadable);
    let why = out.accounts[0]
        .unreadable
        .iter()
        .find(|u| u.asset_id == td)
        .expect("unreadable row");
    assert_eq!(why.reason, ChainReadFailure::UnresolvedInvestment);
    assert!(alerts(&l.env, AlertKind::WalletMismatch).await.is_empty());

    // The link, then the next reading.
    let linked_out = link(
        &l,
        json!([{ "investment_id": INV_TREASURY, "asset_id": td }]),
        false,
    )
    .await
    .expect("link");
    assert_eq!(linked_out.changes.len(), 1);
    assert_eq!(linked_out.changes[0].previous_asset_id, None);
    assert!(linked_out.audit_id.is_some());
    let summary = run_pluggy_sync(&l.env.service).await.expect("pluggy_sync");
    let run = &summary["item_runs"][0];
    assert_eq!(run["investments_without_asset"], 0);
    assert_eq!(run["assets_updated"], 1);
    assert!(unresolved(&l).await.is_empty());
    let out = wallet_balance(&l, false).await;
    let row = out.accounts[0]
        .assets
        .iter()
        .find(|a| a.asset_id == td)
        .unwrap();
    assert_eq!(row.status, WalletStatus::Match);

    let asset = asset_record(&l.env, td).await;
    assert_eq!(asset.identifiers["isin"], "BRFICTTESO01");
    assert_eq!(asset.terms["maturity_date"], "2029-05-15");
    assert_eq!(asset.terms["issuer"], "Tesouro Nacional");
    assert_eq!(asset.terms["issuer_cnpj"], "00000000000272");
    assert!(
        asset.terms.get("indexer").is_none(),
        "no indexer for treasury"
    );
    assert_eq!(asset.name, "Tesouro IPCA+ 2029");
    assert_eq!(asset.symbol.as_deref(), Some("TD-IPCA+-2029"));
    let update = l
        .env
        .store
        .with_read(|r| r.list_audit_entries(&Default::default()))
        .await
        .unwrap()
        .into_iter()
        .filter(|a| a.capability == "asset_upsert")
        .max_by_key(|a| a.id)
        .unwrap();
    assert_eq!(update.actor, "system:pluggy_sync");

    // Undone, the terms go back; the institution prevails at the next reading.
    undo(&l.env, update.id).await;
    assert_eq!(asset_record(&l.env, td).await.terms, json!({}));
    run_pluggy_sync(&l.env.service).await.expect("pluggy_sync");
    assert_eq!(
        asset_record(&l.env, td).await.terms["maturity_date"],
        "2029-05-15"
    );
}

/// Section 2.12: an alert opened before the fix stays while the investment has no asset,
/// and closes when the linked asset reads `match`.
#[tokio::test]
async fn a_not_on_chain_alert_stays_while_unresolved_and_closes_after_the_link() {
    let l = linked(false).await;
    let td = bare_treasury(&l).await;
    // The institution does not show the bond: `not_on_chain`, with an alert.
    serve_investments(&l, vec![cdb("10432.18")]);
    run_pluggy_sync(&l.env.service).await.expect("pluggy_sync");
    let open = alerts(&l.env, AlertKind::WalletMismatch).await;
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].data["status"], "not_on_chain");

    // It shows it, without asset: the alert stays as it is.
    serve_investments(&l, vec![cdb("10432.18"), treasury(INV_TREASURY, "2.5")]);
    run_pluggy_sync(&l.env.service).await.expect("pluggy_sync");
    let kept = alerts(&l.env, AlertKind::WalletMismatch).await;
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].status, AlertStatus::Open);
    assert_eq!(kept[0].updated_at, open[0].updated_at);

    // Linked: the asset matches and the alert closes.
    link(
        &l,
        json!([{ "investment_id": INV_TREASURY, "asset_id": td }]),
        false,
    )
    .await
    .expect("link");
    run_pluggy_sync(&l.env.service).await.expect("pluggy_sync");
    let closed = alerts(&l.env, AlertKind::WalletMismatch).await;
    assert_eq!(closed.len(), 1);
    assert_eq!(closed[0].status, AlertStatus::Resolved);
}

/// Section 2.12: the institution completes and corrects the terms of a linked asset; a field
/// two investments of the same asset disagree on stays as it is.
#[tokio::test]
async fn the_institution_completes_and_corrects_the_asset_terms() {
    let l = linked(false).await;
    let mut input = asset_input(AssetKind::BankBond, "CDBFICT2", json!({}));
    input.terms = Some(json!({ "maturity_date": "2029-01-01", "indexer": "CDI", "note": "B3" }));
    let bond = l
        .env
        .service
        .execute::<AssetUpsert>(actor(), TokenProfile::Full, input)
        .await
        .expect("bond")
        .asset
        .id;
    buy(&l.env.service, l.account_id, bond, date("2026-11-20"), "2").await;
    link(
        &l,
        json!([
            { "investment_id": INV_BOND, "asset_id": bond },
            { "investment_id": INV_BOND_2, "asset_id": bond }
        ]),
        false,
    )
    .await
    .expect("link");
    serve_investments(
        &l,
        vec![
            cdb("10432.18"),
            other_bond(INV_BOND, "2030-06-17"),
            other_bond(INV_BOND_2, "2031-06-16"),
        ],
    );
    let summary = run_pluggy_sync(&l.env.service).await.expect("pluggy_sync");
    assert_eq!(summary["item_runs"][0]["assets_updated"], 1);
    let asset = asset_record(&l.env, bond).await;
    assert_eq!(asset.terms["issuer"], "Banco Fictício Dois S.A.");
    assert_eq!(asset.terms["issuer_cnpj"], "00000000000353");
    assert_eq!(asset.terms["indexer"], "CDI");
    assert_eq!(asset.terms["rate"], "1.05");
    assert_eq!(
        asset.terms["maturity_date"], "2029-01-01",
        "the two investments disagree on the maturity"
    );
    assert_eq!(asset.terms["note"], "B3", "other terms stay");

    // The CDB of `linked` already has the institution's terms: nothing to change.
    let first_cdb = asset_record(&l.env, l.cdb).await;
    assert_eq!(first_cdb.terms["rate"], "1.1");

    // One investment left: the institution's maturity prevails.
    serve_investments(
        &l,
        vec![cdb("10432.18"), other_bond(INV_BOND, "2030-06-17")],
    );
    run_pluggy_sync(&l.env.service).await.expect("pluggy_sync");
    assert_eq!(
        asset_record(&l.env, bond).await.terms["maturity_date"],
        "2030-06-17"
    );
}

/// Section 2.12: `pluggy_investment_link` validates the pairs, supports `dry_run` and is
/// undone by `audit_undo`, which restores the map.
#[tokio::test]
async fn pluggy_investment_link_validates_and_audit_undo_restores_the_map() {
    let l = linked(false).await;
    let td = bare_treasury(&l).await;

    for (links, field) in [
        (json!([]), "links"),
        (
            json!([{ "investment_id": "inv-1", "asset_id": td }]),
            "links[0].investment_id",
        ),
        (
            json!([{ "investment_id": INV_TREASURY, "asset_id": 999_999 }]),
            "links[0].asset_id",
        ),
        (
            json!([
                { "investment_id": INV_TREASURY, "asset_id": td },
                { "investment_id": INV_TREASURY.to_uppercase(), "asset_id": l.cdb }
            ]),
            "links[1].investment_id",
        ),
    ] {
        let err = link(&l, links, false).await.expect_err("invalid");
        assert_eq!(err.code, AppErrorCode::ValidationFailed, "{field}");
        assert_eq!(err.field.as_deref(), Some(field));
    }
    let mut closed = asset_input(AssetKind::BankBond, "CDBVENCIDO", json!({}));
    closed.status = Some(pfip_domain::AssetStatus::Inactive);
    let inactive = l
        .env
        .service
        .execute::<AssetUpsert>(actor(), TokenProfile::Full, closed)
        .await
        .expect("inactive")
        .asset
        .id;
    let err = link(
        &l,
        json!([{ "investment_id": INV_TREASURY, "asset_id": inactive }]),
        false,
    )
    .await
    .expect_err("inactive asset");
    assert_eq!(err.field.as_deref(), Some("links[0].asset_id"));

    // dry_run writes nothing.
    let dry = link(
        &l,
        json!([{ "investment_id": INV_TREASURY, "asset_id": td }]),
        true,
    )
    .await
    .expect("dry run");
    assert!(dry.dry_run);
    assert_eq!(dry.changes.len(), 1);
    assert!(investment_map(&l.env).await.is_empty());

    // A link, a second one that replaces it, and one already in the map.
    link(
        &l,
        json!([{ "investment_id": INV_TREASURY.to_uppercase(), "asset_id": td }]),
        false,
    )
    .await
    .expect("first link");
    assert_eq!(investment_map(&l.env).await.get(INV_TREASURY), Some(&td));
    let second = link(
        &l,
        json!([
            { "investment_id": INV_TREASURY, "asset_id": l.cdb },
            { "investment_id": INV_BOND, "asset_id": l.cdb }
        ]),
        false,
    )
    .await
    .expect("second link");
    assert_eq!(second.changes.len(), 2);
    assert_eq!(second.changes[0].previous_asset_id, Some(td));
    let same = link(
        &l,
        json!([{ "investment_id": INV_BOND, "asset_id": l.cdb }]),
        false,
    )
    .await
    .expect("same link");
    assert!(same.changes.is_empty());
    assert_eq!(same.unchanged, 1);

    undo(&l.env, second.audit_id.expect("audit")).await;
    let map = investment_map(&l.env).await;
    assert_eq!(map.get(INV_TREASURY), Some(&td));
    assert!(!map.contains_key(INV_BOND));
}

/// Section 3.2: `pluggy_investment_link` is the one tool of phase 9, a reversible write of
/// the `connections` group, without an HTTP route and without scenarios.
#[test]
fn pluggy_investment_link_is_registered_for_phase_9() {
    use pfip_app::{CapabilityRegistry, Level, Toolset};
    let reg = CapabilityRegistry::current();
    assert_eq!(reg.len(), 84);
    assert_eq!(CapabilityRegistry::phase8().len(), 83);
    let meta = reg.get("pluggy_investment_link").expect("registered");
    assert_eq!(meta.level, Level::Reversible);
    assert_eq!(meta.toolset, Toolset::Connections);
    assert_eq!(meta.phase, 9);
    assert!(!meta.http);
    assert!(!meta.scenario);
    assert!(TokenProfile::Full.allows("pluggy_investment_link", meta.level));
    assert!(!TokenProfile::ReadOnly.allows("pluggy_investment_link", meta.level));
    assert!(meta.description.contains("unresolved_investments"));
    assert!(meta.description.contains("audit_undo"));
}
