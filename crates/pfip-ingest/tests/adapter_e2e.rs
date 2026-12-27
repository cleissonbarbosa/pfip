use std::collections::BTreeMap;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;

use jiff::civil::date;
use pfip_app::capabilities::account::{AccountUpsert, AccountUpsertInput};
use pfip_app::capabilities::audit::{AuditUndo, AuditUndoInput};
use pfip_app::capabilities::import::{
    ASSET_CHANGE_MAP_SETTING_KEY, DocumentRegister, DocumentRegisterInput,
    INSTITUTION_MAP_SETTING_KEY, ImportBatchAddEntries, ImportBatchAddEntriesInput,
    ImportBatchCommit, ImportBatchCommitInput, ImportBatchGet, ImportBatchGetInput,
    ImportEntryAnswer, ImportRun, ImportRunInput, ProposedImportEntryInput, RefundKind,
};
use pfip_app::capabilities::institution::{InstitutionUpsert, InstitutionUpsertInput};
use pfip_app::capabilities::portfolio::{PositionList, PositionListInput};
use pfip_app::{
    Actor, AppErrorCode, AppService, BatchIssueSeverity, DocumentKind, DocumentRecord,
    DocumentWithContent, FixedClock, ImportBatchStatus, ImportEntryStatus, ImporterPort,
    InMemoryStore, Store, StoreExt, TokenProfile, UpsertFxRate,
};
use pfip_domain::{
    AccountKind, AccountStatus, Currency, InstitutionKind, Jurisdiction, TrackingMode,
};
use pfip_ingest::IngestImporterAdapter;
use rust_decimal::Decimal;
use serde_json::Value;

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .parent()
        .expect("workspace root")
        .join("fixtures")
        .join("import")
}

fn fixture_path_str(filename: &str) -> String {
    fixtures_dir()
        .join(filename)
        .to_str()
        .expect("UTF-8 fixture path")
        .to_string()
}

fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).expect("valid decimal")
}

async fn setup_service() -> (Arc<InMemoryStore>, AppService) {
    let store = Arc::new(InMemoryStore::new());
    let dyn_store: Arc<dyn Store> = store.clone();
    let clock = Arc::new(FixedClock::from_date(date(2026, 12, 7)));
    let service =
        AppService::new(dyn_store, clock).with_importer(Arc::new(IngestImporterAdapter::new()));
    (store, service)
}

struct AccountSpec<'a> {
    inst_name: &'a str,
    inst_kind: InstitutionKind,
    country: &'a str,
    acc_name: &'a str,
    acc_kind: AccountKind,
    jurisdiction: Jurisdiction,
    currency: &'a str,
}

async fn create_institution_and_account(service: &AppService, spec: AccountSpec<'_>) -> i64 {
    create_account_with_mode(service, spec, TrackingMode::Ledger).await
}

async fn create_account_with_mode(
    service: &AppService,
    spec: AccountSpec<'_>,
    tracking_mode: TrackingMode,
) -> i64 {
    let inst = service
        .execute::<InstitutionUpsert>(
            Actor::token("test-agent"),
            TokenProfile::Full,
            InstitutionUpsertInput {
                id: None,
                name: spec.inst_name.to_string(),
                kind: spec.inst_kind,
                country: spec.country.to_string(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("institution_upsert");

    let acc = service
        .execute::<AccountUpsert>(
            Actor::token("test-agent"),
            TokenProfile::Full,
            AccountUpsertInput {
                id: None,
                institution_id: inst.institution.id,
                name: spec.acc_name.to_string(),
                kind: spec.acc_kind,
                tracking_mode,
                jurisdiction: spec.jurisdiction,
                currency: Currency::new(spec.currency).unwrap(),
                status: Some(AccountStatus::Active),
                history_complete_since: None,
                external_refs: None,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("account_upsert");

    acc.account.id
}

#[tokio::test]
async fn e2e_b3_trades_full_import_reimport_dedup_and_audit_undo() {
    let (_store, service) = setup_service().await;

    let atlantico_id = create_institution_and_account(
        &service,
        AccountSpec {
            inst_name: "Corretora Atlântico",
            inst_kind: InstitutionKind::Broker,
            country: "BR",
            acc_name: "Corretora Atlântico — Renda Variável",
            acc_kind: AccountKind::Brokerage,
            jurisdiction: Jurisdiction::Br,
            currency: "BRL",
        },
    )
    .await;
    let serra_id = create_institution_and_account(
        &service,
        AccountSpec {
            inst_name: "Corretora Serra",
            inst_kind: InstitutionKind::Broker,
            country: "BR",
            acc_name: "Corretora Serra — Renda Variável",
            acc_kind: AccountKind::Brokerage,
            jurisdiction: Jurisdiction::Br,
            currency: "BRL",
        },
    )
    .await;

    // 1. document_register
    let reg = service
        .execute::<DocumentRegister>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            DocumentRegisterInput {
                path: Some(fixture_path_str("b3_trades_synthetic.xlsx")),
                kind: Some(DocumentKind::TradeStatement),
                ..DocumentRegisterInput::default()
            },
        )
        .await
        .expect("document_register b3_trades");

    assert!(!reg.already_existed);
    assert_eq!(reg.recognized_importer.as_deref(), Some("b3_trades"));
    assert!(
        reg.document
            .text
            .as_deref()
            .is_some_and(|t| t.contains("HRZN3")),
        "xlsx text extraction must populate searchable text"
    );

    let inst_map = BTreeMap::from([
        ("Corretora Atlântico".to_string(), atlantico_id),
        ("Corretora Serra".to_string(), serra_id),
    ]);

    // 2. import_run
    let run = service
        .execute::<ImportRun>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            ImportRunInput {
                document_id: reg.document.id,
                importer: None,
                institution_map: Some(inst_map.clone()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("import_run b3_trades");

    assert_eq!(run.batch.importer.as_deref(), Some("b3_trades"));
    assert_eq!(run.batch.status, ImportBatchStatus::Validated);
    assert!(run.batch.validation.valid_for_commit);
    assert!(run.batch.validation.blockers.is_empty());
    assert_eq!(run.entries.len(), 4);
    assert_eq!(run.batch.new_assets.len(), 3);

    // 3. import_batch_get
    let fetched = service
        .execute::<ImportBatchGet>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            ImportBatchGetInput {
                batch_id: run.batch.id,
            },
        )
        .await
        .expect("import_batch_get");

    assert_eq!(fetched.batch.id, run.batch.id);
    assert_eq!(fetched.document.id, reg.document.id);
    assert_eq!(fetched.entries.len(), 4);

    // 4. import_batch_commit
    let commit = service
        .execute::<ImportBatchCommit>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            ImportBatchCommitInput {
                batch_id: run.batch.id,
                companion_batch_ids: Vec::new(),
                allow_mismatch: false,
                reason: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("import_batch_commit");

    assert_eq!(commit.batch.status, ImportBatchStatus::Committed);
    assert_eq!(commit.committed_entry_ids.len(), 4);
    assert_eq!(commit.created_asset_ids.len(), 3);
    assert_eq!(commit.skipped_duplicate_count, 0);
    let commit_audit_id = commit.audit_id.expect("commit must record audit_id");

    // Verify resulting positions (HRZN3: 100 - 20 = 80, SOLR4: 15, VERT11: 25)
    let positions = service
        .execute::<PositionList>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            PositionListInput::default(),
        )
        .await
        .expect("position_list after commit");
    assert_eq!(positions.items.len(), 3);
    let hrzn_pos = positions
        .items
        .iter()
        .find(|p| p.asset_symbol.as_deref() == Some("HRZN3"))
        .expect("HRZN3 position");
    assert_eq!(hrzn_pos.quantity.value(), dec("80"));
    assert_eq!(hrzn_pos.account_id, atlantico_id);

    let solr_pos = positions
        .items
        .iter()
        .find(|p| p.asset_symbol.as_deref() == Some("SOLR4"))
        .expect("SOLR4 position");
    assert_eq!(solr_pos.quantity.value(), dec("15"));
    assert_eq!(solr_pos.account_id, serra_id);

    // 5. Re-import the exact same file -> 0 duplicates committed!
    let reg_again = service
        .execute::<DocumentRegister>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            DocumentRegisterInput {
                path: Some(fixture_path_str("b3_trades_synthetic.xlsx")),
                kind: Some(DocumentKind::TradeStatement),
                ..DocumentRegisterInput::default()
            },
        )
        .await
        .expect("document_register re-import");
    assert!(reg_again.already_existed);
    assert_eq!(reg_again.document.id, reg.document.id);
    assert!(reg_again.existing_batch_ids.contains(&run.batch.id));

    let rerun = service
        .execute::<ImportRun>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            ImportRunInput {
                document_id: reg.document.id,
                importer: None,
                institution_map: Some(inst_map),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("import_run re-import");

    // Assets now exist in catalog -> no new_assets proposed, all 4 entries detected as duplicates!
    assert!(rerun.batch.new_assets.is_empty());
    assert_eq!(rerun.entries.len(), 4);
    assert!(
        rerun
            .entries
            .iter()
            .all(|e| e.status == ImportEntryStatus::Duplicate),
        "all 4 re-imported entries must be marked as probable duplicates: {:?}",
        rerun.entries
    );

    let recommit = service
        .execute::<ImportBatchCommit>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            ImportBatchCommitInput {
                batch_id: rerun.batch.id,
                companion_batch_ids: Vec::new(),
                allow_mismatch: false,
                reason: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("import_batch_commit re-import");
    assert!(
        recommit.committed_entry_ids.is_empty(),
        "re-import commit must record 0 duplicate entries"
    );
    assert_eq!(recommit.skipped_duplicate_count, 4);

    // 6. audit_undo on original batch commit -> batch transitions to `reverted` and positions clear!
    let undo = service
        .execute::<AuditUndo>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: commit_audit_id,
                confirm: true,
                reason: Some("Revertendo importação sintética de teste B3".to_string()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("audit_undo on import_batch_commit");
    assert_eq!(undo.undone_audit_id, commit_audit_id);

    let after_undo_batch = service
        .execute::<ImportBatchGet>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            ImportBatchGetInput {
                batch_id: run.batch.id,
            },
        )
        .await
        .expect("import_batch_get after undo");
    assert_eq!(after_undo_batch.batch.status, ImportBatchStatus::Reverted);
    assert!(after_undo_batch.batch.reverted_at.is_some());

    let positions_after_undo = service
        .execute::<PositionList>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            PositionListInput::default(),
        )
        .await
        .expect("position_list after undo");
    assert!(
        positions_after_undo.items.is_empty(),
        "all positions must be cleared after reverting the only committed batch"
    );
}

#[tokio::test]
async fn e2e_coinbase_csv_fx_fill_convert_reimport_and_audit_undo() {
    let (store, service) = setup_service().await;

    // Seed USD PTAX sell rate so foreign-currency Coinbase entries auto-fill `fx_rate`.
    store
        .with_write(false, |tx| {
            tx.upsert_fx_rate(&UpsertFxRate {
                currency: Currency::usd(),
                date: date(2026, 11, 2),
                buy: dec("5.7900"),
                sell: dec("5.8000"),
                source: "bcb_ptax".to_string(),
                collected_at: "2026-11-02T18:00:00Z".to_string(),
            })?;
            Ok(())
        })
        .await
        .expect("seed USD PTAX");

    let coinbase_id = create_institution_and_account(
        &service,
        AccountSpec {
            inst_name: "Coinbase",
            inst_kind: InstitutionKind::CryptoExchange,
            country: "US",
            acc_name: "Coinbase",
            acc_kind: AccountKind::CryptoExchange,
            jurisdiction: Jurisdiction::Foreign,
            currency: "USD",
        },
    )
    .await;
    let wallet_id = create_institution_and_account(
        &service,
        AccountSpec {
            inst_name: "Custódia Própria",
            inst_kind: InstitutionKind::Wallet,
            country: "BR",
            acc_name: "Carteira Fria Sintética",
            acc_kind: AccountKind::CryptoWallet,
            jurisdiction: Jurisdiction::Foreign,
            currency: "USD",
        },
    )
    .await;

    // 1. document_register
    let reg = service
        .execute::<DocumentRegister>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            DocumentRegisterInput {
                path: Some(fixture_path_str("coinbase_synthetic.csv")),
                kind: Some(DocumentKind::TradeStatement),
                account_id: Some(coinbase_id),
                ..DocumentRegisterInput::default()
            },
        )
        .await
        .expect("document_register coinbase");

    assert!(!reg.already_existed);
    assert_eq!(reg.recognized_importer.as_deref(), Some("coinbase_csv"));

    // 2. import_run
    let run = service
        .execute::<ImportRun>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            ImportRunInput {
                document_id: reg.document.id,
                importer: None,
                institution_map: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("import_run coinbase");

    assert_eq!(run.batch.importer.as_deref(), Some("coinbase_csv"));
    // 6 CSV rows -> 7 entries (Convert emits linked sell + buy)
    assert_eq!(run.entries.len(), 7);
    assert_eq!(run.batch.new_assets.len(), 3);

    // Every USD entry must have `fx_rate` populated from `fx_rates`!
    for entry in &run.entries {
        assert_eq!(
            entry.payload.get("fx_rate").and_then(Value::as_str),
            Some("5.8000"),
            "line {} must have PTAX fx_rate filled",
            entry.line_no
        );
    }

    // Receive/Send rows lack counterpart_account_id until paired -> 2 blockers on lines 9 & 10.
    let transfer_rows: Vec<_> = run
        .entries
        .iter()
        .filter(|e| {
            matches!(
                e.payload.get("type").and_then(Value::as_str),
                Some("transfer_in" | "transfer_out")
            )
        })
        .collect();
    assert_eq!(transfer_rows.len(), 2);

    // Pair the two transfer rows with `wallet_id` (exclude unpaired rows and add paired replacements).
    let exclude_ids: Vec<i64> = transfer_rows.iter().map(|e| e.id).collect();
    let paired_replacements: Vec<ProposedImportEntryInput> = transfer_rows
        .iter()
        .map(|e| {
            let mut payload = e.payload.clone();
            if let Value::Object(ref mut map) = payload {
                map.insert("counterpart_account_id".to_string(), Value::from(wallet_id));
            }
            ProposedImportEntryInput {
                line_no: Some(e.line_no),
                payload,
                source_ref: e.source_ref.clone(),
            }
        })
        .collect();

    let updated = service
        .execute::<ImportBatchAddEntries>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            ImportBatchAddEntriesInput {
                batch_id: run.batch.id,
                entries: paired_replacements,
                new_assets: Vec::new(),
                declared_positions: Vec::new(),
                exclude_entry_ids: exclude_ids,
                include_duplicate_ids: Vec::new(),
                answers: Vec::new(),
                companion_batch_ids: Vec::new(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("pair transfer rows in coinbase batch");

    assert_eq!(updated.batch.status, ImportBatchStatus::Validated);
    assert!(updated.batch.validation.valid_for_commit);
    assert!(updated.batch.validation.blockers.is_empty());

    // 3. import_batch_get
    let batch_detail = service
        .execute::<ImportBatchGet>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            ImportBatchGetInput {
                batch_id: run.batch.id,
            },
        )
        .await
        .expect("import_batch_get coinbase");
    assert_eq!(batch_detail.batch.status, ImportBatchStatus::Validated);

    // 4. import_batch_commit
    let commit = service
        .execute::<ImportBatchCommit>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            ImportBatchCommitInput {
                batch_id: run.batch.id,
                companion_batch_ids: Vec::new(),
                allow_mismatch: false,
                reason: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("import_batch_commit coinbase");

    assert_eq!(commit.batch.status, ImportBatchStatus::Committed);
    assert_eq!(commit.committed_entry_ids.len(), 7);
    assert_eq!(commit.created_asset_ids.len(), 3);
    assert_eq!(commit.skipped_excluded_count, 2);
    let commit_audit_id = commit.audit_id.expect("commit audit_id");

    // Verify positions: BTCD = 0.10 - 0.05 - 0.02 = 0.03; ETHD = 1.25 + 0.015 = 1.265; USDDEMO = 500 - 200 = 300
    let positions = service
        .execute::<PositionList>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            PositionListInput::default(),
        )
        .await
        .expect("position_list coinbase");
    assert_eq!(positions.items.len(), 3);
    let find_qty = |sym: &str| {
        positions
            .items
            .iter()
            .find(|p| p.asset_symbol.as_deref() == Some(sym))
            .unwrap_or_else(|| panic!("missing position {sym}"))
            .quantity
            .value()
    };
    assert_eq!(find_qty("BTCD"), dec("0.03"));
    assert_eq!(find_qty("ETHD"), dec("1.265"));
    assert_eq!(find_qty("USDDEMO"), dec("300"));

    // 5. Re-import same Coinbase CSV -> existing 5 trade/convert/reward entries are flagged Duplicate!
    let rerun = service
        .execute::<ImportRun>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            ImportRunInput {
                document_id: reg.document.id,
                importer: None,
                institution_map: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("re-import coinbase");

    assert!(rerun.batch.new_assets.is_empty());
    let dup_count = rerun
        .entries
        .iter()
        .filter(|e| e.status == ImportEntryStatus::Duplicate)
        .count();
    assert_eq!(
        dup_count, 5,
        "all 5 non-transfer entries must be detected as duplicates on re-import"
    );

    // 6. audit_undo -> batch becomes `reverted` and positions are cleared
    service
        .execute::<AuditUndo>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: commit_audit_id,
                confirm: true,
                reason: Some("Revertendo importação sintética Coinbase".to_string()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("audit_undo coinbase commit");

    let reverted = service
        .execute::<ImportBatchGet>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            ImportBatchGetInput {
                batch_id: run.batch.id,
            },
        )
        .await
        .expect("import_batch_get after undo");
    assert_eq!(reverted.batch.status, ImportBatchStatus::Reverted);

    let pos_after = service
        .execute::<PositionList>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            PositionListInput::default(),
        )
        .await
        .expect("position_list after undo");
    assert!(pos_after.items.is_empty());
}

#[tokio::test]
async fn adapter_preserves_unparsed_lines_unmapped_institutions_and_rejects_unknown_headers() {
    let (_store, service) = setup_service().await;
    let adapter = IngestImporterAdapter::new();

    let atlantico_id = create_institution_and_account(
        &service,
        AccountSpec {
            inst_name: "Corretora Atlântico",
            inst_kind: InstitutionKind::Broker,
            country: "BR",
            acc_name: "Corretora Atlântico — Ações",
            acc_kind: AccountKind::Brokerage,
            jurisdiction: Jurisdiction::Br,
            currency: "BRL",
        },
    )
    .await;

    // 1. Unparsed line in B3 workbook becomes an explicit `unparsed_line` warning in import_run!
    let reg_unparsed = service
        .execute::<DocumentRegister>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            DocumentRegisterInput {
                path: Some(fixture_path_str("b3_with_unparseable_row.xlsx")),
                kind: Some(DocumentKind::TradeStatement),
                ..DocumentRegisterInput::default()
            },
        )
        .await
        .expect("register b3_with_unparseable_row");

    let run_unparsed = service
        .execute::<ImportRun>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            ImportRunInput {
                document_id: reg_unparsed.document.id,
                importer: None,
                institution_map: Some(BTreeMap::from([(
                    "Corretora Atlântico".to_string(),
                    atlantico_id,
                )])),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("import_run with unparseable row");

    assert!(
        run_unparsed
            .batch
            .validation
            .warnings
            .iter()
            .any(|w| w.code == "unparsed_line" && w.severity == BatchIssueSeverity::Warning),
        "unparsed_lines must NEVER be silently dropped; got warnings: {:?}",
        run_unparsed.batch.validation.warnings
    );

    // 2. Unmapped institution becomes an explicit `unmapped_institution` warning from adapter!
    let pos_bytes =
        std::fs::read(fixtures_dir().join("b3_position_synthetic.xlsx")).expect("read b3_position");
    let doc = DocumentWithContent {
        record: DocumentRecord {
            id: 99,
            sha256: "00".repeat(32),
            filename: "b3_position_synthetic.xlsx".to_string(),
            mime: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet".to_string(),
            size_bytes: pos_bytes.len() as i64,
            text: None,
            kind: DocumentKind::PositionStatement,
            account_id: None,
            period_start: None,
            period_end: None,
            registered_by: "test".to_string(),
            registered_at: "2026-12-07T12:00:00Z".to_string(),
        },
        content: pos_bytes,
    };
    let partial_map = BTreeMap::from([("Corretora Atlântico".to_string(), atlantico_id)]);
    let direct_out = adapter
        .run_importer(None, &doc, &[], &[], &partial_map, &[], &[])
        .expect("adapter parses with partial institution map");
    assert!(
        direct_out.warnings.iter().any(|w| {
            w.code == "unmapped_institution"
                && w.severity == BatchIssueSeverity::Warning
                && w.message.contains("Corretora Serra")
        }),
        "unmapped_institutions must become explicit BatchIssue warnings; got: {:?}",
        direct_out.warnings
    );

    // 3. Unknown header workbook is rejected explicitly (ValidationFailed), never misread!
    let reg_unknown = service
        .execute::<DocumentRegister>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            DocumentRegisterInput {
                path: Some(fixture_path_str("b3_unknown_header.xlsx")),
                kind: Some(DocumentKind::Other),
                ..DocumentRegisterInput::default()
            },
        )
        .await
        .expect("register b3_unknown_header");
    assert!(reg_unknown.recognized_importer.is_none());

    let err = service
        .execute::<ImportRun>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            ImportRunInput {
                document_id: reg_unknown.document.id,
                importer: None,
                institution_map: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("unknown header workbook must fail explicitly");
    assert_eq!(err.code, AppErrorCode::ValidationFailed);
}

// ---------------------------------------------------------------------------
// Institution routing, importer warnings and the saved institution map
// (docs/integracoes/importacao.md, "Várias contas num arquivo"). Synthetic data only.
// ---------------------------------------------------------------------------

fn warnings_with_code<'a>(
    warnings: &'a [pfip_app::BatchIssue],
    code: &str,
) -> Vec<&'a pfip_app::BatchIssue> {
    warnings.iter().filter(|w| w.code == code).collect()
}

async fn register_fixture(service: &AppService, filename: &str, kind: DocumentKind) -> i64 {
    service
        .execute::<DocumentRegister>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            DocumentRegisterInput {
                path: Some(fixture_path_str(filename)),
                kind: Some(kind),
                ..DocumentRegisterInput::default()
            },
        )
        .await
        .expect("document_register")
        .document
        .id
}

async fn run_import(
    service: &AppService,
    document_id: i64,
    institution_map: Option<BTreeMap<String, i64>>,
) -> pfip_app::capabilities::import::ImportRunOutput {
    service
        .execute::<ImportRun>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            ImportRunInput {
                document_id,
                importer: None,
                institution_map,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("import_run")
}

async fn saved_institution_map(store: &Arc<InMemoryStore>) -> BTreeMap<String, i64> {
    store
        .with_read(|r| r.get_setting(INSTITUTION_MAP_SETTING_KEY))
        .await
        .expect("read setting")
        .map(|rec| serde_json::from_value(rec.value).expect("institution map JSON"))
        .unwrap_or_default()
}

#[tokio::test]
async fn importer_warnings_survive_batch_revalidation() {
    let (_store, service) = setup_service().await;
    // Two accounts: no single-account fallback applies.
    let atlantico_id = create_institution_and_account(
        &service,
        AccountSpec {
            inst_name: "Corretora Atlântico",
            inst_kind: InstitutionKind::Broker,
            country: "BR",
            acc_name: "Atlântico Ações",
            acc_kind: AccountKind::Brokerage,
            jurisdiction: Jurisdiction::Br,
            currency: "BRL",
        },
    )
    .await;
    create_institution_and_account(
        &service,
        AccountSpec {
            inst_name: "Corretora Serra",
            inst_kind: InstitutionKind::Broker,
            country: "BR",
            acc_name: "Serra Ações",
            acc_kind: AccountKind::Brokerage,
            jurisdiction: Jurisdiction::Br,
            currency: "BRL",
        },
    )
    .await;

    let doc_id = register_fixture(
        &service,
        "b3_movement_synthetic.xlsx",
        DocumentKind::MovementStatement,
    )
    .await;
    // Only "Corretora Atlântico" is mapped: "Corretora Serra" stays without an account.
    let run = run_import(
        &service,
        doc_id,
        Some(BTreeMap::from([(
            "Corretora Atlântico".to_string(),
            atlantico_id,
        )])),
    )
    .await;

    let check = |warnings: &[pfip_app::BatchIssue], stage: &str| {
        let unmapped = warnings_with_code(warnings, "unmapped_institution");
        assert!(
            unmapped
                .iter()
                .any(|w| w.message.contains("Corretora Serra")),
            "{stage}: unmapped_institution must reach the user; got {warnings:?}"
        );
        let skipped = warnings_with_code(warnings, "skipped_line");
        assert_eq!(
            skipped.len(),
            1,
            "{stage}: one skipped_line warning for the settlement row; got {warnings:?}"
        );
        assert!(skipped[0].message.contains("Transferência - Liquidação"));
        assert!(skipped[0].message.contains('9'));
    };
    check(&run.batch.validation.warnings, "import_run");
    assert!(
        !run.entries.iter().any(|e| e.line_no == 9),
        "the settlement row must not become a proposed entry"
    );

    // Unmapped rows are blocked, and the blocker names the institution.
    assert!(
        run.batch
            .validation
            .blockers
            .iter()
            .any(|b| b.code == "account_not_found" && b.message.contains("Corretora Serra")),
        "blockers: {:?}",
        run.batch.validation.blockers
    );

    let fetched = service
        .execute::<ImportBatchGet>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            ImportBatchGetInput {
                batch_id: run.batch.id,
            },
        )
        .await
        .expect("import_batch_get");
    check(&fetched.batch.validation.warnings, "import_batch_get");
}

#[tokio::test]
async fn single_balance_account_is_never_used_as_fallback_for_incompatible_rows() {
    let (_store, service) = setup_service().await;
    let fgts_id = create_account_with_mode(
        &service,
        AccountSpec {
            inst_name: "Banco Fictício Público",
            inst_kind: InstitutionKind::Government,
            country: "BR",
            acc_name: "FGTS Fictício",
            acc_kind: AccountKind::Fgts,
            jurisdiction: Jurisdiction::Br,
            currency: "BRL",
        },
        TrackingMode::Balance,
    )
    .await;

    let doc_id = register_fixture(
        &service,
        "b3_movement_synthetic.xlsx",
        DocumentKind::MovementStatement,
    )
    .await;
    let run = run_import(&service, doc_id, None).await;

    assert!(
        run.entries
            .iter()
            .all(|e| e.payload.get("account_id").and_then(Value::as_i64) != Some(fgts_id)),
        "no B3 row may fall back to the balance-mode account"
    );
    assert!(
        !run.batch
            .validation
            .blockers
            .iter()
            .any(|b| b.code == "incompatible_account_mode"),
        "blockers: {:?}",
        run.batch.validation.blockers
    );

    // The cause is visible: one warning per institution, naming the account that was
    // not used and why.
    let unmapped = warnings_with_code(&run.batch.validation.warnings, "unmapped_institution");
    for inst in ["Corretora Atlântico", "Corretora Serra"] {
        assert!(
            unmapped
                .iter()
                .any(|w| w.message.contains(inst) && w.message.contains("FGTS Fictício")),
            "expected an unmapped_institution warning for {inst}; got {unmapped:?}"
        );
    }
}

#[tokio::test]
async fn single_ledger_account_fallback_is_kept_and_reported() {
    let (_store, service) = setup_service().await;
    let only_id = create_institution_and_account(
        &service,
        AccountSpec {
            inst_name: "Corretora Única",
            inst_kind: InstitutionKind::Broker,
            country: "BR",
            acc_name: "Única Ações",
            acc_kind: AccountKind::Brokerage,
            jurisdiction: Jurisdiction::Br,
            currency: "BRL",
        },
    )
    .await;

    let doc_id = register_fixture(
        &service,
        "b3_trades_synthetic.xlsx",
        DocumentKind::TradeStatement,
    )
    .await;
    let run = run_import(&service, doc_id, None).await;

    assert!(
        run.entries
            .iter()
            .all(|e| e.payload.get("account_id").and_then(Value::as_i64) == Some(only_id)),
        "a single ledger account still receives unmapped rows"
    );
    let unmapped = warnings_with_code(&run.batch.validation.warnings, "unmapped_institution");
    assert!(
        unmapped
            .iter()
            .any(|w| w.message.contains("Corretora Atlântico") && w.message.contains("Única Ações")),
        "the fallback must be reported; got {unmapped:?}"
    );
}

#[tokio::test]
async fn confirmed_batch_saves_institution_map_and_undo_restores_it() {
    let (store, service) = setup_service().await;
    let atlantico_id = create_institution_and_account(
        &service,
        AccountSpec {
            inst_name: "Corretora Atlântico",
            inst_kind: InstitutionKind::Broker,
            country: "BR",
            acc_name: "Atlântico Ações",
            acc_kind: AccountKind::Brokerage,
            jurisdiction: Jurisdiction::Br,
            currency: "BRL",
        },
    )
    .await;
    let serra_id = create_institution_and_account(
        &service,
        AccountSpec {
            inst_name: "Corretora Serra",
            inst_kind: InstitutionKind::Broker,
            country: "BR",
            acc_name: "Serra Ações",
            acc_kind: AccountKind::Brokerage,
            jurisdiction: Jurisdiction::Br,
            currency: "BRL",
        },
    )
    .await;
    let expected = BTreeMap::from([
        ("Corretora Atlântico".to_string(), atlantico_id),
        ("Corretora Serra".to_string(), serra_id),
    ]);

    // A draft batch does not touch the saved map.
    let trades_doc = register_fixture(
        &service,
        "b3_trades_synthetic.xlsx",
        DocumentKind::TradeStatement,
    )
    .await;
    let run = run_import(&service, trades_doc, Some(expected.clone())).await;
    assert!(saved_institution_map(&store).await.is_empty());

    let commit = service
        .execute::<ImportBatchCommit>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            ImportBatchCommitInput {
                batch_id: run.batch.id,
                companion_batch_ids: Vec::new(),
                allow_mismatch: false,
                reason: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("import_batch_commit");
    let commit_audit_id = commit.audit_id.expect("commit audit id");

    // Confirming the batch confirms the mapping.
    assert_eq!(saved_institution_map(&store).await, expected);

    // The next import routes rows by the saved map, with no institution_map in the call.
    let movement_doc = register_fixture(
        &service,
        "b3_movement_synthetic.xlsx",
        DocumentKind::MovementStatement,
    )
    .await;
    let next = run_import(&service, movement_doc, None).await;
    assert!(
        warnings_with_code(&next.batch.validation.warnings, "unmapped_institution").is_empty(),
        "warnings: {:?}",
        next.batch.validation.warnings
    );
    let jcp = next
        .entries
        .iter()
        .find(|e| e.line_no == 3)
        .expect("JCP row of Corretora Serra");
    assert_eq!(
        jcp.payload.get("account_id").and_then(Value::as_i64),
        Some(serra_id)
    );

    // Undoing the confirmation removes what it added to the map.
    service
        .execute::<AuditUndo>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: commit_audit_id,
                confirm: true,
                reason: Some("Teste sintético do mapeamento".to_string()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("audit_undo on import_batch_commit");
    assert!(saved_institution_map(&store).await.is_empty());
}

// ---------------------------------------------------------------------------
// Transfer pairing, uncertain asset kind and joint commit
// (docs/integracoes/importacao.md, "Transferências", "Classe do ativo",
// "Confirmar lotes juntos"). Synthetic workbooks only.
// ---------------------------------------------------------------------------

const XLSX_MIME: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";

const MOVEMENT_HEADER: [&str; 8] = [
    "Entrada/Saída",
    "Data",
    "Movimentação",
    "Produto",
    "Instituição",
    "Quantidade",
    "Preço unitário",
    "Valor da Operação",
];

const TRADES_HEADER: [&str; 7] = [
    "Data do Negócio",
    "Tipo de Movimentação",
    "Instituição",
    "Código de Negociação",
    "Quantidade",
    "Preço",
    "Valor",
];

/// Writes a synthetic workbook to `dir` and registers it as a document.
async fn register_synthetic_xlsx(
    service: &AppService,
    dir: &tempfile::TempDir,
    filename: &str,
    sheet: &str,
    header: &[&str],
    rows: Vec<Vec<&str>>,
    kind: DocumentKind,
) -> i64 {
    let mut all = vec![header.to_vec()];
    all.extend(rows);
    let path = dir.path().join(filename);
    std::fs::write(&path, pfip_ingest::build_synthetic_xlsx(&[(sheet, all)]))
        .expect("write synthetic workbook");
    service
        .execute::<DocumentRegister>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            DocumentRegisterInput {
                path: Some(path.to_str().expect("UTF-8 path").to_string()),
                mime: Some(XLSX_MIME.to_string()),
                kind: Some(kind),
                ..DocumentRegisterInput::default()
            },
        )
        .await
        .expect("document_register")
        .document
        .id
}

async fn two_broker_accounts(service: &AppService) -> (i64, i64) {
    let atlantico = create_institution_and_account(
        service,
        AccountSpec {
            inst_name: "Corretora Atlântico",
            inst_kind: InstitutionKind::Broker,
            country: "BR",
            acc_name: "Atlântico Ações",
            acc_kind: AccountKind::Brokerage,
            jurisdiction: Jurisdiction::Br,
            currency: "BRL",
        },
    )
    .await;
    let serra = create_institution_and_account(
        service,
        AccountSpec {
            inst_name: "Corretora Serra",
            inst_kind: InstitutionKind::Broker,
            country: "BR",
            acc_name: "Serra Ações",
            acc_kind: AccountKind::Brokerage,
            jurisdiction: Jurisdiction::Br,
            currency: "BRL",
        },
    )
    .await;
    (atlantico, serra)
}

fn broker_map(atlantico: i64, serra: i64) -> Option<BTreeMap<String, i64>> {
    Some(BTreeMap::from([
        ("Corretora Atlântico".to_string(), atlantico),
        ("Corretora Serra".to_string(), serra),
    ]))
}

async fn commit(
    service: &AppService,
    batch_id: i64,
    companion_batch_ids: Vec<i64>,
) -> Result<pfip_app::capabilities::import::ImportBatchCommitOutput, pfip_app::AppError> {
    service
        .execute::<ImportBatchCommit>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            ImportBatchCommitInput {
                batch_id,
                companion_batch_ids,
                allow_mismatch: false,
                reason: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
}

#[tokio::test]
async fn paired_transfer_gets_counterparts_and_commit_links_the_legs() {
    let (store, service) = setup_service().await;
    let (atlantico, serra) = two_broker_accounts(&service).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let doc_id = register_synthetic_xlsx(
        &service,
        &dir,
        "movimentacao_transferencia.xlsx",
        "Movimentacao",
        &MOVEMENT_HEADER,
        vec![
            vec![
                "Credito",
                "04/11/2026",
                "COMPRA / VENDA",
                "HRZN3 - HORIZONTE ENERGIA S.A.",
                "Corretora Atlântico",
                "100",
                "R$ 25,00",
                "R$ 2.500,00",
            ],
            vec![
                "Debito",
                "05/11/2026",
                "Transferência",
                "HRZN3 - HORIZONTE ENERGIA S.A.",
                "Corretora Atlântico",
                "100",
                "-",
                "-",
            ],
            vec![
                "Credito",
                "05/11/2026",
                "Transferência",
                "HRZN3 - HORIZONTE ENERGIA S.A.",
                "Corretora Serra",
                "100",
                "-",
                "-",
            ],
        ],
        DocumentKind::MovementStatement,
    )
    .await;

    let run = run_import(&service, doc_id, broker_map(atlantico, serra)).await;
    assert!(
        run.batch.validation.blockers.is_empty(),
        "{:?}",
        run.batch.validation.blockers
    );
    let payload_of = |line: i64| -> &Value {
        &run.entries
            .iter()
            .find(|e| e.line_no == line)
            .expect("entry for line")
            .payload
    };
    assert_eq!(payload_of(3)["type"], "transfer_out");
    assert_eq!(payload_of(3)["account_id"], atlantico);
    assert_eq!(payload_of(3)["counterpart_account_id"], serra);
    assert_eq!(payload_of(4)["type"], "transfer_in");
    assert_eq!(payload_of(4)["account_id"], serra);
    assert_eq!(payload_of(4)["counterpart_account_id"], atlantico);

    let committed = commit(&service, run.batch.id, Vec::new())
        .await
        .expect("commit");
    assert_eq!(committed.committed_entry_ids.len(), 3);

    let ledger = store
        .with_read(|r| r.list_all_active_entries())
        .await
        .expect("ledger");
    let out = ledger
        .iter()
        .find(|e| e.entry_type == pfip_domain::EntryType::TransferOut)
        .expect("transfer_out");
    let inn = ledger
        .iter()
        .find(|e| e.entry_type == pfip_domain::EntryType::TransferIn)
        .expect("transfer_in");
    assert_eq!(inn.related_entry_id, Some(out.id));
    assert_eq!(out.counterpart_account_id, Some(serra));
    assert_eq!(inn.counterpart_account_id, Some(atlantico));

    let positions = service
        .execute::<PositionList>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            PositionListInput::default(),
        )
        .await
        .expect("position_list");
    let held: Vec<(i64, Decimal)> = positions
        .items
        .iter()
        .map(|p| (p.account_id, p.quantity.value()))
        .collect();
    assert_eq!(held, vec![(serra, dec("100"))]);
}

#[tokio::test]
async fn unpaired_transfer_is_blocked_with_a_clear_message() {
    let (_store, service) = setup_service().await;
    let (atlantico, serra) = two_broker_accounts(&service).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let doc_id = register_synthetic_xlsx(
        &service,
        &dir,
        "movimentacao_sem_par.xlsx",
        "Movimentacao",
        &MOVEMENT_HEADER,
        vec![
            vec![
                "Credito",
                "04/11/2026",
                "COMPRA / VENDA",
                "HRZN3 - HORIZONTE ENERGIA S.A.",
                "Corretora Atlântico",
                "100",
                "R$ 25,00",
                "R$ 2.500,00",
            ],
            vec![
                "Debito",
                "05/11/2026",
                "Transferência",
                "HRZN3 - HORIZONTE ENERGIA S.A.",
                "Corretora Atlântico",
                "40",
                "-",
                "-",
            ],
        ],
        DocumentKind::MovementStatement,
    )
    .await;

    let run = run_import(&service, doc_id, broker_map(atlantico, serra)).await;
    let blockers = &run.batch.validation.blockers;
    assert_eq!(blockers.len(), 1, "{blockers:?}");
    assert_eq!(blockers[0].code, "unpaired_transfer");
    assert_eq!(blockers[0].line_no, Some(3));
    assert!(
        blockers[0].message.contains("counterpart_account_id"),
        "{blockers:?}"
    );
}

#[tokio::test]
async fn transfer_legs_landing_in_the_same_account_cancel_out() {
    let (_store, service) = setup_service().await;
    let (atlantico, _serra) = two_broker_accounts(&service).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let doc_id = register_synthetic_xlsx(
        &service,
        &dir,
        "movimentacao_mesma_conta.xlsx",
        "Movimentacao",
        &MOVEMENT_HEADER,
        vec![
            vec![
                "Credito",
                "04/11/2026",
                "COMPRA / VENDA",
                "HRZN3 - HORIZONTE ENERGIA S.A.",
                "Corretora Atlântico",
                "100",
                "R$ 25,00",
                "R$ 2.500,00",
            ],
            vec![
                "Debito",
                "05/11/2026",
                "Transferência",
                "HRZN3 - HORIZONTE ENERGIA S.A.",
                "Corretora Atlântico",
                "100",
                "-",
                "-",
            ],
            vec![
                "Credito",
                "05/11/2026",
                "Transferência",
                "HRZN3 - HORIZONTE ENERGIA S.A.",
                "Corretora Serra",
                "100",
                "-",
                "-",
            ],
        ],
        DocumentKind::MovementStatement,
    )
    .await;

    // Both institutions point to the same account: the pair cancels out.
    let run = run_import(&service, doc_id, broker_map(atlantico, atlantico)).await;
    assert!(
        run.batch.validation.blockers.is_empty(),
        "{:?}",
        run.batch.validation.blockers
    );
    let lines: Vec<i64> = run.entries.iter().map(|e| e.line_no).collect();
    assert_eq!(lines, vec![2]);
    let skipped = warnings_with_code(&run.batch.validation.warnings, "skipped_line");
    assert_eq!(skipped.len(), 1, "{:?}", run.batch.validation.warnings);
    assert!(skipped[0].message.contains("anula"), "{skipped:?}");
    assert!(skipped[0].message.contains("3, 4"), "{skipped:?}");
}

#[tokio::test]
async fn uncertain_asset_kind_warns_until_the_class_is_confirmed() {
    let (_store, service) = setup_service().await;
    let (atlantico, serra) = two_broker_accounts(&service).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let doc_id = register_synthetic_xlsx(
        &service,
        &dir,
        "negociacao_classe_incerta.xlsx",
        "Negociacao",
        &TRADES_HEADER,
        vec![vec![
            "03/11/2026",
            "Compra",
            "Corretora Atlântico",
            "MIST11",
            "10",
            "R$ 100,00",
            "R$ 1.000,00",
        ]],
        DocumentKind::TradeStatement,
    )
    .await;

    let run = run_import(&service, doc_id, broker_map(atlantico, serra)).await;
    let uncertain = warnings_with_code(&run.batch.validation.warnings, "uncertain_asset_kind");
    assert_eq!(uncertain.len(), 1, "{:?}", run.batch.validation.warnings);
    assert!(uncertain[0].message.contains("MIST11"), "{uncertain:?}");
    assert!(uncertain[0].message.contains("fii"), "{uncertain:?}");
    assert_eq!(uncertain[0].severity, BatchIssueSeverity::Warning);
    assert!(run.batch.new_assets[0].kind_uncertain);

    // The AI (or the user) confirms the class: the warning goes away.
    let mut confirmed = run.batch.new_assets[0].clone();
    confirmed.kind = pfip_domain::AssetKind::Fiagro;
    confirmed.kind_uncertain = false;
    let updated = service
        .execute::<ImportBatchAddEntries>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            ImportBatchAddEntriesInput {
                batch_id: run.batch.id,
                entries: Vec::new(),
                new_assets: vec![confirmed],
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
        .expect("import_batch_add_entries");
    assert!(
        warnings_with_code(&updated.batch.validation.warnings, "uncertain_asset_kind").is_empty(),
        "{:?}",
        updated.batch.validation.warnings
    );
    assert_eq!(
        updated.batch.new_assets[0].kind,
        pfip_domain::AssetKind::Fiagro
    );
}

#[tokio::test]
async fn trades_and_movement_batches_are_validated_and_committed_together() {
    let (store, service) = setup_service().await;
    let (atlantico, serra) = two_broker_accounts(&service).await;
    let dir = tempfile::tempdir().expect("tempdir");

    // Buy 100 on 03/11, sell 150 on 20/11: only possible with the 50 bonus shares
    // credited on 10/11 by the movement statement.
    let trades_doc = register_synthetic_xlsx(
        &service,
        &dir,
        "negociacao_conjunta.xlsx",
        "Negociacao",
        &TRADES_HEADER,
        vec![
            vec![
                "03/11/2026",
                "Compra",
                "Corretora Atlântico",
                "HRZN3",
                "100",
                "R$ 25,00",
                "R$ 2.500,00",
            ],
            vec![
                "20/11/2026",
                "Venda",
                "Corretora Atlântico",
                "HRZN3",
                "150",
                "R$ 20,00",
                "R$ 3.000,00",
            ],
        ],
        DocumentKind::TradeStatement,
    )
    .await;
    let movement_doc = register_synthetic_xlsx(
        &service,
        &dir,
        "movimentacao_conjunta.xlsx",
        "Movimentacao",
        &MOVEMENT_HEADER,
        vec![vec![
            "Credito",
            "10/11/2026",
            "Bonificação em Ativos",
            "HRZN3 - HORIZONTE ENERGIA S.A.",
            "Corretora Atlântico",
            "50",
            "R$ 10,00",
            "R$ 500,00",
        ]],
        DocumentKind::MovementStatement,
    )
    .await;

    let trades = run_import(&service, trades_doc, broker_map(atlantico, serra)).await;
    let movement = run_import(&service, movement_doc, broker_map(atlantico, serra)).await;
    assert!(
        trades
            .batch
            .validation
            .blockers
            .iter()
            .any(|b| b.code == "insufficient_position"),
        "alone, the sale has no shares: {:?}",
        trades.batch.validation.blockers
    );

    // One at a time, the trades batch cannot be confirmed.
    let alone = commit(&service, trades.batch.id, Vec::new())
        .await
        .expect_err("trades batch alone must be blocked");
    assert_eq!(alone.code, AppErrorCode::Conflict);

    // Repeating a batch in the group is refused.
    let repeated = commit(&service, trades.batch.id, vec![trades.batch.id])
        .await
        .expect_err("a batch cannot be its own companion");
    assert_eq!(repeated.code, AppErrorCode::ValidationFailed);

    // Together, they validate in date order and commit as one operation.
    let joint = commit(&service, trades.batch.id, vec![movement.batch.id])
        .await
        .expect("joint commit");
    assert_eq!(joint.batch.status, ImportBatchStatus::Committed);
    assert_eq!(joint.companion_batches.len(), 1);
    assert_eq!(joint.companion_batches[0].id, movement.batch.id);
    assert_eq!(
        joint.companion_batches[0].status,
        ImportBatchStatus::Committed
    );
    assert_eq!(joint.committed_entry_ids.len(), 3);
    // The asset proposed by both batches is created once.
    assert_eq!(joint.created_asset_ids.len(), 1);
    let audit_id = joint.audit_id.expect("one audit record");

    let positions = service
        .execute::<PositionList>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            PositionListInput::default(),
        )
        .await
        .expect("position_list");
    assert!(
        positions
            .items
            .iter()
            .all(|p| p.quantity.value() == dec("0")),
        "100 + 50 - 150 leaves nothing: {:?}",
        positions.items
    );

    // One undo reverts the whole group.
    service
        .execute::<AuditUndo>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id,
                confirm: true,
                reason: Some("Teste de confirmação conjunta".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("audit_undo");
    for batch_id in [trades.batch.id, movement.batch.id] {
        let batch = service
            .execute::<ImportBatchGet>(
                Actor::token("claude-code"),
                TokenProfile::Full,
                ImportBatchGetInput { batch_id },
            )
            .await
            .expect("import_batch_get")
            .batch;
        assert_eq!(batch.status, ImportBatchStatus::Reverted);
    }
    let ledger = store
        .with_read(|r| r.list_all_active_entries())
        .await
        .expect("ledger");
    assert!(ledger.is_empty(), "{ledger:?}");
}

// ---------------------------------------------------------------------------
// B3 movement events decided in Q-50 (docs/integracoes/importacao.md, "Eventos que
// dependem da posição" and "Responder aos bloqueios"). All rows are synthetic.
// ---------------------------------------------------------------------------

async fn trades_doc(
    service: &AppService,
    dir: &tempfile::TempDir,
    filename: &str,
    rows: Vec<Vec<&str>>,
) -> i64 {
    register_synthetic_xlsx(
        service,
        dir,
        filename,
        "Negociacao",
        &TRADES_HEADER,
        rows,
        DocumentKind::TradeStatement,
    )
    .await
}

async fn movement_doc(
    service: &AppService,
    dir: &tempfile::TempDir,
    filename: &str,
    rows: Vec<Vec<&str>>,
) -> i64 {
    register_synthetic_xlsx(
        service,
        dir,
        filename,
        "Movimentacao",
        &MOVEMENT_HEADER,
        rows,
        DocumentKind::Other,
    )
    .await
}

async fn answer(
    service: &AppService,
    batch_id: i64,
    answers: Vec<ImportEntryAnswer>,
    new_assets: Vec<pfip_app::ProposedNewAsset>,
) -> Result<pfip_app::capabilities::import::ImportBatchAddEntriesOutput, pfip_app::AppError> {
    service
        .execute::<ImportBatchAddEntries>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            ImportBatchAddEntriesInput {
                batch_id,
                entries: Vec::new(),
                new_assets,
                declared_positions: Vec::new(),
                exclude_entry_ids: Vec::new(),
                include_duplicate_ids: Vec::new(),
                answers,
                companion_batch_ids: Vec::new(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
}

/// `import_batch_add_entries` validating `batch_id` together with `companion_batch_ids`.
async fn answer_with_companions(
    service: &AppService,
    batch_id: i64,
    companion_batch_ids: Vec<i64>,
    answers: Vec<ImportEntryAnswer>,
) -> Result<pfip_app::capabilities::import::ImportBatchAddEntriesOutput, pfip_app::AppError> {
    service
        .execute::<ImportBatchAddEntries>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            ImportBatchAddEntriesInput {
                batch_id,
                entries: Vec::new(),
                new_assets: Vec::new(),
                declared_positions: Vec::new(),
                exclude_entry_ids: Vec::new(),
                include_duplicate_ids: Vec::new(),
                answers,
                companion_batch_ids,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
}

fn blockers_with_code<'a>(
    batch: &'a pfip_app::ImportBatchRecord,
    code: &str,
) -> Vec<&'a pfip_app::BatchIssue> {
    batch
        .validation
        .blockers
        .iter()
        .filter(|b| b.code == code)
        .collect()
}

async fn active_entries(store: &Arc<InMemoryStore>) -> Vec<pfip_domain::LedgerEntry> {
    store
        .with_read(|r| r.list_all_active_entries())
        .await
        .expect("list entries")
}

async fn asset_id_of(store: &Arc<InMemoryStore>, symbol: &str) -> i64 {
    store
        .with_read(|r| r.list_all_assets())
        .await
        .expect("list assets")
        .into_iter()
        .find(|a| a.symbol.as_deref() == Some(symbol))
        .unwrap_or_else(|| panic!("asset {symbol}"))
        .id
}

async fn position_of(service: &AppService, account_id: i64, symbol: &str) -> Option<Decimal> {
    let out = service
        .execute::<PositionList>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            PositionListInput {
                account_id: Some(account_id),
                ..PositionListInput::default()
            },
        )
        .await
        .expect("position_list");
    out.items
        .into_iter()
        .find(|p| p.asset_symbol.as_deref() == Some(symbol))
        .map(|p| p.quantity.value())
}

async fn saved_asset_change_map(store: &Arc<InMemoryStore>) -> BTreeMap<String, String> {
    store
        .with_read(|r| r.get_setting(ASSET_CHANGE_MAP_SETTING_KEY))
        .await
        .expect("read setting")
        .map(|rec| serde_json::from_value(rec.value).expect("asset change map JSON"))
        .unwrap_or_default()
}

#[tokio::test]
async fn split_and_reverse_split_factors_come_from_the_position_of_the_group() {
    let (store, service) = setup_service().await;
    let (atlantico, serra) = two_broker_accounts(&service).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let trades = trades_doc(
        &service,
        &dir,
        "negociacao_eventos.xlsx",
        vec![
            vec![
                "03/11/2026",
                "Compra",
                "Corretora Atlântico",
                "HRZN3",
                "40",
                "R$ 25,00",
                "R$ 1.000,00",
            ],
            vec![
                "03/11/2026",
                "Compra",
                "Corretora Serra",
                "SOLR4",
                "30",
                "R$ 10,00",
                "R$ 300,00",
            ],
        ],
    )
    .await;
    let movement_rows = vec![
        // 40 shares credited on a position of 40: factor 2.
        vec![
            "Credito",
            "16/11/2026",
            "Desdobro",
            "HRZN3 - HORIZONTE ENERGIA S.A.",
            "Corretora Atlântico",
            "40",
            "-",
            "-",
        ],
        // A position of 30 becomes 3: factor 10.
        vec![
            "Credito",
            "17/11/2026",
            "Grupamento",
            "SOLR4 - SOLARIS INDUSTRIAL S.A.",
            "Corretora Serra",
            "3",
            "-",
            "-",
        ],
    ];
    let movement = movement_doc(
        &service,
        &dir,
        "movimentacao_eventos.xlsx",
        movement_rows.clone(),
    )
    .await;
    let trades_run = run_import(&service, trades, broker_map(atlantico, serra)).await;
    let movement_run = run_import(&service, movement, broker_map(atlantico, serra)).await;

    // Alone, the movement batch sees no position on the event day.
    let missing = blockers_with_code(&movement_run.batch, "insufficient_position");
    assert_eq!(
        missing.len(),
        2,
        "{:?}",
        movement_run.batch.validation.blockers
    );

    let out = commit(&service, movement_run.batch.id, vec![trades_run.batch.id])
        .await
        .expect("joint commit");
    assert_eq!(out.committed_entry_ids.len(), 4);

    assert_eq!(
        position_of(&service, atlantico, "HRZN3").await,
        Some(dec("80"))
    );
    assert_eq!(position_of(&service, serra, "SOLR4").await, Some(dec("3")));

    let entries = active_entries(&store).await;
    let split = entries
        .iter()
        .find(|e| e.entry_type == pfip_domain::EntryType::Split)
        .expect("split entry");
    assert_eq!(split.quantity, Some(dec("2")));
    let reverse = entries
        .iter()
        .find(|e| e.entry_type == pfip_domain::EntryType::ReverseSplit)
        .expect("reverse split entry");
    assert_eq!(reverse.quantity, Some(dec("10")));

    // Importing the same file again duplicates nothing: the event lines match the
    // committed lines, even though the ledger holds the factor and the line the quantity.
    let again = movement_doc(&service, &dir, "movimentacao_eventos_2.xlsx", movement_rows).await;
    let again_run = run_import(&service, again, broker_map(atlantico, serra)).await;
    let statuses: Vec<ImportEntryStatus> = again_run.entries.iter().map(|e| e.status).collect();
    assert_eq!(
        statuses,
        vec![ImportEntryStatus::Duplicate, ImportEntryStatus::Duplicate],
        "{:?}",
        again_run.batch.validation
    );
    assert!(
        again_run.batch.validation.blockers.is_empty(),
        "{:?}",
        again_run.batch.validation.blockers
    );
}

#[tokio::test]
async fn position_update_repeats_the_position_or_brings_an_asset_change_that_the_map_keeps() {
    let (store, service) = setup_service().await;
    let (atlantico, serra) = two_broker_accounts(&service).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let trades = trades_doc(
        &service,
        &dir,
        "negociacao_troca.xlsx",
        vec![
            vec![
                "03/11/2026",
                "Compra",
                "Corretora Atlântico",
                "VELH11",
                "20",
                "R$ 100,00",
                "R$ 2.000,00",
            ],
            vec![
                "03/11/2026",
                "Compra",
                "Corretora Atlântico",
                "REPT11",
                "15",
                "R$ 10,00",
                "R$ 150,00",
            ],
        ],
    )
    .await;
    let trades_run = run_import(&service, trades, broker_map(atlantico, serra)).await;
    commit(&service, trades_run.batch.id, Vec::new())
        .await
        .expect("commit trades");

    let movement_rows = vec![
        // line 2: repeats the position of 15: left out.
        vec![
            "Credito",
            "10/11/2026",
            "Atualização",
            "REPT11 - FII REPETE RENDA",
            "Corretora Atlântico",
            "15",
            "-",
            "-",
        ],
        // line 3: a new fund share with no position: the arrival of an asset change.
        vec![
            "Credito",
            "12/11/2026",
            "Atualização",
            "NOVO11 - FII NOVO RENDA",
            "Corretora Atlântico",
            "10",
            "-",
            "-",
        ],
    ];
    let movement = movement_doc(
        &service,
        &dir,
        "movimentacao_troca.xlsx",
        movement_rows.clone(),
    )
    .await;
    let run = run_import(&service, movement, broker_map(atlantico, serra)).await;

    let skipped = warnings_with_code(&run.batch.validation.warnings, "skipped_line");
    assert_eq!(skipped.len(), 1, "{:?}", run.batch.validation.warnings);
    assert!(skipped[0].message.contains('2'), "{skipped:?}");
    let missing = blockers_with_code(&run.batch, "asset_change_source_missing");
    assert_eq!(missing.len(), 1, "{:?}", run.batch.validation.blockers);
    assert_eq!(missing[0].line_no, Some(3));
    assert!(missing[0].message.contains("NOVO11"), "{missing:?}");
    // Revalidating does not pile up the validator's own warnings.
    let again = service
        .execute::<ImportBatchGet>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            ImportBatchGetInput {
                batch_id: run.batch.id,
            },
        )
        .await
        .expect("import_batch_get");
    assert_eq!(
        warnings_with_code(&again.batch.validation.warnings, "skipped_line").len(),
        1
    );

    // An answer to the wrong blocker is refused.
    let change_row = run.entries.iter().find(|e| e.line_no == 3).expect("line 3");
    let wrong = answer(
        &service,
        run.batch.id,
        vec![ImportEntryAnswer {
            entry_id: change_row.id,
            refund_kind: Some(RefundKind::Dividend),
            ..ImportEntryAnswer::default()
        }],
        Vec::new(),
    )
    .await
    .expect_err("refund_kind does not answer an asset change");
    assert_eq!(wrong.code, AppErrorCode::ValidationFailed);

    let answered = answer(
        &service,
        run.batch.id,
        vec![ImportEntryAnswer {
            entry_id: change_row.id,
            source_asset_ref: Some("VELH11".to_string()),
            ..ImportEntryAnswer::default()
        }],
        Vec::new(),
    )
    .await
    .expect("answer the source");
    assert!(
        answered.batch.validation.blockers.is_empty(),
        "{:?}",
        answered.batch.validation.blockers
    );

    let out = commit(&service, run.batch.id, Vec::new())
        .await
        .expect("commit");
    // Two symbol_change legs: out of VELH11 (whole position), into NOVO11.
    assert_eq!(out.committed_entry_ids.len(), 2);
    assert_eq!(
        position_of(&service, atlantico, "VELH11")
            .await
            .unwrap_or_default(),
        Decimal::ZERO
    );
    assert_eq!(
        position_of(&service, atlantico, "NOVO11").await,
        Some(dec("10"))
    );
    assert_eq!(
        position_of(&service, atlantico, "REPT11").await,
        Some(dec("15"))
    );

    let entries = active_entries(&store).await;
    let velh = asset_id_of(&store, "VELH11").await;
    let novo = asset_id_of(&store, "NOVO11").await;
    let out_leg = entries
        .iter()
        .find(|e| e.entry_type == pfip_domain::EntryType::SymbolChange && e.asset_id == Some(velh))
        .expect("out leg");
    assert_eq!(out_leg.quantity, Some(dec("20")));
    let in_leg = entries
        .iter()
        .find(|e| e.entry_type == pfip_domain::EntryType::SymbolChange && e.asset_id == Some(novo))
        .expect("in leg");
    assert_eq!(in_leg.quantity, Some(dec("10")));
    assert_eq!(in_leg.related_entry_id, Some(out_leg.id));

    // The total cost moves whole to the new asset.
    let state = store
        .with_read(|r| r.list_holdings())
        .await
        .expect("holdings");
    let holding = state
        .iter()
        .find(|h| h.asset_id == novo)
        .expect("holding of NOVO11");
    assert_eq!(holding.total_cost, dec("2000"));

    // The line that only repeated the position is excluded on commit.
    let committed = service
        .execute::<ImportBatchGet>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            ImportBatchGetInput {
                batch_id: run.batch.id,
            },
        )
        .await
        .expect("import_batch_get");
    let repeat_row = committed
        .entries
        .iter()
        .find(|e| e.line_no == 2)
        .expect("line 2");
    assert_eq!(repeat_row.status, ImportEntryStatus::Excluded);

    // The source is saved by new code and date, and applied to the next import.
    assert_eq!(
        saved_asset_change_map(&store).await,
        BTreeMap::from([("NOVO11|2026-11-12".to_string(), "VELH11".to_string())])
    );
    let again_doc = movement_doc(&service, &dir, "movimentacao_troca_2.xlsx", movement_rows).await;
    let again_run = run_import(&service, again_doc, broker_map(atlantico, serra)).await;
    let again_row = again_run
        .entries
        .iter()
        .find(|e| e.line_no == 3)
        .expect("line 3");
    assert_eq!(
        again_row
            .payload
            .get("source_asset_ref")
            .and_then(Value::as_str),
        Some("VELH11")
    );
    assert!(blockers_with_code(&again_run.batch, "asset_change_source_missing").is_empty());

    // Undoing the commit restores the map.
    service
        .execute::<AuditUndo>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: out.audit_id.expect("audit id"),
                confirm: true,
                reason: Some("Desfazendo troca de ativo sintética".to_string()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("audit_undo");
    assert!(saved_asset_change_map(&store).await.is_empty());
}

#[tokio::test]
async fn subscription_and_lending_refund_wait_for_the_users_answer() {
    let (store, service) = setup_service().await;
    let (atlantico, serra) = two_broker_accounts(&service).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let movement = movement_doc(
        &service,
        &dir,
        "movimentacao_respostas.xlsx",
        vec![
            // line 2: exercised right; the conversion is not in the file.
            vec![
                "Debito",
                "06/11/2026",
                "Direitos de Subscrição - Exercido",
                "DELT12 - DIREITO FII DELTA",
                "Corretora Serra",
                "7",
                "-",
                "-",
            ],
            // line 3: dividend refunded during stock lending.
            vec![
                "Credito",
                "07/11/2026",
                "Reembolso",
                "HRZN3 - HORIZONTE ENERGIA S.A.",
                "Corretora Atlântico",
                "-",
                "-",
                "R$ 12,34",
            ],
            // line 4: lending fee.
            vec![
                "Credito",
                "08/11/2026",
                "Empréstimo",
                "HRZN3 - HORIZONTE ENERGIA S.A.",
                "Corretora Atlântico",
                "50",
                "-",
                "R$ 3,21",
            ],
            // line 5: Tesouro Direto rounds the price; the value sets it.
            vec![
                "Credito",
                "09/11/2026",
                "Compra",
                "Tesouro IPCA+ 2035",
                "Corretora Serra",
                "0,37",
                "R$ 3.210,00",
                "R$ 1.188,07",
            ],
        ],
    )
    .await;
    let run = run_import(&service, movement, broker_map(atlantico, serra)).await;

    let sub = blockers_with_code(&run.batch, "subscription_amount_missing");
    assert_eq!(sub.len(), 1, "{:?}", run.batch.validation.blockers);
    assert_eq!(sub[0].line_no, Some(2));
    let refund = blockers_with_code(&run.batch, "refund_kind_missing");
    assert_eq!(refund.len(), 1, "{:?}", run.batch.validation.blockers);
    assert_eq!(refund[0].line_no, Some(3));
    assert_eq!(
        run.batch.validation.blockers.len(),
        2,
        "only the two answers are missing: {:?}",
        run.batch.validation.blockers
    );

    let sub_row = run.entries.iter().find(|e| e.line_no == 2).expect("line 2");
    let refund_row = run.entries.iter().find(|e| e.line_no == 3).expect("line 3");
    let delt11 = pfip_app::ProposedNewAsset {
        asset_ref: "DELT11".to_string(),
        kind: pfip_domain::AssetKind::Fii,
        symbol: Some("DELT11".to_string()),
        name: "FII Delta".to_string(),
        currency: Currency::brl(),
        identifiers: serde_json::json!({}),
        terms: serde_json::json!({}),
        reserved: false,
        price_source: None,
        kind_uncertain: false,
    };
    let answered = answer(
        &service,
        run.batch.id,
        vec![
            ImportEntryAnswer {
                entry_id: sub_row.id,
                gross_amount: Some(dec("700")),
                asset_ref: Some("DELT11".to_string()),
                ..ImportEntryAnswer::default()
            },
            ImportEntryAnswer {
                entry_id: refund_row.id,
                refund_kind: Some(RefundKind::Jcp),
                ..ImportEntryAnswer::default()
            },
        ],
        vec![delt11],
    )
    .await
    .expect("answers");
    assert!(
        answered.batch.validation.blockers.is_empty(),
        "{:?}",
        answered.batch.validation.blockers
    );

    commit(&service, run.batch.id, Vec::new())
        .await
        .expect("commit");
    let entries = active_entries(&store).await;
    let delt = asset_id_of(&store, "DELT11").await;
    let subscription = entries
        .iter()
        .find(|e| e.entry_type == pfip_domain::EntryType::Subscription)
        .expect("subscription");
    assert_eq!(subscription.asset_id, Some(delt));
    assert_eq!(subscription.quantity, Some(dec("7")));
    assert_eq!(subscription.unit_price, Some(dec("100")));
    assert_eq!(subscription.gross_amount, Some(dec("700")));
    assert_eq!(subscription.date.to_string(), "2026-11-06");

    let jcp = entries
        .iter()
        .find(|e| e.entry_type == pfip_domain::EntryType::Jcp)
        .expect("refund as jcp");
    assert_eq!(jcp.net_amount, dec("12.34"));
    assert!(
        entries
            .iter()
            .any(|e| e.entry_type == pfip_domain::EntryType::LendingFee
                && e.net_amount == dec("3.21"))
    );
    let treasury = entries
        .iter()
        .find(|e| e.entry_type == pfip_domain::EntryType::Buy)
        .expect("treasury buy");
    assert_eq!(treasury.unit_price, Some(dec("3211")));
    assert_eq!(position_of(&service, serra, "DELT11").await, Some(dec("7")));
}

#[tokio::test]
async fn the_fraction_leaves_before_a_later_reverse_split_sets_its_factor() {
    let (store, service) = setup_service().await;
    let (atlantico, serra) = two_broker_accounts(&service).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let trades = trades_doc(
        &service,
        &dir,
        "negociacao_fracao.xlsx",
        vec![vec![
            "05/01/2023",
            "Compra",
            "Corretora Atlântico",
            "HRZN3",
            "29",
            "R$ 10,00",
            "R$ 290,00",
        ]],
    )
    .await;
    let movement = movement_doc(
        &service,
        &dir,
        "movimentacao_fracao.xlsx",
        vec![
            // 29 become 2.9, and the fraction of 0.9 leaves the same day.
            vec![
                "Credito",
                "10/01/2023",
                "Grupamento",
                "HRZN3 - HORIZONTE ENERGIA S.A.",
                "Corretora Atlântico",
                "2,9",
                "-",
                "-",
            ],
            vec![
                "Debito",
                "10/01/2023",
                "Fração em Ativos",
                "HRZN3 - HORIZONTE ENERGIA S.A.",
                "Corretora Atlântico",
                "0,9",
                "-",
                "-",
            ],
            // The 2 left become 0.2: the line has the new position, without the fraction.
            vec![
                "Credito",
                "12/06/2024",
                "Grupamento",
                "HRZN3 - HORIZONTE ENERGIA S.A.",
                "Corretora Atlântico",
                "0,2",
                "-",
                "-",
            ],
            // Both payments are cancelled years later.
            vec![
                "Credito",
                "15/09/2026",
                "Evento em Dinheiro - Excluído",
                "HRZN3 - HORIZONTE ENERGIA S.A.",
                "Corretora Atlântico",
                "0,9",
                "-",
                "-",
            ],
            vec![
                "Credito",
                "15/09/2026",
                "Evento em Dinheiro - Excluído",
                "HRZN3 - HORIZONTE ENERGIA S.A.",
                "Corretora Atlântico",
                "0,2",
                "-",
                "-",
            ],
        ],
    )
    .await;
    let trades_run = run_import(&service, trades, broker_map(atlantico, serra)).await;
    let movement_run = run_import(&service, movement, broker_map(atlantico, serra)).await;

    commit(&service, movement_run.batch.id, vec![trades_run.batch.id])
        .await
        .expect("joint commit");

    // Both reverse splits have factor 10: the second sees the position without the fraction.
    let entries = active_entries(&store).await;
    let factors: Vec<Option<Decimal>> = entries
        .iter()
        .filter(|e| e.entry_type == pfip_domain::EntryType::ReverseSplit)
        .map(|e| e.quantity)
        .collect();
    assert_eq!(factors, vec![Some(dec("10")), Some(dec("10"))]);
    let sale_dates: Vec<jiff::civil::Date> = entries
        .iter()
        .filter(|e| e.entry_type == pfip_domain::EntryType::Sell)
        .map(|e| e.date)
        .collect();
    assert_eq!(
        sale_dates,
        vec![
            jiff::civil::Date::new(2023, 1, 10).unwrap(),
            jiff::civil::Date::new(2026, 9, 15).unwrap()
        ]
    );
    assert!(
        position_of(&service, atlantico, "HRZN3")
            .await
            .is_none_or(|q| q.is_zero())
    );
}

#[tokio::test]
async fn the_fixed_income_transfer_without_cash_takes_the_whole_position() {
    let (store, service) = setup_service().await;
    let (atlantico, serra) = two_broker_accounts(&service).await;
    let dir = tempfile::tempdir().expect("tempdir");
    const BOND: &str = "CDB - CDBFICT0009 - BANCO FICTICIO S.A.";
    let movement_rows = vec![
        vec![
            "Credito",
            "03/11/2026",
            "Aplicação",
            BOND,
            "Corretora Atlântico",
            "1000",
            "R$ 1,00",
            "R$ 1.000,00",
        ],
        // The quantity of the line (20) is not the unit of the position (1000).
        vec![
            "Debito",
            "13/11/2026",
            "Transferencia sem Financeiro",
            BOND,
            "Corretora Atlântico",
            "20",
            "-",
            "-",
        ],
        vec![
            "Credito",
            "13/11/2026",
            "Transferencia sem Financeiro",
            BOND,
            "Corretora Serra",
            "20",
            "-",
            "-",
        ],
    ];
    let movement = movement_doc(
        &service,
        &dir,
        "movimentacao_transferencia.xlsx",
        movement_rows.clone(),
    )
    .await;
    let run = run_import(&service, movement, broker_map(atlantico, serra)).await;
    assert!(
        run.batch.validation.blockers.is_empty(),
        "{:?}",
        run.batch.validation.blockers
    );

    commit(&service, run.batch.id, Vec::new())
        .await
        .expect("commit");

    let entries = active_entries(&store).await;
    let transfers: Vec<(pfip_domain::EntryType, Option<Decimal>)> = entries
        .iter()
        .filter(|e| {
            matches!(
                e.entry_type,
                pfip_domain::EntryType::TransferOut | pfip_domain::EntryType::TransferIn
            )
        })
        .map(|e| (e.entry_type, e.quantity))
        .collect();
    assert_eq!(
        transfers,
        vec![
            (pfip_domain::EntryType::TransferOut, Some(dec("1000"))),
            (pfip_domain::EntryType::TransferIn, Some(dec("1000"))),
        ]
    );
    assert_eq!(
        position_of(&service, serra, "CDBFICT0009").await,
        Some(dec("1000"))
    );
    assert!(
        position_of(&service, atlantico, "CDBFICT0009")
            .await
            .is_none_or(|q| q.is_zero())
    );

    // Importing the same file again duplicates nothing.
    let again = movement_doc(
        &service,
        &dir,
        "movimentacao_transferencia_2.xlsx",
        movement_rows,
    )
    .await;
    let again_run = run_import(&service, again, broker_map(atlantico, serra)).await;
    assert!(
        again_run
            .entries
            .iter()
            .all(|e| e.status == ImportEntryStatus::Duplicate),
        "{:?}",
        again_run.entries
    );

    // Without a position at the origin, both sides are blocked.
    let empty = movement_doc(
        &service,
        &dir,
        "movimentacao_transferencia_3.xlsx",
        vec![
            vec![
                "Debito",
                "20/11/2026",
                "Transferencia sem Financeiro",
                BOND,
                "Corretora Atlântico",
                "20",
                "-",
                "-",
            ],
            vec![
                "Credito",
                "20/11/2026",
                "Transferencia sem Financeiro",
                BOND,
                "Corretora Serra",
                "20",
                "-",
                "-",
            ],
        ],
    )
    .await;
    let empty_run = run_import(&service, empty, broker_map(atlantico, serra)).await;
    assert_eq!(
        blockers_with_code(&empty_run.batch, "insufficient_position").len(),
        2,
        "{:?}",
        empty_run.batch.validation.blockers
    );
}

#[tokio::test]
async fn a_blocker_only_the_group_shows_is_seen_and_answered_with_the_companions() {
    let (store, service) = setup_service().await;
    let (atlantico, serra) = two_broker_accounts(&service).await;
    let dir = tempfile::tempdir().expect("tempdir");
    // Batch A: the purchase of the old asset, in 2021.
    let trades = trades_doc(
        &service,
        &dir,
        "negociacao_grupo.xlsx",
        vec![vec![
            "10/03/2021",
            "Compra",
            "Corretora Atlântico",
            "VELH3",
            "100",
            "R$ 10,00",
            "R$ 1.000,00",
        ]],
    )
    .await;
    // Batch B: the shares move to another broker (lines 2 and 3), and years later the new
    // asset arrives there with no position (line 4).
    let movement = movement_doc(
        &service,
        &dir,
        "movimentacao_grupo.xlsx",
        vec![
            vec![
                "Debito",
                "01/06/2021",
                "Transferência",
                "VELH3 - VELHA EMPRESA S.A.",
                "Corretora Atlântico",
                "100",
                "-",
                "-",
            ],
            vec![
                "Credito",
                "01/06/2021",
                "Transferência",
                "VELH3 - VELHA EMPRESA S.A.",
                "Corretora Serra",
                "100",
                "-",
                "-",
            ],
            vec![
                "Credito",
                "02/03/2026",
                "Atualização",
                "NOVA3 - NOVA EMPRESA S.A.",
                "Corretora Serra",
                "100",
                "-",
                "-",
            ],
        ],
    )
    .await;
    let a = run_import(&service, trades, broker_map(atlantico, serra)).await;
    let b = run_import(&service, movement, broker_map(atlantico, serra)).await;
    let update = b.entries.iter().find(|e| e.line_no == 4).expect("line 4");
    let codes = |entry: &pfip_app::ImportEntryRecord| -> Vec<String> {
        entry.issues.iter().map(|i| i.code.clone()).collect()
    };

    // Alone, B cannot compute the position: the transfer has no purchase before it.
    assert_eq!(codes(update), vec!["insufficient_position".to_string()]);
    let source = || {
        vec![ImportEntryAnswer {
            entry_id: update.id,
            source_asset_ref: Some("VELH3".to_string()),
            ..ImportEntryAnswer::default()
        }]
    };
    let alone = answer(&service, b.batch.id, source(), Vec::new())
        .await
        .expect_err("alone, the line has no blocker asking for an answer");
    assert_eq!(alone.code, AppErrorCode::ValidationFailed);

    // The companions follow the rule of the joint commit.
    let repeated = answer_with_companions(&service, b.batch.id, vec![b.batch.id], Vec::new())
        .await
        .expect_err("batch_id is not its own companion");
    assert_eq!(repeated.code, AppErrorCode::ValidationFailed);

    // With A, a call with only the companions validates B jointly and stores its blockers.
    let joint = answer_with_companions(&service, b.batch.id, vec![a.batch.id], Vec::new())
        .await
        .expect("joint revalidation");
    let stored = service
        .execute::<ImportBatchGet>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            ImportBatchGetInput {
                batch_id: b.batch.id,
            },
        )
        .await
        .expect("import_batch_get");
    let stored_update = stored
        .entries
        .iter()
        .find(|e| e.id == update.id)
        .expect("line 4");
    assert_eq!(
        codes(stored_update),
        vec!["asset_change_source_missing".to_string()]
    );
    assert_eq!(
        joint
            .batch
            .validation
            .blockers
            .iter()
            .map(|b| (b.code.as_str(), b.line_no))
            .collect::<Vec<_>>(),
        vec![("asset_change_source_missing", Some(4))]
    );

    // The joint commit is refused naming the batch, the line and the entry of the blocker.
    let refused = commit(&service, b.batch.id, vec![a.batch.id])
        .await
        .expect_err("the source is missing");
    assert_eq!(refused.code, AppErrorCode::Conflict);
    assert!(
        refused.message.contains(&format!("#{}", b.batch.id))
            && refused.message.contains("linha 4")
            && refused
                .message
                .contains(&format!("`entry_id` {}", update.id)),
        "{}",
        refused.message
    );
    assert!(
        refused.hint.as_deref().is_some_and(
            |h| h.contains("companion_batch_ids") && h.contains("import_batch_add_entries")
        ),
        "{:?}",
        refused.hint
    );

    // A call without companions validates B alone again.
    let back = answer(&service, b.batch.id, Vec::new(), Vec::new())
        .await
        .expect("revalidate alone");
    let back_update = back
        .entries
        .iter()
        .find(|e| e.id == update.id)
        .expect("line 4");
    assert_eq!(
        codes(back_update),
        vec!["insufficient_position".to_string()]
    );

    // One call with the answer and the companions is enough.
    let answered = answer_with_companions(&service, b.batch.id, vec![a.batch.id], source())
        .await
        .expect("answer with the companions");
    assert!(
        answered.batch.validation.blockers.is_empty(),
        "{:?}",
        answered.batch.validation.blockers
    );

    commit(&service, b.batch.id, vec![a.batch.id])
        .await
        .expect("joint commit");
    let changes = active_entries(&store)
        .await
        .into_iter()
        .filter(|e| e.entry_type == pfip_domain::EntryType::SymbolChange)
        .count();
    assert_eq!(changes, 2);
    assert_eq!(
        position_of(&service, serra, "VELH3")
            .await
            .unwrap_or_default(),
        Decimal::ZERO
    );
    assert_eq!(
        position_of(&service, serra, "NOVA3").await,
        Some(dec("100"))
    );
    assert_eq!(
        position_of(&service, atlantico, "VELH3")
            .await
            .unwrap_or_default(),
        Decimal::ZERO
    );
}
