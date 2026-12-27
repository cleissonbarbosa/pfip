use std::collections::BTreeMap;
use std::sync::Arc;

use base64::Engine as _;
use jiff::civil::date;
use pfip_app::capabilities::{
    account::{AccountList, AccountListInput, AccountUpsert, AccountUpsertInput},
    asset::{AssetGet, AssetGetInput, AssetUpsert, AssetUpsertInput},
    audit::{AuditUndo, AuditUndoInput, RestorePointList, RestorePointListInput},
    context::{OverviewGet, OverviewGetInput, SearchText, SearchTextInput},
    entry::{EntryList, EntryListInput, EntryRecord, EntryRecordInput},
    import::{
        DocumentList, DocumentListInput, DocumentRegister, DocumentRegisterInput,
        ImportBatchAddEntries, ImportBatchAddEntriesInput, ImportBatchCommit,
        ImportBatchCommitInput, ImportBatchCreate, ImportBatchCreateInput, ImportBatchDiscard,
        ImportBatchDiscardInput, ImportBatchGet, ImportBatchGetInput, ImportBatchList,
        ImportBatchListInput, ImportRun, ImportRunInput, ProposedImportEntryInput,
        RESTORE_POINT_THRESHOLD_SETTING_KEY,
    },
    institution::{InstitutionUpsert, InstitutionUpsertInput},
    market::{PriceRecord, PriceRecordInput},
    portfolio::{PositionList, PositionListInput},
    quality::{DataQualityGet, DataQualityGetInput},
};
use pfip_app::{
    Actor, AppError, AppErrorCode, AppService, BatchIssue, BatchIssueSeverity, CapabilityRegistry,
    DocumentKind, DocumentWithContent, FixedClock, ImportBatchStatus, ImportEntryStatus,
    ImporterPort, ImporterProposedEntry, ImporterRunOutput, InMemoryStore, Level,
    NewImportDeclaredPosition, ProposedNewAsset, StoreExt, TokenProfile, Toolset,
    normalize_pt_text,
};
use pfip_domain::{
    Account, AccountKind, AccountStatus, Asset, AssetKind, Currency, EntrySource, EntryType,
    FxRate, InstitutionKind, Jurisdiction, NewLedgerEntry, Price, TrackingMode,
};
use rust_decimal::Decimal;
use rust_decimal::prelude::FromStr;
use serde_json::{Value, json};

fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).expect("valid test decimal")
}

fn actor() -> Actor {
    Actor::token("claude-phase2-test")
}

fn test_service_on(d: jiff::civil::Date) -> (AppService, Arc<InMemoryStore>) {
    let store = Arc::new(InMemoryStore::new());
    let clock = Arc::new(FixedClock::from_date(d));
    let service = AppService::new(store.clone(), clock);
    (service, store)
}

async fn seed_institution(service: &AppService, name: &str) -> i64 {
    service
        .execute::<InstitutionUpsert>(
            actor(),
            TokenProfile::Full,
            InstitutionUpsertInput {
                id: None,
                name: name.into(),
                kind: InstitutionKind::Broker,
                country: "BR".into(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("seed institution")
        .institution
        .id
}

async fn seed_account(
    service: &AppService,
    institution_id: i64,
    name: &str,
    mode: TrackingMode,
    history_complete_since: Option<jiff::civil::Date>,
) -> i64 {
    service
        .execute::<AccountUpsert>(
            actor(),
            TokenProfile::Full,
            AccountUpsertInput {
                id: None,
                institution_id,
                name: name.into(),
                kind: if mode == TrackingMode::Balance {
                    AccountKind::Bank
                } else {
                    AccountKind::Brokerage
                },
                tracking_mode: mode,
                jurisdiction: Jurisdiction::Br,
                currency: Currency::brl(),
                status: Some(AccountStatus::Active),
                history_complete_since,
                external_refs: None,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("seed account")
        .account
        .id
}

async fn seed_asset(
    service: &AppService,
    kind: AssetKind,
    symbol: Option<&str>,
    name: &str,
    currency: Currency,
) -> i64 {
    service
        .execute::<AssetUpsert>(
            actor(),
            TokenProfile::Full,
            AssetUpsertInput {
                id: None,
                kind,
                symbol: symbol.map(ToString::to_string),
                name: name.into(),
                currency,
                identifiers: None,
                terms: None,
                reserved: Some(false),
                price_source: None,
                status: None,
                risk: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("seed asset")
        .asset
        .id
}

#[allow(clippy::too_many_arguments)]
fn buy_payload(
    account_id: i64,
    asset_id: Option<i64>,
    asset_ref: Option<&str>,
    d: &str,
    qty: &str,
    unit_price: &str,
    currency: &str,
    fx_rate: Option<&str>,
    external_id: Option<&str>,
) -> Value {
    let q = dec(qty);
    let p = dec(unit_price);
    let total = (q * p).normalize().to_string();
    let mut obj = json!({
        "account_id": account_id,
        "date": d,
        "type": "buy",
        "quantity": qty,
        "unit_price": unit_price,
        "gross_amount": total,
        "net_amount": total,
        "currency": currency,
        "source": "ai",
    });
    if let Some(aid) = asset_id {
        obj["asset_id"] = json!(aid);
    }
    if let Some(aref) = asset_ref {
        obj["asset_ref"] = json!(aref);
    }
    if let Some(fx) = fx_rate {
        obj["fx_rate"] = json!(fx);
    }
    if let Some(ext) = external_id {
        obj["external_id"] = json!(ext);
    }
    obj
}

fn sell_payload(account_id: i64, asset_id: i64, d: &str, qty: &str, unit_price: &str) -> Value {
    let q = dec(qty);
    let p = dec(unit_price);
    let total = (q * p).normalize().to_string();
    json!({
        "account_id": account_id,
        "date": d,
        "type": "sell",
        "asset_id": asset_id,
        "quantity": qty,
        "unit_price": unit_price,
        "gross_amount": total,
        "net_amount": total,
        "currency": "BRL",
        "source": "ai",
    })
}

async fn register_sample_doc(service: &AppService, name: &str, content: &str) -> i64 {
    let b64 = base64::engine::general_purpose::STANDARD.encode(content.as_bytes());
    service
        .execute::<DocumentRegister>(
            actor(),
            TokenProfile::Full,
            DocumentRegisterInput {
                content_base64: Some(b64),
                filename: Some(name.into()),
                mime: Some("text/csv".into()),
                kind: Some(DocumentKind::TradeStatement),
                ..DocumentRegisterInput::default()
            },
        )
        .await
        .expect("register sample doc")
        .document
        .id
}

// ============================================================================
// 1. Registry: 41 capabilities, exact 27 HTTP=true, exact levels & toolsets
// ============================================================================

#[test]
fn registry_phase2_exposes_all_41_capabilities_with_exact_http_and_levels() {
    assert_eq!(CapabilityRegistry::phase0().len(), 22);
    assert_eq!(CapabilityRegistry::phase1().len(), 31);

    let reg2 = CapabilityRegistry::phase2();
    assert_eq!(reg2.len(), 41, "Phase 2 registry exposes 41 capabilities");
    assert_eq!(CapabilityRegistry::current().len(), 84);
    assert_eq!(CapabilityRegistry::default().len(), 84);

    let http_true_count = reg2.list().iter().filter(|m| m.http).count();
    assert_eq!(
        http_true_count, 27,
        "Phase 2 exposes exactly 27 capabilities via HTTP"
    );

    let phase2_expected: [(&str, Level, Toolset, bool); 10] = [
        ("search_text", Level::Read, Toolset::Core, true),
        (
            "document_register",
            Level::Reversible,
            Toolset::Import,
            false,
        ),
        ("document_list", Level::Read, Toolset::Import, true),
        ("import_run", Level::Reversible, Toolset::Import, true),
        (
            "import_batch_create",
            Level::Reversible,
            Toolset::Import,
            false,
        ),
        (
            "import_batch_add_entries",
            Level::Reversible,
            Toolset::Import,
            false,
        ),
        ("import_batch_get", Level::Read, Toolset::Import, true),
        ("import_batch_list", Level::Read, Toolset::Import, true),
        (
            "import_batch_commit",
            Level::Reversible,
            Toolset::Import,
            true,
        ),
        (
            "import_batch_discard",
            Level::Sensitive,
            Toolset::Import,
            true,
        ),
    ];

    for (name, level, toolset, http) in phase2_expected {
        let meta = reg2
            .get(name)
            .unwrap_or_else(|| panic!("missing capability {name}"));
        assert_eq!(meta.level, level, "level mismatch for {name}");
        assert_eq!(meta.toolset, toolset, "toolset mismatch for {name}");
        assert_eq!(meta.phase, 2, "phase mismatch for {name}");
        assert_eq!(meta.http, http, "http mismatch for {name}");
        assert!(!meta.description.trim().is_empty());
        assert_eq!(meta.annotations.read_only_hint, level == Level::Read);
        assert_eq!(meta.annotations.destructive_hint, level == Level::Sensitive);
    }
}

// ============================================================================
// 2. document_register: path & base64, >20 MB limit_exceeded, SHA-256 dedup
// ============================================================================

#[tokio::test]
async fn document_register_handles_path_base64_size_limit_and_sha256_dedup() {
    let (service, _store) = test_service_on(date(2026, 12, 8));
    let inst = seed_institution(&service, "Corretora Boreal").await;
    let acct = seed_account(&service, inst, "Boreal Ações", TrackingMode::Ledger, None).await;

    // 1. Base64 registration
    let csv_content = "data,ativo,qtd\n2026-06-01,EXEM3,10\n";
    let b64 = base64::engine::general_purpose::STANDARD.encode(csv_content.as_bytes());
    let reg1 = service
        .execute::<DocumentRegister>(
            actor(),
            TokenProfile::Full,
            DocumentRegisterInput {
                content_base64: Some(b64.clone()),
                filename: Some("negociacao-junho.csv".into()),
                kind: Some(DocumentKind::TradeStatement),
                account_id: Some(acct),
                period_start: Some(date(2026, 6, 1)),
                period_end: Some(date(2026, 6, 30)),
                ..DocumentRegisterInput::default()
            },
        )
        .await
        .expect("register base64 document");
    assert!(!reg1.already_existed);
    assert!(reg1.existing_batch_ids.is_empty());
    assert_eq!(reg1.document.mime, "text/csv");
    assert_eq!(reg1.document.size_bytes, csv_content.len() as i64);
    assert_eq!(reg1.document.text.as_deref(), Some(csv_content.trim()));

    // Create a batch from this document so dedup returns its batch id
    let batch = service
        .execute::<ImportBatchCreate>(
            actor(),
            TokenProfile::Full,
            ImportBatchCreateInput {
                document_id: reg1.document.id,
                account_id: Some(acct),
                period_start: None,
                period_end: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create batch");

    // 2. Re-register identical bytes via disk path -> SHA-256 dedup returns existing doc & batch IDs!
    let tmp_path =
        std::env::temp_dir().join(format!("pfip-phase2-test-{}.csv", std::process::id()));
    std::fs::write(&tmp_path, csv_content.as_bytes()).expect("write temp csv");
    let reg_dup = service
        .execute::<DocumentRegister>(
            actor(),
            TokenProfile::Full,
            DocumentRegisterInput {
                path: Some(tmp_path.to_string_lossy().to_string()),
                ..DocumentRegisterInput::default()
            },
        )
        .await
        .expect("dedup register from path");
    let _ = std::fs::remove_file(&tmp_path);

    assert!(reg_dup.already_existed);
    assert_eq!(reg_dup.document.id, reg1.document.id);
    assert_eq!(reg_dup.existing_batch_ids, vec![batch.batch.id]);

    // 3. Register a distinct file via disk path
    let tmp_path2 =
        std::env::temp_dir().join(format!("pfip-phase2-test2-{}.txt", std::process::id()));
    std::fs::write(&tmp_path2, b"Extrato de saldo em 2026-07-01").expect("write temp txt");
    let reg_disk = service
        .execute::<DocumentRegister>(
            actor(),
            TokenProfile::Full,
            DocumentRegisterInput {
                path: Some(tmp_path2.to_string_lossy().to_string()),
                kind: Some(DocumentKind::BalanceStatement),
                ..DocumentRegisterInput::default()
            },
        )
        .await
        .expect("register second doc from path");
    let _ = std::fs::remove_file(&tmp_path2);
    assert!(!reg_disk.already_existed);
    assert_ne!(reg_disk.document.id, reg1.document.id);
    assert_eq!(reg_disk.document.mime, "text/plain");

    // 4. Reject >20 MB payload with LimitExceeded
    let oversized = vec![b'A'; 20 * 1024 * 1024 + 1];
    let oversized_b64 = base64::engine::general_purpose::STANDARD.encode(&oversized);
    let err = service
        .execute::<DocumentRegister>(
            actor(),
            TokenProfile::Full,
            DocumentRegisterInput {
                content_base64: Some(oversized_b64),
                filename: Some("enorme.csv".into()),
                ..DocumentRegisterInput::default()
            },
        )
        .await
        .expect_err("oversized document must be rejected");
    assert_eq!(err.code, AppErrorCode::LimitExceeded);

    // 5. document_list lists metadata with filters & pagination (never raw BLOB bytes)
    let listed = service
        .execute::<DocumentList>(
            actor(),
            TokenProfile::Full,
            DocumentListInput {
                account_id: Some(acct),
                ..DocumentListInput::default()
            },
        )
        .await
        .expect("document_list");
    assert_eq!(listed.items.len(), 1);
    assert_eq!(listed.items[0].id, reg1.document.id);
    let serialized = serde_json::to_value(&listed).expect("serialize document_list");
    assert!(serialized["items"][0].get("content").is_none());
}

// ============================================================================
// 3. Full AI reading workflow -> commit -> overview_get -> audit_undo -> reverted
// ============================================================================

#[tokio::test]
async fn full_ai_reading_workflow_commit_and_audit_undo_reverts_cleanly() {
    let (service, _store) = test_service_on(date(2026, 12, 8));
    let inst = seed_institution(&service, "Corretora Sol").await;
    let acct = seed_account(&service, inst, "Sol Ações BR", TrackingMode::Ledger, None).await;
    let existing_asset = seed_asset(
        &service,
        AssetKind::StockBr,
        Some("EXEM3"),
        "Exemplo S.A.",
        Currency::brl(),
    )
    .await;

    let doc_id = register_sample_doc(&service, "nota-sol.pdf", "Nota sintetica").await;

    // 1. Create empty draft batch
    let created = service
        .execute::<ImportBatchCreate>(
            actor(),
            TokenProfile::Full,
            ImportBatchCreateInput {
                document_id: doc_id,
                account_id: Some(acct),
                period_start: Some(date(2026, 5, 1)),
                period_end: Some(date(2026, 5, 31)),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("import_batch_create");
    assert_eq!(created.batch.status, ImportBatchStatus::Draft);

    // overview_get counts active draft/validated batches in pending.import_batches
    let ov1 = service
        .execute::<OverviewGet>(actor(), TokenProfile::Full, OverviewGetInput {})
        .await
        .expect("overview_get");
    assert_eq!(ov1.pending.import_batches, 1);

    // 2. Add entries (one existing asset, one proposed new asset) + declared positions
    let added = service
        .execute::<ImportBatchAddEntries>(
            actor(),
            TokenProfile::Full,
            ImportBatchAddEntriesInput {
                batch_id: created.batch.id,
                entries: vec![
                    ProposedImportEntryInput {
                        line_no: Some(1),
                        payload: buy_payload(
                            acct,
                            Some(existing_asset),
                            None,
                            "2026-05-10",
                            "100",
                            "25",
                            "BRL",
                            None,
                            Some("sol-tx-1"),
                        ),
                        source_ref: Some("página 1, linha 1".into()),
                    },
                    ProposedImportEntryInput {
                        line_no: Some(2),
                        payload: buy_payload(
                            acct,
                            None,
                            Some("NOVO11"),
                            "2026-05-15",
                            "50",
                            "100",
                            "BRL",
                            None,
                            Some("sol-tx-2"),
                        ),
                        source_ref: Some("página 1, linha 2".into()),
                    },
                ],
                new_assets: vec![ProposedNewAsset {
                    asset_ref: "NOVO11".into(),
                    kind: AssetKind::Fii,
                    symbol: Some("NOVO11".into()),
                    name: "Fundo Imobiliário Novo".into(),
                    currency: Currency::brl(),
                    identifiers: json!({}),
                    terms: json!({}),
                    reserved: false,
                    price_source: None,
                    kind_uncertain: false,
                }],
                declared_positions: vec![
                    NewImportDeclaredPosition {
                        account_id: acct,
                        asset_ref: "EXEM3".into(),
                        date: date(2026, 5, 31),
                        quantity: dec("100"),
                    },
                    NewImportDeclaredPosition {
                        account_id: acct,
                        asset_ref: "NOVO11".into(),
                        date: date(2026, 5, 31),
                        quantity: dec("50"),
                    },
                ],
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

    assert_eq!(added.batch.status, ImportBatchStatus::Validated);
    assert!(added.batch.validation.valid_for_commit);
    assert!(added.batch.validation.blockers.is_empty());
    assert_eq!(added.batch.validation.reconciliations.len(), 2);
    assert!(
        added
            .batch
            .validation
            .reconciliations
            .iter()
            .all(|r| r.matches)
    );

    // 3. Inspect via import_batch_get and import_batch_list
    let detail = service
        .execute::<ImportBatchGet>(
            actor(),
            TokenProfile::Full,
            ImportBatchGetInput {
                batch_id: created.batch.id,
            },
        )
        .await
        .expect("import_batch_get");
    assert_eq!(detail.document.id, doc_id);
    assert_eq!(detail.entries.len(), 2);
    assert_eq!(detail.declared_positions.len(), 2);

    let list = service
        .execute::<ImportBatchList>(
            actor(),
            TokenProfile::Full,
            ImportBatchListInput {
                status: Some(ImportBatchStatus::Validated),
                account_id: Some(acct),
                ..ImportBatchListInput::default()
            },
        )
        .await
        .expect("import_batch_list");
    assert_eq!(list.items.len(), 1);

    // 4. Dry-run commit simulates effects without mutating state
    let dry = service
        .execute::<ImportBatchCommit>(
            actor(),
            TokenProfile::Full,
            ImportBatchCommitInput {
                batch_id: created.batch.id,
                companion_batch_ids: Vec::new(),
                allow_mismatch: false,
                reason: None,
                dry_run: true,
                idempotency_key: None,
            },
        )
        .await
        .expect("dry_run commit");
    assert!(dry.dry_run);
    assert!(dry.audit_id.is_none());
    assert_eq!(dry.committed_entry_ids.len(), 2);
    assert_eq!(dry.created_asset_ids.len(), 1);

    let still_validated = service
        .execute::<ImportBatchGet>(
            actor(),
            TokenProfile::Full,
            ImportBatchGetInput {
                batch_id: created.batch.id,
            },
        )
        .await
        .expect("batch still validated after dry_run");
    assert_eq!(still_validated.batch.status, ImportBatchStatus::Validated);

    // 5. Real commit
    let committed = service
        .execute::<ImportBatchCommit>(
            actor(),
            TokenProfile::Full,
            ImportBatchCommitInput {
                batch_id: created.batch.id,
                companion_batch_ids: Vec::new(),
                allow_mismatch: false,
                reason: None,
                dry_run: false,
                idempotency_key: Some("commit-ai-1".into()),
            },
        )
        .await
        .expect("real commit");
    assert!(!committed.dry_run);
    let commit_audit_id = committed.audit_id.expect("audit_id present");
    assert_eq!(committed.batch.status, ImportBatchStatus::Committed);
    assert_eq!(committed.committed_entry_ids.len(), 2);
    assert_eq!(committed.created_asset_ids.len(), 1);
    let created_asset_id = committed.created_asset_ids[0];
    assert_eq!(committed.position_effects.len(), 2);

    // overview_get pending.import_batches drops back to 0
    let ov2 = service
        .execute::<OverviewGet>(actor(), TokenProfile::Full, OverviewGetInput {})
        .await
        .expect("overview_get after commit");
    assert_eq!(ov2.pending.import_batches, 0);

    // Positions exist
    let pos_after = service
        .execute::<PositionList>(actor(), TokenProfile::Full, PositionListInput::default())
        .await
        .expect("position_list");
    assert_eq!(pos_after.items.len(), 2);

    // 6. audit_undo reverts batch to `reverted`, voids entries, zeroes positions, keeps created asset in catalog
    let undone = service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: commit_audit_id,
                confirm: true,
                reason: Some("Extrato enviado por engano".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("audit_undo on commit");
    assert_eq!(undone.undone_audit_id, commit_audit_id);

    let reverted = service
        .execute::<ImportBatchGet>(
            actor(),
            TokenProfile::Full,
            ImportBatchGetInput {
                batch_id: created.batch.id,
            },
        )
        .await
        .expect("import_batch_get after undo");
    assert_eq!(reverted.batch.status, ImportBatchStatus::Reverted);
    assert!(reverted.batch.reverted_at.is_some());

    let active_entries = service
        .execute::<EntryList>(actor(), TokenProfile::Full, EntryListInput::default())
        .await
        .expect("entry_list");
    assert!(active_entries.items.is_empty());

    let pos_reverted = service
        .execute::<PositionList>(actor(), TokenProfile::Full, PositionListInput::default())
        .await
        .expect("position_list after undo");
    assert!(pos_reverted.items.is_empty());

    // Created asset remains in catalog without position (per docs/integracoes/importacao.md)
    let asset_still_exists = service
        .execute::<AssetGet>(
            actor(),
            TokenProfile::Full,
            AssetGetInput {
                id: Some(created_asset_id),
                kind: None,
                symbol: None,
            },
        )
        .await
        .expect("created asset remains in catalog");
    assert_eq!(asset_still_exists.asset.symbol.as_deref(), Some("NOVO11"));
}

// ============================================================================
// 4. Re-importing identical entries marks all as duplicate & commits 0 duplicates
// ============================================================================

#[tokio::test]
async fn reimporting_identical_entries_marks_all_duplicate_and_commits_zero() {
    let (service, _store) = test_service_on(date(2026, 12, 8));
    let inst = seed_institution(&service, "Corretora Norte").await;
    let acct = seed_account(&service, inst, "Norte Ações", TrackingMode::Ledger, None).await;
    let asset = seed_asset(
        &service,
        AssetKind::StockBr,
        Some("EXEM3"),
        "Exemplo S.A.",
        Currency::brl(),
    )
    .await;

    let doc1 = register_sample_doc(&service, "extrato-1.csv", "batch 1").await;
    let b1 = service
        .execute::<ImportBatchCreate>(
            actor(),
            TokenProfile::Full,
            ImportBatchCreateInput {
                document_id: doc1,
                account_id: Some(acct),
                period_start: Some(date(2026, 4, 1)),
                period_end: Some(date(2026, 4, 30)),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create b1");

    let e1 = buy_payload(
        acct,
        Some(asset),
        None,
        "2026-04-05",
        "10",
        "30",
        "BRL",
        None,
        None,
    );
    let e2 = buy_payload(
        acct,
        Some(asset),
        None,
        "2026-04-12",
        "20",
        "32",
        "BRL",
        None,
        Some("ext-norte-2"),
    );

    service
        .execute::<ImportBatchAddEntries>(
            actor(),
            TokenProfile::Full,
            ImportBatchAddEntriesInput {
                batch_id: b1.batch.id,
                entries: vec![
                    ProposedImportEntryInput {
                        line_no: Some(1),
                        payload: e1.clone(),
                        source_ref: None,
                    },
                    ProposedImportEntryInput {
                        line_no: Some(2),
                        payload: e2.clone(),
                        source_ref: None,
                    },
                ],
                new_assets: Vec::new(),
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
        .expect("add b1");

    service
        .execute::<ImportBatchCommit>(
            actor(),
            TokenProfile::Full,
            ImportBatchCommitInput {
                batch_id: b1.batch.id,
                companion_batch_ids: Vec::new(),
                allow_mismatch: false,
                reason: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("commit b1");

    // Re-import the exact same 2 entries in a second batch
    let doc2 = register_sample_doc(&service, "extrato-2.csv", "batch 2 reimport").await;
    let b2 = service
        .execute::<ImportBatchCreate>(
            actor(),
            TokenProfile::Full,
            ImportBatchCreateInput {
                document_id: doc2,
                account_id: Some(acct),
                period_start: Some(date(2026, 4, 1)),
                period_end: Some(date(2026, 4, 30)),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create b2");

    let added2 = service
        .execute::<ImportBatchAddEntries>(
            actor(),
            TokenProfile::Full,
            ImportBatchAddEntriesInput {
                batch_id: b2.batch.id,
                entries: vec![
                    ProposedImportEntryInput {
                        line_no: Some(1),
                        payload: e1,
                        source_ref: None,
                    },
                    ProposedImportEntryInput {
                        line_no: Some(2),
                        payload: e2,
                        source_ref: None,
                    },
                ],
                new_assets: Vec::new(),
                declared_positions: vec![NewImportDeclaredPosition {
                    account_id: acct,
                    asset_ref: "EXEM3".into(),
                    date: date(2026, 4, 30),
                    quantity: dec("30"),
                }],
                exclude_entry_ids: Vec::new(),
                include_duplicate_ids: Vec::new(),
                answers: Vec::new(),
                companion_batch_ids: Vec::new(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("add b2");

    assert_eq!(added2.batch.status, ImportBatchStatus::Validated);
    assert!(
        added2
            .entries
            .iter()
            .all(|e| e.status == ImportEntryStatus::Duplicate)
    );
    assert!(
        added2
            .batch
            .validation
            .warnings
            .iter()
            .any(|w| w.code == "probable_duplicate")
    );
    // Period overlap warning also fires for overlapping committed batch
    assert!(
        added2
            .batch
            .validation
            .warnings
            .iter()
            .any(|w| w.code == "period_overlap")
    );

    // Committing b2 inserts 0 duplicates and preserves position = 30
    let committed2 = service
        .execute::<ImportBatchCommit>(
            actor(),
            TokenProfile::Full,
            ImportBatchCommitInput {
                batch_id: b2.batch.id,
                companion_batch_ids: Vec::new(),
                allow_mismatch: false,
                reason: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("commit b2 with 0 duplicates");
    assert!(committed2.committed_entry_ids.is_empty());
    assert_eq!(committed2.skipped_duplicate_count, 2);

    let entries = service
        .execute::<EntryList>(actor(), TokenProfile::Full, EntryListInput::default())
        .await
        .expect("entry_list");
    assert_eq!(entries.items.len(), 2);
}

// ============================================================================
// 5. Planted error blocked by position reconciliation; allow_mismatch surfaces in data_quality_get
// ============================================================================

#[tokio::test]
async fn position_mismatch_blocks_and_allow_mismatch_surfaces_in_data_quality() {
    let (service, _store) = test_service_on(date(2026, 12, 8));
    let inst = seed_institution(&service, "Corretora Leste").await;
    let acct = seed_account(&service, inst, "Leste Ações", TrackingMode::Ledger, None).await;
    let asset = seed_asset(
        &service,
        AssetKind::Fii,
        Some("FIIX11"),
        "FII Exemplo",
        Currency::brl(),
    )
    .await;

    let doc_id = register_sample_doc(&service, "extrato-fii.pdf", "fii").await;
    let b = service
        .execute::<ImportBatchCreate>(
            actor(),
            TokenProfile::Full,
            ImportBatchCreateInput {
                document_id: doc_id,
                account_id: Some(acct),
                period_start: Some(date(2026, 7, 1)),
                period_end: Some(date(2026, 7, 31)),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create batch");

    // Planted error: batch says 140 shares bought, but statement declares 150 shares!
    let added = service
        .execute::<ImportBatchAddEntries>(
            actor(),
            TokenProfile::Full,
            ImportBatchAddEntriesInput {
                batch_id: b.batch.id,
                entries: vec![ProposedImportEntryInput {
                    line_no: Some(1),
                    payload: buy_payload(
                        acct,
                        Some(asset),
                        None,
                        "2026-07-10",
                        "140",
                        "10",
                        "BRL",
                        None,
                        None,
                    ),
                    source_ref: Some("pág 1".into()),
                }],
                new_assets: Vec::new(),
                declared_positions: vec![NewImportDeclaredPosition {
                    account_id: acct,
                    asset_ref: "FIIX11".into(),
                    date: date(2026, 7, 31),
                    quantity: dec("150"),
                }],
                exclude_entry_ids: Vec::new(),
                include_duplicate_ids: Vec::new(),
                answers: Vec::new(),
                companion_batch_ids: Vec::new(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("add mismatched entry");

    assert_eq!(added.batch.status, ImportBatchStatus::Draft);
    assert!(!added.batch.validation.valid_for_commit);
    assert_eq!(added.batch.validation.blockers.len(), 1);
    assert_eq!(added.batch.validation.blockers[0].code, "position_mismatch");
    assert_eq!(
        added.batch.validation.reconciliations[0].difference,
        dec("-10")
    );
    assert!(!added.batch.validation.reconciliations[0].matches);

    // Normal commit blocked
    let err = service
        .execute::<ImportBatchCommit>(
            actor(),
            TokenProfile::Full,
            ImportBatchCommitInput {
                batch_id: b.batch.id,
                companion_batch_ids: Vec::new(),
                allow_mismatch: false,
                reason: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("commit blocked by position_mismatch");
    assert_eq!(err.code, AppErrorCode::Conflict);

    // allow_mismatch without reason rejected
    let err_no_reason = service
        .execute::<ImportBatchCommit>(
            actor(),
            TokenProfile::Full,
            ImportBatchCommitInput {
                batch_id: b.batch.id,
                companion_batch_ids: Vec::new(),
                allow_mismatch: true,
                reason: Some("   ".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("allow_mismatch requires non-empty reason");
    assert_eq!(err_no_reason.code, AppErrorCode::ValidationFailed);

    // allow_mismatch + reason commits and surfaces in data_quality_get
    let committed = service
        .execute::<ImportBatchCommit>(
            actor(),
            TokenProfile::Full,
            ImportBatchCommitInput {
                batch_id: b.batch.id,
                companion_batch_ids: Vec::new(),
                allow_mismatch: true,
                reason: Some("10 cotas bonificadas ainda em liquidação".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("commit with allow_mismatch");
    assert_eq!(committed.batch.status, ImportBatchStatus::Committed);
    assert!(committed.batch.validation.unresolved_divergence);

    let dq = service
        .execute::<DataQualityGet>(actor(), TokenProfile::Full, DataQualityGetInput::default())
        .await
        .expect("data_quality_get");
    assert_eq!(dq.import_divergences.len(), 1);
    assert_eq!(dq.import_divergences[0].batch_id, b.batch.id);
    assert_eq!(
        dq.import_divergences[0].reason,
        "10 cotas bonificadas ainda em liquidação"
    );

    // Undoing the commit removes the divergence from data_quality_get
    service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: committed.audit_id.expect("audit_id"),
                confirm: true,
                reason: Some("Corrigir extrato completo".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("undo allow_mismatch commit");

    let dq_after = service
        .execute::<DataQualityGet>(actor(), TokenProfile::Full, DataQualityGetInput::default())
        .await
        .expect("data_quality_get after undo");
    assert!(dq_after.import_divergences.is_empty());
}

// ============================================================================
// 6. Opening position replacement (Q-55): match replaces & pulls back history; mismatch blocks
// ============================================================================

#[tokio::test]
async fn opening_position_replacement_matches_replaces_and_qty_mismatch_blocks() {
    let (service, _store) = test_service_on(date(2026, 12, 8));
    let inst = seed_institution(&service, "Corretora Sul").await;
    let acct = seed_account(
        &service,
        inst,
        "Sul Ações",
        TrackingMode::Ledger,
        Some(date(2026, 6, 1)),
    )
    .await;
    let stock = seed_asset(
        &service,
        AssetKind::StockBr,
        Some("SULA3"),
        "Sul Exemplo ON",
        Currency::brl(),
    )
    .await;
    let btc = seed_asset(
        &service,
        AssetKind::Crypto,
        Some("BTC"),
        "Bitcoin",
        Currency::brl(),
    )
    .await;

    // Seed existing opening_position on 2026-06-01: 100 SULA3 @ R$20 (total cost 2000)
    let open_rec = service
        .execute::<EntryRecord>(
            actor(),
            TokenProfile::Full,
            EntryRecordInput {
                entries: vec![NewLedgerEntry {
                    account_id: acct,
                    date: date(2026, 6, 1),
                    settlement_date: None,
                    entry_type: EntryType::OpeningPosition,
                    asset_id: Some(stock),
                    quantity: Some(dec("100")),
                    unit_price: Some(dec("20")),
                    gross_amount: Some(dec("2000")),
                    fees: None,
                    tax_withheld: None,
                    net_amount: dec("2000"),
                    currency: Currency::brl(),
                    fx_rate: None,
                    counterpart_account_id: None,
                    related_entry_id: None,
                    external_id: None,
                    source: EntrySource::Manual,
                    notes: Some("Posição inicial manual".into()),
                }],
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("record opening_position");
    let opening_id = open_rec.created_ids[0];

    // Case A: historical entries with WRONG quantity (80 != 100) -> BLOCKER!
    let doc_bad = register_sample_doc(&service, "hist-bad.csv", "hist bad").await;
    let b_bad = service
        .execute::<ImportBatchCreate>(
            actor(),
            TokenProfile::Full,
            ImportBatchCreateInput {
                document_id: doc_bad,
                account_id: Some(acct),
                period_start: None,
                period_end: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create b_bad");
    let bad_res = service
        .execute::<ImportBatchAddEntries>(
            actor(),
            TokenProfile::Full,
            ImportBatchAddEntriesInput {
                batch_id: b_bad.batch.id,
                entries: vec![ProposedImportEntryInput {
                    line_no: Some(1),
                    payload: buy_payload(
                        acct,
                        Some(stock),
                        None,
                        "2026-03-01",
                        "80",
                        "20",
                        "BRL",
                        None,
                        None,
                    ),
                    source_ref: None,
                }],
                new_assets: Vec::new(),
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
        .expect("add b_bad");
    assert_eq!(bad_res.batch.status, ImportBatchStatus::Draft);
    assert!(
        bad_res
            .batch
            .validation
            .blockers
            .iter()
            .any(|b| b.code == "opening_position_quantity_mismatch")
    );
    assert!(!bad_res.batch.validation.opening_replacements[0].quantity_matches);

    // Discard bad batch
    service
        .execute::<ImportBatchDiscard>(
            actor(),
            TokenProfile::Full,
            ImportBatchDiscardInput {
                batch_id: b_bad.batch.id,
                confirm: true,
                reason: Some("Quantidade histórica incompleta".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("discard b_bad");

    // Case B: historical entries with matching qty (100) but different cost (2500 vs 2000) -> Warning!
    let doc_cost = register_sample_doc(&service, "hist-cost.csv", "hist cost").await;
    let b_cost = service
        .execute::<ImportBatchCreate>(
            actor(),
            TokenProfile::Full,
            ImportBatchCreateInput {
                document_id: doc_cost,
                account_id: Some(acct),
                period_start: None,
                period_end: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create b_cost");
    let cost_res = service
        .execute::<ImportBatchAddEntries>(
            actor(),
            TokenProfile::Full,
            ImportBatchAddEntriesInput {
                batch_id: b_cost.batch.id,
                entries: vec![ProposedImportEntryInput {
                    line_no: Some(1),
                    payload: buy_payload(
                        acct,
                        Some(stock),
                        None,
                        "2026-03-01",
                        "100",
                        "25",
                        "BRL",
                        None,
                        None,
                    ),
                    source_ref: None,
                }],
                new_assets: Vec::new(),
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
        .expect("add b_cost");
    assert_eq!(cost_res.batch.status, ImportBatchStatus::Validated);
    assert!(cost_res.batch.validation.blockers.is_empty());
    assert!(
        cost_res
            .batch
            .validation
            .warnings
            .iter()
            .any(|w| w.code == "opening_position_cost_mismatch")
    );
    assert!(cost_res.batch.validation.opening_replacements[0].quantity_matches);
    assert!(!cost_res.batch.validation.opening_replacements[0].cost_matches);

    service
        .execute::<ImportBatchDiscard>(
            actor(),
            TokenProfile::Full,
            ImportBatchDiscardInput {
                batch_id: b_cost.batch.id,
                confirm: true,
                reason: Some("Usar lote com custo exato".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("discard b_cost");

    // Case C: historical entries matching BOTH qty (60 + 40 = 100) and cost (1200 + 800 = 2000)
    let doc_ok = register_sample_doc(&service, "hist-ok.csv", "hist ok").await;
    let b_ok = service
        .execute::<ImportBatchCreate>(
            actor(),
            TokenProfile::Full,
            ImportBatchCreateInput {
                document_id: doc_ok,
                account_id: Some(acct),
                period_start: None,
                period_end: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create b_ok");
    let ok_res = service
        .execute::<ImportBatchAddEntries>(
            actor(),
            TokenProfile::Full,
            ImportBatchAddEntriesInput {
                batch_id: b_ok.batch.id,
                entries: vec![
                    ProposedImportEntryInput {
                        line_no: Some(1),
                        payload: buy_payload(
                            acct,
                            Some(stock),
                            None,
                            "2026-02-10",
                            "60",
                            "20",
                            "BRL",
                            None,
                            None,
                        ),
                        source_ref: None,
                    },
                    ProposedImportEntryInput {
                        line_no: Some(2),
                        payload: buy_payload(
                            acct,
                            Some(stock),
                            None,
                            "2026-04-15",
                            "40",
                            "20",
                            "BRL",
                            None,
                            None,
                        ),
                        source_ref: None,
                    },
                ],
                new_assets: Vec::new(),
                declared_positions: vec![NewImportDeclaredPosition {
                    account_id: acct,
                    asset_ref: "SULA3".into(),
                    date: date(2026, 6, 1),
                    quantity: dec("100"),
                }],
                exclude_entry_ids: Vec::new(),
                include_duplicate_ids: Vec::new(),
                answers: Vec::new(),
                companion_batch_ids: Vec::new(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("add b_ok");
    assert_eq!(ok_res.batch.status, ImportBatchStatus::Validated);
    assert!(ok_res.batch.validation.blockers.is_empty());
    assert_eq!(ok_res.batch.validation.opening_replacements.len(), 1);
    assert!(ok_res.batch.validation.opening_replacements[0].quantity_matches);
    assert!(ok_res.batch.validation.opening_replacements[0].cost_matches);

    let committed = service
        .execute::<ImportBatchCommit>(
            actor(),
            TokenProfile::Full,
            ImportBatchCommitInput {
                batch_id: b_ok.batch.id,
                companion_batch_ids: Vec::new(),
                allow_mismatch: false,
                reason: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("commit opening replacement");
    assert_eq!(committed.replaced_opening_entry_ids, vec![opening_id]);

    // Final position must remain 100 (NOT 200!)
    let positions = service
        .execute::<PositionList>(actor(), TokenProfile::Full, PositionListInput::default())
        .await
        .expect("position_list");
    assert_eq!(positions.items.len(), 1);
    assert_eq!(positions.items[0].quantity.value(), dec("100"));

    // Account history_complete_since pulled back to 2026-02-10
    let accts = service
        .execute::<AccountList>(actor(), TokenProfile::Full, AccountListInput::default())
        .await
        .expect("account_list");
    let updated_acct = accts.items.iter().find(|a| a.account.id == acct).unwrap();
    assert_eq!(
        updated_acct.account.history_complete_since,
        Some(date(2026, 2, 10))
    );

    // Undo restores opening_position AND history_complete_since back to 2026-06-01
    service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: committed.audit_id.expect("audit_id"),
                confirm: true,
                reason: Some("Desfazer substituição de histórico".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("undo opening replacement");

    let accts_after = service
        .execute::<AccountList>(actor(), TokenProfile::Full, AccountListInput::default())
        .await
        .expect("account_list after undo");
    let restored_acct = accts_after
        .items
        .iter()
        .find(|a| a.account.id == acct)
        .unwrap();
    assert_eq!(
        restored_acct.account.history_complete_since,
        Some(date(2026, 6, 1))
    );

    let positions_after = service
        .execute::<PositionList>(actor(), TokenProfile::Full, PositionListInput::default())
        .await
        .expect("position_list after undo");
    assert_eq!(positions_after.items.len(), 1);
    assert_eq!(positions_after.items[0].quantity.value(), dec("100"));

    // Also verify Crypto 1e-8 quantity tolerance (Q-55)
    service
        .execute::<EntryRecord>(
            actor(),
            TokenProfile::Full,
            EntryRecordInput {
                entries: vec![NewLedgerEntry {
                    account_id: acct,
                    date: date(2026, 6, 1),
                    settlement_date: None,
                    entry_type: EntryType::OpeningPosition,
                    asset_id: Some(btc),
                    quantity: Some(dec("1.00000000")),
                    unit_price: Some(dec("500000")),
                    gross_amount: Some(dec("500000")),
                    fees: None,
                    tax_withheld: None,
                    net_amount: dec("500000"),
                    currency: Currency::brl(),
                    fx_rate: None,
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
        .expect("crypto opening");

    let doc_btc = register_sample_doc(&service, "btc-hist.csv", "btc").await;
    let b_btc = service
        .execute::<ImportBatchCreate>(
            actor(),
            TokenProfile::Full,
            ImportBatchCreateInput {
                document_id: doc_btc,
                account_id: Some(acct),
                period_start: None,
                period_end: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("btc batch");
    let btc_res = service
        .execute::<ImportBatchAddEntries>(
            actor(),
            TokenProfile::Full,
            ImportBatchAddEntriesInput {
                batch_id: b_btc.batch.id,
                entries: vec![ProposedImportEntryInput {
                    line_no: Some(1),
                    payload: json!({
                        "account_id": acct,
                        "date": "2026-03-01",
                        "type": "buy",
                        "asset_id": btc,
                        "quantity": "0.99999999",
                        "unit_price": "500000",
                        "gross_amount": "500000",
                        "net_amount": "500000",
                        "currency": "BRL",
                        "source": "ai",
                    }),
                    source_ref: None,
                }],
                new_assets: Vec::new(),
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
        .expect("btc within 1e-8 tolerance");
    assert_eq!(btc_res.batch.status, ImportBatchStatus::Validated);
    assert!(btc_res.batch.validation.opening_replacements[0].quantity_matches);
}

// ============================================================================
// 7. All remaining blockers & warnings (insufficient_position, undefined_asset,
//    incompatible_account_mode, missing_fx_rate, price_deviation, period_gap,
//    no_declared_position, adjustment_present)
// ============================================================================

#[tokio::test]
async fn validator_detects_all_blockers_and_warnings() {
    let (service, _store) = test_service_on(date(2026, 12, 8));
    let inst = seed_institution(&service, "Banco Oeste").await;
    let ledger_acct = seed_account(
        &service,
        inst,
        "Oeste Corretora",
        TrackingMode::Ledger,
        None,
    )
    .await;
    let balance_acct = seed_account(
        &service,
        inst,
        "Oeste Conta Corrente",
        TrackingMode::Balance,
        None,
    )
    .await;
    let asset = seed_asset(
        &service,
        AssetKind::StockBr,
        Some("OEST3"),
        "Oeste S.A.",
        Currency::brl(),
    )
    .await;

    // Seed stored price = R$100 on 2026-09-10 so buy at R$150 triggers >25% price_deviation
    service
        .execute::<PriceRecord>(
            actor(),
            TokenProfile::Full,
            PriceRecordInput {
                asset_id: asset,
                date: date(2026, 9, 10),
                close: dec("100"),
                currency: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("record price");

    // Commit a prior batch covering 2026-08-01..2026-08-31 to trigger period_gap in September
    let doc_aug = register_sample_doc(&service, "ago.csv", "agosto").await;
    let b_aug = service
        .execute::<ImportBatchCreate>(
            actor(),
            TokenProfile::Full,
            ImportBatchCreateInput {
                document_id: doc_aug,
                account_id: Some(ledger_acct),
                period_start: Some(date(2026, 8, 1)),
                period_end: Some(date(2026, 8, 31)),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("b_aug");
    service
        .execute::<ImportBatchAddEntries>(
            actor(),
            TokenProfile::Full,
            ImportBatchAddEntriesInput {
                batch_id: b_aug.batch.id,
                entries: vec![ProposedImportEntryInput {
                    line_no: Some(1),
                    payload: buy_payload(
                        ledger_acct,
                        Some(asset),
                        None,
                        "2026-08-15",
                        "10",
                        "100",
                        "BRL",
                        None,
                        None,
                    ),
                    source_ref: None,
                }],
                new_assets: Vec::new(),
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
        .expect("add aug");
    service
        .execute::<ImportBatchCommit>(
            actor(),
            TokenProfile::Full,
            ImportBatchCommitInput {
                batch_id: b_aug.batch.id,
                companion_batch_ids: Vec::new(),
                allow_mismatch: false,
                reason: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("commit aug");

    // Batch with all remaining blockers:
    // - incompatible_account_mode (buy on balance_acct)
    // - undefined_asset (asset_ref: "INEXISTENTE3")
    // - missing_fx_rate (USD without fx_rate or stored PTAX)
    // - entry_validation_failed (future date)
    // - insufficient_position (sell 50 when only 10 owned)
    let doc_err = register_sample_doc(&service, "erros.csv", "erros").await;
    let b_err = service
        .execute::<ImportBatchCreate>(
            actor(),
            TokenProfile::Full,
            ImportBatchCreateInput {
                document_id: doc_err,
                account_id: Some(ledger_acct),
                period_start: None,
                period_end: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("b_err");
    let err_out = service
        .execute::<ImportBatchAddEntries>(
            actor(),
            TokenProfile::Full,
            ImportBatchAddEntriesInput {
                batch_id: b_err.batch.id,
                entries: vec![
                    ProposedImportEntryInput {
                        line_no: Some(1),
                        payload: buy_payload(
                            balance_acct,
                            Some(asset),
                            None,
                            "2026-09-10",
                            "1",
                            "100",
                            "BRL",
                            None,
                            None,
                        ),
                        source_ref: None,
                    },
                    ProposedImportEntryInput {
                        line_no: Some(2),
                        payload: buy_payload(
                            ledger_acct,
                            None,
                            Some("INEXISTENTE3"),
                            "2026-09-10",
                            "1",
                            "100",
                            "BRL",
                            None,
                            None,
                        ),
                        source_ref: None,
                    },
                    ProposedImportEntryInput {
                        line_no: Some(3),
                        payload: buy_payload(
                            ledger_acct,
                            Some(asset),
                            None,
                            "2026-09-10",
                            "1",
                            "20",
                            "USD",
                            None,
                            None,
                        ),
                        source_ref: None,
                    },
                    ProposedImportEntryInput {
                        line_no: Some(4),
                        payload: buy_payload(
                            ledger_acct,
                            Some(asset),
                            None,
                            "2027-01-01",
                            "1",
                            "100",
                            "BRL",
                            None,
                            None,
                        ),
                        source_ref: None,
                    },
                    ProposedImportEntryInput {
                        line_no: Some(5),
                        payload: sell_payload(ledger_acct, asset, "2026-09-10", "50", "100"),
                        source_ref: None,
                    },
                ],
                new_assets: Vec::new(),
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
        .expect("add b_err");

    let blocker_codes: Vec<&str> = err_out
        .batch
        .validation
        .blockers
        .iter()
        .map(|b| b.code.as_str())
        .collect();
    assert!(blocker_codes.contains(&"incompatible_account_mode"));
    assert!(blocker_codes.contains(&"undefined_asset"));
    assert!(blocker_codes.contains(&"missing_fx_rate"));
    assert!(blocker_codes.contains(&"entry_validation_failed"));
    assert!(blocker_codes.contains(&"insufficient_position"));

    // Now test warnings: price_deviation (>25%), period_gap, no_declared_position, adjustment_present
    let doc_warn = register_sample_doc(&service, "avisos.csv", "avisos").await;
    let b_warn = service
        .execute::<ImportBatchCreate>(
            actor(),
            TokenProfile::Full,
            ImportBatchCreateInput {
                document_id: doc_warn,
                account_id: Some(ledger_acct),
                period_start: Some(date(2026, 9, 10)),
                period_end: Some(date(2026, 9, 15)),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("b_warn");
    let warn_out = service
        .execute::<ImportBatchAddEntries>(
            actor(),
            TokenProfile::Full,
            ImportBatchAddEntriesInput {
                batch_id: b_warn.batch.id,
                entries: vec![
                    ProposedImportEntryInput {
                        line_no: Some(1),
                        payload: buy_payload(
                            ledger_acct,
                            Some(asset),
                            None,
                            "2026-09-10",
                            "5",
                            "150",
                            "BRL",
                            None,
                            None,
                        ),
                        source_ref: None,
                    },
                    ProposedImportEntryInput {
                        line_no: Some(2),
                        payload: json!({
                            "account_id": ledger_acct,
                            "date": "2026-09-12",
                            "type": "adjustment",
                            "net_amount": "0",
                            "currency": "BRL",
                            "source": "ai",
                            "notes": "Ajuste de arredondamento",
                        }),
                        source_ref: None,
                    },
                ],
                new_assets: Vec::new(),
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
        .expect("add b_warn");

    assert_eq!(warn_out.batch.status, ImportBatchStatus::Validated);
    let warn_codes: Vec<&str> = warn_out
        .batch
        .validation
        .warnings
        .iter()
        .map(|w| w.code.as_str())
        .collect();
    assert!(warn_codes.contains(&"price_deviation"));
    assert!(warn_codes.contains(&"period_gap"));
    assert!(warn_codes.contains(&"no_declared_position"));
    assert!(warn_codes.contains(&"adjustment_present"));
}

// ============================================================================
// 8. import_run with wired ImporterPort + automatic pre-import-<id> restore point
// ============================================================================

struct MockCsvImporter {
    account_id: i64,
    asset_id: i64,
}

impl ImporterPort for MockCsvImporter {
    fn recognize_importer(&self, filename: &str, _mime: &str, _content: &[u8]) -> Option<String> {
        if filename.ends_with(".mock.csv") {
            Some("mock_trades".to_string())
        } else {
            None
        }
    }

    fn extract_text(&self, _filename: &str, _mime: &str, content: &[u8]) -> Option<String> {
        String::from_utf8(content.to_vec()).ok()
    }

    fn run_importer(
        &self,
        importer_name: Option<&str>,
        _doc: &DocumentWithContent,
        _accounts: &[Account],
        _assets: &[Asset],
        _institution_map: &BTreeMap<String, i64>,
        _prices: &[Price],
        _fx_rates: &[FxRate],
    ) -> Result<ImporterRunOutput, AppError> {
        let name = importer_name.unwrap_or("mock_trades").to_string();
        Ok(ImporterRunOutput {
            importer_name: name,
            period_start: Some(date(2026, 10, 1)),
            period_end: Some(date(2026, 10, 31)),
            entries: vec![
                ImporterProposedEntry {
                    line_no: 1,
                    payload: buy_payload(
                        self.account_id,
                        Some(self.asset_id),
                        None,
                        "2026-10-05",
                        "10",
                        "50",
                        "BRL",
                        None,
                        Some("mock-1"),
                    ),
                    source_ref: Some("linha 2".into()),
                },
                ImporterProposedEntry {
                    line_no: 2,
                    payload: buy_payload(
                        self.account_id,
                        Some(self.asset_id),
                        None,
                        "2026-10-10",
                        "15",
                        "52",
                        "BRL",
                        None,
                        Some("mock-2"),
                    ),
                    source_ref: Some("linha 3".into()),
                },
            ],
            declared_positions: vec![NewImportDeclaredPosition {
                account_id: self.account_id,
                asset_ref: "MOCK3".into(),
                date: date(2026, 10, 31),
                quantity: dec("25"),
            }],
            new_assets: Vec::new(),
            warnings: vec![BatchIssue {
                code: "unparsed_line".to_string(),
                severity: BatchIssueSeverity::Warning,
                message: "Linha 4 não reconhecida pelo importador.".to_string(),
                line_no: Some(4),
                field: None,
            }],
        })
    }
}

#[tokio::test]
async fn import_run_uses_importer_port_and_commit_creates_restore_point_above_threshold() {
    let store = Arc::new(InMemoryStore::new());
    let clock = Arc::new(FixedClock::from_date(date(2026, 12, 8)));
    let base_service = AppService::new(store.clone(), clock.clone());
    let inst = seed_institution(&base_service, "Corretora Mock").await;
    let acct = seed_account(
        &base_service,
        inst,
        "Mock Ações",
        TrackingMode::Ledger,
        None,
    )
    .await;
    let asset = seed_asset(
        &base_service,
        AssetKind::StockBr,
        Some("MOCK3"),
        "Mock S.A.",
        Currency::brl(),
    )
    .await;

    // Set restore point threshold to 2 for fast test verification
    store
        .with_write(false, |tx| {
            tx.upsert_setting(
                RESTORE_POINT_THRESHOLD_SETTING_KEY,
                &json!(2),
                "2026-12-08T12:00:00Z",
            )
        })
        .await
        .expect("set threshold");

    let service = base_service.with_importer(Arc::new(MockCsvImporter {
        account_id: acct,
        asset_id: asset,
    }));
    let _ = service.importer();

    let b64 = base64::engine::general_purpose::STANDARD.encode(b"mock csv content");
    let reg = service
        .execute::<DocumentRegister>(
            actor(),
            TokenProfile::Full,
            DocumentRegisterInput {
                content_base64: Some(b64),
                filename: Some("trades.mock.csv".into()),
                ..DocumentRegisterInput::default()
            },
        )
        .await
        .expect("register mock csv");
    assert_eq!(reg.recognized_importer.as_deref(), Some("mock_trades"));

    let run = service
        .execute::<ImportRun>(
            actor(),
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
        .expect("import_run");

    assert_eq!(run.batch.status, ImportBatchStatus::Validated);
    assert_eq!(run.batch.importer.as_deref(), Some("mock_trades"));
    assert_eq!(run.entries.len(), 2);
    assert!(
        run.batch
            .validation
            .warnings
            .iter()
            .any(|w| w.code == "unparsed_line")
    );

    let committed = service
        .execute::<ImportBatchCommit>(
            actor(),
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
        .expect("commit with auto restore point");
    let expected_rp = format!("pre-import-{}", run.batch.id);
    assert_eq!(
        committed.restore_point.as_deref(),
        Some(expected_rp.as_str())
    );

    let rps = service
        .execute::<RestorePointList>(actor(), TokenProfile::Full, RestorePointListInput {})
        .await
        .expect("restore_point_list");
    assert!(rps.items.iter().any(|rp| rp.name == expected_rp));
}

// ============================================================================
// 9. import_batch_discard requires confirm + reason; token profiles block writes
// ============================================================================

#[tokio::test]
async fn import_batch_discard_and_token_profiles_enforced() {
    let (service, _store) = test_service_on(date(2026, 12, 8));
    let doc_id = register_sample_doc(&service, "descarte.csv", "dados").await;
    let created = service
        .execute::<ImportBatchCreate>(
            actor(),
            TokenProfile::Full,
            ImportBatchCreateInput {
                document_id: doc_id,
                account_id: None,
                period_start: None,
                period_end: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create batch");

    // Without confirm -> ConfirmationRequired
    let no_confirm = service
        .execute::<ImportBatchDiscard>(
            actor(),
            TokenProfile::Full,
            ImportBatchDiscardInput {
                batch_id: created.batch.id,
                confirm: false,
                reason: Some("motivo".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("confirm required");
    assert_eq!(no_confirm.code, AppErrorCode::ConfirmationRequired);

    // Without reason -> ConfirmationRequired
    let no_reason = service
        .execute::<ImportBatchDiscard>(
            actor(),
            TokenProfile::Full,
            ImportBatchDiscardInput {
                batch_id: created.batch.id,
                confirm: true,
                reason: Some("  ".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("reason required");
    assert_eq!(no_reason.code, AppErrorCode::ConfirmationRequired);

    // Confirm + reason -> Discarded, and undoable via audit_undo!
    let discarded = service
        .execute::<ImportBatchDiscard>(
            actor(),
            TokenProfile::Full,
            ImportBatchDiscardInput {
                batch_id: created.batch.id,
                confirm: true,
                reason: Some("Arquivo duplicado enviado por engano".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("discard batch");
    assert_eq!(discarded.batch.status, ImportBatchStatus::Discarded);

    service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: discarded.audit_id.expect("audit_id"),
                confirm: true,
                reason: Some("Reabrir lote descartado".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("undo discard");

    let restored = service
        .execute::<ImportBatchGet>(
            actor(),
            TokenProfile::Full,
            ImportBatchGetInput {
                batch_id: created.batch.id,
            },
        )
        .await
        .expect("get restored batch");
    assert_eq!(restored.batch.status, ImportBatchStatus::Draft);
}

#[tokio::test]
async fn read_only_and_unattended_profiles_block_all_phase2_writes_and_allow_reads() {
    let (service, _store) = test_service_on(date(2026, 12, 8));
    let doc_id = register_sample_doc(&service, "perfil.csv", "conteudo").await;
    let created = service
        .execute::<ImportBatchCreate>(
            actor(),
            TokenProfile::Full,
            ImportBatchCreateInput {
                document_id: doc_id,
                account_id: None,
                period_start: None,
                period_end: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create batch");

    let write_calls: [(&str, Value); 6] = [
        (
            "document_register",
            json!({"content_base64": "QQ==", "filename": "a.txt"}),
        ),
        ("import_run", json!({"document_id": doc_id})),
        ("import_batch_create", json!({"document_id": doc_id})),
        (
            "import_batch_add_entries",
            json!({"batch_id": created.batch.id}),
        ),
        ("import_batch_commit", json!({"batch_id": created.batch.id})),
        (
            "import_batch_discard",
            json!({"batch_id": created.batch.id, "confirm": true, "reason": "x"}),
        ),
    ];

    for profile in [TokenProfile::ReadOnly, TokenProfile::Unattended] {
        for (cap, payload) in &write_calls {
            let err = service
                .call_json(cap, actor(), profile, payload.clone())
                .await
                .expect_err("write must be blocked");
            assert_eq!(
                err.code,
                AppErrorCode::NotSupported,
                "profile {profile:?} must block {cap}"
            );
        }

        // All 4 Phase 2 read capabilities succeed
        service
            .call_json("search_text", actor(), profile, json!({"query": "perfil"}))
            .await
            .expect("search_text allowed");
        service
            .call_json("document_list", actor(), profile, json!({}))
            .await
            .expect("document_list allowed");
        service
            .call_json(
                "import_batch_get",
                actor(),
                profile,
                json!({"batch_id": created.batch.id}),
            )
            .await
            .expect("import_batch_get allowed");
        service
            .call_json("import_batch_list", actor(), profile, json!({}))
            .await
            .expect("import_batch_list allowed");
    }
}

// ============================================================================
// 10. search_text: Portuguese accent normalization across documents, entries, assets
// ============================================================================

#[tokio::test]
async fn search_text_normalizes_portuguese_accents_across_entities() {
    assert_eq!(
        normalize_pt_text("Ação Ordinária — Relatório"),
        "acao ordinaria — relatorio"
    );
    assert_eq!(normalize_pt_text("  Órgão   Único  "), "orgao unico");

    let (service, _store) = test_service_on(date(2026, 12, 8));
    let inst = seed_institution(&service, "Corretora Centro").await;
    let acct = seed_account(&service, inst, "Centro Ações", TrackingMode::Ledger, None).await;
    let asset = seed_asset(
        &service,
        AssetKind::StockBr,
        Some("ACAO3"),
        "Ação Brasileira S.A.",
        Currency::brl(),
    )
    .await;

    // Document with accented filename and unaccented + accented text
    register_sample_doc(
        &service,
        "Relatório-Negociação.csv",
        "Resumo da acao ordinaria e bonificacao do trimestre",
    )
    .await;

    // Ledger entry with accented notes
    service
        .execute::<EntryRecord>(
            actor(),
            TokenProfile::Full,
            EntryRecordInput {
                entries: vec![NewLedgerEntry {
                    account_id: acct,
                    date: date(2026, 6, 15),
                    settlement_date: None,
                    entry_type: EntryType::Buy,
                    asset_id: Some(asset),
                    quantity: Some(dec("10")),
                    unit_price: Some(dec("20")),
                    gross_amount: Some(dec("200")),
                    fees: None,
                    tax_withheld: None,
                    net_amount: dec("200"),
                    currency: Currency::brl(),
                    fx_rate: None,
                    counterpart_account_id: None,
                    related_entry_id: None,
                    external_id: None,
                    source: EntrySource::Manual,
                    notes: Some("Operação de compra com revisão de relatório".into()),
                }],
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("record entry");

    // "ação" matches unaccented "acao" in document AND accented "Ação" in asset!
    let res_acao = service
        .execute::<SearchText>(
            actor(),
            TokenProfile::Full,
            SearchTextInput {
                query: "ação".into(),
                entity_types: None,
                limit: None,
            },
        )
        .await
        .expect("search ação");
    assert_eq!(res_acao.normalized_query, "acao");
    assert!(res_acao.items.iter().any(|h| h.entity_type == "document"));
    assert!(res_acao.items.iter().any(|h| h.entity_type == "asset"));

    // "relatorio" (without accent) matches "Relatório" in document AND "relatório" in ledger_entry!
    let res_rel = service
        .execute::<SearchText>(
            actor(),
            TokenProfile::Full,
            SearchTextInput {
                query: "relatorio".into(),
                entity_types: None,
                limit: None,
            },
        )
        .await
        .expect("search relatorio");
    assert!(res_rel.items.iter().any(|h| h.entity_type == "document"));
    assert!(
        res_rel
            .items
            .iter()
            .any(|h| h.entity_type == "ledger_entry")
    );

    // Filter to only `ledger_entry`
    let res_only_entries = service
        .execute::<SearchText>(
            actor(),
            TokenProfile::Full,
            SearchTextInput {
                query: "operacao".into(),
                entity_types: Some(vec!["ledger_entry".into()]),
                limit: Some(10),
            },
        )
        .await
        .expect("search operacao in ledger_entry");
    assert_eq!(res_only_entries.total, 1);
    assert_eq!(res_only_entries.items[0].entity_type, "ledger_entry");
}

#[tokio::test]
async fn exclude_entry_and_force_include_duplicate_work_as_expected() {
    let (service, _store) = test_service_on(date(2026, 12, 8));
    let inst = seed_institution(&service, "Corretora Delta").await;
    let acct = seed_account(&service, inst, "Delta Ações", TrackingMode::Ledger, None).await;
    let asset = seed_asset(
        &service,
        AssetKind::StockBr,
        Some("DELT3"),
        "Delta S.A.",
        Currency::brl(),
    )
    .await;

    // Existing entry so identical line in batch is flagged as probable_duplicate
    let dup_payload = buy_payload(
        acct,
        Some(asset),
        None,
        "2026-06-10",
        "10",
        "25",
        "BRL",
        None,
        None,
    );
    service
        .execute::<EntryRecord>(
            actor(),
            TokenProfile::Full,
            EntryRecordInput {
                entries: vec![serde_json::from_value(dup_payload.clone()).expect("valid entry")],
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("seed existing buy");

    let doc_id = register_sample_doc(&service, "delta.csv", "delta").await;
    let b = service
        .execute::<ImportBatchCreate>(
            actor(),
            TokenProfile::Full,
            ImportBatchCreateInput {
                document_id: doc_id,
                account_id: Some(acct),
                period_start: None,
                period_end: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create batch");

    let added = service
        .execute::<ImportBatchAddEntries>(
            actor(),
            TokenProfile::Full,
            ImportBatchAddEntriesInput {
                batch_id: b.batch.id,
                entries: vec![
                    ProposedImportEntryInput {
                        line_no: Some(1),
                        payload: dup_payload,
                        source_ref: None,
                    },
                    ProposedImportEntryInput {
                        line_no: Some(2),
                        payload: buy_payload(
                            acct,
                            Some(asset),
                            None,
                            "2026-06-11",
                            "5",
                            "26",
                            "BRL",
                            None,
                            None,
                        ),
                        source_ref: None,
                    },
                ],
                new_assets: Vec::new(),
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
        .expect("add 2 entries");
    assert_eq!(added.entries[0].status, ImportEntryStatus::Duplicate);
    assert_eq!(added.entries[1].status, ImportEntryStatus::Pending);

    // Release entry 0 from duplicate AND exclude entry 1
    let adjusted = service
        .execute::<ImportBatchAddEntries>(
            actor(),
            TokenProfile::Full,
            ImportBatchAddEntriesInput {
                batch_id: b.batch.id,
                entries: Vec::new(),
                new_assets: Vec::new(),
                declared_positions: Vec::new(),
                exclude_entry_ids: vec![added.entries[1].id],
                include_duplicate_ids: vec![added.entries[0].id],
                answers: Vec::new(),
                companion_batch_ids: Vec::new(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("adjust statuses");
    assert_eq!(adjusted.entries[0].status, ImportEntryStatus::Pending);
    assert_eq!(adjusted.entries[1].status, ImportEntryStatus::Excluded);

    let committed = service
        .execute::<ImportBatchCommit>(
            actor(),
            TokenProfile::Full,
            ImportBatchCommitInput {
                batch_id: b.batch.id,
                companion_batch_ids: Vec::new(),
                allow_mismatch: false,
                reason: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("commit adjusted batch");
    assert_eq!(committed.committed_entry_ids.len(), 1);
    assert_eq!(committed.skipped_excluded_count, 1);
    assert_eq!(committed.skipped_duplicate_count, 0);

    // Position is now 10 (initial) + 10 (force-included second identical buy) = 20
    let pos = service
        .execute::<PositionList>(actor(), TokenProfile::Full, PositionListInput::default())
        .await
        .expect("position_list");
    assert_eq!(pos.items[0].quantity.value(), dec("20"));
}

// ---------------------------------------------------------------------------
// Saved institution map (`docs/integracoes/importacao.md`, "Várias contas num arquivo").
// ---------------------------------------------------------------------------

#[test]
fn confirmed_institution_map_skips_ambiguous_names_and_keeps_saved_spelling() {
    use pfip_app::InstitutionMapChange;
    use pfip_app::capabilities::import::confirmed_institution_map_changes;

    let current = BTreeMap::from([
        ("Corretora Atlantico".to_string(), 10),
        ("Corretora Serra".to_string(), 20),
    ]);
    let confirmed = vec![
        // Same account as saved, different spelling: no change.
        ("CORRETORA ATLÂNTICO".to_string(), 10),
        // Saved under another account: updated under the saved spelling.
        ("Corretora Serra".to_string(), 21),
        ("Corretora Serra".to_string(), 21),
        // New name: added.
        ("Corretora Vale".to_string(), 30),
        // Rows of one name in two accounts: ambiguous, never saved.
        ("Corretora Mista".to_string(), 40),
        ("Corretora Mista".to_string(), 41),
        // Rows without an account are ignored.
        ("Corretora Nula".to_string(), 0),
    ];

    let changes = confirmed_institution_map_changes(&confirmed, &current);
    assert_eq!(
        changes,
        vec![
            InstitutionMapChange {
                institution: "Corretora Serra".to_string(),
                previous_account_id: Some(20),
                account_id: 21,
            },
            InstitutionMapChange {
                institution: "Corretora Vale".to_string(),
                previous_account_id: None,
                account_id: 30,
            },
        ]
    );
}

#[tokio::test]
async fn reverting_institution_map_changes_keeps_later_changes() {
    use pfip_app::InstitutionMapChange;
    use pfip_app::capabilities::import::{
        INSTITUTION_MAP_SETTING_KEY, revert_institution_map_changes,
    };

    let store = Arc::new(InMemoryStore::new());
    store
        .with_write(false, |tx| {
            tx.upsert_setting(
                INSTITUTION_MAP_SETTING_KEY,
                &json!({"Corretora Serra": 21, "Corretora Vale": 31}),
                "2026-12-08T12:00:00Z",
            )
        })
        .await
        .expect("seed map");

    // The undone commit had set Serra 20 -> 21 and added Vale -> 30; a later commit
    // moved Vale to 31, which must survive the undo.
    let changes = vec![
        InstitutionMapChange {
            institution: "Corretora Serra".to_string(),
            previous_account_id: Some(20),
            account_id: 21,
        },
        InstitutionMapChange {
            institution: "Corretora Vale".to_string(),
            previous_account_id: None,
            account_id: 30,
        },
    ];
    let reverted = store
        .with_write(false, move |tx| {
            revert_institution_map_changes(tx, &changes, "2026-12-08T13:00:00Z")
        })
        .await
        .expect("revert");
    assert_eq!(reverted, 1);

    let saved: BTreeMap<String, i64> = store
        .with_read(|r| r.get_setting(INSTITUTION_MAP_SETTING_KEY))
        .await
        .expect("read")
        .map(|rec| serde_json::from_value(rec.value).expect("map JSON"))
        .unwrap_or_default();
    assert_eq!(
        saved,
        BTreeMap::from([
            ("Corretora Serra".to_string(), 20),
            ("Corretora Vale".to_string(), 31),
        ])
    );
}

// ============================================================================
// Joint commit: companion batches must exist and still be open
// (docs/integracoes/importacao.md, "Confirmar lotes juntos").
// ============================================================================

async fn ai_batch_with_buy(
    service: &AppService,
    acct: i64,
    asset: i64,
    doc_name: &str,
    qty: &str,
) -> i64 {
    let doc_id = register_sample_doc(service, doc_name, doc_name).await;
    let created = service
        .execute::<ImportBatchCreate>(
            actor(),
            TokenProfile::Full,
            ImportBatchCreateInput {
                document_id: doc_id,
                account_id: Some(acct),
                period_start: None,
                period_end: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("import_batch_create");
    service
        .execute::<ImportBatchAddEntries>(
            actor(),
            TokenProfile::Full,
            ImportBatchAddEntriesInput {
                batch_id: created.batch.id,
                entries: vec![ProposedImportEntryInput {
                    line_no: Some(1),
                    payload: buy_payload(
                        acct,
                        Some(asset),
                        None,
                        "2026-05-10",
                        qty,
                        "25",
                        "BRL",
                        None,
                        Some(doc_name),
                    ),
                    source_ref: None,
                }],
                new_assets: Vec::new(),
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
    created.batch.id
}

async fn commit_with_companions(
    service: &AppService,
    batch_id: i64,
    companion_batch_ids: Vec<i64>,
) -> Result<pfip_app::capabilities::import::ImportBatchCommitOutput, AppError> {
    service
        .execute::<ImportBatchCommit>(
            actor(),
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
async fn joint_commit_rejects_missing_or_already_committed_companions() {
    let (service, _store) = test_service_on(date(2026, 12, 8));
    let inst = seed_institution(&service, "Corretora Sol").await;
    let acct = seed_account(&service, inst, "Sol Ações BR", TrackingMode::Ledger, None).await;
    let asset = seed_asset(
        &service,
        AssetKind::StockBr,
        Some("EXEM3"),
        "Exemplo S.A.",
        Currency::brl(),
    )
    .await;
    let first = ai_batch_with_buy(&service, acct, asset, "nota-sol-1.pdf", "10").await;
    let second = ai_batch_with_buy(&service, acct, asset, "nota-sol-2.pdf", "11").await;
    let third = ai_batch_with_buy(&service, acct, asset, "nota-sol-3.pdf", "12").await;

    let missing = commit_with_companions(&service, first, vec![9_999])
        .await
        .expect_err("unknown companion");
    assert_eq!(missing.code, AppErrorCode::NotFound);

    commit_with_companions(&service, second, Vec::new())
        .await
        .expect("commit second alone");
    let already = commit_with_companions(&service, first, vec![second])
        .await
        .expect_err("committed companion");
    assert_eq!(already.code, AppErrorCode::Conflict);
    assert!(
        already.message.contains(&format!("#{second}")),
        "{already:?}"
    );

    // Nothing from the failed attempts was written: the first batch is still open.
    let still_open = service
        .execute::<ImportBatchGet>(
            actor(),
            TokenProfile::Full,
            ImportBatchGetInput { batch_id: first },
        )
        .await
        .expect("import_batch_get")
        .batch;
    assert_eq!(still_open.status, ImportBatchStatus::Validated);

    let joint = commit_with_companions(&service, first, vec![third])
        .await
        .expect("joint commit");
    assert_eq!(joint.committed_entry_ids.len(), 2);
    assert_eq!(joint.companion_batches.len(), 1);
}
