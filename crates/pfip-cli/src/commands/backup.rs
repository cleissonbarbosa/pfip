use clap::{Args, Subcommand};
use pfip_app::StoreExt;
use pfip_store::FerrousStore;
use serde_json::json;

use crate::commands::{load_config_or_default, now_utc_iso, open_encrypted_store, today_sao_paulo};
use crate::error::CliError;
use crate::paths::PfipPaths;

/// Setting key storing the UTC timestamp of the latest successful `pfip backup verify`.
pub const SETTING_LAST_BACKUP_VERIFY_AT: &str = "backup.last_verified_at";

/// Arguments for `pfip backup`.
#[derive(Debug, Clone, Args)]
pub struct BackupArgs {
    #[command(subcommand)]
    pub command: BackupCommand,
}

/// Subcommands under `pfip backup`.
#[derive(Debug, Clone, Subcommand)]
pub enum BackupCommand {
    /// Cria uma cópia consistente do banco com manifesto, verificação de integridade e retenção.
    Now,
    /// Lista os backups disponíveis em ordem do mais recente para o mais antigo.
    List,
    /// Restaura o backup mais recente em diretório temporário, verifica integridade e compara patrimônio.
    Verify,
}

/// Executes `pfip backup`.
pub async fn execute(paths: &PfipPaths, args: BackupArgs) -> Result<(), CliError> {
    let config = load_config_or_default(paths)?;

    match args.command {
        BackupCommand::Now => {
            let (store, _, _) = open_encrypted_store(paths)?;
            let backup_cfg = config.to_backup_config(paths);
            let info = store.create_backup(&backup_cfg, &now_utc_iso())?;

            println!("Backup concluído com sucesso.");
            println!("Arquivo: {}", info.path.display());
            println!("Manifesto: {}", info.manifest_path.display());
            println!("SHA-256: {}", info.manifest.sha256);
            println!("Esquema: v{}", info.manifest.schema_version);
            if let Some(extra) = info.extra_copy_path {
                println!("Cópia extra: {}", extra.display());
            } else {
                println!(
                    "Aviso: `backup.extra_dir` está vazio. Configure uma cópia fora da máquina em `config.toml`."
                );
            }

            Ok(())
        }
        BackupCommand::List => {
            let backups = FerrousStore::list_backups(paths.backups_dir())?;
            if backups.is_empty() {
                println!(
                    "Nenhum backup encontrado em {}.",
                    paths.backups_dir().display()
                );
                return Ok(());
            }

            println!("ARQUIVO\tCRIADO_EM\tTAMANHO_BYTES\tESQUEMA");
            for item in backups {
                println!(
                    "{}\t{}\t{}\tv{}",
                    item.manifest.filename,
                    item.manifest.created_at,
                    item.manifest.size_bytes,
                    item.manifest.schema_version
                );
            }

            Ok(())
        }
        BackupCommand::Verify => {
            let backups = FerrousStore::list_backups(paths.backups_dir())?;
            let latest = backups.first().ok_or_else(|| {
                CliError::VerificationFailed(
                    "Nenhum backup encontrado para verificar. Execute `pfip backup now` primeiro."
                        .to_string(),
                )
            })?;

            let (store, _, _) = open_encrypted_store(paths)?;
            let report = store.verify_backup(&latest.path, today_sao_paulo())?;

            if !report.integrity_ok
                || report.foreign_key_violations > 0
                || !report.net_worth_matches
            {
                return Err(CliError::VerificationFailed(format!(
                    "Falha na verificação do backup {}: integridade={}, violacoes_fk={}, patrimonio_identico={}.",
                    latest.manifest.filename,
                    report.integrity_ok,
                    report.foreign_key_violations,
                    report.net_worth_matches
                )));
            }

            let verified_at = now_utc_iso();
            store
                .with_write(false, move |tx| {
                    tx.upsert_setting(
                        SETTING_LAST_BACKUP_VERIFY_AT,
                        &json!(verified_at),
                        &verified_at,
                    )
                })
                .await?;

            println!(
                "Verificação de restauração concluída com sucesso para {}.",
                latest.manifest.filename
            );
            println!("Integridade: OK (0 violações de chave estrangeira).");
            println!("Patrimônio reconstruído confere exatamente com o banco em uso.");

            Ok(())
        }
    }
}
