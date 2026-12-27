//! Phase 8 `coinbase_sync` tests (`docs/roadmap/especificacoes/fase-8-conexoes-automaticas.md`,
//! sections 2.8 to 2.11 and 5), with the real `coinbase_api` importer and a fake Coinbase:
//!
//! - skipped without the account or the key; a key that can trade or transfer stops the run;
//! - batch in review with `batch_review`, resolved on commit and on discard (and reopened by
//!   undoing the discard);
//! - automatic commit: clean, refused with one warning, allowed with only `skipped_line`, and
//!   undone by `audit_undo`;
//! - a new asset gets the CoinGecko id of a known code, or the `missing_coingecko_id` warning
//!   (section 2.16);
//! - known ids and ids seen in an earlier document are not imported again; a pending
//!   transaction comes back; the reading window starts `overlap_days` before the last entry;
//! - balances recorded on network `coinbase`, compared with the position after the batch.
//!
//! Fictitious symbols (BTCD, ETHD) and identifiers only.

mod phase8_common;

use std::collections::{BTreeMap, BTreeSet};

use base64::Engine as _;
use std::sync::{Arc, Mutex};

use pfip_app::capabilities::audit::{AuditUndo, AuditUndoInput};
use pfip_app::capabilities::connections::{
    ConnectionList, ConnectionListInput, WalletBalanceGet, WalletBalanceGetInput,
};
use pfip_app::capabilities::import::{
    DocumentRegister, DocumentRegisterInput, ImportBatchAddEntries, ImportBatchAddEntriesInput,
    ImportBatchCommit, ImportBatchCommitInput, ImportBatchDiscard, ImportBatchDiscardInput,
    ImportRun, ImportRunInput,
};
use pfip_app::connections::run_coinbase_sync;
use pfip_app::{
    AlertFilter, AlertRecord, AppError, AppErrorCode, CoinbasePermissions, ConnectionPort,
    DocumentFilter, DocumentKind, DocumentWithContent, ImportBatchFilter, ImportBatchRecord,
    ImportBatchStatus, ImporterPort, ImporterRunOutput, StoreExt, TokenProfile,
};
use pfip_domain::{Account, Asset, FxRate, Price};
use pfip_domain::{AccountKind, AlertKind, AlertStatus, AssetKind, InstitutionKind, WalletStatus};
use pfip_ingest::IngestImporterAdapter;
use serde_json::{Value, json};

use phase8_common::*;

/// Thursday 2026-12-10 23:05 UTC, 20:05 in São Paulo.
const RUN_AT: &str = "2026-12-10T23:05:00Z";

struct Coinbase {
    env: Env,
    account_id: i64,
    btc: i64,
}

async fn coinbase(auto_commit: bool) -> Coinbase {
    coinbase_in(env_at(RUN_AT), auto_commit).await
}

async fn coinbase_in(env: Env, auto_commit: bool) -> Coinbase {
    let inst = institution(&env.service, "Coinbase", InstitutionKind::CryptoExchange).await;
    let account_id = account(
        &env.service,
        inst,
        "Coinbase",
        AccountKind::CryptoExchange,
        json!({ "coinbase": { "sync": true, "auto_commit": auto_commit } }),
    )
    .await;
    let btc = asset(&env.service, AssetKind::Crypto, "BTCD", json!({})).await;
    Coinbase {
        env,
        account_id,
        btc,
    }
}

fn btc_account(balance: &str) -> Value {
    json!({
        "id": "acc-btcd",
        "type": "wallet",
        "currency": { "code": "BTCD", "type": "crypto" },
        "balance": { "amount": balance, "currency": "BTCD" }
    })
}

fn tx(id: &str, kind: &str, status: &str, amount: &str, created_at: &str) -> Value {
    json!({
        "id": id,
        "type": kind,
        "status": status,
        "amount": { "amount": amount, "currency": "BTCD" },
        "native_amount": { "amount": "1000.00", "currency": "BRL" },
        "created_at": created_at
    })
}

fn buy_tx(id: &str, amount: &str) -> Value {
    tx(id, "buy", "completed", amount, "2026-12-09T12:00:00Z")
}

fn set_coinbase(env: &Env, balance: &str, transactions: Vec<Value>) {
    env.port.set_coinbase(Some(FakeCoinbase::read_only(
        vec![btc_account(balance)],
        BTreeMap::from([("acc-btcd".to_string(), transactions)]),
    )));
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

async fn connection_documents(env: &Env, account_id: i64) -> usize {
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
        .len()
}

async fn btc_position(env: &Env, account_id: i64, asset_id: i64) -> rust_decimal::Decimal {
    env.store
        .with_read(move |r| {
            Ok(r.list_positions()?
                .into_iter()
                .find(|p| p.account_id == account_id && p.asset_id == asset_id)
                .map(|p| p.quantity.value())
                .unwrap_or_default())
        })
        .await
        .unwrap()
}

// ============================================================================
// Skips and the permission check
// ============================================================================

#[tokio::test]
async fn coinbase_sync_is_skipped_without_account_or_key() {
    let env = env_at(RUN_AT);
    set_coinbase(&env, "0", Vec::new());
    let summary = run_coinbase_sync(&env.service).await.expect("skipped");
    assert_eq!(summary["skipped"], true);
    assert!(
        summary["reason"]
            .as_str()
            .unwrap()
            .contains("coinbase.sync")
    );

    let c = coinbase(false).await;
    let summary = run_coinbase_sync(&c.env.service).await.expect("skipped");
    assert_eq!(summary["skipped"], true);
    assert!(
        summary["reason"]
            .as_str()
            .unwrap()
            .contains("pfip connect coinbase")
    );
    assert!(c.env.port.coinbase_calls().is_empty());
}

#[tokio::test]
async fn coinbase_sync_with_two_flagged_accounts_is_a_validation_error() {
    let c = coinbase(false).await;
    let inst = institution(
        &c.env.service,
        "Coinbase 2",
        InstitutionKind::CryptoExchange,
    )
    .await;
    account(
        &c.env.service,
        inst,
        "Coinbase 2",
        AccountKind::CryptoExchange,
        json!({ "coinbase": { "sync": true } }),
    )
    .await;
    set_coinbase(&c.env, "0", Vec::new());
    let err = run_coinbase_sync(&c.env.service).await.unwrap_err();
    assert_eq!(err.code, AppErrorCode::ValidationFailed);
    assert!(c.env.port.coinbase_calls().is_empty());
}

#[tokio::test]
async fn coinbase_sync_refuses_a_key_that_can_trade_and_stores_the_check() {
    let c = coinbase(false).await;
    set_coinbase(&c.env, "0.5", vec![buy_tx("tx-1", "0.5")]);
    c.env.port.with_coinbase(|cb| {
        cb.permissions = Ok(CoinbasePermissions {
            can_view: true,
            can_trade: true,
            can_transfer: false,
        })
    });
    let err = run_coinbase_sync(&c.env.service).await.unwrap_err();
    assert_eq!(err.code, AppErrorCode::NotSupported, "not retried");
    assert!(err.hint.unwrap().contains("View"));
    assert_eq!(c.env.port.coinbase_calls(), vec!["permissions"]);
    assert_eq!(connection_documents(&c.env, c.account_id).await, 0);

    let setting = c
        .env
        .store
        .with_read(|r| r.get_setting("coinbase_key_permissions"))
        .await
        .unwrap()
        .expect("permissions stored");
    assert_eq!(setting.value["can_trade"], true);
    assert_eq!(setting.value["can_transfer"], false);
    assert_eq!(setting.value["checked_at"], RUN_AT);

    // connection_list shows the stored check.
    let out = c
        .env
        .service
        .execute::<ConnectionList>(actor(), TokenProfile::ReadOnly, ConnectionListInput {})
        .await
        .unwrap();
    // The fake Alchemy key also lists the wallet, without account (section 2.16).
    let entry = out
        .connections
        .iter()
        .find(|c| c.kind == pfip_app::capabilities::connections::ConnectionKind::Coinbase)
        .expect("the Coinbase connection");
    assert_eq!(entry.account_id, Some(c.account_id));
    assert!(entry.permissions.as_ref().unwrap().can_trade);
    assert_eq!(entry.auto_commit, Some(false));
}

#[tokio::test]
async fn coinbase_call_failure_is_an_error_without_document() {
    let c = coinbase(false).await;
    set_coinbase(&c.env, "0.5", vec![buy_tx("tx-1", "0.5")]);
    c.env.port.with_coinbase(|cb| {
        cb.transactions_error = Some(AppError::internal(
            "coinbase-transient",
            "A Coinbase respondeu HTTP 503 ao consultar transações.",
        ))
    });
    let err = run_coinbase_sync(&c.env.service).await.unwrap_err();
    assert_eq!(err.code, AppErrorCode::Internal, "retried by the scheduler");
    assert_eq!(connection_documents(&c.env, c.account_id).await, 0);
    assert!(batches(&c.env).await.is_empty());
}

// ============================================================================
// Batch in review
// ============================================================================

#[tokio::test]
async fn batch_in_review_opens_batch_review_resolved_on_discard_and_reopened_by_undo() {
    let c = coinbase(false).await;
    set_coinbase(&c.env, "0.5", vec![buy_tx("tx-1", "0.5")]);
    let summary = run_coinbase_sync(&c.env.service)
        .await
        .expect("coinbase_sync");
    assert_eq!(summary["new_transactions"], 1);
    assert_eq!(summary["auto_committed"], false);
    assert_eq!(summary["since"], Value::Null, "no entry yet: whole history");
    assert_no_address(&summary.to_string());
    assert!(!summary.to_string().contains("tx-1"), "no transaction id");

    let batch = batches(&c.env).await.pop().expect("batch");
    assert_eq!(batch.created_by, "system:coinbase_sync");
    assert_eq!(batch.importer.as_deref(), Some("coinbase_api"));
    assert_eq!(summary["batch_id"], batch.id);
    assert_eq!(connection_documents(&c.env, c.account_id).await, 1);

    let review = alerts(&c.env, AlertKind::BatchReview).await;
    assert_eq!(review.len(), 1);
    assert_eq!(review[0].group_key, format!("batch_review:{}", batch.id));
    assert_eq!(review[0].status, AlertStatus::Open);
    assert_eq!(review[0].created_by, "system:coinbase_sync");
    assert_eq!(review[0].data["entries"], 1);

    // The balance read matches the position after the batch: no mismatch.
    assert!(alerts(&c.env, AlertKind::WalletMismatch).await.is_empty());
    let readings = c
        .env
        .store
        .with_read(|r| r.latest_wallet_readings(None))
        .await
        .unwrap();
    assert_eq!(readings.len(), 1);
    assert_eq!(readings[0].network, "coinbase");
    assert_eq!(readings[0].asset_id, c.btc);
    assert_eq!(readings[0].quantity, dec("0.5"));

    // A second run finds nothing new and leaves the alert alone.
    let summary = run_coinbase_sync(&c.env.service).await.expect("second run");
    assert_eq!(summary["new_transactions"], 0);
    assert_eq!(summary["document_id"], Value::Null);
    assert_eq!(alerts(&c.env, AlertKind::BatchReview).await.len(), 1);
    assert_eq!(connection_documents(&c.env, c.account_id).await, 1);

    // Discarding resolves the alert; undoing the discard reopens it.
    let discard = c
        .env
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
    assert_eq!(discard.batch.status, ImportBatchStatus::Discarded);
    let review = alerts(&c.env, AlertKind::BatchReview).await;
    assert_eq!(review[0].status, AlertStatus::Resolved);

    let audit_id = c
        .env
        .store
        .with_read(|r| r.list_audit_entries(&Default::default()))
        .await
        .unwrap()
        .into_iter()
        .filter(|a| a.capability == "import_batch_discard")
        .map(|a| a.id)
        .max()
        .unwrap();
    let undo = c
        .env
        .service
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
        .expect("undo discard");
    assert!(undo.restored_summary.contains("voltou a ficar aberto"));
    let review = alerts(&c.env, AlertKind::BatchReview).await;
    assert_eq!(review[0].status, AlertStatus::Open);
}

#[tokio::test]
async fn committing_the_batch_resolves_batch_review() {
    let c = coinbase(false).await;
    set_coinbase(&c.env, "0.5", vec![buy_tx("tx-1", "0.5")]);
    run_coinbase_sync(&c.env.service)
        .await
        .expect("coinbase_sync");
    let batch = batches(&c.env).await.pop().unwrap();
    c.env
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
    let review = alerts(&c.env, AlertKind::BatchReview).await;
    assert_eq!(review.len(), 1);
    assert_eq!(review[0].status, AlertStatus::Resolved);
}

#[tokio::test]
async fn balance_different_from_the_position_after_the_batch_opens_wallet_mismatch() {
    let c = coinbase(false).await;
    // The account says 0.7, but the only transaction brings 0.5.
    set_coinbase(&c.env, "0.7", vec![buy_tx("tx-1", "0.5")]);
    run_coinbase_sync(&c.env.service)
        .await
        .expect("coinbase_sync");
    let mismatch = alerts(&c.env, AlertKind::WalletMismatch).await;
    assert_eq!(mismatch.len(), 1);
    assert_eq!(
        mismatch[0].group_key,
        format!("wallet_mismatch:{}:{}", c.account_id, c.btc)
    );
    assert_eq!(mismatch[0].created_by, "system:coinbase_sync");

    // wallet_balance_get compares the stored balance with the same basis: the position
    // after the batch in review.
    let out = c
        .env
        .service
        .execute::<WalletBalanceGet>(
            actor(),
            TokenProfile::ReadOnly,
            WalletBalanceGetInput::default(),
        )
        .await
        .unwrap();
    let account = &out.accounts[0];
    assert_eq!(account.account_id, c.account_id);
    let btc = &account.assets[0];
    assert_eq!(btc.status, WalletStatus::Mismatch);
    assert_eq!(btc.chain_quantity, Some(dec("0.7")));
    assert_eq!(btc.ledger_quantity, dec("0.5"));
    assert_eq!(btc.difference, Some(dec("0.2")));
    assert_eq!(btc.networks[0].network, "coinbase");
}

async fn stored_btc_view(c: &Coinbase) -> pfip_app::capabilities::connections::WalletAssetBalance {
    let out = c
        .env
        .service
        .execute::<WalletBalanceGet>(
            actor(),
            TokenProfile::ReadOnly,
            WalletBalanceGetInput {
                account_id: Some(c.account_id),
                refresh: false,
            },
        )
        .await
        .expect("wallet_balance_get");
    out.accounts[0]
        .assets
        .iter()
        .find(|a| a.asset_id == c.btc)
        .cloned()
        .expect("BTCD")
}

#[tokio::test]
async fn wallet_balance_get_uses_the_basis_of_the_routine_for_a_batch_in_review() {
    let c = coinbase(false).await;
    set_coinbase(&c.env, "0.5", vec![buy_tx("tx-1", "0.5")]);
    run_coinbase_sync(&c.env.service)
        .await
        .expect("coinbase_sync");
    // The routine raised no alert, and the screen agrees: match against the batch.
    assert!(alerts(&c.env, AlertKind::WalletMismatch).await.is_empty());
    let btc = stored_btc_view(&c).await;
    assert_eq!(btc.status, WalletStatus::Match);
    assert_eq!(btc.ledger_quantity, dec("0.5"));
    assert_eq!(btc.difference, Some(dec("0")));

    // Refresh compares with the same basis.
    let refreshed = c
        .env
        .service
        .execute::<WalletBalanceGet>(
            actor(),
            TokenProfile::ReadOnly,
            WalletBalanceGetInput {
                account_id: Some(c.account_id),
                refresh: true,
            },
        )
        .await
        .expect("refresh");
    assert_eq!(refreshed.accounts[0].assets[0].status, WalletStatus::Match);

    // Without the batch in review, the basis is the ledger again.
    let batch = batches(&c.env).await.pop().unwrap();
    discard(&c.env, batch.id).await;
    let btc = stored_btc_view(&c).await;
    assert_eq!(btc.status, WalletStatus::NotInLedger);
    assert_eq!(btc.ledger_quantity, dec("0"));
}

// ============================================================================
// Automatic commit
// ============================================================================

#[tokio::test]
async fn clean_batch_is_committed_automatically_and_undone_by_audit_undo() {
    let c = coinbase(true).await;
    set_coinbase(&c.env, "0.5", vec![buy_tx("tx-1", "0.5")]);
    let summary = run_coinbase_sync(&c.env.service)
        .await
        .expect("coinbase_sync");
    assert_eq!(summary["auto_committed"], true, "{summary}");
    assert_eq!(summary["batch_status"], "committed");
    assert!(alerts(&c.env, AlertKind::BatchReview).await.is_empty());
    assert!(alerts(&c.env, AlertKind::WalletMismatch).await.is_empty());
    assert_eq!(btc_position(&c.env, c.account_id, c.btc).await, dec("0.5"));

    let audits = c
        .env
        .store
        .with_read(|r| r.list_audit_entries(&Default::default()))
        .await
        .unwrap();
    let commit = audits
        .iter()
        .find(|a| a.capability == "import_batch_commit")
        .expect("commit audited");
    assert_eq!(commit.actor, "system:coinbase_sync");
    assert!(
        audits
            .iter()
            .filter(|a| a.capability == "document_register" || a.capability == "import_run")
            .all(|a| a.actor == "system:coinbase_sync")
    );

    c.env
        .service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: commit.id,
                confirm: true,
                reason: Some("Teste".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("undo the automatic commit");
    assert_eq!(btc_position(&c.env, c.account_id, c.btc).await, dec("0"));
}

#[tokio::test]
async fn automatic_commit_is_allowed_with_only_skipped_lines() {
    let c = coinbase(true).await;
    set_coinbase(
        &c.env,
        "0.5",
        vec![
            tx("tx-2", "buy", "pending", "0.1", "2026-12-10T22:00:00Z"),
            buy_tx("tx-1", "0.5"),
        ],
    );
    let summary = run_coinbase_sync(&c.env.service)
        .await
        .expect("coinbase_sync");
    assert_eq!(summary["auto_committed"], true, "{summary}");
    let batch = batches(&c.env).await.pop().unwrap();
    let codes: Vec<&str> = batch
        .validation
        .warnings
        .iter()
        .map(|w| w.code.as_str())
        .collect();
    assert_eq!(codes, vec!["skipped_line"]);
}

#[tokio::test]
async fn automatic_commit_is_refused_with_one_warning() {
    let c = coinbase(true).await;
    set_coinbase(
        &c.env,
        "0.5",
        vec![
            tx(
                "tx-9",
                "mystery_type",
                "completed",
                "0.1",
                "2026-12-09T13:00:00Z",
            ),
            buy_tx("tx-1", "0.5"),
        ],
    );
    let summary = run_coinbase_sync(&c.env.service)
        .await
        .expect("coinbase_sync");
    assert_eq!(summary["auto_committed"], false);
    let batch = batches(&c.env).await.pop().unwrap();
    assert_ne!(batch.status, ImportBatchStatus::Committed);
    assert!(
        batch
            .validation
            .warnings
            .iter()
            .any(|w| w.code == "unparsed_line")
    );
    let review = alerts(&c.env, AlertKind::BatchReview).await;
    assert_eq!(review.len(), 1);
    assert!(review[0].data["warnings"].as_u64().unwrap() >= 1);
    assert_eq!(btc_position(&c.env, c.account_id, c.btc).await, dec("0"));
}

/// One Coinbase account of `code` holding `balance`, with one buy of that quantity.
fn set_coinbase_with_buy_of(env: &Env, code: &str, balance: &str) {
    let account_id = format!("acc-{}", code.to_ascii_lowercase());
    env.port.set_coinbase(Some(FakeCoinbase::read_only(
        vec![json!({
            "id": account_id,
            "type": "wallet",
            "currency": { "code": code, "type": "crypto" },
            "balance": { "amount": balance, "currency": code }
        })],
        BTreeMap::from([(
            account_id,
            vec![json!({
                "id": format!("tx-{code}"),
                "type": "buy",
                "status": "completed",
                "amount": { "amount": balance, "currency": code },
                "native_amount": { "amount": "1000.00", "currency": "BRL" },
                "created_at": "2026-12-09T12:00:00Z"
            })],
        )]),
    )));
}

fn warning_codes(batch: &ImportBatchRecord) -> Vec<&str> {
    batch
        .validation
        .warnings
        .iter()
        .map(|w| w.code.as_str())
        .collect()
}

/// Section 2.16: a new asset of a known code gets its CoinGecko id, and the batch stays clean.
#[tokio::test]
async fn new_asset_of_a_known_code_gets_the_coingecko_id_and_is_committed_automatically() {
    let c = coinbase(true).await;
    set_coinbase_with_buy_of(&c.env, "SOL", "2");
    let summary = run_coinbase_sync(&c.env.service)
        .await
        .expect("coinbase_sync");
    assert_eq!(summary["auto_committed"], true, "{summary}");
    let batch = batches(&c.env).await.pop().unwrap();
    assert!(warning_codes(&batch).is_empty(), "{:?}", batch.validation);

    let sol = c
        .env
        .store
        .with_read(|r| r.get_asset_by_kind_symbol(AssetKind::Crypto, "SOL"))
        .await
        .unwrap()
        .expect("SOL created by the commit");
    assert_eq!(sol.identifiers["coingecko_id"], "solana");
}

/// Section 2.16: an unknown code warns with `missing_coingecko_id`, which keeps the batch in
/// review; the warning goes away when the asset comes back with the id.
#[tokio::test]
async fn new_asset_without_coingecko_id_warns_and_blocks_the_automatic_commit() {
    let c = coinbase(true).await;
    set_coinbase_with_buy_of(&c.env, "ADAD", "3");
    let summary = run_coinbase_sync(&c.env.service)
        .await
        .expect("coinbase_sync");
    assert_eq!(summary["auto_committed"], false, "{summary}");
    let batch = batches(&c.env).await.pop().unwrap();
    assert_ne!(batch.status, ImportBatchStatus::Committed);
    assert_eq!(warning_codes(&batch), vec!["missing_coingecko_id"]);
    let warning = &batch.validation.warnings[0];
    assert!(warning.message.contains("ADAD"), "{}", warning.message);
    assert_eq!(warning.field.as_deref(), Some("new_assets"));
    assert_eq!(alerts(&c.env, AlertKind::BatchReview).await.len(), 1);

    let mut proposed = batch.new_assets[0].clone();
    assert_eq!(proposed.identifiers, json!({}));
    proposed.identifiers = json!({ "coingecko_id": "adad-demo" });
    let out = c
        .env
        .service
        .execute::<ImportBatchAddEntries>(
            actor(),
            TokenProfile::Full,
            ImportBatchAddEntriesInput {
                batch_id: batch.id,
                entries: Vec::new(),
                new_assets: vec![proposed],
                declared_positions: Vec::new(),
                exclude_entry_ids: Vec::new(),
                include_duplicate_ids: Vec::new(),
                answers: Vec::new(),
                companion_batch_ids: Vec::new(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("the AI sends the asset with the id");
    assert!(
        warning_codes(&out.batch).is_empty(),
        "{:?}",
        out.batch.validation.warnings
    );
}

/// Section 2.16: a dollar entry older than the stored PTAX is blocked, and the blocker says the
/// `price_refresh` call that brings the missing PTAX, 7 days before the entry.
#[tokio::test]
async fn dollar_entry_without_ptax_is_blocked_with_the_price_refresh_call() {
    let c = coinbase(true).await;
    let mut buy = buy_tx("tx-usd", "0.5");
    buy["created_at"] = json!("2026-03-02T12:00:00Z");
    buy["native_amount"] = json!({ "amount": "200.00", "currency": "USD" });
    set_coinbase(&c.env, "0.5", vec![buy]);
    let summary = run_coinbase_sync(&c.env.service)
        .await
        .expect("coinbase_sync");
    assert_eq!(summary["auto_committed"], false, "{summary}");

    let batch = batches(&c.env).await.pop().unwrap();
    let blocker = batch
        .validation
        .blockers
        .iter()
        .find(|b| b.code == "missing_fx_rate")
        .expect("missing_fx_rate");
    // 2026-03-02 − 7 days = 2026-02-23.
    assert!(
        blocker.message.contains("`price_refresh`")
            && blocker.message.contains("`fx_from: \"2026-02-23\"`"),
        "{}",
        blocker.message
    );
}

// ============================================================================
// What is new
// ============================================================================

#[tokio::test]
async fn known_and_seen_ids_are_not_imported_again_and_pending_comes_back() {
    let c = coinbase(true).await;
    let pending = tx("tx-2", "buy", "pending", "0.1", "2026-12-10T22:00:00Z");
    let canceled = tx("tx-3", "buy", "canceled", "0.2", "2026-12-08T10:00:00Z");
    set_coinbase(
        &c.env,
        "0.5",
        vec![pending.clone(), buy_tx("tx-1", "0.5"), canceled.clone()],
    );
    let first = run_coinbase_sync(&c.env.service).await.expect("first run");
    assert_eq!(first["new_transactions"], 3);
    assert_eq!(first["auto_committed"], true, "{first}");
    assert_eq!(
        c.env.port.coinbase_calls().last().unwrap(),
        "transactions:acc-btcd:-",
        "whole history on the first run"
    );

    // Second run: tx-1 is in the ledger, tx-3 came canceled in the first document; only the
    // pending tx-2 is new, and it is skipped by rule: a document, no batch.
    let second = run_coinbase_sync(&c.env.service).await.expect("second run");
    assert_eq!(second["transactions_read"], 3);
    assert_eq!(second["new_transactions"], 1);
    assert_eq!(second["skipped_only"], true);
    assert_eq!(second["batch_id"], Value::Null);
    assert_eq!(connection_documents(&c.env, c.account_id).await, 2);
    assert_eq!(batches(&c.env).await.len(), 1);
    // The window starts `overlap_days` (7) before the last entry (2026-12-09).
    assert_eq!(second["since"], "2026-12-02");
    assert_eq!(
        c.env.port.coinbase_calls().last().unwrap(),
        "transactions:acc-btcd:2026-12-02"
    );

    // Third run: tx-2 is completed now and comes in.
    c.env.port.with_coinbase(|cb| {
        cb.accounts = Ok(vec![btc_account("0.6")]);
        cb.transactions.insert(
            "acc-btcd".into(),
            vec![
                tx("tx-2", "buy", "completed", "0.1", "2026-12-10T22:00:00Z"),
                buy_tx("tx-1", "0.5"),
                canceled,
            ],
        );
    });
    let third = run_coinbase_sync(&c.env.service).await.expect("third run");
    assert_eq!(third["new_transactions"], 1);
    assert_eq!(third["auto_committed"], true, "{third}");
    assert_eq!(btc_position(&c.env, c.account_id, c.btc).await, dec("0.6"));
    assert!(alerts(&c.env, AlertKind::WalletMismatch).await.is_empty());
}

#[tokio::test]
async fn ids_of_a_batch_in_review_are_known() {
    let c = coinbase(false).await;
    set_coinbase(&c.env, "0.5", vec![buy_tx("tx-1", "0.5")]);
    run_coinbase_sync(&c.env.service).await.expect("first run");
    let second = run_coinbase_sync(&c.env.service).await.expect("second run");
    assert_eq!(second["new_transactions"], 0);
    assert_eq!(batches(&c.env).await.len(), 1);
}

// ============================================================================
// Recovery of a failed import_run
// ============================================================================

/// The real importers, except that the next `failures` parses of a registered document fail.
/// `coinbase_sync` dry-parses an unregistered copy (id 0), which always goes through.
struct FailingImportRun {
    inner: IngestImporterAdapter,
    failures: Mutex<usize>,
}

impl ImporterPort for FailingImportRun {
    fn recognize_importer(&self, filename: &str, mime: &str, content: &[u8]) -> Option<String> {
        self.inner.recognize_importer(filename, mime, content)
    }

    fn extract_text(&self, filename: &str, mime: &str, content: &[u8]) -> Option<String> {
        self.inner.extract_text(filename, mime, content)
    }

    fn run_importer(
        &self,
        importer_name: Option<&str>,
        doc: &DocumentWithContent,
        accounts: &[Account],
        assets: &[Asset],
        institution_map: &BTreeMap<String, i64>,
        prices: &[Price],
        fx_rates: &[FxRate],
    ) -> Result<ImporterRunOutput, AppError> {
        let fail = doc.record.id != 0 && {
            let mut left = self.failures.lock().unwrap();
            let fail = *left > 0;
            *left = left.saturating_sub(1);
            fail
        };
        if fail {
            return Err(AppError::internal(
                "test-import-failure",
                "Falha simulada do importador.",
            ));
        }
        self.inner.run_importer(
            importer_name,
            doc,
            accounts,
            assets,
            institution_map,
            prices,
            fx_rates,
        )
    }
}

fn document_transaction_ids(content: &[u8]) -> BTreeSet<String> {
    let doc: Value = serde_json::from_slice(content).expect("document JSON");
    doc["transactions"]
        .as_array()
        .expect("transactions")
        .iter()
        .map(|item| item["transaction"]["id"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn failed_import_run_is_recovered_by_the_next_run_and_skipped_ones_stay_filtered() {
    let importer = Arc::new(FailingImportRun {
        inner: IngestImporterAdapter::new(),
        failures: Mutex::new(1),
    });
    let c = coinbase_in(env_with_importer(RUN_AT, importer), false).await;
    set_coinbase(
        &c.env,
        "0.5",
        vec![
            buy_tx("tx-1", "0.5"),
            tx("tx-3", "buy", "canceled", "0.2", "2026-12-08T10:00:00Z"),
        ],
    );

    // First run: the document is written, the importer fails, no batch.
    let err = run_coinbase_sync(&c.env.service).await.unwrap_err();
    assert_eq!(err.code, AppErrorCode::Internal, "retried by the scheduler");
    let documents = c
        .env
        .store
        .with_read(|r| {
            r.list_documents(&DocumentFilter {
                kind: Some(DocumentKind::ConnectionData),
                ..DocumentFilter::default()
            })
        })
        .await
        .unwrap();
    assert_eq!(documents.len(), 1);
    let first_doc = documents[0].id;
    assert!(err.message.contains(&format!("documento {first_doc}")));
    assert!(!err.message.contains("import_run"), "no manual step");
    assert!(!err.message.contains("tx-1"));
    assert!(batches(&c.env).await.is_empty());

    // Second run: tx-1 produces an entry and is not in any entry or live batch: it comes in
    // again, although it came completed in the first document. tx-3 (canceled, no entry)
    // stays filtered.
    let summary = run_coinbase_sync(&c.env.service).await.expect("second run");
    assert_eq!(summary["transactions_read"], 2);
    assert_eq!(summary["new_transactions"], 1);
    let batch = batches(&c.env).await.pop().expect("batch created");
    assert_eq!(summary["batch_entries"], 1);
    let lines = c
        .env
        .store
        .with_read(move |r| r.list_import_entries(batch.id))
        .await
        .unwrap();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].payload["external_id"], "tx-1");
    let second_doc = summary["document_id"].as_i64().expect("second document");
    assert_ne!(second_doc, first_doc);
    let content = c
        .env
        .store
        .with_read(move |r| r.get_document_with_content(second_doc))
        .await
        .unwrap()
        .expect("document")
        .content;
    assert_eq!(
        document_transaction_ids(&content),
        BTreeSet::from(["tx-1".to_string()])
    );

    // Third run: tx-1 is a line of the live batch now; nothing is new.
    let third = run_coinbase_sync(&c.env.service).await.expect("third run");
    assert_eq!(third["new_transactions"], 0);
    assert_eq!(batches(&c.env).await.len(), 1);
}

// ============================================================================
// Discarded batches
// ============================================================================

async fn discard(env: &Env, batch_id: i64) {
    env.service
        .execute::<ImportBatchDiscard>(
            actor(),
            TokenProfile::Full,
            ImportBatchDiscardInput {
                batch_id,
                confirm: true,
                reason: Some("Teste".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("discard");
}

#[tokio::test]
async fn transactions_of_a_discarded_routine_batch_do_not_come_back() {
    let c = coinbase(false).await;
    set_coinbase(&c.env, "0.5", vec![buy_tx("tx-1", "0.5")]);
    run_coinbase_sync(&c.env.service).await.expect("first run");
    let batch = batches(&c.env).await.pop().expect("batch");
    discard(&c.env, batch.id).await;

    // No committed entry: the whole history is read again, tx-1 included.
    let second = run_coinbase_sync(&c.env.service).await.expect("second run");
    assert_eq!(second["since"], Value::Null);
    assert_eq!(
        c.env.port.coinbase_calls().last().unwrap(),
        "transactions:acc-btcd:-"
    );
    assert_eq!(second["transactions_read"], 1);
    assert_eq!(second["new_transactions"], 0);
    assert_eq!(second["document_id"], Value::Null);
    assert_eq!(batches(&c.env).await.len(), 1);
    assert_eq!(connection_documents(&c.env, c.account_id).await, 1);
    let review = alerts(&c.env, AlertKind::BatchReview).await;
    assert_eq!(review.len(), 1);
    assert_eq!(review[0].status, AlertStatus::Resolved);

    // Undoing the discard makes the batch live again: still known, still one batch.
    let audit_id = c
        .env
        .store
        .with_read(|r| r.list_audit_entries(&Default::default()))
        .await
        .unwrap()
        .into_iter()
        .filter(|a| a.capability == "import_batch_discard")
        .map(|a| a.id)
        .max()
        .unwrap();
    c.env
        .service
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
        .expect("undo discard");
    let third = run_coinbase_sync(&c.env.service).await.expect("third run");
    assert_eq!(third["new_transactions"], 0);
    assert_eq!(batches(&c.env).await.len(), 1);
    let review = alerts(&c.env, AlertKind::BatchReview).await;
    assert_eq!(review.len(), 1);
    assert_eq!(review[0].status, AlertStatus::Open);
}

#[tokio::test]
async fn a_discarded_batch_of_a_manual_import_does_not_hide_transactions() {
    let c = coinbase(false).await;
    // The person imports the same Coinbase document by hand, then discards that batch.
    let read_at: jiff::Timestamp = "2026-12-10T12:00:00Z".parse().unwrap();
    let doc = c.env.port.coinbase_snapshot(
        read_at,
        vec![btc_account("0.5")],
        vec![("acc-btcd".to_string(), buy_tx("tx-1", "0.5"))],
    );
    let content = serde_json::to_vec(&doc).unwrap();
    let registered = c
        .env
        .service
        .execute::<DocumentRegister>(
            actor(),
            TokenProfile::Full,
            DocumentRegisterInput {
                content_base64: Some(base64::engine::general_purpose::STANDARD.encode(&content)),
                filename: Some("coinbase-manual.json".into()),
                mime: Some("application/json".into()),
                kind: Some(DocumentKind::TradeStatement),
                account_id: Some(c.account_id),
                ..DocumentRegisterInput::default()
            },
        )
        .await
        .expect("document_register");
    let run = c
        .env
        .service
        .execute::<ImportRun>(
            actor(),
            TokenProfile::Full,
            ImportRunInput {
                document_id: registered.document.id,
                importer: Some("coinbase_api".into()),
                institution_map: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("import_run");
    assert_ne!(run.batch.created_by, "system:coinbase_sync");
    discard(&c.env, run.batch.id).await;

    set_coinbase(&c.env, "0.5", vec![buy_tx("tx-1", "0.5")]);
    let summary = run_coinbase_sync(&c.env.service)
        .await
        .expect("coinbase_sync");
    assert_eq!(summary["new_transactions"], 1);
    let routine_batch = batches(&c.env)
        .await
        .into_iter()
        .find(|b| b.id != run.batch.id);
    assert_eq!(
        routine_batch.expect("routine batch").created_by,
        "system:coinbase_sync"
    );
}
