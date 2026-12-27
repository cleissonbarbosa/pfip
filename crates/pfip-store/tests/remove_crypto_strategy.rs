//! Removal of the crypto strategy of phases 10 and 11 (ADR 0032), against real FerrousDB:
//!
//! 1. Migration 0014 from a database at version 13 with strategy rows: the ten `crypto_*`
//!    tables are gone; the alerts of the removed kinds, their notifications, the scanner
//!    routine and its runs, the `crypto.*` preferences, the radar's provider quotas and the
//!    replay keys of the removed tools are deleted; the agent's tokens are revoked; the
//!    audit log, the account and every other row stay; `idx_alert_live_group` stays unique;
//!    the removed alert kinds are refused.
//! 2. A logical export taken at version 13 imports into version 14 without those rows.
//!
//! All values are fictitious.

use ferrous_db::{Connection, DataType, Database, Output};
use pfip_store::migrations::{all_migrations, run_migrations, split_sql_statements};
use pfip_store::{CURRENT_SCHEMA_VERSION, export_logical, import_logical};

const AT: &str = "2026-12-13T10:00:00Z";

const CRYPTO_TABLES: [&str; 10] = [
    "crypto_wallet",
    "crypto_funding",
    "crypto_policy",
    "crypto_observation",
    "crypto_run",
    "crypto_decision",
    "crypto_evidence",
    "crypto_intent",
    "crypto_event",
    "crypto_posting",
];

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

fn texts(conn: &mut Connection, sql: &str) -> Vec<String> {
    rows(conn, sql)
        .into_iter()
        .map(|r| match &r[0] {
            Some(DataType::Text(t)) => t.clone(),
            other => panic!("expected text from {sql}, got {other:?}"),
        })
        .collect()
}

fn count(conn: &mut Connection, table: &str) -> i64 {
    match &rows(conn, &format!("SELECT COUNT(*) FROM {table}"))[0][0] {
        Some(DataType::Integer(n)) => *n,
        other => panic!("unexpected count {other:?}"),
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

fn has_table(conn: &mut Connection, table: &str) -> bool {
    conn.table_schema(table).expect("table schema").is_some()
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

fn insert_alert(conn: &mut Connection, kind: &str, group_key: &str) -> Result<(), String> {
    conn.execute(&format!(
        "INSERT INTO alert (kind, severity, group_key, subject_kind, subject_ref, \
         subject_label, title, body, data, status, created_by, created_at, updated_at) VALUES \
         ('{kind}', 'attention', '{group_key}', 'account', '1', 'Carteira Fictícia', \
          'Título', 'Texto', '{{}}', 'open', 'test', '{AT}', '{AT}')"
    ))
    .map(|_| ())
    .map_err(|e| format!("{e:?}"))
}

fn notify(conn: &mut Connection, alert_id: i64) {
    exec(
        conn,
        &format!(
            "INSERT INTO notification (channel, alert_id, severity, status, created_at, \
             next_attempt_at) VALUES ('telegram', {alert_id}, 'attention', 'sent', '{AT}', '{AT}')"
        ),
    );
}

/// A database at version 13 with one row of each kind the removal deletes, and one row of the
/// same tables that it keeps. Alerts: 1 `crypto_risk`, 2 `crypto_control`, 3 the scanner's
/// failure, 4 `missing_price` (kept). Notifications for 1, 3 and 4.
fn seeded_v13() -> Database {
    let db = Database::in_memory();
    migrate_to(&db, 13);
    let mut conn = db.connect();
    for sql in [
        "INSERT INTO institution (name, kind, country, created_at) VALUES \
         ('Corretora Fictícia', 'crypto_exchange', 'BR', '2026-01-01T00:00:00Z')",
        "INSERT INTO account (institution_id, name, kind, tracking_mode, jurisdiction, currency, \
         created_at, updated_at) VALUES (1, 'Carteira Fictícia', 'crypto_wallet', 'ledger', 'br', \
         'BRL', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
        "INSERT INTO audit_log (at, actor, capability, level, input, effect) VALUES \
         ('2026-12-13T10:00:00Z', 'test', 'crypto_policy_upsert', 'reversible', '{}', \
          '{\"kind\":\"crypto_fact\",\"reference\":\"teste\"}')",
        "INSERT INTO crypto_wallet (account_id, wallet_ref, strategy_ref, bound_at) VALUES \
         (1, 'carteira-ficticia', 'estrategia-ficticia', '2026-12-13T10:00:00Z')",
        "INSERT INTO crypto_funding (crypto_wallet_id, event_ref, occurred_at, kind, amount_usd, \
         basis, audit_log_id) VALUES (1, 'ingresso-1', '2026-12-13T10:00:00Z', 'inflow', '10', \
         '{}', 1)",
        "INSERT INTO crypto_policy (policy_hash, rules, created_at, audit_log_id) VALUES \
         ('resumo-ficticio', '{}', '2026-12-13T10:00:00Z', 1)",
        "INSERT INTO crypto_observation (event_ref, source, network, mint, observed_at, \
         received_at, payload) VALUES ('observacao-1', 'teste', 'solana', 'AtivoFicticio1', \
         '2026-12-13T10:00:00Z', '2026-12-13T10:00:01Z', '{}')",
        "INSERT INTO crypto_run (mode, crypto_policy_id, request_ref, starts_at, parameters, \
         created_at) VALUES ('paper', 1, 'pedido-1', '2026-12-13T10:00:00Z', '{}', \
         '2026-12-13T10:00:00Z')",
        "INSERT INTO crypto_decision (crypto_run_id, decision_ref, crypto_policy_id, mint, \
         decided_at, verdict, evidence, reasons) VALUES (1, 'decisao-1', 1, 'AtivoFicticio1', \
         '2026-12-13T10:00:02Z', 'pass', '{}', '[]')",
        "INSERT INTO crypto_evidence (crypto_decision_id, crypto_observation_id) VALUES (1, 1)",
        "INSERT INTO crypto_intent (crypto_run_id, crypto_decision_id, intent_ref, message_hash, \
         reserved, created_at, audit_log_id) VALUES (1, 1, 'intencao-1', 'resumo', '0', \
         '2026-12-13T10:00:03Z', 1)",
        "INSERT INTO crypto_event (crypto_run_id, crypto_intent_id, event_ref, at, kind, details, \
         audit_log_id) VALUES (1, 1, 'evento-1', '2026-12-13T10:00:04Z', 'stopped', '{}', 1)",
        "INSERT INTO routine_run (routine, started_at, finished_at, status) VALUES \
         ('crypto_scan', '2026-12-13T10:00:00Z', '2026-12-13T10:00:01Z', 'error'), \
         ('stale_data_check', '2026-12-13T10:00:00Z', '2026-12-13T10:00:01Z', 'ok')",
        "INSERT INTO setting (\"key\", value, updated_at) VALUES \
         ('crypto.watched', '[]', '2026-12-13T10:00:00Z'), \
         ('crypto.agent.auto_start', 'true', '2026-12-13T10:00:00Z'), \
         ('teste.preferencia', '1', '2026-12-13T10:00:00Z')",
        "INSERT INTO market_usage (source, month, calls) VALUES \
         ('crypto_jupiter', '2026-12', 3), ('crypto_rugcheck', '2026-12', 1), \
         ('fonte_ficticia', '2026-12', 5)",
        "INSERT INTO idempotency_key (\"key\", actor, capability, result, created_at) VALUES \
         ('chave-1', 'test', 'crypto_run_stop', '{}', '2026-12-13T10:00:00Z'), \
         ('chave-2', 'test', 'entry_record', '{}', '2026-12-13T10:00:00Z')",
        "INSERT INTO api_token (name, token_hash, profile, created_at, revoked_at) VALUES \
         ('agente-simulacao-auto-2', 'hash-2', 'unattended', '2026-12-13T10:00:00Z', NULL), \
         ('agente-simulacao-auto-1', 'hash-1', 'unattended', '2026-12-13T10:00:00Z', \
          '2026-12-14T00:00:00Z'), \
         ('cliente-ficticio', 'hash-3', 'full', '2026-12-13T10:00:00Z', NULL)",
    ] {
        exec(&mut conn, sql);
    }
    insert_alert(&mut conn, "crypto_risk", "crypto_risk:AtivoFicticio1").expect("alert 1");
    insert_alert(&mut conn, "crypto_control", "crypto_control:sessao").expect("alert 2");
    insert_alert(&mut conn, "routine_failed", "routine_failed:crypto_scan").expect("alert 3");
    insert_alert(&mut conn, "missing_price", "missing_price:1").expect("alert 4");
    notify(&mut conn, 1);
    notify(&mut conn, 3);
    notify(&mut conn, 4);
    drop(conn);
    db
}

/// The rows that stay, once the strategy is gone.
fn assert_strategy_removed(conn: &mut Connection) {
    for table in CRYPTO_TABLES {
        assert!(!has_table(conn, table), "{table} must be dropped");
    }
    assert_eq!(
        texts(conn, "SELECT kind FROM alert ORDER BY id"),
        ["missing_price"]
    );
    assert_eq!(count(conn, "notification"), 1);
    assert_eq!(
        texts(conn, "SELECT routine FROM routine_run ORDER BY id"),
        ["stale_data_check"]
    );
    assert!(
        texts(conn, "SELECT name FROM routine")
            .iter()
            .all(|n| n != "crypto_scan")
    );
    assert_eq!(
        texts(conn, "SELECT \"key\" FROM setting ORDER BY \"key\""),
        ["teste.preferencia"]
    );
    assert_eq!(
        texts(conn, "SELECT source FROM market_usage ORDER BY source"),
        ["fonte_ficticia"]
    );
    assert_eq!(
        texts(
            conn,
            "SELECT capability FROM idempotency_key ORDER BY capability"
        ),
        ["entry_record"]
    );
    // Audit records and the account itself are never deleted.
    assert_eq!(count(conn, "audit_log"), 1);
    assert_eq!(
        texts(conn, "SELECT kind FROM account ORDER BY id"),
        ["crypto_wallet"]
    );

    // The agent's active token is revoked; the others keep what they had.
    let tokens = rows(conn, "SELECT name, revoked_at FROM api_token ORDER BY name");
    let revoked = |name: &str| -> Option<String> {
        tokens
            .iter()
            .find(|r| r[0] == Some(DataType::Text(name.into())))
            .and_then(|r| match &r[1] {
                Some(DataType::Text(t)) => Some(t.clone()),
                _ => None,
            })
    };
    let now = revoked("agente-simulacao-auto-2").expect("agent token revoked");
    assert!(
        now.ends_with('Z') && now.parse::<jiff::Timestamp>().is_ok(),
        "revoked_at in UTC: {now}"
    );
    assert_eq!(
        revoked("agente-simulacao-auto-1").as_deref(),
        Some("2026-12-14T00:00:00Z")
    );
    assert_eq!(revoked("cliente-ficticio"), None);

    // The removed kinds are refused again.
    assert!(insert_alert(conn, "crypto_risk", "crypto_risk:outro").is_err());
}

#[test]
fn migration_0014_from_version_13_removes_the_crypto_strategy() {
    let db = seeded_v13();
    let mut conn = db.connect();
    let alert_indexes = indexes(&mut conn, "alert");
    let routines_v13 = count(&mut conn, "routine");
    drop(conn);

    let report = run_migrations(&db, None).expect("migrate 13 -> 14");
    assert_eq!(report.from_version, 13);
    assert_eq!(report.to_version, 14);
    assert_eq!(report.applied, vec![14]);
    assert!(!report.rebuild_required, "nothing derived changes");
    assert_eq!(CURRENT_SCHEMA_VERSION, 14);

    let mut conn = db.connect();
    assert_strategy_removed(&mut conn);
    assert_eq!(count(&mut conn, "routine"), routines_v13 - 1);
    // FDB-18: `idx_alert_live_group` keeps its unique and partial flags.
    assert_eq!(indexes(&mut conn, "alert"), alert_indexes);
    let dup = insert_alert(&mut conn, "missing_price", "missing_price:1");
    assert!(
        dup.as_ref().is_err_and(|e| e.contains("UNIQUE")),
        "a second live alert of the group must be refused: {dup:?}"
    );
}

#[test]
fn a_version_13_export_imports_without_the_crypto_strategy() {
    let source = seeded_v13();
    let dir = tempfile::tempdir().expect("tempdir");
    let export_dir = dir.path().join("export");
    let manifest =
        export_logical(&source, &export_dir, "2026-12-19T12:00:00Z").expect("export at v13");
    assert_eq!(manifest.schema_version, 13);
    assert!(
        manifest
            .tables
            .iter()
            .all(|t| !t.table.starts_with("crypto_")),
        "removed tables are not exported"
    );

    let target = Database::in_memory();
    run_migrations(&target, None).expect("migrate target");
    let report = import_logical(&target, &export_dir).expect("import into v14");
    assert_eq!(report.schema_version, 14);
    assert!(report.integrity_ok);

    let mut conn = target.connect();
    assert_strategy_removed(&mut conn);
}
