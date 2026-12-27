//! Phase 8 store integration tests against real FerrousDB
//! (`docs/roadmap/especificacoes/fase-8-conexoes-automaticas.md`, section 3.1):
//!
//! 1. Migration 0010 from a database at version 9 with rows: schema version 10, the indexes
//!    of `document` and `alert` unchanged (FDB-18), `document.sha256` still unique,
//!    `idx_alert_live_group` still unique, `connection_data` documents, the new alert kinds
//!    and the `import_batch` subject accepted, the routines `coinbase_sync` and
//!    `wallet_sync`, and a rebuild required.
//! 2. `wallet_reading`: insert in the caller's transaction, exact quantities, the latest
//!    reading per (account, asset, network), refusals.
//! 3. Alerts `wallet_mismatch` and `batch_review` through the store.
//! 4. Logical export/import round-trip of all 43 tables including `wallet_reading`.
//!
//! All values are fictitious.

use std::str::FromStr;

use ferrous_db::{Connection, DataType, Database, Output};
use pfip_app::{AlertFilter, AppErrorCode, NewAlert, SchemaObjectKind, StoreExt};
use pfip_domain::{
    AlertCondition, AlertKind, AlertSeverity, AlertStatus, AlertSubjectKind, BatchReviewFacts,
    NewWalletReading, ReadingSource, batch_review_condition,
};
use pfip_store::migrations::{all_migrations, run_migrations, split_sql_statements};
use pfip_store::{
    CURRENT_SCHEMA_VERSION, FerrousReadTx, FerrousStore, FerrousWriteTx, export_logical,
    import_logical,
};
use rust_decimal::Decimal;
use serde_json::json;
use tempfile::tempdir;

fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).expect("decimal literal")
}

fn exec(conn: &mut Connection, sql: &str) {
    conn.execute(sql)
        .unwrap_or_else(|e| panic!("statement failed: {sql}: {e:?}"));
}

fn rows(conn: &mut Connection, sql: &str) -> Vec<Vec<Option<DataType>>> {
    match conn.execute(sql).expect("query") {
        Output::Rows(rs) => rs.rows,
        other => panic!("expected rows from {sql}, got {other:?}"),
    }
}

/// `(name, unique, partial)` of every index of a table.
fn indexes(conn: &mut Connection, table: &str) -> Vec<(String, i64, i64)> {
    rows(conn, &format!("PRAGMA index_list('{table}')"))
        .into_iter()
        .map(|r| match (&r[1], &r[2], &r[4]) {
            (
                Some(DataType::Text(name)),
                Some(DataType::Integer(unique)),
                Some(DataType::Integer(partial)),
            ) => (name.clone(), *unique, *partial),
            other => panic!("unexpected index_list row {other:?}"),
        })
        .collect()
}

/// Applies the migrations up to `version`, the way `run_migrations` does.
fn migrate_to(db: &Database, version: u32) {
    let mut conn = db.connect();
    for migration in all_migrations().iter().filter(|m| m.version <= version) {
        conn.begin().expect("begin");
        for stmt in split_sql_statements(migration.sql) {
            exec(&mut conn, &stmt);
        }
        exec(
            &mut conn,
            &format!("PRAGMA user_version = {}", migration.version),
        );
        conn.commit().expect("commit");
    }
}

/// An institution, a self-custody wallet (1), a Coinbase account (2), ETH (1) and USDC (2).
fn seed_accounts_and_assets(conn: &mut Connection) {
    exec(
        conn,
        "INSERT INTO institution (name, kind, country, created_at) VALUES \
         ('Custódia própria', 'self', 'BR', '2026-01-01T00:00:00Z'), \
         ('Coinbase', 'crypto_exchange', 'US', '2026-01-01T00:00:00Z')",
    );
    exec(
        conn,
        "INSERT INTO account (institution_id, name, kind, tracking_mode, jurisdiction, currency, \
         created_at, updated_at) VALUES \
         (1, 'Carteira própria', 'crypto_wallet', 'ledger', 'br', 'BRL', \
          '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'), \
         (2, 'Coinbase', 'crypto_exchange', 'ledger', 'foreign', 'USD', \
          '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
    );
    exec(
        conn,
        "INSERT INTO asset (kind, symbol, name, currency, created_at, updated_at) VALUES \
         ('crypto', 'ETH', 'Ether', 'BRL', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'), \
         ('stablecoin', 'USDC', 'USD Coin', 'BRL', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
    );
}

fn insert_document(conn: &mut Connection, sha: &str, kind: &str) -> Result<(), String> {
    conn.execute(&format!(
        "INSERT INTO document (sha256, filename, mime, size_bytes, content, kind, \
         registered_by, registered_at) VALUES \
         ('{sha}', 'extrato.json', 'application/json', 2, X'7B7D', '{kind}', \
          'test', '2026-12-10T23:05:00Z')"
    ))
    .map(|_| ())
    .map_err(|e| format!("{e:?}"))
}

fn insert_alert(
    conn: &mut Connection,
    kind: &str,
    subject_kind: &str,
    group_key: &str,
    status: &str,
) -> Result<(), String> {
    conn.execute(&format!(
        "INSERT INTO alert (kind, severity, group_key, subject_kind, subject_ref, \
         subject_label, title, body, data, status, created_by, created_at, updated_at) VALUES \
         ('{kind}', 'attention', '{group_key}', '{subject_kind}', '1', 'Carteira própria', \
          'Título', 'Texto', '{{}}', '{status}', 'test', '2026-12-10T23:10:00Z', \
          '2026-12-10T23:10:00Z')"
    ))
    .map(|_| ())
    .map_err(|e| format!("{e:?}"))
}

fn reading(
    account_id: i64,
    asset_id: i64,
    network: &str,
    quantity: &str,
    read_at: &str,
) -> NewWalletReading {
    NewWalletReading {
        account_id,
        asset_id,
        network: network.to_string(),
        source: ReadingSource::WalletSync,
        provider: "alchemy".to_string(),
        quantity: dec(quantity),
        block_ref: Some("0x1".to_string()),
        read_at: read_at.to_string(),
    }
}

/// Inserts the readings in one transaction, through the store API.
fn write_readings(db: &Database, readings: &[NewWalletReading]) {
    let mut conn = db.connect();
    conn.begin().expect("begin");
    let mut tx = FerrousWriteTx::new(&mut conn);
    tx.insert_wallet_readings(readings)
        .expect("insert wallet readings");
    conn.commit().expect("commit");
}

// ---------------------------------------------------------------------------
// 1. Migration 0010
// ---------------------------------------------------------------------------

#[test]
fn migration_0010_from_version_9_keeps_unique_indexes_and_adds_phase_8_objects() {
    let db = Database::in_memory();
    migrate_to(&db, 9);
    let mut conn = db.connect();
    seed_accounts_and_assets(&mut conn);
    insert_document(&mut conn, "aa01", "other").expect("document at v9");
    insert_alert(&mut conn, "missing_price", "account", "g:1", "open").expect("alert at v9");
    let document_indexes = indexes(&mut conn, "document");
    let alert_indexes = indexes(&mut conn, "alert");
    assert!(
        alert_indexes.contains(&("idx_alert_live_group".to_string(), 1, 1)),
        "unique partial index at v9: {alert_indexes:?}"
    );
    // The CHECK of v9 refuses the phase 8 values.
    assert!(insert_document(&mut conn, "aa02", "connection_data").is_err());
    assert!(insert_alert(&mut conn, "wallet_mismatch", "account", "g:2", "open").is_err());
    drop(conn);

    // Up to the latest version: 0011 (phase 9) runs after 0010 and keeps every check below.
    let report = run_migrations(&db, None).expect("migrate 9 -> latest");
    assert_eq!(report.from_version, 9);
    assert_eq!(report.to_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(report.applied, vec![10, 11, 12, 13, 14]);
    assert!(report.rebuild_required, "fees in kind change positions");
    assert_eq!(CURRENT_SCHEMA_VERSION, 14);

    let mut conn = db.connect();
    assert_eq!(
        rows(&mut conn, "PRAGMA user_version")[0][0],
        Some(DataType::Integer(14))
    );

    // FDB-18: the same indexes, with the same unique and partial flags.
    assert_eq!(indexes(&mut conn, "document"), document_indexes);
    assert_eq!(indexes(&mut conn, "alert"), alert_indexes);

    // `document.sha256` stays unique, and `connection_data` is accepted.
    let dup = insert_document(&mut conn, "aa01", "connection_data");
    assert!(
        dup.as_ref().is_err_and(|e| e.contains("UNIQUE")),
        "duplicate sha256 must be refused: {dup:?}"
    );
    insert_document(&mut conn, "aa03", "connection_data").expect("connection_data document");
    assert!(insert_document(&mut conn, "aa04", "unknown_kind").is_err());

    // `idx_alert_live_group` stays unique: one live alert per group key.
    let dup = insert_alert(&mut conn, "missing_price", "account", "g:1", "open");
    assert!(
        dup.as_ref().is_err_and(|e| e.contains("UNIQUE")),
        "a second live alert of the group must be refused: {dup:?}"
    );
    insert_alert(&mut conn, "missing_price", "account", "g:1", "resolved")
        .expect("a resolved alert of the group is allowed");
    insert_alert(
        &mut conn,
        "wallet_mismatch",
        "account",
        "wallet_mismatch:1:1",
        "open",
    )
    .expect("wallet_mismatch alert");
    insert_alert(
        &mut conn,
        "batch_review",
        "import_batch",
        "batch_review:7",
        "open",
    )
    .expect("batch_review alert about an import batch");
    let dup = insert_alert(
        &mut conn,
        "wallet_mismatch",
        "account",
        "wallet_mismatch:1:1",
        "seen",
    );
    assert!(dup.is_err(), "the new kinds keep one live alert per group");
    assert!(insert_alert(&mut conn, "unknown_kind", "account", "g:9", "open").is_err());
    assert!(insert_alert(&mut conn, "integrity", "unknown_subject", "g:9", "open").is_err());

    // Routines.
    let routines = rows(
        &mut conn,
        "SELECT name, schedule, enabled, config FROM routine \
         WHERE name IN ('coinbase_sync', 'wallet_sync') ORDER BY name ASC",
    );
    assert_eq!(
        routines,
        vec![
            vec![
                Some(DataType::Text("coinbase_sync".to_string())),
                Some(DataType::Text("daily 20:05".to_string())),
                Some(DataType::Boolean(true)),
                Some(DataType::Text("{\"overlap_days\":7}".to_string())),
            ],
            vec![
                Some(DataType::Text("wallet_sync".to_string())),
                Some(DataType::Text("daily 20:10".to_string())),
                Some(DataType::Boolean(true)),
                Some(DataType::Text("{\"tolerance\":\"0\"}".to_string())),
            ],
        ]
    );

    // `wallet_reading` exists, with its CHECK on `source` and its foreign keys.
    assert_eq!(
        indexes(&mut conn, "wallet_reading"),
        vec![("idx_wallet_reading_account_asset".to_string(), 0, 0)]
    );
    assert!(
        conn.execute(
            "INSERT INTO wallet_reading (account_id, asset_id, network, source, provider, \
             quantity, read_at) VALUES (1, 1, 'ethereum', 'manual', 'x', '1', \
             '2026-12-10T23:10:00Z')"
        )
        .is_err(),
        "source is wallet_sync or coinbase_sync"
    );
}

#[tokio::test]
async fn migrated_store_lists_43_tables_and_15_routines() {
    let store = FerrousStore::open_in_memory().expect("open in-memory store");
    store.migrate().expect("migrate");
    // Phase 9 (0011) adds no table and one routine.
    assert_eq!(store.schema_version().expect("schema version"), 14);

    let schema = store
        .with_read(|tx| tx.schema_metadata())
        .await
        .expect("schema metadata");
    let tables: Vec<&str> = schema
        .iter()
        .filter(|o| o.kind == SchemaObjectKind::Table)
        .map(|o| o.name.as_str())
        .collect();
    assert_eq!(tables.len(), 43);
    let wallet = schema
        .iter()
        .find(|o| o.name == "wallet_reading")
        .expect("wallet_reading metadata");
    let approx: Vec<&str> = wallet
        .columns
        .iter()
        .filter(|c| c.is_approx)
        .map(|c| c.name.as_str())
        .collect();
    assert_eq!(approx, vec!["quantity_approx"]);

    let routines = store
        .with_read(|tx| tx.list_routines())
        .await
        .expect("routines");
    assert_eq!(routines.len(), 15);
    let wallet_sync = routines
        .iter()
        .find(|r| r.name == "wallet_sync")
        .expect("wallet_sync");
    assert_eq!(wallet_sync.config["tolerance"], json!("0"));
    let coinbase_sync = routines
        .iter()
        .find(|r| r.name == "coinbase_sync")
        .expect("coinbase_sync");
    assert_eq!(coinbase_sync.config["overlap_days"], json!(7));
}

// ---------------------------------------------------------------------------
// 2. wallet_reading
// ---------------------------------------------------------------------------

#[test]
fn wallet_readings_round_trip_and_latest_per_account_asset_and_network() {
    let db = Database::in_memory();
    run_migrations(&db, None).expect("migrate");
    let mut conn = db.connect();
    seed_accounts_and_assets(&mut conn);
    drop(conn);

    let day1 = "2026-12-09T23:10:00Z";
    let day2 = "2026-12-10T23:10:00Z";
    // Day 1.
    let mut conn = db.connect();
    conn.begin().expect("begin");
    let mut tx = FerrousWriteTx::new(&mut conn);
    let written = tx
        .insert_wallet_readings(&[
            reading(1, 1, "ethereum", "1.000000000000000000", day1),
            reading(1, 1, "arbitrum", "0.25", day1),
            reading(1, 2, "polygon", "150.000000", day1),
            // Same instant and same network: the greater id is the latest.
            reading(1, 2, "polygon", "149.5", day1),
        ])
        .expect("insert day 1");
    assert_eq!(written.len(), 4);
    assert!(written.windows(2).all(|w| w[0].id < w[1].id));
    assert_eq!(written[2].quantity, dec("150"));
    assert_eq!(written[0].block_ref.as_deref(), Some("0x1"));
    // Visible inside the caller's transaction, before the commit.
    assert_eq!(tx.latest_wallet_readings(Some(1)).expect("latest").len(), 3);
    conn.rollback().expect("rollback");

    // Nothing was kept after the rollback.
    let conn = db.connect();
    assert!(
        FerrousReadTx::new(&conn)
            .latest_wallet_readings(None)
            .expect("latest")
            .is_empty()
    );
    drop(conn);

    write_readings(
        &db,
        &[
            reading(1, 1, "ethereum", "1.000000000000000000", day1),
            reading(1, 1, "arbitrum", "0.25", day1),
            reading(1, 2, "polygon", "150.000000", day1),
            reading(1, 2, "polygon", "149.5", day1),
        ],
    );
    // Day 2: Ethereum changed by one wei; Polygon was not read (USDC stays on day 1).
    write_readings(
        &db,
        &[
            reading(1, 1, "ethereum", "1.000000000000000001", day2),
            reading(1, 1, "arbitrum", "0.25", day2),
        ],
    );
    // The Coinbase account.
    let mut coinbase = reading(2, 1, "coinbase", "0.5", day2);
    coinbase.source = ReadingSource::CoinbaseSync;
    coinbase.provider = "coinbase".to_string();
    coinbase.block_ref = None;
    write_readings(&db, &[coinbase]);

    let conn = db.connect();
    let read = FerrousReadTx::new(&conn);
    let wallet = read.latest_wallet_readings(Some(1)).expect("latest of 1");
    let summary: Vec<(i64, i64, &str, Decimal, &str)> = wallet
        .iter()
        .map(|r| {
            (
                r.account_id,
                r.asset_id,
                r.network.as_str(),
                r.quantity,
                r.read_at.as_str(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            (1, 1, "arbitrum", dec("0.25"), day2),
            (1, 1, "ethereum", dec("1.000000000000000001"), day2),
            (1, 2, "polygon", dec("149.5"), day1),
        ]
    );
    // The wei survives: the quantity is exact text.
    assert_eq!(wallet[1].quantity.to_string(), "1.000000000000000001");
    assert_eq!(wallet[0].source, ReadingSource::WalletSync);
    assert_eq!(wallet[0].provider, "alchemy");

    let all = read.latest_wallet_readings(None).expect("latest of all");
    assert_eq!(all.len(), 4);
    assert_eq!(all[..3], wallet[..]);
    assert_eq!(all[3].account_id, 2);
    assert_eq!(all[3].network, "coinbase");
    assert_eq!(all[3].source, ReadingSource::CoinbaseSync);
    assert_eq!(all[3].block_ref, None);
    assert!(
        read.latest_wallet_readings(Some(99))
            .expect("none")
            .is_empty()
    );
    drop(read);
    drop(conn);

    // Every reading is kept: origin data.
    let mut conn = db.connect();
    assert_eq!(
        rows(&mut conn, "SELECT COUNT(*) FROM wallet_reading")[0][0],
        Some(DataType::Integer(7))
    );
    let approx = rows(
        &mut conn,
        "SELECT quantity, quantity_approx FROM wallet_reading WHERE network = 'coinbase'",
    );
    assert_eq!(approx[0][0], Some(DataType::Text("0.5".to_string())));
    assert!(matches!(approx[0][1], Some(DataType::Real(_))));
}

#[test]
fn wallet_reading_refusals_roll_nothing_in() {
    let db = Database::in_memory();
    run_migrations(&db, None).expect("migrate");
    let mut conn = db.connect();
    seed_accounts_and_assets(&mut conn);

    conn.begin().expect("begin");
    let mut tx = FerrousWriteTx::new(&mut conn);
    let err = tx
        .insert_wallet_readings(&[reading(1, 1, "ethereum", "-0.1", "2026-12-10T23:10:00Z")])
        .unwrap_err();
    assert_eq!(err.field.as_deref(), Some("quantity"));
    let err = tx
        .insert_wallet_readings(&[reading(99, 1, "ethereum", "1", "2026-12-10T23:10:00Z")])
        .unwrap_err();
    assert_eq!(err.code, AppErrorCode::NotFound);
    assert!(tx.insert_wallet_readings(&[]).expect("empty").is_empty());
    conn.rollback().expect("rollback");
}

// ---------------------------------------------------------------------------
// 3. Alerts through the store
// ---------------------------------------------------------------------------

#[tokio::test]
async fn wallet_mismatch_and_batch_review_alerts_round_trip() {
    let store = FerrousStore::open_in_memory().expect("open in-memory store");
    store.migrate().expect("migrate");

    let mismatch = AlertCondition {
        kind: AlertKind::WalletMismatch,
        severity: AlertSeverity::Attention,
        group_key: "wallet_mismatch:1:1".to_string(),
        subject_kind: AlertSubjectKind::Account,
        subject_ref: "1".to_string(),
        subject_label: "Carteira própria".to_string(),
        title: "Saldo de ETH na Carteira própria diferente do registro".to_string(),
        body: "A quantidade lida na rede é diferente da posição calculada pelos lançamentos."
            .to_string(),
        data: json!({
            "chain_quantity": "1.25",
            "ledger_quantity": "1.2491",
            "difference": "0.0009",
            "status": "mismatch",
            "read_at": "2026-12-10T23:10:03Z",
            "source": "wallet_sync",
        }),
    };
    let review = batch_review_condition(&BatchReviewFacts {
        source: ReadingSource::CoinbaseSync,
        batch_id: 7,
        account_name: "Coinbase".to_string(),
        entries: 12,
        blocks: 0,
        warnings: 2,
    });
    let (a, b) = store
        .with_write(false, move |tx| {
            let a = tx.insert_alert(&NewAlert {
                condition: mismatch,
                created_by: "system:wallet_sync".to_string(),
                created_at: "2026-12-10T23:10:03Z".to_string(),
            })?;
            let b = tx.insert_alert(&NewAlert {
                condition: review,
                created_by: "system:coinbase_sync".to_string(),
                created_at: "2026-12-10T23:05:09Z".to_string(),
            })?;
            Ok((a, b))
        })
        .await
        .expect("insert phase 8 alerts");
    assert_eq!(a.kind, AlertKind::WalletMismatch);
    assert_eq!(b.kind, AlertKind::BatchReview);

    let listed = store
        .with_read(|tx| {
            tx.list_alerts(&AlertFilter {
                statuses: vec![AlertStatus::Open],
                limit: 10,
                ..AlertFilter::default()
            })
        })
        .await
        .expect("list alerts");
    let review = listed
        .iter()
        .find(|r| r.kind == AlertKind::BatchReview)
        .expect("batch_review listed");
    assert_eq!(review.subject_kind, AlertSubjectKind::ImportBatch);
    assert_eq!(review.subject_ref, "7");
    assert_eq!(review.subject_label, "Lote 7");
    assert_eq!(review.data["warnings"], json!(2));
    let mismatch = listed
        .iter()
        .find(|r| r.kind == AlertKind::WalletMismatch)
        .expect("wallet_mismatch listed");
    assert_eq!(mismatch.data["difference"], json!("0.0009"));

    let dup = store
        .with_write(false, |tx| {
            let mut again = batch_review_condition(&BatchReviewFacts {
                source: ReadingSource::CoinbaseSync,
                batch_id: 7,
                account_name: "Coinbase".to_string(),
                entries: 12,
                blocks: 1,
                warnings: 2,
            });
            again.title = "Duplicado".to_string();
            tx.insert_alert(&NewAlert {
                condition: again,
                created_by: "system:coinbase_sync".to_string(),
                created_at: "2026-12-11T23:05:09Z".to_string(),
            })
        })
        .await;
    assert!(dup.is_err(), "one live batch_review per batch");
}

// ---------------------------------------------------------------------------
// 4. Logical export
// ---------------------------------------------------------------------------

#[test]
fn logical_export_round_trips_43_tables_with_wallet_readings() {
    let src = Database::in_memory();
    run_migrations(&src, None).expect("migrate source");
    let mut conn = src.connect();
    seed_accounts_and_assets(&mut conn);
    drop(conn);
    let mut coinbase = reading(2, 1, "coinbase", "0.5", "2026-12-10T23:05:00Z");
    coinbase.source = ReadingSource::CoinbaseSync;
    coinbase.provider = "coinbase".to_string();
    coinbase.block_ref = None;
    write_readings(
        &src,
        &[
            reading(
                1,
                1,
                "ethereum",
                "1.000000000000000001",
                "2026-12-10T23:10:00Z",
            ),
            reading(1, 2, "polygon", "150", "2026-12-10T23:10:00Z"),
            coinbase,
        ],
    );

    let dir = tempdir().expect("tempdir");
    let export_dir = dir.path().join("export");
    let manifest = export_logical(&src, &export_dir, "2026-12-10T23:30:00Z").expect("export");
    assert_eq!(manifest.tables.len(), 43);
    let exported = manifest
        .tables
        .iter()
        .find(|t| t.table == "wallet_reading")
        .map(|t| t.row_count);
    assert_eq!(exported, Some(3));

    let dst = Database::in_memory();
    run_migrations(&dst, None).expect("migrate destination");
    let report = import_logical(&dst, &export_dir).expect("import");
    assert_eq!(report.tables_imported, 43);
    assert!(report.integrity_ok);

    let src_conn = src.connect();
    let dst_conn = dst.connect();
    let before = FerrousReadTx::new(&src_conn)
        .latest_wallet_readings(None)
        .expect("source readings");
    let after = FerrousReadTx::new(&dst_conn)
        .latest_wallet_readings(None)
        .expect("imported readings");
    assert_eq!(before.len(), 3);
    assert_eq!(before, after);
    assert_eq!(after[0].quantity.to_string(), "1.000000000000000001");
}
