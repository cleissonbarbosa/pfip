//! Consistent live backups, manifests, retention pruning, verification, and offline restore.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use ferrous_db::Database;
use jiff::civil::Date;
use pfip_app::{AppError, StoreRead, StoreWrite};
use pfip_domain::{GroupBy, Scope, compute_networth, evaluate_positions, reprocess_ledger};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::FerrousStore;
use crate::migrations::{
    IntegrityReport, TempDirGuard, check_integrity, open_database_with_key, read_user_version,
    run_migrations,
};
use crate::repo::{FerrousReadTx, FerrousWriteTx};
use crate::runtime::writer_limits;

/// Exact FerrousDB crate version pinned by PFIP.
pub const FERROUSDB_VERSION: &str = "0.1.0";

/// Retention and destination settings for backups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupConfig {
    pub backups_dir: PathBuf,
    pub extra_dir: Option<PathBuf>,
    pub keep_daily: usize,
    pub keep_weekly: usize,
    pub keep_monthly: usize,
}

impl BackupConfig {
    pub fn new(backups_dir: impl Into<PathBuf>) -> Self {
        Self {
            backups_dir: backups_dir.into(),
            extra_dir: None,
            keep_daily: 7,
            keep_weekly: 4,
            keep_monthly: 12,
        }
    }
}

/// Sidecar JSON manifest stored alongside every `.ferrous` backup file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupManifest {
    pub pfip_version: String,
    pub ferrousdb_version: String,
    pub schema_version: u32,
    pub created_at: String,
    pub filename: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub encrypted: bool,
}

/// Metadata describing a backup file and its manifest on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupInfo {
    pub path: PathBuf,
    pub manifest_path: PathBuf,
    pub manifest: BackupManifest,
    pub extra_copy_path: Option<PathBuf>,
}

/// Result of restoring a backup to a temporary directory, checking integrity,
/// rebuilding derived tables, and comparing net worth against the live store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupVerifyReport {
    pub backup_path: PathBuf,
    pub integrity_ok: bool,
    pub foreign_key_violations: usize,
    #[serde(with = "rust_decimal::serde::str")]
    pub live_net_worth_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub restored_net_worth_brl: Decimal,
    pub net_worth_matches: bool,
}

/// Result of an offline full backup restore (`pfip restore`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreReport {
    pub pre_restore_point: String,
    pub restored_from: PathBuf,
    pub schema_version: u32,
    pub migrations_applied: Vec<u32>,
    pub integrity: IntegrityReport,
}

fn sanitize_timestamp(ts: &str) -> String {
    ts.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect()
}

fn sha256_file(path: &Path) -> Result<(String, u64), AppError> {
    let bytes = fs::read(path).map_err(|err| {
        tracing::error!(error = %err, "failed to read file for sha256");
        AppError::internal(
            "io-sha256",
            "Falha ao ler arquivo para cálculo de integridade.",
        )
    })?;
    let size = bytes.len() as u64;
    let digest = hex::encode(Sha256::digest(&bytes));
    Ok((digest, size))
}

fn restore_dir_for(db_path: &Path) -> PathBuf {
    let mut os = db_path.as_os_str().to_os_string();
    os.push(".restore");
    PathBuf::from(os)
}

fn wal_path_for(db_path: &Path) -> PathBuf {
    let mut os = db_path.as_os_str().to_os_string();
    os.push(".wal");
    PathBuf::from(os)
}

fn remove_stale_wal(db_path: &Path) -> Result<(), AppError> {
    let wal = wal_path_for(db_path);
    if wal.exists() {
        fs::remove_file(&wal).map_err(|err| {
            tracing::error!(error = %err, "failed to remove stale WAL file");
            AppError::internal("io-remove-wal", "Falha ao remover arquivo WAL obsoleto.")
        })?;
    }
    Ok(())
}

fn compute_total_net_worth_brl(db: &Database, as_of: Date) -> Result<Decimal, AppError> {
    let conn = db.connect();
    let tx = FerrousReadTx::new(&conn);

    let institutions: BTreeMap<_, _> = tx
        .list_all_institutions()?
        .into_iter()
        .map(|i| (i.id, i))
        .collect();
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
    let positions = tx.list_positions()?;
    let holdings = tx.list_holdings()?;
    let valuations = tx.list_all_active_valuations()?;

    let evaluated = evaluate_positions(
        &positions,
        &holdings,
        &valuations,
        &accounts,
        &assets,
        as_of,
    );
    let summary = compute_networth(
        &evaluated,
        &accounts,
        &institutions,
        &assets,
        as_of,
        GroupBy::Account,
        Scope::Total,
    );
    Ok(summary.net_worth.value.amount)
}

fn apply_retention(config: &BackupConfig) -> Result<(), AppError> {
    let backups = list_backups(&config.backups_dir)?;
    let mut keep: BTreeSet<PathBuf> = BTreeSet::new();

    let mut daily_days: BTreeSet<String> = BTreeSet::new();
    let mut weekly_keys: BTreeSet<(i16, i8)> = BTreeSet::new();
    let mut monthly_keys: BTreeSet<String> = BTreeSet::new();

    for info in &backups {
        let ts = &info.manifest.created_at;
        let date_str = ts.get(..10).unwrap_or("");
        let month_str = ts.get(..7).unwrap_or("");

        if config.keep_daily > 0
            && !date_str.is_empty()
            && !daily_days.contains(date_str)
            && daily_days.len() < config.keep_daily
        {
            daily_days.insert(date_str.to_string());
            keep.insert(info.path.clone());
        }

        if config.keep_weekly > 0
            && let Ok(d) = date_str.parse::<Date>()
        {
            let iso = d.iso_week_date();
            let wk = (iso.year(), iso.week());
            if !weekly_keys.contains(&wk) && weekly_keys.len() < config.keep_weekly {
                weekly_keys.insert(wk);
                keep.insert(info.path.clone());
            }
        }

        if config.keep_monthly > 0
            && !month_str.is_empty()
            && !monthly_keys.contains(month_str)
            && monthly_keys.len() < config.keep_monthly
        {
            monthly_keys.insert(month_str.to_string());
            keep.insert(info.path.clone());
        }
    }

    for info in &backups {
        if !keep.contains(&info.path) {
            let _ = fs::remove_file(&info.path);
            let _ = fs::remove_file(&info.manifest_path);
        }
    }

    Ok(())
}

/// Creates a consistent encrypted/plain backup copy via `Database::save_copy`, writes its
/// manifest, verifies the copy's integrity, mirrors to `extra_dir` when set, and applies retention.
pub fn create_backup(
    db: &Database,
    encryption_key: Option<[u8; 32]>,
    config: &BackupConfig,
    now_utc: &str,
) -> Result<BackupInfo, AppError> {
    fs::create_dir_all(&config.backups_dir).map_err(|err| {
        tracing::error!(error = %err, "failed to create backups directory");
        AppError::internal("backup-mkdir", "Falha ao criar diretório de backups.")
    })?;

    let stem = format!("pfip-{}", sanitize_timestamp(now_utc));
    let filename = format!("{stem}.ferrous");
    let backup_path = config.backups_dir.join(&filename);
    let manifest_path = config.backups_dir.join(format!("{stem}.manifest.json"));

    db.save_copy(&backup_path).map_err(|err| {
        tracing::error!(error = %err, "Database::save_copy failed during backup");
        AppError::internal("backup-copy", "Falha ao gerar cópia consistente do banco.")
    })?;

    // Immediately verify the backup file opens and passes integrity checks.
    let copy_db = open_database_with_key(&backup_path, encryption_key)?;
    let mut copy_conn = copy_db.connect();
    let schema_version = read_user_version(&mut copy_conn)?;
    let integrity = check_integrity(&mut copy_conn)?;
    drop(copy_conn);
    drop(copy_db);

    if !integrity.integrity_ok || integrity.foreign_key_violations > 0 {
        let _ = fs::remove_file(&backup_path);
        return Err(AppError::internal(
            "backup-integrity",
            "A cópia de backup falhou na verificação de integridade.",
        ));
    }

    let (sha256, size_bytes) = sha256_file(&backup_path)?;
    let manifest = BackupManifest {
        pfip_version: env!("CARGO_PKG_VERSION").to_string(),
        ferrousdb_version: FERROUSDB_VERSION.to_string(),
        schema_version,
        created_at: now_utc.to_string(),
        filename: filename.clone(),
        sha256,
        size_bytes,
        encrypted: encryption_key.is_some(),
    };

    let manifest_json = serde_json::to_string_pretty(&manifest).map_err(|_| {
        AppError::internal(
            "backup-manifest-encode",
            "Falha ao serializar manifesto do backup.",
        )
    })?;
    fs::write(&manifest_path, &manifest_json).map_err(|err| {
        tracing::error!(error = %err, "failed to write backup manifest");
        AppError::internal(
            "backup-manifest-write",
            "Falha ao gravar manifesto do backup.",
        )
    })?;

    let extra_copy_path = if let Some(extra_dir) = config
        .extra_dir
        .as_ref()
        .filter(|p| !p.as_os_str().is_empty())
    {
        fs::create_dir_all(extra_dir).map_err(|err| {
            tracing::error!(error = %err, "failed to create extra_dir for backup");
            AppError::internal(
                "backup-extra-mkdir",
                "Falha ao criar diretório secundário de backup.",
            )
        })?;
        let extra_db = extra_dir.join(&filename);
        let extra_manifest = extra_dir.join(format!("{stem}.manifest.json"));
        fs::copy(&backup_path, &extra_db).map_err(|err| {
            tracing::error!(error = %err, "failed to copy backup to extra_dir");
            AppError::internal(
                "backup-extra-copy",
                "Falha ao replicar backup para o diretório secundário.",
            )
        })?;
        fs::write(&extra_manifest, &manifest_json).map_err(|err| {
            tracing::error!(error = %err, "failed to write manifest to extra_dir");
            AppError::internal(
                "backup-extra-manifest",
                "Falha ao gravar manifesto no diretório secundário.",
            )
        })?;
        Some(extra_db)
    } else {
        None
    };

    apply_retention(config)?;

    Ok(BackupInfo {
        path: backup_path,
        manifest_path,
        manifest,
        extra_copy_path,
    })
}

/// Lists all backups found in `backups_dir`, sorted newest-first by `created_at`.
pub fn list_backups(backups_dir: &Path) -> Result<Vec<BackupInfo>, AppError> {
    if !backups_dir.exists() {
        return Ok(Vec::new());
    }
    let entries = fs::read_dir(backups_dir).map_err(|err| {
        tracing::error!(error = %err, "failed to read backups directory");
        AppError::internal("backup-list", "Falha ao listar diretório de backups.")
    })?;

    let mut out = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|err| {
            tracing::error!(error = %err, "failed to iterate backups directory");
            AppError::internal("backup-list-entry", "Falha ao ler entrada de backup.")
        })?;
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.ends_with(".manifest.json") {
            continue;
        }
        let raw = fs::read_to_string(&path).map_err(|err| {
            tracing::error!(error = %err, "failed to read backup manifest");
            AppError::internal("backup-manifest-read", "Falha ao ler manifesto de backup.")
        })?;
        let manifest: BackupManifest = serde_json::from_str(&raw).map_err(|err| {
            tracing::error!(error = %err, "failed to parse backup manifest");
            AppError::internal(
                "backup-manifest-parse",
                "Manifesto de backup inválido ou corrompido.",
            )
        })?;
        let db_file = backups_dir.join(&manifest.filename);
        out.push(BackupInfo {
            path: db_file,
            manifest_path: path,
            manifest,
            extra_copy_path: None,
        });
    }

    out.sort_by(|a, b| b.manifest.created_at.cmp(&a.manifest.created_at));
    Ok(out)
}

/// Verifies a backup by restoring it into a temporary directory, running integrity checks,
/// rebuilding derived tables, and comparing total BRL net worth against `live_store`.
pub fn verify_backup(
    live_store: &FerrousStore,
    backup_path: &Path,
    encryption_key: Option<[u8; 32]>,
    as_of: Date,
) -> Result<BackupVerifyReport, AppError> {
    if !backup_path.exists() {
        return Err(AppError::not_found(
            "Arquivo de backup não encontrado.",
            Vec::new(),
        ));
    }

    let temp = TempDirGuard::new("verify-backup")?;
    let restored_path = temp.path().join("verified.ferrous");
    fs::copy(backup_path, &restored_path).map_err(|err| {
        tracing::error!(error = %err, "failed to copy backup for verification");
        AppError::internal(
            "backup-verify-copy",
            "Falha ao copiar backup para diretório temporário de verificação.",
        )
    })?;

    let restored_store = match encryption_key {
        Some(key) => FerrousStore::open_encrypted(&restored_path, key)?,
        None => FerrousStore::open_plain(&restored_path)?,
    };

    let integrity = restored_store.check_integrity()?;
    restored_store.rebuild_derived()?;

    let restored_net_worth_brl = compute_total_net_worth_brl(restored_store.database(), as_of)?;
    let live_net_worth_brl = compute_total_net_worth_brl(live_store.database(), as_of)?;

    drop(restored_store);

    Ok(BackupVerifyReport {
        backup_path: backup_path.to_path_buf(),
        integrity_ok: integrity.integrity_ok,
        foreign_key_violations: integrity.foreign_key_violations,
        live_net_worth_brl,
        restored_net_worth_brl,
        net_worth_matches: live_net_worth_brl == restored_net_worth_brl,
    })
}

fn rebuild_derived_on_db(db: &Database) -> Result<(), AppError> {
    let mut conn = db.connect_with_limits(writer_limits());
    conn.begin().map_err(|err| {
        tracing::error!(error = %err, "failed to begin rebuild transaction");
        AppError::internal(
            "rebuild-begin",
            "Falha ao iniciar reconstrução de derivados.",
        )
    })?;

    let res = (|| -> Result<(), AppError> {
        let mut tx = FerrousWriteTx::new(&mut conn);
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
            &mut tx, &entries, &accounts, &assets, &state,
        )?;
        Ok(())
    })();

    match res {
        Ok(()) => conn.commit().map_err(|err| {
            tracing::error!(error = %err, "failed to commit rebuild transaction");
            AppError::internal(
                "rebuild-commit",
                "Falha ao confirmar reconstrução de tabelas derivadas.",
            )
        }),
        Err(err) => {
            let _ = conn.rollback();
            Err(err)
        }
    }
}

/// Offline restore of a backup file onto `db_path` (service must be stopped).
///
/// Saves a `pre-restore-<date>` restore point before replacing `db_path`, removes stale `.wal`,
/// verifies integrity, applies pending migrations, and rebuilds derived tables.
pub fn restore_backup_offline(
    db_path: &Path,
    backup_path: &Path,
    encryption_key: Option<[u8; 32]>,
    now_utc: &str,
) -> Result<RestoreReport, AppError> {
    if !backup_path.exists() {
        return Err(AppError::not_found(
            "Arquivo de backup não encontrado para restauração.",
            Vec::new(),
        ));
    }

    let pre_restore_point = format!("pre-restore-{}", sanitize_timestamp(now_utc));

    if db_path.exists() {
        let existing_db = open_database_with_key(db_path, encryption_key)?;
        let existing_conn = existing_db.connect();
        existing_conn
            .create_restore_point(&pre_restore_point)
            .map_err(|err| {
                tracing::error!(error = %err, "failed to create pre-restore point");
                AppError::internal(
                    "restore-pre-point",
                    "Falha ao salvar ponto de restauração antes de restaurar o backup.",
                )
            })?;
        drop(existing_conn);
        drop(existing_db);
    }

    if let Some(parent) = db_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|err| {
            tracing::error!(error = %err, "failed to create db parent directory");
            AppError::internal("restore-mkdir", "Falha ao preparar diretório do banco.")
        })?;
    }

    remove_stale_wal(db_path)?;
    fs::copy(backup_path, db_path).map_err(|err| {
        tracing::error!(error = %err, "failed to copy backup over db_path");
        AppError::internal(
            "restore-copy",
            "Falha ao copiar arquivo de backup sobre o banco.",
        )
    })?;

    let restored_db = open_database_with_key(db_path, encryption_key)?;
    let mig_report = run_migrations(&restored_db, Some(db_path))?;
    rebuild_derived_on_db(&restored_db)?;

    let mut conn = restored_db.connect();
    let integrity = check_integrity(&mut conn)?;
    drop(conn);
    drop(restored_db);

    if !integrity.integrity_ok || integrity.foreign_key_violations > 0 {
        return Err(AppError::internal(
            "restore-integrity",
            "O banco restaurado não passou na verificação de integridade.",
        ));
    }

    Ok(RestoreReport {
        pre_restore_point,
        restored_from: backup_path.to_path_buf(),
        schema_version: mig_report.to_version,
        migrations_applied: mig_report.applied,
        integrity,
    })
}

/// Offline restoration of a named restore point onto `db_path` (service must be stopped).
///
/// FERROUSDB(FDB-13): `Connection::restore_to` fails on encrypted databases in FerrousDB 0.1.0,
/// so offline restoration copies `<db_path>.restore/<point_name>.ferrous` over `db_path`,
/// removes any stale `<db_path>.wal`, reopens with `encryption_key`, and validates
/// `PRAGMA integrity_check` + `PRAGMA foreign_key_check`.
pub fn restore_point_restore_offline(
    db_path: &Path,
    point_name: &str,
    encryption_key: Option<[u8; 32]>,
) -> Result<IntegrityReport, AppError> {
    let valid_name = !point_name.is_empty()
        && point_name.len() <= 64
        && point_name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !valid_name {
        return Err(AppError::validation(
            "name",
            "Nome de ponto de restauração inválido.",
            "Informe um nome válido contendo apenas letras ASCII, dígitos, hífen ou sublinhado.",
        ));
    }

    // FERROUSDB(FDB-13): Copy `.restore/<name>.ferrous` directly over `db_path`, drop stale WAL,
    // reopen encrypted, and run `PRAGMA integrity_check` + `PRAGMA foreign_key_check`.
    let snap_path = restore_dir_for(db_path).join(format!("{point_name}.ferrous"));
    if !snap_path.exists() {
        return Err(AppError::not_found(
            format!("Ponto de restauração '{point_name}' não encontrado."),
            Vec::new(),
        ));
    }

    remove_stale_wal(db_path)?;
    fs::copy(&snap_path, db_path).map_err(|err| {
        tracing::error!(error = %err, "failed to copy restore point snapshot over db_path");
        AppError::internal(
            "restore-point-copy",
            "Falha ao restaurar arquivo a partir do ponto de restauração.",
        )
    })?;

    let db = open_database_with_key(db_path, encryption_key)?;
    let mut conn = db.connect();
    let integrity = check_integrity(&mut conn)?;
    drop(conn);
    drop(db);

    if !integrity.integrity_ok || integrity.foreign_key_violations > 0 {
        return Err(AppError::internal(
            "restore-point-integrity",
            "Verificação de integridade falhou após restaurar o ponto de restauração.",
        ));
    }

    Ok(integrity)
}
