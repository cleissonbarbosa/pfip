//! Phase 9 store integration tests against real FerrousDB
//! (`docs/roadmap/especificacoes/fase-9-open-finance.md`, section 3.1):
//!
//! 1. Migration 0011 from a database at version 10 with rows: schema version 11, the indexes
//!    of `wallet_reading` and `alert` unchanged (FDB-18), `idx_alert_live_group` still
//!    unique, the `pluggy_sync` origin and the `connection_attention` alert accepted, and the
//!    `pluggy_sync` routine with its configuration. No rebuild.
//! 2. `wallet_reading` of an institution and `connection_attention` alerts through the store.
//!
//! All values are fictitious.

use std::str::FromStr;

use ferrous_db::{Connection, DataType, Database, Output};
use pfip_app::{AlertFilter, NewAlert, StoreExt};
use pfip_domain::{
    AlertKind, AlertStatus, ConnectionAttentionRules, ConnectionItemFacts, NewWalletReading,
    ReadingSource, connection_item_conditions,
};
use pfip_store::migrations::{all_migrations, run_migrations, split_sql_statements};
use pfip_store::{CURRENT_SCHEMA_VERSION, FerrousStore, FerrousWriteTx};
use rust_decimal::Decimal;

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

/// A bank, an account at it (1) and a CDB (1).
fn seed(conn: &mut Connection) {
    exec(
        conn,
        "INSERT INTO institution (name, kind, country, created_at) VALUES \
         ('Banco Fictício', 'bank', 'BR', '2026-01-01T00:00:00Z')",
    );
    exec(
        conn,
        "INSERT INTO account (institution_id, name, kind, tracking_mode, jurisdiction, currency, \
         created_at, updated_at) VALUES \
         (1, 'Banco Fictício', 'bank', 'ledger', 'br', 'BRL', \
          '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
    );
    exec(
        conn,
        "INSERT INTO asset (kind, name, currency, created_at, updated_at) VALUES \
         ('bank_bond', 'CDB Banco Fictício 2028', 'BRL', '2026-01-01T00:00:00Z', \
          '2026-01-01T00:00:00Z')",
    );
}

fn insert_reading(conn: &mut Connection, source: &str) -> Result<(), String> {
    conn.execute(&format!(
        "INSERT INTO wallet_reading (account_id, asset_id, network, source, provider, \
         quantity, read_at) VALUES (1, 1, 'pluggy', '{source}', 'pluggy', '10', \
         '2026-12-10T12:12:00Z')"
    ))
    .map(|_| ())
    .map_err(|e| format!("{e:?}"))
}

fn insert_alert(
    conn: &mut Connection,
    kind: &str,
    group_key: &str,
    status: &str,
) -> Result<(), String> {
    conn.execute(&format!(
        "INSERT INTO alert (kind, severity, group_key, subject_kind, subject_ref, \
         subject_label, title, body, data, status, created_by, created_at, updated_at) VALUES \
         ('{kind}', 'attention', '{group_key}', 'account', '1', 'Banco Fictício', \
          'Título', 'Texto', '{{}}', '{status}', 'test', '2026-12-10T23:15:00Z', \
          '2026-12-10T23:15:00Z')"
    ))
    .map(|_| ())
    .map_err(|e| format!("{e:?}"))
}

// ---------------------------------------------------------------------------
// 1. Migration 0011
// ---------------------------------------------------------------------------

#[test]
fn migration_0011_from_version_10_adds_phase_9_values() {
    let db = Database::in_memory();
    migrate_to(&db, 10);
    let mut conn = db.connect();
    seed(&mut conn);
    insert_reading(&mut conn, "coinbase_sync").expect("reading at v10");
    insert_alert(&mut conn, "missing_price", "g:1", "open").expect("alert at v10");
    let reading_indexes = indexes(&mut conn, "wallet_reading");
    let alert_indexes = indexes(&mut conn, "alert");
    assert!(
        alert_indexes.contains(&("idx_alert_live_group".to_string(), 1, 1)),
        "unique partial index at v10: {alert_indexes:?}"
    );
    // The CHECK of v10 refuses the phase 9 values.
    assert!(insert_reading(&mut conn, "pluggy_sync").is_err());
    assert!(insert_alert(&mut conn, "connection_attention", "g:2", "open").is_err());
    drop(conn);

    let report = run_migrations(&db, None).expect("migrate 10 -> latest");
    assert_eq!(report.from_version, 10);
    assert_eq!(report.to_version, 14);
    assert_eq!(report.applied, vec![11, 12, 13, 14]);
    assert!(!report.rebuild_required, "nothing derived changes");
    assert_eq!(CURRENT_SCHEMA_VERSION, 14);

    let mut conn = db.connect();
    assert_eq!(
        rows(&mut conn, "PRAGMA user_version")[0][0],
        Some(DataType::Integer(14))
    );

    // FDB-18: the same indexes, with the same unique and partial flags.
    assert_eq!(indexes(&mut conn, "wallet_reading"), reading_indexes);
    assert_eq!(indexes(&mut conn, "alert"), alert_indexes);

    // The rows of v10 are kept, and the new origin is accepted.
    assert_eq!(
        rows(&mut conn, "SELECT COUNT(*) FROM wallet_reading")[0][0],
        Some(DataType::Integer(1))
    );
    insert_reading(&mut conn, "pluggy_sync").expect("pluggy_sync reading");
    assert!(insert_reading(&mut conn, "manual").is_err());

    // `idx_alert_live_group` stays unique, and the new kind is accepted.
    let dup = insert_alert(&mut conn, "missing_price", "g:1", "open");
    assert!(
        dup.as_ref().is_err_and(|e| e.contains("UNIQUE")),
        "a second live alert of the group must be refused: {dup:?}"
    );
    insert_alert(
        &mut conn,
        "connection_attention",
        "connection_attention:1:item_error",
        "open",
    )
    .expect("connection_attention alert");
    assert!(
        insert_alert(
            &mut conn,
            "connection_attention",
            "connection_attention:1:item_error",
            "seen",
        )
        .is_err(),
        "the new kind keeps one live alert per group"
    );
    insert_alert(&mut conn, "wallet_mismatch", "wallet_mismatch:1:1", "open")
        .expect("phase 8 kinds are still accepted");
    assert!(insert_alert(&mut conn, "unknown_kind", "g:9", "open").is_err());

    // The routine.
    let routine = rows(
        &mut conn,
        "SELECT name, schedule, enabled, config FROM routine WHERE name = 'pluggy_sync'",
    );
    assert_eq!(
        routine,
        vec![vec![
            Some(DataType::Text("pluggy_sync".to_string())),
            Some(DataType::Text("daily 20:12".to_string())),
            Some(DataType::Boolean(true)),
            Some(DataType::Text(
                "{\"overlap_days\":7,\"stale_days\":3,\"consent_warning_days\":30}".to_string()
            )),
        ]]
    );
}

// ---------------------------------------------------------------------------
// 2. Readings and alerts through the store
// ---------------------------------------------------------------------------

#[test]
fn institution_readings_through_the_store() {
    let db = Database::in_memory();
    run_migrations(&db, None).expect("migrate");
    let mut conn = db.connect();
    seed(&mut conn);

    // 10.123456789 is kept exactly, as text.
    let quantity = Decimal::from_str("10.123456789").unwrap();
    conn.begin().expect("begin");
    let mut tx = FerrousWriteTx::new(&mut conn);
    tx.insert_wallet_readings(&[NewWalletReading {
        account_id: 1,
        asset_id: 1,
        network: "pluggy".into(),
        source: ReadingSource::PluggySync,
        provider: "pluggy".into(),
        quantity,
        block_ref: None,
        read_at: "2026-12-10T12:12:00Z".into(),
    }])
    .expect("insert pluggy reading");
    let readings = tx.latest_wallet_readings(Some(1)).expect("latest readings");
    assert_eq!(readings.len(), 1);
    assert_eq!(readings[0].source, ReadingSource::PluggySync);
    assert_eq!(readings[0].network, "pluggy");
    assert_eq!(readings[0].quantity, quantity);
    conn.commit().expect("commit");
}

#[tokio::test]
async fn connection_attention_alerts_through_the_store() {
    let store = FerrousStore::open_in_memory().expect("open in-memory store");
    store.migrate().expect("migrate");

    let condition = connection_item_conditions(
        &ConnectionItemFacts {
            account_id: 1,
            account_name: "Banco Fictício".into(),
            item_status: "LOGIN_ERROR".into(),
            error_code: Some("INVALID_CREDENTIALS".into()),
            consent_expires_on: None,
            last_updated_on: None,
        },
        ConnectionAttentionRules::default(),
        jiff::civil::date(2026, 12, 10),
    )
    .remove(0);
    let created = store
        .with_write(false, move |tx| {
            tx.insert_alert(&NewAlert {
                condition,
                created_by: "system:pluggy_sync".to_string(),
                created_at: "2026-12-10T23:15:00Z".to_string(),
            })
        })
        .await
        .expect("insert connection_attention alert");
    assert_eq!(created.kind, AlertKind::ConnectionAttention);
    assert_eq!(created.status, AlertStatus::Open);
    let listed = store
        .with_read(|tx| {
            tx.list_alerts(&AlertFilter {
                kind: Some(AlertKind::ConnectionAttention),
                limit: 10,
                ..AlertFilter::default()
            })
        })
        .await
        .expect("list alerts");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].group_key, "connection_attention:1:item_error");
    assert_eq!(listed[0].data["error_code"], "INVALID_CREDENTIALS");
}
