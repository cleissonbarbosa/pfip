//! Embedded SQL migrations, `PRAGMA user_version` runner, rehearsal, and integrity checks.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use ferrous_db::{Connection, DataType, Database, Output, Param};
use pfip_app::{AllocationPolicyStatus, AppError, StoreRead};
use pfip_domain::reprocess_ledger;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::repo::FerrousReadTx;

/// Latest schema version bundled into the binary (`PRAGMA user_version`).
pub const CURRENT_SCHEMA_VERSION: u32 = 14;

/// Phase 0 foundation DDL script (`migrations/0001_phase0_foundation.sql`).
pub const MIGRATION_0001_SQL: &str = include_str!("../../../migrations/0001_phase0_foundation.sql");

/// Phase 1 market data, snapshots, routines, and dashboard DDL script (`migrations/0002_phase1_market_snapshots_dashboard.sql`).
pub const MIGRATION_0002_SQL: &str =
    include_str!("../../../migrations/0002_phase1_market_snapshots_dashboard.sql");

/// Phase 2 documents, staging import batches, declared positions, and full-text search DDL script (`migrations/0003_phase2_import_documents.sql`).
pub const MIGRATION_0003_SQL: &str =
    include_str!("../../../migrations/0003_phase2_import_documents.sql");

/// Phase 3 allocation policy, monthly cashflow, decision journal, and reports DDL script (`migrations/0004_phase3_allocation_cashflow_memory.sql`).
pub const MIGRATION_0004_SQL: &str =
    include_str!("../../../migrations/0004_phase3_allocation_cashflow_memory.sql");

/// Phase 4 performance and income DDL script (`migrations/0005_phase4_performance_income.sql`).
pub const MIGRATION_0005_SQL: &str =
    include_str!("../../../migrations/0005_phase4_performance_income.sql");
/// Phase 5 alerts and notifications DDL script (`migrations/0006_phase5_alerts_notifications.sql`).
pub const MIGRATION_0006_SQL: &str =
    include_str!("../../../migrations/0006_phase5_alerts_notifications.sql");
/// Phase 6 risk, goals and scenarios DDL script (`migrations/0007_phase6_risk_goals_scenarios.sql`).
pub const MIGRATION_0007_SQL: &str =
    include_str!("../../../migrations/0007_phase6_risk_goals_scenarios.sql");

/// `lending_fee` in the `v_income` view (`migrations/0008_lending_fee_income.sql`).
pub const MIGRATION_0008_SQL: &str =
    include_str!("../../../migrations/0008_lending_fee_income.sql");

/// Phase 7 tax payments, loss balances, assessment and DARF alert
/// (`migrations/0009_phase7_tax.sql`).
pub const MIGRATION_0009_SQL: &str = include_str!("../../../migrations/0009_phase7_tax.sql");

/// Phase 8 balance readings, connection documents, connection alerts and routines
/// (`migrations/0010_phase8_connections.sql`).
pub const MIGRATION_0010_SQL: &str =
    include_str!("../../../migrations/0010_phase8_connections.sql");

/// Phase 9 Open Finance: the `pluggy_sync` origin of readings, the `connection_attention`
/// alert and the `pluggy_sync` routine (`migrations/0011_phase9_open_finance.sql`).
pub const MIGRATION_0011_SQL: &str =
    include_str!("../../../migrations/0011_phase9_open_finance.sql");

/// Phase 10 funding history of the crypto strategy, removed by 0014
/// (`crates/pfip-store/src/0012_crypto_funding.sql`).
pub const MIGRATION_0012_SQL: &str = include_str!("0012_crypto_funding.sql");

/// Phase 10 radar, lab and sessions of the crypto strategy, removed by 0014
/// (`crates/pfip-store/src/0013_crypto_radar.sql`).
pub const MIGRATION_0013_SQL: &str = include_str!("0013_crypto_radar.sql");

/// Removal of the crypto strategy of phases 10 and 11, ADR 0032
/// (`migrations/0014_remove_crypto_strategy.sql`).
pub const MIGRATION_0014_SQL: &str =
    include_str!("../../../migrations/0014_remove_crypto_strategy.sql");

/// Schema version whose script removes the crypto strategy of phases 10 and 11.
pub(crate) const REMOVE_CRYPTO_STRATEGY_VERSION: u32 = 14;

static TEMP_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

/// RAII temporary directory guard under `std::env::temp_dir()` with automatic cleanup on drop.
pub(crate) struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    pub(crate) fn new(prefix: &str) -> Result<Self, AppError> {
        let pid = std::process::id();
        let seq = TEMP_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!("pfip-{prefix}-{pid}-{nanos}-{seq}"));
        fs::create_dir_all(&path).map_err(|err| {
            tracing::error!(error = %err, "failed to create temporary directory");
            AppError::internal(
                "temp-dir-create",
                "Falha ao criar diretório temporário para verificação.",
            )
        })?;
        Ok(Self { path })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Static definition of an embedded forward-only database migration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Migration {
    pub version: u32,
    pub name: &'static str,
    pub sql: &'static str,
    pub requires_rebuild: bool,
}

const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "0001_phase0_foundation",
        sql: MIGRATION_0001_SQL,
        requires_rebuild: false,
    },
    Migration {
        version: 2,
        name: "0002_phase1_market_snapshots_dashboard",
        sql: MIGRATION_0002_SQL,
        requires_rebuild: false,
    },
    Migration {
        version: 3,
        name: "0003_phase2_import_documents",
        sql: MIGRATION_0003_SQL,
        requires_rebuild: false,
    },
    Migration {
        version: 4,
        name: "0004_phase3_allocation_cashflow_memory",
        sql: MIGRATION_0004_SQL,
        requires_rebuild: false,
    },
    Migration {
        version: 5,
        name: "0005_phase4_performance_income",
        sql: MIGRATION_0005_SQL,
        requires_rebuild: false,
    },
    Migration {
        version: 6,
        name: "0006_phase5_alerts_notifications",
        sql: MIGRATION_0006_SQL,
        requires_rebuild: false,
    },
    Migration {
        version: 7,
        name: "0007_phase6_risk_goals_scenarios",
        sql: MIGRATION_0007_SQL,
        requires_rebuild: false,
    },
    Migration {
        version: 8,
        name: "0008_lending_fee_income",
        sql: MIGRATION_0008_SQL,
        requires_rebuild: false,
    },
    // The assessment table is derived from entries that already exist: fill it.
    Migration {
        version: 9,
        name: "0009_phase7_tax",
        sql: MIGRATION_0009_SQL,
        requires_rebuild: true,
    },
    // A `fee` with an asset and a quantity now takes the quantity out of the position, and
    // marks the tax period for review (`fase-8-conexoes-automaticas.md`, section 2.5):
    // rebuild positions and assessments from the entries that already exist.
    Migration {
        version: 10,
        name: "0010_phase8_connections",
        sql: MIGRATION_0010_SQL,
        requires_rebuild: true,
    },
    // New check values and a routine: nothing derived changes.
    Migration {
        version: 11,
        name: "0011_phase9_open_finance",
        sql: MIGRATION_0011_SQL,
        requires_rebuild: false,
    },
    Migration {
        version: 12,
        name: "0012_crypto_funding",
        sql: MIGRATION_0012_SQL,
        requires_rebuild: false,
    },
    Migration {
        version: 13,
        name: "0013_crypto_radar",
        sql: MIGRATION_0013_SQL,
        requires_rebuild: false,
    },
    // Deletes strategy rows and tables. Entries, positions and snapshots never used them.
    Migration {
        version: 14,
        name: "0014_remove_crypto_strategy",
        sql: MIGRATION_0014_SQL,
        requires_rebuild: false,
    },
];

/// Returns all embedded migrations in ascending version order.
pub fn all_migrations() -> &'static [Migration] {
    MIGRATIONS
}

/// Summary returned after running pending migrations against a database.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationReport {
    pub from_version: u32,
    pub to_version: u32,
    pub applied: Vec<u32>,
    pub restore_point: Option<String>,
    pub rebuild_required: bool,
}

/// Summary returned after rehearsing pending migrations on an isolated copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationRehearsalReport {
    pub from_version: u32,
    pub to_version: u32,
    pub applied: Vec<u32>,
    pub integrity_ok: bool,
    pub foreign_key_violations: usize,
}

/// Physical, logical, and referential integrity check result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntegrityReport {
    pub integrity_ok: bool,
    pub physical_total_pages: u64,
    pub foreign_key_violations: usize,
    pub derived_consistent: bool,
    pub details: Vec<String>,
}

/// Splits a multi-statement SQL migration script into individual executable statements,
/// stripping `--` line comments while preserving single-quoted and double-quoted literals.
pub fn split_sql_statements(script: &str) -> Vec<String> {
    let mut statements = Vec::new();
    let mut current = String::new();
    let mut chars = script.chars().peekable();
    let mut in_single_quote = false;
    let mut in_double_quote = false;

    while let Some(c) = chars.next() {
        if in_single_quote {
            current.push(c);
            if c == '\'' {
                if chars.peek() == Some(&'\'') {
                    if let Some(escaped) = chars.next() {
                        current.push(escaped);
                    }
                } else {
                    in_single_quote = false;
                }
            }
            continue;
        }

        if in_double_quote {
            current.push(c);
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    if let Some(escaped) = chars.next() {
                        current.push(escaped);
                    }
                } else {
                    in_double_quote = false;
                }
            }
            continue;
        }

        if c == '-' && chars.peek() == Some(&'-') {
            chars.next();
            for nc in chars.by_ref() {
                if nc == '\n' {
                    current.push('\n');
                    break;
                }
            }
            continue;
        }

        if c == '/' && chars.peek() == Some(&'*') {
            chars.next();
            while let Some(nc) = chars.next() {
                if nc == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    break;
                }
            }
            current.push(' ');
            continue;
        }

        if c == '\'' {
            in_single_quote = true;
            current.push(c);
            continue;
        }

        if c == '"' {
            in_double_quote = true;
            current.push(c);
            continue;
        }

        if c == ';' {
            let trimmed = current.trim();
            if !trimmed.is_empty() {
                statements.push(trimmed.to_string());
            }
            current.clear();
        } else {
            current.push(c);
        }
    }

    let trimmed = current.trim();
    if !trimmed.is_empty() {
        statements.push(trimmed.to_string());
    }
    statements
}

/// Deletes the notifications of the alerts that migration 0014 removes, so that the alerts
/// can go without breaking `notification.alert_id`.
///
/// FERROUSDB(FDB-21): `DELETE` does not accept a subquery in its `WHERE`, so
/// `DELETE FROM notification WHERE alert_id IN (SELECT id FROM alert ...)` cannot live in the
/// script. The ids are read first and deleted one by one, inside the migration transaction.
fn delete_removed_alert_notifications(conn: &mut Connection) -> Result<(), AppError> {
    const SELECT: &str = "SELECT id FROM alert WHERE kind = 'crypto_risk' \
        OR kind = 'crypto_control' OR group_key = 'routine_failed:crypto_scan' ORDER BY id";
    const DELETE: &str = "DELETE FROM notification WHERE alert_id = ?1";
    let failed = |conn: &mut Connection, err: &ferrous_db::FerrousDBError, sql: &str| {
        let diag = conn.diagnose(err, Some(sql));
        tracing::error!(
            code = diag.code,
            message = %diag.message,
            "failed to delete notifications of removed crypto alerts"
        );
        AppError::internal(
            "migration-exec",
            "Falha ao aplicar migração 0014_remove_crypto_strategy.",
        )
    };
    let rows = match conn.execute(SELECT) {
        Ok(Output::Rows(rs)) => rs.rows,
        Ok(_) => Vec::new(),
        Err(err) => return Err(failed(conn, &err, SELECT)),
    };
    for row in rows {
        let Some(Some(DataType::Integer(id))) = row.first() else {
            continue;
        };
        if let Err(err) = conn.execute_with(DELETE, [Param::from(*id)]) {
            return Err(failed(conn, &err, DELETE));
        }
    }
    Ok(())
}

pub(crate) fn exec_pragma_rows(
    conn: &mut Connection,
    sql: &str,
) -> Result<ferrous_db::ResultSet, AppError> {
    match conn.execute(sql) {
        Ok(Output::Rows(rs)) => Ok(rs),
        Ok(_) => Err(AppError::internal(
            "pragma-non-rows",
            "Consulta de metadados do banco retornou formato inesperado.",
        )),
        Err(err) => {
            let diag = conn.diagnose(&err, Some(sql));
            tracing::error!(
                code = diag.code,
                variant = diag.variant,
                message = %diag.message,
                hint = ?diag.hint,
                "ferrousdb PRAGMA execution failed"
            );
            Err(AppError::internal(
                "pragma-exec",
                "Falha ao executar comando interno de verificação do banco.",
            ))
        }
    }
}

/// Reads `PRAGMA user_version` using `conn.execute("PRAGMA user_version")`.
pub fn read_user_version(conn: &mut Connection) -> Result<u32, AppError> {
    let rs = exec_pragma_rows(conn, "PRAGMA user_version")?;
    let version = match rs.rows.first().and_then(|r| r.first()) {
        Some(Some(DataType::Integer(v))) => u32::try_from(*v).map_err(|_| {
            AppError::internal(
                "pragma-user-version-range",
                "Versão do esquema do banco fora do intervalo esperado.",
            )
        })?,
        _ => {
            return Err(AppError::internal(
                "pragma-user-version-parse",
                "Não foi possível ler a versão do esquema do banco.",
            ));
        }
    };
    Ok(version)
}

pub(crate) fn open_database_with_key(
    path: &Path,
    encryption_key: Option<[u8; 32]>,
) -> Result<Database, AppError> {
    let res = match encryption_key {
        Some(key) => Database::open_encrypted(path, key),
        None => Database::open(path),
    };
    res.map_err(|err| {
        tracing::error!(error = %err, "failed to open FerrousDB database");
        AppError::internal(
            "db-open",
            "Não foi possível abrir o banco de dados. Verifique o arquivo e a chave de criptografia.",
        )
    })
}

/// Applies all pending forward-only migrations inside transactions.
///
/// Uses a temporary migration connection with `allow_schema: true`. When file-backed and
/// pending migrations exist, creates a `pre-migration-<from_version>` restore point before
/// applying and validates `PRAGMA integrity_check` + `PRAGMA foreign_key_check` afterward.
pub fn run_migrations(db: &Database, db_path: Option<&Path>) -> Result<MigrationReport, AppError> {
    let mut conn = db.connect();
    let from_version = read_user_version(&mut conn)?;

    let pending: Vec<&Migration> = all_migrations()
        .iter()
        .filter(|m| m.version > from_version)
        .collect();

    if pending.is_empty() {
        return Ok(MigrationReport {
            from_version,
            to_version: from_version,
            applied: Vec::new(),
            restore_point: None,
            rebuild_required: false,
        });
    }

    let restore_point = if db_path.is_some() {
        let rp_name = format!("pre-migration-{from_version}");
        conn.create_restore_point(&rp_name).map_err(|err| {
            let diag = conn.diagnose(&err, None);
            tracing::error!(
                code = diag.code,
                variant = diag.variant,
                message = %diag.message,
                hint = ?diag.hint,
                "failed to create pre-migration restore point"
            );
            AppError::internal(
                "migration-restore-point",
                "Falha ao criar ponto de restauração antes da migração.",
            )
        })?;
        Some(rp_name)
    } else {
        None
    };

    let mut applied = Vec::with_capacity(pending.len());
    let mut to_version = from_version;
    let mut rebuild_required = false;

    for migration in pending {
        conn.begin().map_err(|err| {
            let diag = conn.diagnose(&err, None);
            tracing::error!(
                migration = migration.name,
                code = diag.code,
                message = %diag.message,
                "failed to begin migration transaction"
            );
            AppError::internal("migration-begin", "Falha ao iniciar transação de migração.")
        })?;

        if migration.version == REMOVE_CRYPTO_STRATEGY_VERSION
            && let Err(err) = delete_removed_alert_notifications(&mut conn)
        {
            let _ = conn.rollback();
            return Err(err);
        }

        let statements = split_sql_statements(migration.sql);
        for stmt in &statements {
            if let Err(err) = conn.execute(stmt) {
                let diag = conn.diagnose(&err, Some(stmt));
                let _ = conn.rollback();
                tracing::error!(
                    migration = migration.name,
                    code = diag.code,
                    variant = diag.variant,
                    message = %diag.message,
                    hint = ?diag.hint,
                    "migration statement failed"
                );
                return Err(AppError::internal(
                    "migration-exec",
                    format!("Falha ao aplicar migração {}.", migration.name),
                ));
            }
        }

        let set_ver_sql = format!("PRAGMA user_version = {}", migration.version);
        if let Err(err) = conn.execute(&set_ver_sql) {
            let diag = conn.diagnose(&err, Some(&set_ver_sql));
            let _ = conn.rollback();
            tracing::error!(
                migration = migration.name,
                code = diag.code,
                message = %diag.message,
                "failed to set PRAGMA user_version"
            );
            return Err(AppError::internal(
                "migration-version",
                "Falha ao atualizar versão do esquema do banco.",
            ));
        }

        if let Err(err) = conn.commit() {
            let diag = conn.diagnose(&err, None);
            let _ = conn.rollback();
            tracing::error!(
                migration = migration.name,
                code = diag.code,
                message = %diag.message,
                "failed to commit migration transaction"
            );
            return Err(AppError::internal(
                "migration-commit",
                "Falha ao confirmar transação de migração.",
            ));
        }

        applied.push(migration.version);
        to_version = migration.version;
        rebuild_required |= migration.requires_rebuild;
    }

    let integrity = check_integrity_pragmas(&mut conn)?;
    if !integrity.integrity_ok || integrity.foreign_key_violations > 0 {
        return Err(AppError::internal(
            "migration-integrity",
            "Verificação de integridade falhou após aplicação de migração.",
        ));
    }

    Ok(MigrationReport {
        from_version,
        to_version,
        applied,
        restore_point,
        rebuild_required,
    })
}

/// Rehearses pending migrations without touching the live database.
///
/// FERROUSDB(FDB-13): `branch_switch` and `branch_diff` fail on encrypted databases in
/// FerrousDB 0.1.0, so rehearsal copies via `Database::save_copy` into a temporary file,
/// reopens with the same encryption key, applies pending migrations, and runs integrity checks.
pub fn rehearse_migrations(
    db: &Database,
    encryption_key: Option<[u8; 32]>,
) -> Result<MigrationRehearsalReport, AppError> {
    // FERROUSDB(FDB-13): Use `save_copy` into a temporary file instead of `branch_create`/`branch_switch`.
    let temp = TempDirGuard::new("rehearse")?;
    let copy_path = temp.path().join("rehearsal.ferrous");
    db.save_copy(&copy_path).map_err(|err| {
        tracing::error!(error = %err, "save_copy failed during migration rehearsal");
        AppError::internal(
            "rehearse-copy",
            "Falha ao criar cópia temporária para ensaio de migração.",
        )
    })?;

    let copy_db = open_database_with_key(&copy_path, encryption_key)?;
    let report = run_migrations(&copy_db, None)?;
    let mut conn = copy_db.connect();
    let integrity = check_integrity(&mut conn)?;
    drop(conn);
    drop(copy_db);

    Ok(MigrationRehearsalReport {
        from_version: report.from_version,
        to_version: report.to_version,
        applied: report.applied,
        integrity_ok: integrity.integrity_ok,
        foreign_key_violations: integrity.foreign_key_violations,
    })
}

fn check_integrity_pragmas(conn: &mut Connection) -> Result<IntegrityReport, AppError> {
    let mut details = Vec::new();

    let ic_rs = exec_pragma_rows(conn, "PRAGMA integrity_check")?;
    let mut integrity_ok = !ic_rs.rows.is_empty();
    for row in &ic_rs.rows {
        match row.first() {
            Some(Some(DataType::Text(val))) if val == "ok" => {}
            other => {
                integrity_ok = false;
                details.push(format!("PRAGMA integrity_check: {other:?}"));
            }
        }
    }

    let fkc_rs = exec_pragma_rows(conn, "PRAGMA foreign_key_check")?;
    let foreign_key_violations = fkc_rs.rows.len();
    if foreign_key_violations > 0 {
        integrity_ok = false;
        details.push(format!(
            "PRAGMA foreign_key_check encontrou {foreign_key_violations} violação(ões)."
        ));
    }

    let phys = conn.check_physical_integrity().map_err(|err| {
        let diag = conn.diagnose(&err, None);
        tracing::error!(
            code = diag.code,
            message = %diag.message,
            "physical integrity check failed"
        );
        AppError::internal(
            "integrity-physical",
            "Falha na verificação física de páginas do banco.",
        )
    })?;

    Ok(IntegrityReport {
        integrity_ok,
        physical_total_pages: u64::from(phys.total_pages),
        foreign_key_violations,
        derived_consistent: true,
        details,
    })
}

/// Runs `PRAGMA integrity_check`, `PRAGMA foreign_key_check`, physical page integrity checks,
/// and derived-table reproducibility verification when the schema is initialized.
pub fn check_integrity(conn: &mut Connection) -> Result<IntegrityReport, AppError> {
    let mut report = check_integrity_pragmas(conn)?;

    let has_ledger = conn
        .table_schema("ledger_entry")
        .map_err(|err| {
            let diag = conn.diagnose(&err, None);
            tracing::error!(code = diag.code, message = %diag.message, "schema lookup failed");
            AppError::internal(
                "integrity-schema",
                "Falha ao inspecionar esquema durante verificação de integridade.",
            )
        })?
        .is_some();

    if !has_ledger {
        return Ok(report);
    }

    let read_tx = FerrousReadTx::new(conn);
    let entries = read_tx.list_all_active_entries()?;
    let accounts: BTreeMap<_, _> = read_tx
        .list_all_accounts()?
        .into_iter()
        .map(|a| (a.id, a))
        .collect();
    let assets: BTreeMap<_, _> = read_tx
        .list_all_assets()?
        .into_iter()
        .map(|a| (a.id, a))
        .collect();

    let expected = reprocess_ledger(&entries, &accounts, &assets, None)?;

    let mut actual_positions = read_tx.list_positions()?;
    let mut expected_positions = expected.positions;
    actual_positions.sort_by_key(|p| (p.account_id, p.asset_id));
    expected_positions.sort_by_key(|p| (p.account_id, p.asset_id));

    let mut actual_holdings = read_tx.list_holdings()?;
    let mut expected_holdings = expected.holdings;
    actual_holdings.sort_by_key(|h| (h.asset_id, h.jurisdiction));
    expected_holdings.sort_by_key(|h| (h.asset_id, h.jurisdiction));

    let mut actual_lots = read_tx.list_lots()?;
    let mut expected_lots = expected.lots;
    for lot in &mut actual_lots {
        lot.id = None;
    }
    for lot in &mut expected_lots {
        lot.id = None;
    }
    actual_lots.sort_by_key(|l| (l.account_id, l.asset_id, l.origin_entry_id, l.date));
    expected_lots.sort_by_key(|l| (l.account_id, l.asset_id, l.origin_entry_id, l.date));

    if actual_positions != expected_positions {
        report.derived_consistent = false;
        report
            .details
            .push("Tabela derivada `position` diverge dos lançamentos.".to_string());
    }
    if actual_holdings != expected_holdings {
        report.derived_consistent = false;
        report
            .details
            .push("Tabela derivada `holding` diverge dos lançamentos.".to_string());
    }
    if actual_lots != expected_lots {
        report.derived_consistent = false;
        report
            .details
            .push("Tabela derivada `lot` diverge dos lançamentos.".to_string());
    }

    // Phase 3 policy invariant: at most 1 active policy, and if active, targets must sum to 100%.
    let has_policy = conn
        .table_schema("allocation_policy")
        .map_err(|err| {
            let diag = conn.diagnose(&err, None);
            tracing::error!(code = diag.code, message = %diag.message, "schema lookup failed");
            AppError::internal(
                "integrity-schema",
                "Falha ao inspecionar esquema durante verificação de integridade.",
            )
        })?
        .is_some();

    if has_policy {
        let policies = read_tx.list_policies()?;
        let active_policies: Vec<_> = policies
            .into_iter()
            .filter(|p| p.status == AllocationPolicyStatus::Active)
            .collect();
        if active_policies.len() > 1 {
            report.integrity_ok = false;
            report.details.push(format!(
                "Política de alocação inválida: encontradas {} políticas ativas (esperado no máximo 1).",
                active_policies.len()
            ));
        } else if let Some(active) = active_policies.first() {
            let target_sum = active
                .targets
                .iter()
                .fold(Decimal::ZERO, |acc, t| acc + t.target_pct);
            if target_sum != Decimal::from(100) {
                report.integrity_ok = false;
                report.details.push(format!(
                    "Política de alocação ativa v{} inválida: soma dos alvos é {}% (esperado 100%).",
                    active.version, target_sum
                ));
            }
        }
    }

    Ok(report)
}
