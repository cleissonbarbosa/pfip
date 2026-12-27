//! Phase 2 integration tests for `pfip-store` backed by FerrousDB 0.1.0.
//!
//! Covers:
//! 1. Fresh 0 -> 3 migration & populated encrypted v2 -> v3 upgrade (verifying `unique = 1`
//!    on `ledger_entry` and `valuation` unique indexes after `ALTER TABLE`, plus `FDB-11` FTS check).
//! 2. Document CRUD including binary `BLOB` integrity, SHA-256 deduplication, and filtering.
//! 3. Import batch / entry / declared position CRUD, `link_ledger_entry_import`, and
//!    `update_account_history_complete_since` under writer `allow_unfiltered_write: false`.
//! 4. `search_text` with Portuguese accents (`"ação"` <-> `"acao"`, `"relatório"` <-> `"relatorio"`),
//!    entity-type filtering, voided-entry exclusion, and deterministic ranking.
//! 5. Full `AppService` Phase 2 import workflow & `audit_undo` -> `reverted` end-to-end over
//!    encrypted `FerrousStore`.
//! 6. 29-table logical JSONL export/import round-trip preserving binary `document.content` BLOBs
//!    and Phase 2 cross-table foreign keys.

use std::fs;
use std::str::FromStr;
use std::sync::Arc;

use base64::Engine as _;
use ferrous_db::{DataType, Database, Output};
use jiff::civil::Date;
use pfip_app::{
    Actor, AppErrorCode, AppService, BatchIssue, BatchIssueSeverity, BatchValidationResult,
    DocumentFilter, DocumentKind, FixedClock, IdempotencyRecord, ImportBatchFilter,
    ImportBatchStatus, ImportEntryStatus, InsertLedgerEntry, Level, NewAccount, NewApiToken,
    NewAsset, NewAuditEntry, NewDocument, NewImportBatch, NewImportDeclaredPosition,
    NewImportEntry, NewInstitution, NewValuation, ProposedNewAsset, SchemaObjectKind, SearchQuery,
    StoreExt, TokenProfile, UpsertAllocationClass, UpsertFxRate, UpsertHoliday, UpsertIndexValue,
    UpsertPrice,
};
use pfip_domain::{
    AccountKind, AccountStatus, AssetKind, AssetStatus, Currency, EntrySource, EntryType,
    FreshnessStatus, InstitutionKind, Jurisdiction, NewLedgerEntry, PortfolioSnapshot, Quantity,
    SnapshotPosition, TrackingMode, ValuationMethod, ValuationSource, compute_fingerprint,
};
use pfip_store::migrations::{MIGRATION_0001_SQL, MIGRATION_0002_SQL, split_sql_statements};
use pfip_store::{CURRENT_SCHEMA_VERSION, FerrousStore};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::tempdir;

const TEST_KEY: [u8; 32] = [0xD4; 32];

fn d(s: &str) -> Decimal {
    Decimal::from_str(s).expect("valid decimal literal")
}

fn date(y: i16, m: i8, day: i8) -> Date {
    Date::new(y, m, day).expect("valid civil date")
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn sample_institution(name: &str) -> NewInstitution {
    NewInstitution {
        name: name.to_string(),
        kind: InstitutionKind::Broker,
        country: "BR".to_string(),
        created_at: "2026-01-01T12:00:00Z".to_string(),
    }
}

fn sample_account(institution_id: i64, name: &str) -> NewAccount {
    NewAccount {
        institution_id,
        name: name.to_string(),
        kind: AccountKind::Brokerage,
        tracking_mode: TrackingMode::Ledger,
        jurisdiction: Jurisdiction::Br,
        currency: Currency::brl(),
        status: AccountStatus::Active,
        history_complete_since: Some(date(2026, 1, 1)),
        synthetic_asset_id: None,
        external_refs: json!({}),
        notes: None,
        created_at: "2026-01-01T12:00:00Z".to_string(),
        updated_at: "2026-01-01T12:00:00Z".to_string(),
    }
}

fn sample_asset(kind: AssetKind, symbol: Option<&str>, name: &str) -> NewAsset {
    NewAsset {
        kind,
        symbol: symbol.map(str::to_string),
        name: name.to_string(),
        currency: Currency::brl(),
        identifiers: json!({}),
        terms: json!({}),
        reserved: false,
        price_source: Some("brapi".to_string()),
        status: AssetStatus::Active,
        created_at: "2026-01-01T12:00:00Z".to_string(),
        updated_at: "2026-01-01T12:00:00Z".to_string(),
    }
}

fn pragma_index_unique(
    conn: &mut ferrous_db::Connection,
    table: &str,
    index_name: &str,
) -> Option<i64> {
    let sql = format!("PRAGMA index_list('{table}')");
    let out = conn.execute(&sql).expect("PRAGMA index_list");
    let Output::Rows(rs) = out else {
        panic!("PRAGMA index_list returned non-rows");
    };
    let name_col = rs.columns.iter().position(|c| c == "name").unwrap_or(1);
    let uniq_col = rs.columns.iter().position(|c| c == "unique").unwrap_or(2);
    for row in &rs.rows {
        if let Some(Some(DataType::Text(n))) = row.get(name_col)
            && n == index_name
        {
            return match row.get(uniq_col) {
                Some(Some(DataType::Integer(v))) => Some(*v),
                Some(Some(DataType::Boolean(b))) => Some(i64::from(*b)),
                _ => None,
            };
        }
    }
    None
}

// ============================================================================
// 1. Fresh 0 -> 3 migration, encrypted v2 -> v3 upgrade, unique indexes & FDB-11
// ============================================================================

#[tokio::test]
async fn fresh_migration_0_to_3_and_schema_metadata_describe_all_29_tables() {
    let store = FerrousStore::open_in_memory().expect("open in-memory");
    assert_eq!(store.schema_version().expect("initial version"), 0);

    let report = store.migrate().expect("migrate 0 -> 3");
    assert_eq!(report.from_version, 0);
    assert_eq!(report.to_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(
        report.applied,
        vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14]
    );
    assert_eq!(
        store.schema_version().expect("schema version"),
        CURRENT_SCHEMA_VERSION
    );

    let integrity = store.check_integrity().expect("integrity check");
    assert!(integrity.integrity_ok);
    assert_eq!(integrity.foreign_key_violations, 0);
    assert!(integrity.derived_consistent);

    let schema = store
        .with_read(|tx| tx.schema_metadata())
        .await
        .expect("schema metadata");
    let table_count = schema
        .iter()
        .filter(|o| o.kind == SchemaObjectKind::Table)
        .count();
    let view_count = schema
        .iter()
        .filter(|o| o.kind == SchemaObjectKind::View)
        .count();
    assert_eq!(table_count, 43);
    assert_eq!(view_count, 6);

    for table in [
        "document",
        "import_batch",
        "import_entry",
        "import_declared_position",
    ] {
        assert!(
            schema
                .iter()
                .any(|o| o.name == table && o.kind == SchemaObjectKind::Table),
            "missing Phase 2 table {table} in schema_metadata"
        );
    }

    let ledger_meta = schema
        .iter()
        .find(|o| o.name == "ledger_entry")
        .expect("ledger_entry");
    assert!(
        ledger_meta
            .columns
            .iter()
            .any(|c| c.name == "import_batch_id")
    );
    assert!(ledger_meta.columns.iter().any(|c| c.name == "document_id"));

    let val_meta = schema
        .iter()
        .find(|o| o.name == "valuation")
        .expect("valuation");
    assert!(val_meta.columns.iter().any(|c| c.name == "document_id"));

    let decl_meta = schema
        .iter()
        .find(|o| o.name == "import_declared_position")
        .expect("import_declared_position");
    assert!(
        decl_meta
            .columns
            .iter()
            .any(|c| c.name == "quantity_approx" && c.is_approx)
    );
}

#[tokio::test]
async fn upgrade_populated_encrypted_v2_to_v3_preserves_data_and_unique_indexes() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("upgrade_v2_v3.ferrous");

    // Step 1: Manually build a populated encrypted v2 database.
    {
        let db = Database::open_encrypted(&db_path, TEST_KEY).expect("open encrypted v2");
        let mut conn = db.connect();
        conn.begin().expect("begin v1+v2");
        for stmt in split_sql_statements(MIGRATION_0001_SQL) {
            conn.execute(&stmt).expect("execute v1 stmt");
        }
        for stmt in split_sql_statements(MIGRATION_0002_SQL) {
            conn.execute(&stmt).expect("execute v2 stmt");
        }
        conn.execute("PRAGMA user_version = 2").expect("set v2");
        conn.commit().expect("commit v1+v2");

        conn.begin().expect("begin seed v2");
        conn.execute(
            "INSERT INTO institution (name, kind, country, created_at) \
             VALUES ('Corretora V2', 'broker', 'BR', '2026-01-01T12:00:00Z')",
        )
        .expect("insert inst");
        conn.execute(
            "INSERT INTO asset (kind, symbol, name, currency, identifiers, terms, reserved, status, created_at, updated_at) \
             VALUES ('stock_br', 'ACAO3', 'Ação Ordinária Exemplo', 'BRL', '{}', '{}', false, 'active', '2026-01-01T12:00:00Z', '2026-01-01T12:00:00Z')",
        )
        .expect("insert asset");
        conn.execute(
            "INSERT INTO account (institution_id, name, kind, tracking_mode, jurisdiction, currency, status, external_refs, created_at, updated_at) \
             VALUES (1, 'Conta V2', 'brokerage', 'ledger', 'br', 'BRL', 'active', '{}', '2026-01-01T12:00:00Z', '2026-01-01T12:00:00Z')",
        )
        .expect("insert account");
        conn.execute(
            "INSERT INTO ledger_entry (account_id, date, sequence, type, asset_id, quantity, unit_price, net_amount, currency, external_id, fingerprint, source, notes, created_by, created_at) \
             VALUES (1, '2026-01-10', 1, 'buy', 1, '10', '20.00', '200.00', 'BRL', 'ext-v2-1', 'fp-1', 'manual', NULL, 'test', '2026-01-10T12:00:00Z')",
        )
        .expect("insert ledger_entry with NULL notes");
        conn.execute(
            "INSERT INTO ledger_entry (account_id, date, sequence, type, asset_id, quantity, unit_price, net_amount, currency, external_id, fingerprint, source, notes, created_by, created_at) \
             VALUES (1, '2026-01-11', 1, 'buy', 1, '5', '21.00', '105.00', 'BRL', 'ext-v2-2', 'fp-2', 'manual', 'Compra de ação com relatório fiscal', 'test', '2026-01-11T12:00:00Z')",
        )
        .expect("insert ledger_entry with accented notes");
        conn.execute(
            "INSERT INTO valuation (account_id, asset_id, date, amount, currency, source, created_by, created_at) \
             VALUES (1, 1, '2026-01-31', '350.00', 'BRL', 'manual', 'test', '2026-01-31T18:00:00Z')",
        )
        .expect("insert valuation");
        conn.commit().expect("commit seed v2");
    }

    // Step 2: Rehearse v2 -> v3 (live DB remains v2).
    let store = FerrousStore::open_encrypted(&db_path, TEST_KEY).expect("open store");
    assert_eq!(store.schema_version().expect("v2 version"), 2);

    let rehearsal = store
        .rehearse_migrations()
        .expect("rehearse v2 -> v3 upgrade");
    assert_eq!(rehearsal.from_version, 2);
    assert_eq!(rehearsal.to_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(
        rehearsal.applied,
        vec![3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14]
    );
    assert!(rehearsal.integrity_ok);
    assert_eq!(rehearsal.foreign_key_violations, 0);
    assert_eq!(
        store.schema_version().expect("live still v2"),
        2,
        "rehearsal must not alter live v2 database"
    );

    // Step 3: Run actual v2 -> v3 upgrade migration.
    let report = store.migrate().expect("migrate v2 -> v3");
    assert_eq!(report.from_version, 2);
    assert_eq!(report.to_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(
        report.applied,
        vec![3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14]
    );
    assert_eq!(report.restore_point.as_deref(), Some("pre-migration-2"));

    let integrity = store.check_integrity().expect("integrity after v2 -> v3");
    assert!(integrity.integrity_ok);
    assert_eq!(integrity.foreign_key_violations, 0);

    // Step 4: Verify existing data survived and unique constraints are still enforced!
    let dup_ext = store
        .with_write(false, |tx| {
            let entry = NewLedgerEntry {
                account_id: 1,
                date: date(2026, 1, 12),
                settlement_date: None,
                entry_type: EntryType::Buy,
                asset_id: Some(1),
                quantity: Some(d("1")),
                unit_price: Some(d("20.00")),
                gross_amount: Some(d("20.00")),
                fees: None,
                tax_withheld: None,
                net_amount: d("20.00"),
                currency: Currency::brl(),
                fx_rate: None,
                counterpart_account_id: None,
                related_entry_id: None,
                external_id: Some("ext-v2-1".to_string()),
                source: EntrySource::Manual,
                notes: None,
            };
            let fp = compute_fingerprint(&entry);
            tx.insert_entry(&InsertLedgerEntry {
                entry,
                sequence: 1,
                fingerprint: fp,
                created_by: "test".to_string(),
                created_at: "2026-01-12T12:00:00Z".to_string(),
            })
        })
        .await
        .expect_err("idx_ledger_entry_external_id uniqueness must hold after v3 upgrade");
    assert_eq!(dup_ext.code, AppErrorCode::Duplicate);

    let dup_seq = store
        .with_write(false, |tx| {
            let entry = NewLedgerEntry {
                account_id: 1,
                date: date(2026, 1, 10),
                settlement_date: None,
                entry_type: EntryType::Buy,
                asset_id: Some(1),
                quantity: Some(d("1")),
                unit_price: Some(d("20.00")),
                gross_amount: Some(d("20.00")),
                fees: None,
                tax_withheld: None,
                net_amount: d("20.00"),
                currency: Currency::brl(),
                fx_rate: None,
                counterpart_account_id: None,
                related_entry_id: None,
                external_id: None,
                source: EntrySource::Manual,
                notes: None,
            };
            let fp = compute_fingerprint(&entry);
            tx.insert_entry(&InsertLedgerEntry {
                entry,
                sequence: 1, // collides with existing (account=1, date=2026-01-10, sequence=1)
                fingerprint: fp,
                created_by: "test".to_string(),
                created_at: "2026-01-10T13:00:00Z".to_string(),
            })
        })
        .await
        .expect_err("idx_ledger_entry_order uniqueness must hold after v3 upgrade");
    assert_eq!(dup_seq.code, AppErrorCode::Duplicate);

    let dup_val = store
        .with_write(false, |tx| {
            tx.insert_valuation(&NewValuation {
                account_id: 1,
                asset_id: 1,
                date: date(2026, 1, 31),
                amount: d("360.00"),
                currency: Currency::brl(),
                fx_rate: None,
                source: ValuationSource::Manual,
                notes: None,
                created_by: "test".to_string(),
                created_at: "2026-01-31T19:00:00Z".to_string(),
            })
        })
        .await
        .expect_err("idx_valuation_active uniqueness must hold after v3 upgrade");
    assert_eq!(dup_val.code, AppErrorCode::Duplicate);

    drop(store);

    // Step 5: Directly verify PRAGMA index_list unique=1 on all three recreated unique indexes,
    // plus confirm FDB-11 (FerrousDB 0.1.0 FTS_MATCH is accent-sensitive for Portuguese).
    let db = Database::open_encrypted(&db_path, TEST_KEY).expect("reopen upgraded db");
    let mut conn = db.connect();
    assert_eq!(
        pragma_index_unique(&mut conn, "ledger_entry", "idx_ledger_entry_order"),
        Some(1)
    );
    assert_eq!(
        pragma_index_unique(&mut conn, "ledger_entry", "idx_ledger_entry_external_id"),
        Some(1)
    );
    assert_eq!(
        pragma_index_unique(&mut conn, "valuation", "idx_valuation_active"),
        Some(1)
    );

    // FERROUSDB(FDB-11): Verify FTS_MATCH matches exact accented form but not unaccented form.
    let fts_accented = conn
        .query("SELECT id FROM ledger_entry WHERE FTS_MATCH(notes, 'ação')")
        .expect("FTS_MATCH accented");
    assert_eq!(fts_accented.rows.len(), 1);
    let fts_unaccented = conn
        .query("SELECT id FROM ledger_entry WHERE FTS_MATCH(notes, 'acao')")
        .expect("FTS_MATCH unaccented");
    assert_eq!(
        fts_unaccented.rows.len(),
        0,
        "FDB-11: FerrousDB 0.1.0 FTS_MATCH does not fold Portuguese accents (if this fails, FDB-11 was fixed!)"
    );
}

// ============================================================================
// 2. Document CRUD (binary BLOB integrity, SHA-256 deduplication, filters)
// ============================================================================

#[tokio::test]
async fn document_crud_preserves_binary_blob_enforces_sha256_and_filters() {
    let store = FerrousStore::open_in_memory().expect("open");
    store.migrate().expect("migrate");

    let (acct1, acct2) = store
        .with_write(false, |tx| {
            let inst = tx.insert_institution(&sample_institution("Corretora Docs"))?;
            let a1 = tx.insert_account(&sample_account(inst.id, "Conta Docs 1"))?;
            let a2 = tx.insert_account(&sample_account(inst.id, "Conta Docs 2"))?;
            Ok((a1, a2))
        })
        .await
        .expect("seed accounts");

    // Arbitrary non-UTF-8 binary payload (PDF header + NUL bytes + 0xFF high bytes).
    let binary_bytes: Vec<u8> = vec![
        0x25, 0x50, 0x44, 0x46, 0x2D, 0x31, 0x2E, 0x37, 0x0A, 0x00, 0xFF, 0xFE, 0x80, 0x7F, 0x01,
        0x02, 0xDE, 0xAD, 0xBE, 0xEF,
    ];
    let bin_sha = sha256_hex(&binary_bytes);
    let bin_bytes_clone = binary_bytes.clone();
    let bin_sha_clone = bin_sha.clone();

    let doc1 = store
        .with_write(false, move |tx| {
            tx.insert_document(&NewDocument {
                sha256: bin_sha_clone,
                filename: "extrato_janeiro.pdf".to_string(),
                mime: "application/pdf".to_string(),
                size_bytes: bin_bytes_clone.len() as i64,
                content: bin_bytes_clone,
                text: None,
                kind: DocumentKind::TradeStatement,
                account_id: Some(acct1.id),
                period_start: Some(date(2026, 1, 1)),
                period_end: Some(date(2026, 1, 31)),
                registered_by: "tester".to_string(),
                registered_at: "2026-02-01T10:00:00Z".to_string(),
            })
        })
        .await
        .expect("insert binary doc");
    assert_eq!(doc1.size_bytes, 20);
    assert!(doc1.text.is_none());

    // Duplicate SHA-256 rejected with Duplicate.
    let dup_sha = bin_sha.clone();
    let dup_err = store
        .with_write(false, move |tx| {
            tx.insert_document(&NewDocument {
                sha256: dup_sha,
                filename: "copia.pdf".to_string(),
                mime: "application/pdf".to_string(),
                size_bytes: 20,
                content: vec![0u8; 20],
                text: None,
                kind: DocumentKind::Other,
                account_id: None,
                period_start: None,
                period_end: None,
                registered_by: "tester".to_string(),
                registered_at: "2026-02-01T10:05:00Z".to_string(),
            })
        })
        .await
        .expect_err("duplicate sha256 must fail");
    assert_eq!(dup_err.code, AppErrorCode::Duplicate);

    // Second document (CSV with text, different account and period).
    let csv_bytes = b"date,ticker,qty\n2026-03-05,EXMP3,10\n".to_vec();
    let csv_sha = sha256_hex(&csv_bytes);
    let doc2 = store
        .with_write(false, move |tx| {
            tx.insert_document(&NewDocument {
                sha256: csv_sha,
                filename: "posicao_marco.csv".to_string(),
                mime: "text/csv".to_string(),
                size_bytes: csv_bytes.len() as i64,
                content: csv_bytes,
                text: Some("date,ticker,qty\n2026-03-05,EXMP3,10".to_string()),
                kind: DocumentKind::PositionStatement,
                account_id: Some(acct2.id),
                period_start: Some(date(2026, 3, 1)),
                period_end: Some(date(2026, 3, 31)),
                registered_by: "tester".to_string(),
                registered_at: "2026-04-01T10:00:00Z".to_string(),
            })
        })
        .await
        .expect("insert csv doc");

    // Read metadata, lookup by sha256, and verify raw BLOB bytes match bit-for-bit.
    let bin_sha_read = bin_sha.clone();
    let (meta, by_sha, with_bytes) = store
        .with_read(move |tx| {
            Ok((
                tx.get_document(doc1.id)?,
                tx.get_document_by_sha256(&bin_sha_read)?,
                tx.get_document_with_content(doc1.id)?,
            ))
        })
        .await
        .expect("read document");
    assert_eq!(meta.expect("meta"), doc1);
    assert_eq!(by_sha.expect("by sha"), doc1);
    let with_bytes = with_bytes.expect("with content");
    assert_eq!(with_bytes.record, doc1);
    assert_eq!(with_bytes.content, binary_bytes);

    // sql_query must mask BLOB content as "<BLOB: N bytes>".
    let sql_res = store
        .sql_query("SELECT id, content FROM document ORDER BY id ASC", 10)
        .expect("sql_query document");
    assert_eq!(sql_res.row_count, 2);
    assert_eq!(sql_res.rows[0][1], json!("<BLOB: 20 bytes>"));

    // Filtering & descending id order in list_documents.
    let (all_docs, by_acct1, by_kind, by_period) = store
        .with_read(move |tx| {
            Ok((
                tx.list_documents(&DocumentFilter::default())?,
                tx.list_documents(&DocumentFilter {
                    account_id: Some(acct1.id),
                    ..DocumentFilter::default()
                })?,
                tx.list_documents(&DocumentFilter {
                    kind: Some(DocumentKind::PositionStatement),
                    ..DocumentFilter::default()
                })?,
                tx.list_documents(&DocumentFilter {
                    from: Some(date(2026, 2, 15)),
                    to: Some(date(2026, 4, 15)),
                    ..DocumentFilter::default()
                })?,
            ))
        })
        .await
        .expect("list_documents filters");

    assert_eq!(all_docs.len(), 2);
    assert_eq!(all_docs[0].id, doc2.id); // newest first
    assert_eq!(all_docs[1].id, doc1.id);
    assert_eq!(by_acct1.len(), 1);
    assert_eq!(by_acct1[0].id, doc1.id);
    assert_eq!(by_kind.len(), 1);
    assert_eq!(by_kind[0].id, doc2.id);
    assert_eq!(by_period.len(), 1);
    assert_eq!(by_period[0].id, doc2.id);
}

// ============================================================================
// 3. Import batch / entry / declared position CRUD & links
// ============================================================================

#[tokio::test]
async fn import_batch_entry_declared_position_crud_and_ledger_links() {
    let store = FerrousStore::open_in_memory().expect("open");
    store.migrate().expect("migrate");

    let (acct1, acct2, asset, doc1, doc2) = store
        .with_write(false, |tx| {
            let inst = tx.insert_institution(&sample_institution("Corretora Import"))?;
            let a1 = tx.insert_account(&sample_account(inst.id, "Conta Imp 1"))?;
            let a2 = tx.insert_account(&sample_account(inst.id, "Conta Imp 2"))?;
            let asset = tx.insert_asset(&sample_asset(
                AssetKind::StockBr,
                Some("IMP3"),
                "Importada SA",
            ))?;
            let bytes1 = b"doc1".to_vec();
            let d1 = tx.insert_document(&NewDocument {
                sha256: sha256_hex(&bytes1),
                filename: "b3_negociacao.xlsx".to_string(),
                mime: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
                    .to_string(),
                size_bytes: bytes1.len() as i64,
                content: bytes1,
                text: Some("b3 negociacao".to_string()),
                kind: DocumentKind::TradeStatement,
                account_id: Some(a1.id),
                period_start: Some(date(2026, 2, 1)),
                period_end: Some(date(2026, 2, 28)),
                registered_by: "tester".to_string(),
                registered_at: "2026-03-01T10:00:00Z".to_string(),
            })?;
            let bytes2 = b"doc2".to_vec();
            let d2 = tx.insert_document(&NewDocument {
                sha256: sha256_hex(&bytes2),
                filename: "nota_ia.pdf".to_string(),
                mime: "application/pdf".to_string(),
                size_bytes: bytes2.len() as i64,
                content: bytes2,
                text: None,
                kind: DocumentKind::TradeStatement,
                account_id: None, // multi-account / unspecified on doc
                period_start: None,
                period_end: None,
                registered_by: "tester".to_string(),
                registered_at: "2026-03-02T10:00:00Z".to_string(),
            })?;
            Ok((a1, a2, asset, d1, d2))
        })
        .await
        .expect("seed fixtures");

    // Batch 1 (deterministic importer) & Batch 2 (AI batch with importer = None).
    let (mut batch1, batch2) = store
        .with_write(false, move |tx| {
            let b1 = tx.insert_import_batch(&NewImportBatch {
                document_id: doc1.id,
                status: ImportBatchStatus::Draft,
                importer: Some("b3_trades".to_string()),
                created_by: "importer:b3_trades".to_string(),
                created_at: "2026-03-01T10:01:00Z".to_string(),
                period_start: Some(date(2026, 2, 1)),
                period_end: Some(date(2026, 2, 28)),
                new_assets: vec![ProposedNewAsset {
                    asset_ref: "NOVO11".to_string(),
                    kind: AssetKind::Fii,
                    symbol: Some("NOVO11".to_string()),
                    name: "Fundo Novo".to_string(),
                    currency: Currency::brl(),
                    identifiers: json!({}),
                    terms: json!({}),
                    reserved: false,
                    price_source: None,
                    kind_uncertain: false,
                }],
                validation: BatchValidationResult::default(),
            })?;
            let b2 = tx.insert_import_batch(&NewImportBatch {
                document_id: doc2.id,
                status: ImportBatchStatus::Draft,
                importer: None,
                created_by: "ai:agent".to_string(),
                created_at: "2026-03-02T10:01:00Z".to_string(),
                period_start: None,
                period_end: None,
                new_assets: Vec::new(),
                validation: BatchValidationResult::default(),
            })?;
            Ok((b1, b2))
        })
        .await
        .expect("insert batches");

    assert_eq!(batch1.importer.as_deref(), Some("b3_trades"));
    assert_eq!(batch2.importer, None);
    let batch1_id = batch1.id;
    let batch2_id = batch2.id;

    // Insert entries into both batches, update entry, link ledger entry, upsert declared positions.
    let (entries_b1, decl_after_upsert, updated_acct) = store
        .with_write(false, move |tx| {
            let inserted = tx.insert_import_entries(&[
                NewImportEntry {
                    batch_id: batch1.id,
                    line_no: 2,
                    payload: json!({
                        "account_id": acct1.id,
                        "date": "2026-02-15",
                        "type": "buy",
                        "asset_id": asset.id,
                        "quantity": "10",
                        "net_amount": "100.00",
                        "currency": "BRL",
                        "source": "import"
                    }),
                    source_ref: Some("linha 2".to_string()),
                    status: ImportEntryStatus::Pending,
                    issues: Vec::new(),
                },
                NewImportEntry {
                    batch_id: batch1.id,
                    line_no: 1,
                    payload: json!({
                        "account_id": acct1.id,
                        "date": "2026-02-10",
                        "type": "buy",
                        "asset_id": asset.id,
                        "quantity": "20",
                        "net_amount": "200.00",
                        "currency": "BRL",
                        "source": "import"
                    }),
                    source_ref: Some("linha 1".to_string()),
                    status: ImportEntryStatus::Pending,
                    issues: vec![BatchIssue {
                        code: "price_deviation".to_string(),
                        severity: BatchIssueSeverity::Warning,
                        message: "Preço distante da cotação.".to_string(),
                        line_no: Some(1),
                        field: Some("unit_price".to_string()),
                    }],
                },
            ])?;
            assert_eq!(inserted.len(), 2);

            // Entry on batch2 referencing acct2 (tests list_import_batches account_id via payload).
            tx.insert_import_entries(&[NewImportEntry {
                batch_id: batch2.id,
                line_no: 1,
                payload: json!({
                    "account_id": acct2.id,
                    "date": "2026-02-20",
                    "type": "deposit",
                    "net_amount": "500.00",
                    "currency": "BRL",
                    "source": "ai"
                }),
                source_ref: Some("pág 1".to_string()),
                status: ImportEntryStatus::Pending,
                issues: Vec::new(),
            }])?;

            // Create a real ledger entry and link it to batch1 & doc1 + import_entry.
            let ledger_new = NewLedgerEntry {
                account_id: acct1.id,
                date: date(2026, 2, 10),
                settlement_date: None,
                entry_type: EntryType::Buy,
                asset_id: Some(asset.id),
                quantity: Some(d("20")),
                unit_price: Some(d("10.00")),
                gross_amount: Some(d("200.00")),
                fees: None,
                tax_withheld: None,
                net_amount: d("200.00"),
                currency: Currency::brl(),
                fx_rate: None,
                counterpart_account_id: None,
                related_entry_id: None,
                external_id: None,
                source: EntrySource::Import,
                notes: None,
            };
            let fp = compute_fingerprint(&ledger_new);
            let le = tx.insert_entry(&InsertLedgerEntry {
                entry: ledger_new,
                sequence: 1,
                fingerprint: fp,
                created_by: "tester".to_string(),
                created_at: "2026-03-01T10:05:00Z".to_string(),
            })?;
            tx.link_ledger_entry_import(le.id, batch1.id, doc1.id)?;

            let mut e1 = inserted[1].clone();
            e1.status = ImportEntryStatus::Committed;
            e1.ledger_entry_id = Some(le.id);
            tx.update_import_entry(&e1)?;

            // Declared positions: first upsert, then incremental update (case-insensitive) + add.
            // Exercises filtered `DELETE FROM import_declared_position WHERE batch_id = ?1` under allow_unfiltered_write=false.
            tx.upsert_import_declared_positions(
                batch1.id,
                &[NewImportDeclaredPosition {
                    account_id: acct1.id,
                    asset_ref: "IMP3".to_string(),
                    date: date(2026, 2, 28),
                    quantity: d("25"),
                }],
            )?;
            let decl = tx.upsert_import_declared_positions(
                batch1.id,
                &[
                    NewImportDeclaredPosition {
                        account_id: acct1.id,
                        asset_ref: "imp3".to_string(), // updates existing case-insensitively
                        date: date(2026, 2, 28),
                        quantity: d("30"),
                    },
                    NewImportDeclaredPosition {
                        account_id: acct1.id,
                        asset_ref: "NOVO11".to_string(),
                        date: date(2026, 2, 28),
                        quantity: d("5"),
                    },
                ],
            )?;

            // Update batch1 to validated + update account history_complete_since.
            batch1.status = ImportBatchStatus::Validated;
            batch1.validation.valid_for_commit = true;
            tx.update_import_batch(&batch1)?;

            let updated_acct = tx.update_account_history_complete_since(
                acct1.id,
                Some(date(2025, 6, 1)),
                "2026-03-01T10:06:00Z",
            )?;

            let listed = tx.list_import_entries(batch1.id)?;
            Ok((listed, decl, updated_acct))
        })
        .await
        .expect("import staging CRUD");

    // Entries ordered by (line_no ASC, id ASC).
    assert_eq!(entries_b1.len(), 2);
    assert_eq!(entries_b1[0].line_no, 1);
    assert_eq!(entries_b1[0].status, ImportEntryStatus::Committed);
    assert!(entries_b1[0].ledger_entry_id.is_some());
    assert_eq!(entries_b1[1].line_no, 2);

    // Declared positions merged properly.
    assert_eq!(decl_after_upsert.len(), 2);
    assert_eq!(decl_after_upsert[0].asset_ref, "IMP3");
    assert_eq!(decl_after_upsert[0].quantity, d("30"));
    assert_eq!(decl_after_upsert[1].asset_ref, "NOVO11");
    assert_eq!(decl_after_upsert[1].quantity, d("5"));

    // Account history_complete_since updated.
    assert_eq!(updated_acct.history_complete_since, Some(date(2025, 6, 1)));

    // Verify ledger_entry.import_batch_id & document_id via sql_query.
    let link_rs = store
        .sql_query(
            "SELECT import_batch_id, document_id FROM ledger_entry WHERE id = 1",
            10,
        )
        .expect("sql_query link");
    assert_eq!(link_rs.rows[0][0], json!(batch1_id));
    assert_eq!(link_rs.rows[0][1], json!(doc1.id));

    // Filter batches by status, document_id, and account_id (both via doc and via entry payload).
    let (by_status, by_acct2, by_doc1) = store
        .with_read(move |tx| {
            Ok((
                tx.list_import_batches(&ImportBatchFilter {
                    status: Some(ImportBatchStatus::Validated),
                    ..ImportBatchFilter::default()
                })?,
                tx.list_import_batches(&ImportBatchFilter {
                    account_id: Some(acct2.id),
                    ..ImportBatchFilter::default()
                })?,
                tx.list_import_batches(&ImportBatchFilter {
                    document_id: Some(doc1.id),
                    ..ImportBatchFilter::default()
                })?,
            ))
        })
        .await
        .expect("list_import_batches");

    assert_eq!(by_status.len(), 1);
    assert_eq!(by_status[0].id, batch1_id);
    assert_eq!(by_acct2.len(), 1);
    assert_eq!(by_acct2[0].id, batch2_id);
    assert_eq!(by_acct2[0].importer, None);
    assert_eq!(by_doc1.len(), 1);
    assert_eq!(by_doc1[0].id, batch1_id);
}

// ============================================================================
// 4. search_text (Portuguese accents, entity_types filtering, ranking)
// ============================================================================

#[tokio::test]
async fn search_text_handles_portuguese_accents_filters_and_ranks_deterministically() {
    let store = FerrousStore::open_in_memory().expect("open");
    store.migrate().expect("migrate");

    store
        .with_write(false, |tx| {
            let inst = tx.insert_institution(&sample_institution("Corretora Busca"))?;
            let acct = tx.insert_account(&sample_account(inst.id, "Conta Busca"))?;

            // Assets: exact symbol match + accented Portuguese name.
            let asset_acao = tx.insert_asset(&sample_asset(
                AssetKind::StockBr,
                Some("ACAO"),
                "Ação Ordinária Exemplo",
            ))?;
            tx.insert_asset(&sample_asset(
                AssetKind::Fii,
                Some("RELT11"),
                "Fundo Relatório Imobiliário",
            ))?;

            // Active ledger entry with accented notes + voided entry (must NOT appear).
            let active_new = NewLedgerEntry {
                account_id: acct.id,
                date: date(2026, 3, 10),
                settlement_date: None,
                entry_type: EntryType::Buy,
                asset_id: Some(asset_acao.id),
                quantity: Some(d("10")),
                unit_price: Some(d("15.00")),
                gross_amount: Some(d("150.00")),
                fees: None,
                tax_withheld: None,
                net_amount: d("150.00"),
                currency: Currency::brl(),
                fx_rate: None,
                counterpart_account_id: None,
                related_entry_id: None,
                external_id: None,
                source: EntrySource::Manual,
                notes: Some("Compra de ação conforme relatório de corretagem".to_string()),
            };
            let fp1 = compute_fingerprint(&active_new);
            tx.insert_entry(&InsertLedgerEntry {
                entry: active_new,
                sequence: 1,
                fingerprint: fp1,
                created_by: "tester".to_string(),
                created_at: "2026-03-10T12:00:00Z".to_string(),
            })?;

            let voided_new = NewLedgerEntry {
                account_id: acct.id,
                date: date(2026, 3, 11),
                settlement_date: None,
                entry_type: EntryType::Buy,
                asset_id: Some(asset_acao.id),
                quantity: Some(d("1")),
                unit_price: Some(d("15.00")),
                gross_amount: Some(d("15.00")),
                fees: None,
                tax_withheld: None,
                net_amount: d("15.00"),
                currency: Currency::brl(),
                fx_rate: None,
                counterpart_account_id: None,
                related_entry_id: None,
                external_id: None,
                source: EntrySource::Manual,
                notes: Some("Lançamento anulado sobre ação e relatório".to_string()),
            };
            let fp2 = compute_fingerprint(&voided_new);
            let voided = tx.insert_entry(&InsertLedgerEntry {
                entry: voided_new,
                sequence: 1,
                fingerprint: fp2,
                created_by: "tester".to_string(),
                created_at: "2026-03-11T12:00:00Z".to_string(),
            })?;
            tx.void_entry(
                voided.id,
                "2026-03-12T12:00:00Z",
                "tester",
                "anulado para teste",
            )?;

            // Documents: one with accented filename & text, one unaccented.
            let b1 = b"doc-acao".to_vec();
            tx.insert_document(&NewDocument {
                sha256: sha256_hex(&b1),
                filename: "Relatório_Ação_2026.csv".to_string(),
                mime: "text/csv".to_string(),
                size_bytes: b1.len() as i64,
                content: b1,
                text: Some(
                    "Detalhamento da posição em ação e dividendos no relatório.".to_string(),
                ),
                kind: DocumentKind::PositionStatement,
                account_id: Some(acct.id),
                period_start: None,
                period_end: None,
                registered_by: "tester".to_string(),
                registered_at: "2026-03-15T12:00:00Z".to_string(),
            })?;

            let b2 = b"doc-plain".to_vec();
            tx.insert_document(&NewDocument {
                sha256: sha256_hex(&b2),
                filename: "extrato_simples.txt".to_string(),
                mime: "text/plain".to_string(),
                size_bytes: b2.len() as i64,
                content: b2,
                text: Some("Resumo sem acentos: relatorio anual de acao.".to_string()),
                kind: DocumentKind::Other,
                account_id: None,
                period_start: None,
                period_end: None,
                registered_by: "tester".to_string(),
                registered_at: "2026-03-16T12:00:00Z".to_string(),
            })?;

            Ok(())
        })
        .await
        .expect("seed search fixtures");

    // 1. Unaccented "acao" matches accented "ação" across asset, document, and active ledger_entry!
    let hits_acao = store
        .with_read(|tx| {
            tx.search_text(&SearchQuery {
                query: "acao".to_string(),
                entity_types: Vec::new(),
                limit: 20,
            })
        })
        .await
        .expect("search acao");

    // Expected 4 hits: 1 asset (ACAO), 2 documents, 1 active ledger_entry (voided excluded!).
    assert_eq!(hits_acao.len(), 4);
    // Ranking: exact symbol asset (30+15+25=70) > doc with filename+text+phrase (20+10+15=45) > ledger_entry (10+10=20) > doc text-only (10).
    assert_eq!(hits_acao[0].entity_type, "asset");
    assert_eq!(hits_acao[0].score_rank, 70);
    assert_eq!(hits_acao[1].entity_type, "document");
    assert_eq!(hits_acao[1].title, "Relatório_Ação_2026.csv");
    assert_eq!(hits_acao[1].score_rank, 45);
    assert_eq!(hits_acao[2].entity_type, "ledger_entry");
    assert_eq!(hits_acao[2].score_rank, 20);
    assert_eq!(hits_acao[3].entity_type, "document");
    assert_eq!(hits_acao[3].title, "extrato_simples.txt");
    assert_eq!(hits_acao[3].score_rank, 10);

    // 2. Accented "ação" returns the exact same hits and scores (symmetric normalization!).
    let hits_accented = store
        .with_read(|tx| {
            tx.search_text(&SearchQuery {
                query: "ação".to_string(),
                entity_types: Vec::new(),
                limit: 20,
            })
        })
        .await
        .expect("search ação");
    assert_eq!(hits_accented, hits_acao);

    // 3. "relatorio" <-> "relatório" matches both accented and unaccented records.
    let hits_rel_plain = store
        .with_read(|tx| {
            tx.search_text(&SearchQuery {
                query: "relatorio".to_string(),
                entity_types: Vec::new(),
                limit: 20,
            })
        })
        .await
        .expect("search relatorio");
    let hits_rel_accent = store
        .with_read(|tx| {
            tx.search_text(&SearchQuery {
                query: "relatório".to_string(),
                entity_types: Vec::new(),
                limit: 20,
            })
        })
        .await
        .expect("search relatório");
    assert_eq!(hits_rel_plain, hits_rel_accent);
    assert_eq!(hits_rel_plain.len(), 4);

    // 4. Entity type filtering + limit.
    let docs_only = store
        .with_read(|tx| {
            tx.search_text(&SearchQuery {
                query: "relatorio".to_string(),
                entity_types: vec!["document".to_string()],
                limit: 1,
            })
        })
        .await
        .expect("search docs only");
    assert_eq!(docs_only.len(), 1);
    assert_eq!(docs_only[0].entity_type, "document");
    assert_eq!(docs_only[0].title, "Relatório_Ação_2026.csv");
}

// ============================================================================
// 5. Full AppService Phase 2 import & audit_undo -> reverted over encrypted FerrousStore
// ============================================================================

#[tokio::test]
async fn app_service_phase2_import_and_audit_undo_reverted_over_encrypted_ferrous_store() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("phase2_e2e.ferrous");

    let store = FerrousStore::open_encrypted(&db_path, TEST_KEY).expect("open encrypted");
    store.migrate().expect("migrate");
    let store = Arc::new(store);

    let clock = Arc::new(FixedClock::from_date(date(2026, 12, 8)));
    let service = AppService::new(store.clone(), clock);
    let actor = Actor::token("phase2-agent");

    // 1. Setup institution & account.
    let inst_out = service
        .call_json(
            "institution_upsert",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "name": "Corretora Fase2",
                "kind": "broker",
                "country": "BR"
            }),
        )
        .await
        .expect("institution_upsert");
    let inst_id = inst_out["institution"]["id"].as_i64().expect("inst_id");

    let acct_out = service
        .call_json(
            "account_upsert",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "institution_id": inst_id,
                "name": "Conta Fase2",
                "kind": "brokerage",
                "tracking_mode": "ledger",
                "jurisdiction": "br",
                "currency": "BRL"
            }),
        )
        .await
        .expect("account_upsert");
    let acct_id = acct_out["account"]["id"].as_i64().expect("acct_id");

    // Lower restore point threshold to 2 so commit automatically creates `pre-import-<id>`.
    store
        .with_write(false, |tx| {
            tx.upsert_setting(
                "import.restore_point_threshold",
                &json!(2),
                "2026-12-08T12:00:00Z",
            )
        })
        .await
        .expect("configure threshold");

    // 2. Register source document via base64.
    let raw_doc = "Relatório de negociação\nCompra de ação FASE3\n".as_bytes();
    let b64_doc = base64::engine::general_purpose::STANDARD.encode(raw_doc);
    let doc_out = service
        .call_json(
            "document_register",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "content_base64": b64_doc,
                "filename": "relatorio_negociacao.txt",
                "kind": "trade_statement",
                "account_id": acct_id,
                "period_start": "2026-11-01",
                "period_end": "2026-11-30"
            }),
        )
        .await
        .expect("document_register");
    assert_eq!(doc_out["already_existed"], json!(false));
    let doc_id = doc_out["document"]["id"].as_i64().expect("doc_id");

    // Re-registering same content returns already_existed = true without duplicating.
    let doc_dup = service
        .call_json(
            "document_register",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "content_base64": b64_doc,
                "filename": "relatorio_duplicado.txt"
            }),
        )
        .await
        .expect("document_register dup");
    assert_eq!(doc_dup["already_existed"], json!(true));
    assert_eq!(doc_dup["document"]["id"], json!(doc_id));

    // 3. Create AI staging batch (`importer: None`).
    let batch_out = service
        .call_json(
            "import_batch_create",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "document_id": doc_id,
                "account_id": acct_id
            }),
        )
        .await
        .expect("import_batch_create");
    let batch_id = batch_out["batch"]["id"].as_i64().expect("batch_id");
    assert_eq!(batch_out["batch"]["status"], json!("draft"));

    // 4. Add 2 entries, 1 proposed new asset, and matching declared position.
    let add_out = service
        .call_json(
            "import_batch_add_entries",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "batch_id": batch_id,
                "new_assets": [{
                    "asset_ref": "FASE3",
                    "kind": "stock_br",
                    "symbol": "FASE3",
                    "name": "Ação Fase Dois SA",
                    "currency": "BRL"
                }],
                "entries": [
                    {
                        "payload": {
                            "account_id": acct_id,
                            "date": "2026-11-05",
                            "type": "buy",
                            "asset_ref": "FASE3",
                            "quantity": "100",
                            "unit_price": "20.00",
                            "gross_amount": "2000.00",
                            "net_amount": "2000.00",
                            "currency": "BRL",
                            "source": "ai",
                            "notes": "Primeira compra de ação no relatório"
                        },
                        "source_ref": "linha 1"
                    },
                    {
                        "payload": {
                            "account_id": acct_id,
                            "date": "2026-11-15",
                            "type": "buy",
                            "asset_ref": "FASE3",
                            "quantity": "50",
                            "unit_price": "22.00",
                            "gross_amount": "1100.00",
                            "net_amount": "1100.00",
                            "currency": "BRL",
                            "source": "ai",
                            "notes": "Segunda compra de ação"
                        },
                        "source_ref": "linha 2"
                    }
                ],
                "declared_positions": [{
                    "account_id": acct_id,
                    "asset_ref": "FASE3",
                    "date": "2026-11-30",
                    "quantity": "150"
                }]
            }),
        )
        .await
        .expect("import_batch_add_entries");
    assert_eq!(add_out["batch"]["status"], json!("validated"));
    assert_eq!(
        add_out["batch"]["validation"]["valid_for_commit"],
        json!(true)
    );

    // 5. dry_run commit simulates effects without persisting.
    let dry_commit = service
        .call_json(
            "import_batch_commit",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "batch_id": batch_id,
                "dry_run": true
            }),
        )
        .await
        .expect("dry_run commit");
    assert_eq!(dry_commit["dry_run"], json!(true));
    assert_eq!(
        dry_commit["committed_entry_ids"]
            .as_array()
            .expect("ids")
            .len(),
        2
    );

    // Real commit persists entries, new asset, positions, and pre-import restore point.
    let commit_out = service
        .call_json(
            "import_batch_commit",
            actor.clone(),
            TokenProfile::Full,
            json!({ "batch_id": batch_id }),
        )
        .await
        .expect("real import_batch_commit");
    assert_eq!(commit_out["batch"]["status"], json!("committed"));
    assert_eq!(
        commit_out["restore_point"],
        json!(format!("pre-import-{batch_id}"))
    );
    let commit_audit_id = commit_out["audit_id"].as_i64().expect("audit_id");

    // Verify search_text capability finds the document, asset, and committed ledger entries!
    let search_out = service
        .call_json(
            "search_text",
            actor.clone(),
            TokenProfile::ReadOnly,
            json!({ "query": "acao", "limit": 10 }),
        )
        .await
        .expect("search_text capability");
    let hits = search_out["items"].as_array().expect("items");
    assert!(hits.iter().any(|h| h["entity_type"] == json!("document")));
    assert!(hits.iter().any(|h| h["entity_type"] == json!("asset")));
    assert!(
        hits.iter()
            .any(|h| h["entity_type"] == json!("ledger_entry"))
    );

    // Verify positions exist before undo (150 units of FASE3).
    let pos_before = service
        .call_json(
            "position_list",
            actor.clone(),
            TokenProfile::ReadOnly,
            json!({}),
        )
        .await
        .expect("position_list before undo");
    assert_eq!(pos_before["items"].as_array().expect("items").len(), 1);
    assert_eq!(pos_before["items"][0]["quantity"], json!("150"));

    // 6. Execute `audit_undo` on `import_batch_commit` -> batch becomes `reverted`, positions cleared!
    service
        .call_json(
            "audit_undo",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "audit_id": commit_audit_id,
                "confirm": true,
                "reason": "reverter lote de teste"
            }),
        )
        .await
        .expect("audit_undo import_batch_commit");

    let batch_after = service
        .call_json(
            "import_batch_get",
            actor.clone(),
            TokenProfile::ReadOnly,
            json!({ "batch_id": batch_id }),
        )
        .await
        .expect("import_batch_get after undo");
    assert_eq!(batch_after["batch"]["status"], json!("reverted"));
    assert!(batch_after["batch"]["reverted_at"].is_string());

    let pos_after = service
        .call_json(
            "position_list",
            actor.clone(),
            TokenProfile::ReadOnly,
            json!({}),
        )
        .await
        .expect("position_list after undo");
    assert_eq!(pos_after["items"].as_array().expect("items").len(), 0);

    // Voided entries no longer show up in search_text.
    let search_after = service
        .call_json(
            "search_text",
            actor,
            TokenProfile::ReadOnly,
            json!({ "query": "acao", "entity_types": ["ledger_entry"], "limit": 10 }),
        )
        .await
        .expect("search_text after undo");
    assert_eq!(
        search_after["items"].as_array().expect("items").len(),
        0,
        "voided entries from reverted batch must not appear in search_text"
    );
}

// ============================================================================
// 6. 29-table logical export/import round-trip preserving binary BLOBs & FKs
// ============================================================================

#[tokio::test]
async fn logical_export_and_import_round_trip_all_29_tables_with_binary_blobs() {
    let dir = tempdir().expect("tempdir");
    let src_path = dir.path().join("src_29.ferrous");
    let dst_path = dir.path().join("dst_29.ferrous");
    let export_dir = dir.path().join("export_29");

    let src = FerrousStore::open_encrypted(&src_path, TEST_KEY).expect("open src");
    src.migrate().expect("migrate src");

    // Arbitrary non-UTF-8 binary payload to verify BLOB base64 tagged JSON round-trip.
    let expected_blob: Vec<u8> = (0u8..=255u8).collect();
    let blob_for_seed = expected_blob.clone();

    let (doc_id, batch_id, entry_id) = src
        .with_write(false, move |tx| {
            // Phase 0 + Phase 1 tables (25) + Phase 2 tables (4) = ALL 29 tables populated!
            let inst = tx.insert_institution(&sample_institution("Corretora 29"))?;
            let (custom_class, _) = tx.upsert_allocation_class(&UpsertAllocationClass {
                id: None,
                code: "credito_privado_29".to_string(),
                name: "Crédito Privado 29".to_string(),
                sort_order: 33,
                archived: false,
            })?;
            tx.set_asset_kind_class(AssetKind::CorporateBond, custom_class.id)?;

            let asset = tx.insert_asset(&sample_asset(
                AssetKind::BankBond,
                Some("CDB-29"),
                "CDB Export 29",
            ))?;
            tx.set_asset_allocation_class(asset.id, Some(custom_class.id))?;

            let acct = tx.insert_account(&sample_account(inst.id, "Conta 29"))?;

            // Phase 2: document (with full 0..=255 binary BLOB) + import_batch.
            let doc = tx.insert_document(&NewDocument {
                sha256: sha256_hex(&blob_for_seed),
                filename: "binario_completo.pdf".to_string(),
                mime: "application/pdf".to_string(),
                size_bytes: blob_for_seed.len() as i64,
                content: blob_for_seed,
                text: Some("Documento com conteúdo binário e acentuação".to_string()),
                kind: DocumentKind::TradeStatement,
                account_id: Some(acct.id),
                period_start: Some(date(2026, 12, 1)),
                period_end: Some(date(2026, 12, 7)),
                registered_by: "tester".to_string(),
                registered_at: "2026-12-08T10:00:00Z".to_string(),
            })?;

            let batch = tx.insert_import_batch(&NewImportBatch {
                document_id: doc.id,
                status: ImportBatchStatus::Committed,
                importer: Some("b3_trades".to_string()),
                created_by: "importer:b3_trades".to_string(),
                created_at: "2026-12-08T10:01:00Z".to_string(),
                period_start: Some(date(2026, 12, 1)),
                period_end: Some(date(2026, 12, 7)),
                new_assets: Vec::new(),
                validation: BatchValidationResult {
                    valid_for_commit: true,
                    ..BatchValidationResult::default()
                },
            })?;

            let buy_entry = NewLedgerEntry {
                account_id: acct.id,
                date: date(2026, 12, 1),
                settlement_date: None,
                entry_type: EntryType::Buy,
                asset_id: Some(asset.id),
                quantity: Some(d("1")),
                unit_price: Some(d("1000.00")),
                gross_amount: Some(d("1000.00")),
                fees: None,
                tax_withheld: None,
                net_amount: d("1000.00"),
                currency: Currency::brl(),
                fx_rate: None,
                counterpart_account_id: None,
                related_entry_id: None,
                external_id: Some("exp-29-1".to_string()),
                source: EntrySource::Import,
                notes: Some("Compra importada".to_string()),
            };
            let fp = compute_fingerprint(&buy_entry);
            let inserted_entry = tx.insert_entry(&InsertLedgerEntry {
                entry: buy_entry,
                sequence: 1,
                fingerprint: fp,
                created_by: "test".to_string(),
                created_at: "2026-12-01T12:00:00Z".to_string(),
            })?;
            tx.link_ledger_entry_import(inserted_entry.id, batch.id, doc.id)?;

            let mut import_entries = tx.insert_import_entries(&[NewImportEntry {
                batch_id: batch.id,
                line_no: 1,
                payload: json!({"account_id": acct.id, "type": "buy"}),
                source_ref: Some("linha 1".to_string()),
                status: ImportEntryStatus::Committed,
                issues: Vec::new(),
            }])?;
            import_entries[0].ledger_entry_id = Some(inserted_entry.id);
            tx.update_import_entry(&import_entries[0])?;

            tx.upsert_import_declared_positions(
                batch.id,
                &[NewImportDeclaredPosition {
                    account_id: acct.id,
                    asset_ref: "CDB-29".to_string(),
                    date: date(2026, 12, 7),
                    quantity: d("1"),
                }],
            )?;

            tx.insert_valuation(&NewValuation {
                account_id: acct.id,
                asset_id: asset.id,
                date: date(2026, 12, 1),
                amount: d("1005.00"),
                currency: Currency::brl(),
                fx_rate: None,
                source: ValuationSource::Manual,
                notes: None,
                created_by: "test".to_string(),
                created_at: "2026-12-01T12:00:00Z".to_string(),
            })?;

            tx.insert_audit_entry(&NewAuditEntry {
                at: "2026-12-01T12:00:00Z".to_string(),
                actor: "test".to_string(),
                capability: "import_batch_commit".to_string(),
                level: Level::Reversible,
                input: json!({}),
                effect: json!({}),
                reason: None,
                undoes_id: None,
                restore_point: None,
            })?;
            tx.put_idempotency_key(&IdempotencyRecord {
                key: "idem-29".to_string(),
                actor: "test".to_string(),
                capability: "import_batch_commit".to_string(),
                result: json!({"ok": true}),
                created_at: "2026-12-01T12:00:00Z".to_string(),
            })?;
            tx.insert_api_token(&NewApiToken {
                name: "tok-29".to_string(),
                token_hash: "deadbeef29".to_string(),
                profile: TokenProfile::Full,
                created_at: "2026-12-01T12:00:00Z".to_string(),
            })?;
            tx.upsert_setting("base_currency", &json!("BRL"), "2026-12-01T12:00:00Z")?;

            tx.upsert_price(&UpsertPrice {
                asset_id: asset.id,
                date: date(2026, 12, 7),
                close: d("1010.00"),
                currency: Currency::brl(),
                source: "manual".to_string(),
                collected_at: "2026-12-07T18:00:00Z".to_string(),
                suspect: false,
            })?;
            tx.upsert_fx_rate(&UpsertFxRate {
                currency: Currency::usd(),
                date: date(2026, 12, 7),
                buy: d("5.50"),
                sell: d("5.51"),
                source: "bcb_ptax".to_string(),
                collected_at: "2026-12-07T18:00:00Z".to_string(),
            })?;
            tx.upsert_index_value(&UpsertIndexValue {
                index_code: "CDI".to_string(),
                date: date(2026, 12, 7),
                value: d("0.0004"),
                source: "bcb_sgs".to_string(),
                collected_at: "2026-12-07T18:00:00Z".to_string(),
            })?;
            tx.upsert_holiday(&UpsertHoliday {
                calendar: "BR".to_string(),
                date: date(2026, 12, 25),
                name: "Natal".to_string(),
            })?;
            tx.increment_market_usage("brapi", "2026-12", 4)?;

            tx.upsert_portfolio_snapshot(
                &PortfolioSnapshot {
                    date: date(2026, 12, 7),
                    net_worth_brl: d("1010.00"),
                    investable_brl: d("1010.00"),
                    daily_flow_brl: d("0"),
                    oldest_data: Some(date(2026, 12, 7)),
                    missing_count: 0,
                    stale_count: 0,
                    computed_at: "2026-12-07T20:15:00Z".to_string(),
                },
                &[SnapshotPosition {
                    date: date(2026, 12, 7),
                    account_id: acct.id,
                    asset_id: asset.id,
                    quantity: Quantity::new(d("1")),
                    price_used: Some(d("1010.00")),
                    price_date: Some(date(2026, 12, 7)),
                    valuation_method: ValuationMethod::Curve,
                    value_original: Some(d("1010.00")),
                    currency: Currency::brl(),
                    value_brl: Some(d("1010.00")),
                    allocation_class_id: Some(custom_class.id),
                    freshness: FreshnessStatus::Fresh,
                }],
            )?;

            let run = tx.insert_routine_run("daily_snapshot", "2026-12-07T20:15:00Z")?;
            tx.finish_routine_run(
                run.id,
                "2026-12-07T20:15:01Z",
                "ok",
                &json!({"date": "2026-12-07"}),
                None,
            )?;
            tx.insert_dashboard_session(
                "dash-sess-hash-29",
                "2026-12-07T12:00:00Z",
                "2026-12-07T20:00:00Z",
            )?;
            tx.insert_login_code(
                "dash-code-hash-29",
                "2026-12-07T12:00:00Z",
                "2026-12-07T12:01:00Z",
            )?;

            Ok((doc.id, batch.id, inserted_entry.id))
        })
        .await
        .expect("seed all 29 tables");

    src.rebuild_derived().expect("rebuild derived");

    // Export all 29 tables.
    let manifest = src
        .export_logical(&export_dir, "2026-12-08T12:00:00Z")
        .expect("export logical 29 tables");
    assert_eq!(manifest.schema_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(manifest.tables.len(), 43);
    let phase3_tables = [
        "allocation_policy",
        "policy_target",
        "cashflow_month",
        "report",
        "decision",
        "alert",
        "notification",
        "goal",
        "scenario",
        "tax_payment",
        "tax_carryforward",
        "tax_assessment",
        "wallet_reading",
    ];
    assert!(
        manifest
            .tables
            .iter()
            .filter(|t| !phase3_tables.contains(&t.table.as_str()))
            .all(|t| t.row_count >= 1),
        "every single one of the 29 Phase 0-2 tables must have >= 1 exported row: {:?}",
        manifest
            .tables
            .iter()
            .filter(|t| !phase3_tables.contains(&t.table.as_str()) && t.row_count == 0)
            .map(|t| &t.table)
            .collect::<Vec<_>>()
    );

    // Verify document.jsonl uses tagged `$blob_base64` encoding.
    let doc_jsonl =
        fs::read_to_string(export_dir.join("document.jsonl")).expect("read document.jsonl");
    let doc_row: Value =
        serde_json::from_str(doc_jsonl.lines().next().expect("line")).expect("parse jsonl");
    assert!(
        doc_row["content"]["$blob_base64"].is_string(),
        "BLOB must serialize as tagged $blob_base64 JSON object"
    );

    // Import into freshly migrated encrypted v3 database.
    let dst = FerrousStore::open_encrypted(&dst_path, TEST_KEY).expect("open dst");
    dst.migrate().expect("migrate dst");
    let report = dst.import_logical(&export_dir).expect("import logical");
    assert_eq!(report.tables_imported, 43);
    assert!(report.integrity_ok);

    // Verify binary BLOB integrity, Phase 2 tables, and cross-table FKs after import!
    let (got_doc, got_batch, got_entries, got_decl) = dst
        .with_read(move |tx| {
            Ok((
                tx.get_document_with_content(doc_id)?,
                tx.get_import_batch(batch_id)?,
                tx.list_import_entries(batch_id)?,
                tx.list_import_declared_positions(batch_id)?,
            ))
        })
        .await
        .expect("read imported Phase 2 data");

    let got_doc = got_doc.expect("imported document");
    assert_eq!(
        got_doc.content, expected_blob,
        "binary BLOB bytes must round-trip bit-for-bit across logical export/import"
    );
    assert_eq!(got_doc.record.filename, "binario_completo.pdf");

    let got_batch = got_batch.expect("imported batch");
    assert_eq!(got_batch.status, ImportBatchStatus::Committed);
    assert_eq!(got_batch.importer.as_deref(), Some("b3_trades"));

    assert_eq!(got_entries.len(), 1);
    assert_eq!(got_entries[0].ledger_entry_id, Some(entry_id));
    assert_eq!(got_decl.len(), 1);
    assert_eq!(got_decl[0].quantity, d("1"));

    let link_rs = dst
        .sql_query(
            &format!("SELECT import_batch_id, document_id FROM ledger_entry WHERE id = {entry_id}"),
            10,
        )
        .expect("verify linked ledger_entry after import");
    assert_eq!(link_rs.rows[0][0], json!(batch_id));
    assert_eq!(link_rs.rows[0][1], json!(doc_id));
}

#[tokio::test]
async fn phase2_error_paths_and_discard_undo_behave_cleanly() {
    let store = Arc::new(FerrousStore::open_in_memory().expect("open"));
    store.migrate().expect("migrate");

    // 1. NotFound error paths on Phase 2 write methods.
    let missing_batch = pfip_app::ImportBatchRecord {
        id: 99_999,
        document_id: 1,
        status: ImportBatchStatus::Draft,
        importer: None,
        created_by: "test".to_string(),
        created_at: "2026-12-08T12:00:00Z".to_string(),
        period_start: None,
        period_end: None,
        new_assets: Vec::new(),
        validation: BatchValidationResult::default(),
        restore_point: None,
        committed_at: None,
        committed_by: None,
        reverted_at: None,
    };
    let err_batch = store
        .with_write(false, move |tx| tx.update_import_batch(&missing_batch))
        .await
        .expect_err("missing batch must fail");
    assert_eq!(err_batch.code, AppErrorCode::NotFound);

    let missing_entry = pfip_app::ImportEntryRecord {
        id: 99_999,
        batch_id: 1,
        line_no: 1,
        payload: json!({}),
        source_ref: None,
        status: ImportEntryStatus::Pending,
        issues: Vec::new(),
        ledger_entry_id: None,
    };
    let err_entry = store
        .with_write(false, move |tx| tx.update_import_entry(&missing_entry))
        .await
        .expect_err("missing entry must fail");
    assert_eq!(err_entry.code, AppErrorCode::NotFound);

    let err_decl = store
        .with_write(false, |tx| tx.upsert_import_declared_positions(99_999, &[]))
        .await
        .expect_err("missing batch for declared positions must fail");
    assert_eq!(err_decl.code, AppErrorCode::NotFound);

    let err_link = store
        .with_write(false, |tx| tx.link_ledger_entry_import(99_999, 1, 1))
        .await
        .expect_err("missing ledger entry for link must fail");
    assert_eq!(err_link.code, AppErrorCode::NotFound);

    let err_acct = store
        .with_write(false, |tx| {
            tx.update_account_history_complete_since(99_999, None, "2026-12-08T12:00:00Z")
        })
        .await
        .expect_err("missing account for history_complete_since must fail");
    assert_eq!(err_acct.code, AppErrorCode::NotFound);

    // 2. import_batch_discard + audit_undo restores status via AppService.
    let clock = Arc::new(FixedClock::from_date(date(2026, 12, 8)));
    let service = AppService::new(store.clone(), clock);
    let actor = Actor::token("discard-agent");

    let doc_out = service
        .call_json(
            "document_register",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "content_base64": base64::engine::general_purpose::STANDARD.encode(b"teste descarte"),
                "filename": "descarte.txt"
            }),
        )
        .await
        .expect("register doc");
    let doc_id = doc_out["document"]["id"].as_i64().expect("doc_id");

    let batch_out = service
        .call_json(
            "import_batch_create",
            actor.clone(),
            TokenProfile::Full,
            json!({ "document_id": doc_id }),
        )
        .await
        .expect("create batch");
    let batch_id = batch_out["batch"]["id"].as_i64().expect("batch_id");

    let discard_out = service
        .call_json(
            "import_batch_discard",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "batch_id": batch_id,
                "confirm": true,
                "reason": "arquivo incorreto"
            }),
        )
        .await
        .expect("discard batch");
    assert_eq!(discard_out["batch"]["status"], json!("discarded"));
    let discard_audit_id = discard_out["audit_id"].as_i64().expect("audit_id");

    service
        .call_json(
            "audit_undo",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "audit_id": discard_audit_id,
                "confirm": true,
                "reason": "restaurar lote"
            }),
        )
        .await
        .expect("undo discard");

    let restored = service
        .call_json(
            "import_batch_get",
            actor,
            TokenProfile::ReadOnly,
            json!({ "batch_id": batch_id }),
        )
        .await
        .expect("get restored batch");
    assert_eq!(restored["batch"]["status"], json!("draft"));
}
