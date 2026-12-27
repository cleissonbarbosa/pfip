#![deny(clippy::float_arithmetic)]
#![deny(clippy::float_cmp)]

//! Storage adapter backed exclusively by FerrousDB (`ferrous_db = "=0.1.0"`).
//!
//! Only this crate depends on `ferrous_db` or contains SQL.

pub mod backup;
pub mod export;
pub mod migrations;
pub mod repo;
pub mod runtime;
pub mod scenario;

use std::any::Any;
use std::collections::BTreeMap;
use std::path::Path;

use async_trait::async_trait;
use ferrous_db::Database;
use jiff::civil::Date;
use pfip_app::{
    AppError, BoxedResult, ReadFn, SqlQueryResult, Store, StoreRead, StoreWrite, WriteFn,
};
use pfip_domain::{ReprocessedState, reprocess_ledger};

pub use backup::{
    BackupConfig, BackupInfo, BackupManifest, BackupVerifyReport, FERROUSDB_VERSION, RestoreReport,
    create_backup, list_backups, restore_backup_offline, restore_point_restore_offline,
    verify_backup,
};
pub use export::{
    ExportManifest, ExportTableSummary, ImportReport, export_logical, import_logical,
};
pub use ferrous_db::{CdcEvent, CdcSubscription};
pub use migrations::{
    CURRENT_SCHEMA_VERSION, IntegrityReport, MIGRATION_0001_SQL, MIGRATION_0002_SQL,
    MIGRATION_0003_SQL, MIGRATION_0004_SQL, MIGRATION_0005_SQL, MIGRATION_0006_SQL,
    MIGRATION_0007_SQL, MIGRATION_0008_SQL, MIGRATION_0009_SQL, MIGRATION_0010_SQL,
    MIGRATION_0011_SQL, MIGRATION_0012_SQL, MIGRATION_0013_SQL, MIGRATION_0014_SQL, Migration,
    MigrationRehearsalReport, MigrationReport, all_migrations,
};
pub use repo::{FerrousReadTx, FerrousWriteTx};
pub use runtime::{SQL_QUERY_DEFAULT_MAX_ROWS, SQL_QUERY_MAX_ROWS, StoreRuntime};
pub use scenario::FerrousScenarioPort;

/// FerrousDB-backed implementation of [`pfip_app::ports::Store`].
#[derive(Debug)]
pub struct FerrousStore {
    runtime: StoreRuntime,
}

impl FerrousStore {
    /// Opens an ephemeral in-memory FerrousDB store (primarily for fast tests).
    pub fn open_in_memory() -> Result<Self, AppError> {
        let db = Database::in_memory();
        let runtime = StoreRuntime::start(db, None, None)?;
        Ok(Self { runtime })
    }

    /// Opens or creates an encrypted-at-rest FerrousDB file using the 32-byte key.
    pub fn open_encrypted(path: impl AsRef<Path>, key: [u8; 32]) -> Result<Self, AppError> {
        let path_ref = path.as_ref();
        let db = migrations::open_database_with_key(path_ref, Some(key))?;
        let runtime = StoreRuntime::start(db, Some(path_ref.to_path_buf()), Some(key))?;
        Ok(Self { runtime })
    }

    /// Opens or creates an unencrypted file-backed FerrousDB store (for tests and local inspection).
    pub fn open_plain(path: impl AsRef<Path>) -> Result<Self, AppError> {
        let path_ref = path.as_ref();
        let db = migrations::open_database_with_key(path_ref, None)?;
        let runtime = StoreRuntime::start(db, Some(path_ref.to_path_buf()), None)?;
        Ok(Self { runtime })
    }

    /// Returns a reference to the underlying FerrousDB handle (crate-internal only).
    pub(crate) fn database(&self) -> &Database {
        self.runtime.database()
    }

    /// Returns the database path if file-backed, or `None` for in-memory stores.
    pub fn db_path(&self) -> Option<&Path> {
        self.runtime.db_path()
    }

    /// The encryption key of the database, when encrypted (scenario copies use the same key).
    pub(crate) fn runtime_key(&self) -> Option<[u8; 32]> {
        self.runtime.encryption_key()
    }

    /// Runs a read on a fresh reader connection, on the calling thread.
    pub(crate) fn read_direct(&self, f: pfip_app::ReadFn) -> pfip_app::BoxedResult {
        self.runtime.with_read_direct(f)
    }

    /// Returns `true` if this store was opened with encryption at rest.
    pub fn is_encrypted(&self) -> bool {
        self.runtime.encryption_key().is_some()
    }

    /// Subscribes to committed change-data-capture events from FerrousDB (for SSE streaming).
    pub fn subscribe_cdc_bounded(&self, capacity: usize) -> ferrous_db::CdcSubscription {
        self.runtime.subscribe_cdc_bounded(capacity)
    }

    /// Reads the current `PRAGMA user_version` schema version.
    pub fn schema_version(&self) -> Result<u32, AppError> {
        let mut conn = self.runtime.database().connect();
        migrations::read_user_version(&mut conn)
    }

    /// Applies all pending forward-only migrations.
    pub fn migrate(&self) -> Result<MigrationReport, AppError> {
        migrations::run_migrations(self.runtime.database(), self.runtime.db_path())
    }

    /// Rehearses pending migrations on an isolated temporary copy without altering the live DB.
    pub fn rehearse_migrations(&self) -> Result<MigrationRehearsalReport, AppError> {
        migrations::rehearse_migrations(self.runtime.database(), self.runtime.encryption_key())
    }

    /// Runs physical, logical, foreign-key, and derived-table consistency checks.
    pub fn check_integrity(&self) -> Result<IntegrityReport, AppError> {
        let mut conn = self.runtime.database().connect();
        migrations::check_integrity(&mut conn)
    }

    /// Reprocesses all active ledger entries from scratch and replaces `position`, `holding`,
    /// `lot` and `tax_assessment`.
    pub fn rebuild_derived(&self) -> Result<ReprocessedState, AppError> {
        let boxed = self.runtime.with_write_sync_boxed(
            false,
            Box::new(|tx| {
                let entries = tx.list_all_active_entries()?;
                let accounts: BTreeMap<_, _> = tx
                    .list_all_accounts()?
                    .into_iter()
                    .map(|a| (a.id, a))
                    .collect();
                let assets: BTreeMap<_, _> = tx
                    .list_all_assets()?
                    .into_iter()
                    .map(|a| (a.id, a))
                    .collect();
                let state = reprocess_ledger(&entries, &accounts, &assets, None)?;
                tx.replace_derived_state(&state)?;
                pfip_app::capabilities::tax::rebuild_tax_assessments(
                    tx, &entries, &accounts, &assets, &state,
                )?;
                Ok(Box::new(state) as Box<dyn Any + Send>)
            }),
        )?;
        Ok(*boxed
            .downcast::<ReprocessedState>()
            .expect("rebuild_derived returned mismatched type"))
    }

    /// Runs an arbitrary read-only SQL query on the restricted `sql_query` connection.
    pub fn sql_query(&self, sql: &str, max_rows: usize) -> Result<SqlQueryResult, AppError> {
        self.runtime.execute_sql_query(sql, max_rows)
    }

    /// Creates a consistent backup copy with manifest, integrity verification, optional `extra_dir`
    /// copy, and retention pruning.
    pub fn create_backup(
        &self,
        config: &BackupConfig,
        now_utc: &str,
    ) -> Result<BackupInfo, AppError> {
        backup::create_backup(
            self.runtime.database(),
            self.runtime.encryption_key(),
            config,
            now_utc,
        )
    }

    /// Lists backups stored in `backups_dir`, sorted newest-first.
    pub fn list_backups(backups_dir: impl AsRef<Path>) -> Result<Vec<BackupInfo>, AppError> {
        backup::list_backups(backups_dir.as_ref())
    }

    /// Verifies a backup by restoring to a temporary directory, checking integrity, rebuilding
    /// derived tables, and comparing total BRL net worth with this live store.
    pub fn verify_backup(
        &self,
        backup_path: impl AsRef<Path>,
        as_of: Date,
    ) -> Result<BackupVerifyReport, AppError> {
        backup::verify_backup(
            self,
            backup_path.as_ref(),
            self.runtime.encryption_key(),
            as_of,
        )
    }

    /// Offline restore of a backup onto `db_path` (service must be stopped).
    pub fn restore_backup_offline(
        db_path: impl AsRef<Path>,
        backup_path: impl AsRef<Path>,
        key: Option<[u8; 32]>,
        now_utc: &str,
    ) -> Result<RestoreReport, AppError> {
        backup::restore_backup_offline(db_path.as_ref(), backup_path.as_ref(), key, now_utc)
    }

    /// Offline restore of a named restore point onto `db_path` (service must be stopped).
    pub fn restore_point_restore_offline(
        db_path: impl AsRef<Path>,
        point_name: &str,
        key: Option<[u8; 32]>,
    ) -> Result<IntegrityReport, AppError> {
        backup::restore_point_restore_offline(db_path.as_ref(), point_name, key)
    }

    /// Exports all tables as format-independent JSONL files plus `schema.sql` and `manifest.json`.
    pub fn export_logical(
        &self,
        output_dir: impl AsRef<Path>,
        now_utc: &str,
    ) -> Result<ExportManifest, AppError> {
        export::export_logical(self.runtime.database(), output_dir.as_ref(), now_utc)
    }

    /// Imports a logical JSONL export directory into this store.
    pub fn import_logical(&self, input_dir: impl AsRef<Path>) -> Result<ImportReport, AppError> {
        export::import_logical(self.runtime.database(), input_dir.as_ref())
    }
}

#[async_trait]
impl Store for FerrousStore {
    async fn with_read_boxed(&self, f: ReadFn) -> BoxedResult {
        self.runtime.with_read_boxed(f).await
    }

    async fn with_write_boxed(&self, dry_run: bool, f: WriteFn) -> BoxedResult {
        self.runtime.with_write_boxed(dry_run, f).await
    }

    // FERROUSDB(FDB-20, https://github.com/cleissonbarbosa/ferrousDB/issues/13): a read does
    // not look for commits of other processes while another read or a write of this process
    // is in progress, so a busy service can miss a token revoked from the command line. A
    // write transaction always looks for them: the read runs inside one, rolled back.
    async fn with_fresh_read_boxed(&self, f: ReadFn) -> BoxedResult {
        self.runtime
            .with_write_boxed(
                true,
                Box::new(move |tx: &mut dyn StoreWrite| {
                    let reader: &dyn StoreRead = tx;
                    f(reader)
                }),
            )
            .await
    }
}

#[cfg(test)]
mod fresh_read_tests {
    use super::*;
    use pfip_app::StoreExt;

    /// FDB-20: while a read of this process is in progress, a plain read misses a commit of
    /// another handle (another process in production); `with_fresh_read` sees it. When the
    /// first assertion fails, FerrousDB fixed the issue and the workaround can go.
    #[tokio::test]
    async fn fresh_read_sees_a_revocation_committed_by_another_handle() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pfip.ferrous");
        let key = [7_u8; 32];
        let store = FerrousStore::open_encrypted(&path, key).expect("open store");
        store.migrate().expect("migrate");
        store
            .with_write(false, |tx| {
                tx.insert_dashboard_session(
                    "hash-exemplo",
                    "2026-12-09T10:00:00Z",
                    "2027-01-08T10:00:00Z",
                )
            })
            .await
            .expect("insert session");

        // A read of this process stays in progress.
        let mut busy = store.database().connect();
        busy.begin_concurrent().expect("begin concurrent");
        busy.query("SELECT COUNT(*) FROM dashboard_session")
            .expect("busy read");

        // `pfip token revoke --name dashboard`, from another handle.
        let other = Database::open_encrypted(&path, key).expect("second handle");
        other
            .connect()
            .execute(
                "UPDATE dashboard_session SET revoked_at = '2026-12-09T10:05:00Z' \
                 WHERE revoked_at IS NULL",
            )
            .expect("revoke");

        let plain = store
            .with_read(|r| r.get_dashboard_session_by_hash("hash-exemplo"))
            .await
            .expect("plain read")
            .expect("session");
        assert!(
            plain.revoked_at.is_none(),
            "FDB-20 fixed: a plain read now sees the commit; remove the workaround"
        );

        let fresh = store
            .with_fresh_read(|r| r.get_dashboard_session_by_hash("hash-exemplo"))
            .await
            .expect("fresh read")
            .expect("session");
        assert_eq!(fresh.revoked_at.as_deref(), Some("2026-12-09T10:05:00Z"));

        busy.rollback().expect("end busy read");
    }
}
