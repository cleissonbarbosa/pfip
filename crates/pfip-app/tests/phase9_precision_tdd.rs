//! Phase 9 section 2.14 tests (`docs/roadmap/especificacoes/fase-9-open-finance.md`): the
//! quantity an institution reports is compared within the precision of the side with fewer
//! decimal places, and a finer quantity of the institution prevails through an `adjustment`
//! the person reviews.
//!
//! - finer institution: `match`, one `adjustment` in a batch of the routine with the declared
//!   position, nothing proposed again while it is in review, and the ledger takes the
//!   institution's quantity once committed;
//! - a discarded adjustment does not come back while the quantity read stays the same;
//! - coarser institution: `match`, no adjustment, and the bond gets its declared value;
//! - a real difference stays `mismatch`;
//! - with a batch of the reading in review, the adjustment joins it, and the rounding of a
//!   declared position of the `pluggy_api` batch blocks nothing.
//!
//! Fictitious item ids, ISINs, CNPJs and amounts only.

mod phase8_common;

use std::collections::BTreeMap;

use pfip_app::capabilities::account::AccountUpsert;
use pfip_app::capabilities::asset::AssetUpsert;
use pfip_app::capabilities::connections::{WalletBalanceGet, WalletBalanceGetInput};
use pfip_app::capabilities::import::{
    ImportBatchCommit, ImportBatchCommitInput, ImportBatchDiscard, ImportBatchDiscardInput,
};
use pfip_app::pluggy_sync::run_pluggy_sync;
use pfip_app::{
    AlertFilter, AlertRecord, ImportBatchFilter, ImportBatchRecord, ImportBatchStatus,
    ImportEntryRecord, StoreExt, TokenProfile, ValuationFilter,
};
use pfip_domain::{
    AccountKind, AlertKind, AlertStatus, AssetKind, InstitutionKind, Jurisdiction, WalletStatus,
};
use rust_decimal::Decimal;
use serde_json::{Value, json};

use phase8_common::*;

/// Thursday 2026-12-10 23:15 UTC, 20:15 in São Paulo.
const RUN_AT: &str = "2026-12-10T23:15:00Z";
/// When the Meu Pluggy last refreshed the item: 09:00 in São Paulo, the reading date.
const UPDATED_AT: &str = "2026-12-10T12:00:00Z";
const ITEM: &str = "7c4f0b6e-0000-4000-8000-0000000000a1";
const TD_ISIN: &str = "BRFICTTESO01";
const NOTE: &str = "Quantidade ajustada à precisão informada pelo Open Finance";

struct Fixture {
    env: Env,
    account_id: i64,
    td: i64,
    cdb: i64,
}

fn date(raw: &str) -> jiff::civil::Date {
    raw.parse().expect("date")
}

/// An account linked to [`ITEM`], with a treasury bond (found by its ISIN) and a CDB (found by
/// its terms) bought before `since` in the given quantities.
async fn fixture(td_qty: &str, cdb_qty: &str) -> Fixture {
    let env = env_at(RUN_AT);
    let inst = institution(&env.service, "Banco Fictício", InstitutionKind::Broker).await;
    let mut input = account_input(
        inst,
        "Banco Fictício",
        AccountKind::Brokerage,
        json!({ "pluggy": { "item_id": ITEM, "since": "2026-12-01", "auto_commit": false } }),
    );
    input.jurisdiction = Jurisdiction::Br;
    let account_id = env
        .service
        .execute::<AccountUpsert>(actor(), TokenProfile::Full, input)
        .await
        .expect("account")
        .account
        .id;
    let td = asset(
        &env.service,
        AssetKind::Treasury,
        "TD-IPCA+-2029",
        json!({ "isin": TD_ISIN }),
    )
    .await;
    let mut cdb_input = asset_input(AssetKind::BankBond, "CDBFICT", json!({}));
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
    buy(&env.service, account_id, td, date("2026-11-20"), td_qty).await;
    buy(&env.service, account_id, cdb, date("2026-11-20"), cdb_qty).await;
    Fixture {
        env,
        account_id,
        td,
        cdb,
    }
}

fn treasury(quantity: &str) -> Value {
    json!({
        "id": "inv-td",
        "type": "FIXED_INCOME",
        "subtype": "TREASURY",
        "name": "Tesouro IPCA+ 2029",
        "isin": TD_ISIN,
        "issuer": "Tesouro Nacional",
        "quantity": quantity,
        "amount": "9000.00",
        "dueDate": "2029-05-15T00:00:00Z",
        "currencyCode": "BRL",
        "status": "ACTIVE"
    })
}

fn cdb(quantity: &str) -> Value {
    json!({
        "id": "inv-cdb",
        "type": "FIXED_INCOME",
        "subtype": "CDB",
        "name": "CDB Banco Fictício",
        "issuer": "Banco Fictício S.A.",
        "issuerCNPJ": "00.000.000/0001-91",
        "quantity": quantity,
        "amount": "10432.18",
        "dueDate": "2028-01-15T00:00:00Z",
        "rateType": "CDI",
        "rate": "110",
        "currencyCode": "BRL",
        "status": "ACTIVE"
    })
}

fn treasury_buy(id: &str, quantity: &str, amount: &str) -> Value {
    json!({
        "id": id,
        "type": "BUY",
        "date": "2026-12-08T00:00:00Z",
        "quantity": quantity,
        "value": "100",
        "amount": amount,
        "netAmount": amount
    })
}

/// The fake answers [`ITEM`] with the treasury bond and the CDB in the given quantities, and
/// the given transactions of the treasury bond.
fn serve(env: &Env, td_qty: &str, cdb_qty: &str, td_txs: Vec<Value>) {
    let mut pluggy = FakePluggy::read_only();
    pluggy.items.insert(
        ITEM.into(),
        Ok(json!({
            "id": ITEM,
            "status": "UPDATED",
            "executionStatus": "SUCCESS",
            "lastUpdatedAt": UPDATED_AT,
            "consentExpiresAt": "2027-12-01T00:00:00Z",
            "connector": { "name": "Banco Fictício" }
        })),
    );
    pluggy
        .investments
        .insert(ITEM.into(), vec![treasury(td_qty), cdb(cdb_qty)]);
    pluggy.transactions.insert("inv-td".into(), td_txs);
    env.port.set_pluggy(Some(pluggy));
}

async fn run(env: &Env) -> Value {
    let summary = run_pluggy_sync(&env.service).await.expect("pluggy_sync");
    assert_eq!(summary["result"], "ok", "{summary}");
    summary["item_runs"][0].clone()
}

async fn batches(env: &Env) -> Vec<ImportBatchRecord> {
    env.store
        .with_read(|r| r.list_import_batches(&ImportBatchFilter::default()))
        .await
        .unwrap()
}

async fn lines(env: &Env, batch_id: i64) -> Vec<ImportEntryRecord> {
    env.store
        .with_read(move |r| r.list_import_entries(batch_id))
        .await
        .unwrap()
}

fn adjustments(lines: &[ImportEntryRecord]) -> Vec<&Value> {
    lines
        .iter()
        .map(|l| &l.payload)
        .filter(|p| p["type"] == "adjustment")
        .collect()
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

/// Status, institution quantity and ledger quantity of each asset of the account.
async fn statuses(f: &Fixture) -> BTreeMap<i64, (WalletStatus, Option<Decimal>, Decimal)> {
    let out = f
        .env
        .service
        .execute::<WalletBalanceGet>(
            actor(),
            TokenProfile::ReadOnly,
            WalletBalanceGetInput {
                account_id: Some(f.account_id),
                refresh: false,
            },
        )
        .await
        .expect("wallet_balance_get");
    out.accounts[0]
        .assets
        .iter()
        .map(|a| (a.asset_id, (a.status, a.chain_quantity, a.ledger_quantity)))
        .collect()
}

async fn commit(env: &Env, batch_id: i64) {
    env.service
        .execute::<ImportBatchCommit>(
            actor(),
            TokenProfile::Full,
            ImportBatchCommitInput {
                batch_id,
                companion_batch_ids: Vec::new(),
                allow_mismatch: false,
                reason: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("commit");
}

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

fn codes(issues: &[pfip_app::BatchIssue]) -> Vec<&str> {
    issues.iter().map(|i| i.code.as_str()).collect()
}

// ============================================================================
// The institution reports more places
// ============================================================================

#[tokio::test]
async fn a_finer_institution_quantity_matches_and_proposes_an_adjustment() {
    let f = fixture("3.12", "1").await;
    serve(&f.env, "3.12345678", "1", Vec::new());

    let item = run(&f.env).await;
    assert_eq!(item["new_transactions"], 0);
    assert_eq!(item["precision_adjustments"], 1, "{item}");

    // `match` by precision: no `wallet_mismatch`.
    let by_asset = statuses(&f).await;
    assert_eq!(by_asset[&f.td].0, WalletStatus::Match);
    assert_eq!(by_asset[&f.td].1, Some(dec("3.12345678")));
    assert!(alerts(&f.env, AlertKind::WalletMismatch).await.is_empty());

    // One batch of the routine with only the adjustment and the declared position, on the
    // document of the reading, left in review by the `adjustment_present` warning.
    let all = batches(&f.env).await;
    assert_eq!(all.len(), 1);
    let batch = &all[0];
    assert_eq!(batch.created_by, "system:pluggy_sync");
    assert_eq!(batch.status, ImportBatchStatus::Validated);
    assert!(
        batch.validation.blockers.is_empty(),
        "{:?}",
        batch.validation
    );
    assert!(codes(&batch.validation.warnings).contains(&"adjustment_present"));
    assert_eq!(item["adjustment_batch_id"], json!(batch.id));
    assert_eq!(item["in_review"], json!(batch.id));
    let batch_lines = lines(&f.env, batch.id).await;
    assert_eq!(batch_lines.len(), 1);
    let adj = adjustments(&batch_lines)[0];
    assert_eq!(adj["asset_id"], json!(f.td));
    assert_eq!(adj["account_id"], json!(f.account_id));
    assert_eq!(adj["date"], "2026-12-10");
    assert_eq!(adj["quantity"], "0.00345678");
    assert_eq!(adj["net_amount"], "0");
    assert_eq!(adj["notes"], NOTE);
    assert_eq!(
        adj["external_id"],
        json!(format!("precision:{}:3.12345678", f.td))
    );
    let rows: Vec<_> = batch
        .validation
        .reconciliations
        .iter()
        .filter(|r| r.asset_id == Some(f.td))
        .collect();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].declared_quantity, dec("3.12345678"));
    assert_eq!(rows[0].expected_quantity, dec("3.12345678"));
    assert!(rows[0].matches);
    let review = alerts(&f.env, AlertKind::BatchReview).await;
    assert_eq!(review.len(), 1);
    assert_eq!(review[0].status, AlertStatus::Open);

    // While the batch is in review, the comparison uses the position after it: exact, and
    // nothing is proposed again.
    let item = run(&f.env).await;
    assert_eq!(item["precision_adjustments"], 0, "{item}");
    assert_eq!(batches(&f.env).await.len(), 1);
    assert_eq!(statuses(&f).await[&f.td].0, WalletStatus::Match);

    // Committed, the ledger holds the institution's quantity.
    commit(&f.env, batch.id).await;
    let item = run(&f.env).await;
    assert_eq!(item["precision_adjustments"], 0);
    assert_eq!(batches(&f.env).await.len(), 1);
    let by_asset = statuses(&f).await;
    assert_eq!(by_asset[&f.td].0, WalletStatus::Match);
    assert_eq!(by_asset[&f.td].2, dec("3.12345678"));
}

#[tokio::test]
async fn a_discarded_precision_adjustment_does_not_come_back() {
    let f = fixture("3.12", "1").await;
    serve(&f.env, "3.12345678", "1", Vec::new());
    run(&f.env).await;
    let batch = batches(&f.env).await.pop().expect("batch");
    discard(&f.env, batch.id).await;

    // The same quantity read: nothing proposed, the asset still matches by precision.
    let item = run(&f.env).await;
    assert_eq!(item["precision_adjustments"], 0, "{item}");
    assert_eq!(batches(&f.env).await.len(), 1);
    assert_eq!(statuses(&f).await[&f.td].0, WalletStatus::Match);
    assert!(alerts(&f.env, AlertKind::WalletMismatch).await.is_empty());

    // Another quantity read is another adjustment.
    serve(&f.env, "3.12345679", "1", Vec::new());
    let item = run(&f.env).await;
    assert_eq!(item["precision_adjustments"], 1, "{item}");
    let all = batches(&f.env).await;
    assert_eq!(all.len(), 2);
    let live = all
        .iter()
        .find(|b| b.status == ImportBatchStatus::Validated)
        .expect("batch in review");
    let adj_lines = lines(&f.env, live.id).await;
    assert_eq!(adjustments(&adj_lines)[0]["quantity"], "0.00345679");
}

// ============================================================================
// The ledger has more places, and real differences
// ============================================================================

#[tokio::test]
async fn a_coarser_institution_quantity_matches_without_adjustment_and_the_bond_is_valued() {
    let f = fixture("2.5", "10.49601").await;
    serve(&f.env, "2.5", "10.5", Vec::new());

    let item = run(&f.env).await;
    assert_eq!(item["precision_adjustments"], 0, "{item}");
    assert!(batches(&f.env).await.is_empty());
    let by_asset = statuses(&f).await;
    assert_eq!(by_asset[&f.cdb].0, WalletStatus::Match);
    assert_eq!(by_asset[&f.cdb].2, dec("10.49601"));
    assert!(alerts(&f.env, AlertKind::WalletMismatch).await.is_empty());

    // Section 2.7: the bond in `match` gets the gross amount as its declared value.
    let account_id = f.account_id;
    let values = f
        .env
        .store
        .with_read(move |r| {
            r.list_valuations(&ValuationFilter {
                account_id: Some(account_id),
                limit: 100,
                ..ValuationFilter::default()
            })
        })
        .await
        .unwrap();
    assert!(
        values
            .iter()
            .any(|v| v.asset_id == f.cdb && v.amount == dec("10432.18")),
        "{values:?}"
    );
}

#[tokio::test]
async fn a_real_difference_stays_a_mismatch() {
    // 1 and 2 places: |10.5 − 10.38| = 0.12, not below 0.1.
    let f = fixture("10.38", "1").await;
    serve(&f.env, "10.5", "1", Vec::new());

    let item = run(&f.env).await;
    assert_eq!(item["precision_adjustments"], 0, "{item}");
    assert!(batches(&f.env).await.is_empty());
    assert_eq!(statuses(&f).await[&f.td].0, WalletStatus::Mismatch);
    let open = alerts(&f.env, AlertKind::WalletMismatch).await;
    assert_eq!(open.len(), 1);
}

// ============================================================================
// The batch of the reading
// ============================================================================

#[tokio::test]
async fn the_adjustment_joins_the_batch_of_the_reading_and_rounding_blocks_nothing() {
    // The treasury bond goes from 2.5 to 3.12 by the new purchase, and the institution reports
    // 3.12345678. The CDB, 10.49601 in the ledger, is reported as 10.5.
    let f = fixture("2.5", "10.49601").await;
    serve(
        &f.env,
        "3.12345678",
        "10.5",
        vec![treasury_buy("tx-td-1", "0.62", "62.00")],
    );

    let item = run(&f.env).await;
    assert_eq!(item["new_transactions"], 1);
    assert_eq!(item["precision_adjustments"], 1, "{item}");

    // One batch: the purchase and the adjustment.
    let all = batches(&f.env).await;
    assert_eq!(all.len(), 1);
    let batch = &all[0];
    assert_eq!(batch.importer.as_deref(), Some("pluggy_api"));
    assert_eq!(item["batch_id"], json!(batch.id));
    assert_eq!(item["adjustment_batch_id"], json!(batch.id));
    let batch_lines = lines(&f.env, batch.id).await;
    assert_eq!(batch_lines.len(), 2);
    assert_eq!(adjustments(&batch_lines)[0]["quantity"], "0.00345678");

    // The rounded CDB of the `pluggy_api` batch blocks nothing.
    assert!(
        !codes(&batch.validation.blockers).contains(&"position_mismatch"),
        "{:?}",
        batch.validation.blockers
    );
    let cdb_row = batch
        .validation
        .reconciliations
        .iter()
        .find(|r| r.asset_id == Some(f.cdb))
        .expect("cdb row");
    assert!(cdb_row.matches);
    assert_eq!(cdb_row.expected_quantity, dec("10.49601"));
    let td_row = batch
        .validation
        .reconciliations
        .iter()
        .find(|r| r.asset_id == Some(f.td))
        .expect("td row");
    assert_eq!(td_row.expected_quantity, dec("3.12345678"));

    let by_asset = statuses(&f).await;
    assert_eq!(by_asset[&f.td].0, WalletStatus::Match);
    assert_eq!(by_asset[&f.cdb].0, WalletStatus::Match);
    assert!(alerts(&f.env, AlertKind::WalletMismatch).await.is_empty());
    let review = alerts(&f.env, AlertKind::BatchReview).await;
    assert_eq!(review.len(), 1);
}
