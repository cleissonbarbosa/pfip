use clap::{Args, Subcommand};
use pfip_app::StoreExt;
use serde_json::json;

use crate::commands::{now_utc_iso, open_encrypted_store};
use crate::error::CliError;
use crate::paths::PfipPaths;
use crate::secrets::{encode_key_hex, resolve_key_storage};

/// Setting key storing the UTC timestamp when the user confirmed saving the DB key offline.
pub const SETTING_KEY_SAVED_AT: &str = "security.key_saved_confirmed_at";

/// Arguments for `pfip key`.
#[derive(Debug, Clone, Args)]
pub struct KeyArgs {
    #[command(subcommand)]
    pub command: KeyCommand,
}

/// Subcommands under `pfip key`.
#[derive(Debug, Clone, Subcommand)]
pub enum KeyCommand {
    /// Exibe a chave de criptografia do banco (64 caracteres hexadecimais).
    Export {
        /// Registra na base que a chave foi guardada fora da máquina, limpando o aviso do `pfip doctor`.
        #[arg(long)]
        confirm_saved: bool,
    },
}

/// Executes `pfip key`.
pub async fn execute(paths: &PfipPaths, args: KeyArgs) -> Result<(), CliError> {
    match args.command {
        KeyCommand::Export { confirm_saved } => {
            let storage = resolve_key_storage(paths)?;
            let key = storage.load_db_key()?.ok_or_else(|| {
                CliError::Secret(
                    "Chave de criptografia do banco não encontrada. Execute `pfip init` primeiro."
                        .to_string(),
                )
            })?;

            println!("{}", encode_key_hex(&key));
            println!(
                "Guarde esta chave fora da máquina em local seguro. Sem ela, o banco e os backups não podem ser abertos."
            );

            if confirm_saved {
                let (store, _, _) = open_encrypted_store(paths)?;
                let confirmed_at = now_utc_iso();
                store
                    .with_write(false, move |tx| {
                        tx.upsert_setting(SETTING_KEY_SAVED_AT, &json!(confirmed_at), &confirmed_at)
                    })
                    .await?;
                println!("Confirmação registrada: chave marcada como guardada fora da máquina.");
            }

            Ok(())
        }
    }
}
