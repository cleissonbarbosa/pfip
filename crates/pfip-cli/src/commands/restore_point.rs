use clap::{Args, Subcommand};
use pfip_app::StoreExt;
use pfip_store::FerrousStore;

use crate::commands::{load_config_or_default, open_encrypted_store};
use crate::error::CliError;
use crate::paths::PfipPaths;
use crate::secrets::resolve_key_storage;
use crate::service::ensure_service_stopped;

/// Arguments for `pfip restore-point`.
#[derive(Debug, Clone, Args)]
pub struct RestorePointArgs {
    #[command(subcommand)]
    pub command: RestorePointCommand,
}

/// Subcommands under `pfip restore-point`.
#[derive(Debug, Clone, Subcommand)]
pub enum RestorePointCommand {
    /// Lista os pontos de restauração disponíveis.
    List,
    /// Restaura o banco para um ponto de restauração nomeado. Exige o serviço parado.
    Restore {
        /// Nome do ponto de restauração a restaurar.
        name: String,
    },
}

/// Executes `pfip restore-point`.
pub async fn execute(paths: &PfipPaths, args: RestorePointArgs) -> Result<(), CliError> {
    let config = load_config_or_default(paths)?;

    match args.command {
        RestorePointCommand::List => {
            let (store, _, _) = open_encrypted_store(paths)?;
            let points = store.with_read(|r| r.list_restore_points()).await?;

            if points.is_empty() {
                println!("Nenhum ponto de restauração encontrado.");
                return Ok(());
            }

            println!("NOME\tCRIADO_EM\tTAMANHO_BYTES");
            for point in points {
                let size = point
                    .size_bytes
                    .map(|b| b.to_string())
                    .unwrap_or_else(|| "-".to_string());
                println!("{}\t{}\t{}", point.name, point.created_at, size);
            }

            Ok(())
        }
        RestorePointCommand::Restore { name } => {
            let _service_lock = ensure_service_stopped(paths, config.server.port).await?;
            let trimmed = name.trim();
            if trimmed.is_empty() {
                return Err(CliError::InvalidArgument(
                    "Informe o nome do ponto de restauração.".to_string(),
                ));
            }

            let storage = resolve_key_storage(paths)?;
            let key = storage.load_db_key()?.ok_or_else(|| {
                CliError::Secret(
                    "Chave de criptografia do banco não encontrada. Execute `pfip init --restore` primeiro."
                        .to_string(),
                )
            })?;

            let integrity =
                FerrousStore::restore_point_restore_offline(paths.db_file(), trimmed, Some(key))?;
            if !integrity.integrity_ok || integrity.foreign_key_violations > 0 {
                return Err(CliError::VerificationFailed(format!(
                    "Falha na verificação de integridade após restaurar ponto '{trimmed}'."
                )));
            }

            println!("Banco restaurado com sucesso para o ponto de restauração '{trimmed}'.");
            println!("Integridade: OK (0 violações de chave estrangeira).");

            Ok(())
        }
    }
}
