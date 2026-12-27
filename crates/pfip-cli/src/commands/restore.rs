use std::path::PathBuf;

use clap::Args;
use pfip_store::FerrousStore;

use crate::commands::{load_config_or_default, now_utc_iso};
use crate::error::CliError;
use crate::paths::PfipPaths;
use crate::secrets::resolve_key_storage;
use crate::service::ensure_service_stopped;

/// Arguments for `pfip restore <file>`.
#[derive(Debug, Clone, Args)]
pub struct RestoreArgs {
    /// Caminho do arquivo de backup (`.ferrous`) a restaurar. Exige o serviço parado.
    pub file: PathBuf,
}

/// Executes `pfip restore`.
pub async fn execute(paths: &PfipPaths, args: RestoreArgs) -> Result<(), CliError> {
    let config = load_config_or_default(paths)?;
    // Before the file: a running service prunes old backups, and may just have deleted it.
    let _service_lock = ensure_service_stopped(paths, config.server.port).await?;
    if !args.file.exists() {
        return Err(CliError::InvalidArgument(format!(
            "Arquivo de backup não encontrado: {}",
            args.file.display()
        )));
    }

    paths.ensure_dirs()?;
    let storage = resolve_key_storage(paths)?;
    let key = storage.load_db_key()?.ok_or_else(|| {
        CliError::Secret(
            "Chave de criptografia do banco não encontrada. Em máquina nova, execute `pfip init --restore` antes de restaurar um backup."
                .to_string(),
        )
    })?;

    let report = FerrousStore::restore_backup_offline(
        paths.db_file(),
        &args.file,
        Some(key),
        &now_utc_iso(),
    )?;

    if !report.integrity.integrity_ok || report.integrity.foreign_key_violations > 0 {
        return Err(CliError::VerificationFailed(format!(
            "A verificação de integridade falhou após restaurar {}: integridade={}, violacoes_fk={}.",
            args.file.display(),
            report.integrity.integrity_ok,
            report.integrity.foreign_key_violations
        )));
    }

    println!("Backup restaurado com sucesso de {}.", args.file.display());
    println!("Ponto de segurança anterior: {}", report.pre_restore_point);
    println!("Esquema atual: v{}", report.schema_version);
    println!("Integridade e tabelas derivadas: OK.");

    Ok(())
}
