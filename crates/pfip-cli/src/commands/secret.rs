use std::io::{self, IsTerminal, Write};

use clap::{Args, Subcommand};

use crate::error::CliError;
use crate::paths::PfipPaths;
use crate::secrets::{KNOWN_EXTERNAL_SECRETS, KeyBackend, OWNER_ONLY_NOTE, store_named_secret};

/// Arguments for `pfip secret`.
#[derive(Debug, Clone, Args)]
pub struct SecretArgs {
    #[command(subcommand)]
    pub command: SecretCommand,
}

/// Subcommands under `pfip secret`.
#[derive(Debug, Clone, Subcommand)]
pub enum SecretCommand {
    /// Grava um segredo de serviço externo (`brapi`, `coingecko`, `twelvedata`, `telegram_bot_token`, `telegram_chat_id`, `alchemy`) no armazenamento de segredos. A chave da Coinbase é guardada por `pfip connect coinbase`.
    Set {
        /// Nome do segredo (`brapi`, `coingecko`, `twelvedata`, `telegram_bot_token`, `telegram_chat_id`, `alchemy`).
        name: String,

        /// Valor do segredo (quando omitido, lê da entrada padrão).
        #[arg(long, value_name = "VALOR")]
        value: Option<String>,
    },
}

/// Executes `pfip secret`.
///
/// Never prints the secret value to stdout, stderr, or logs.
pub async fn execute(paths: &PfipPaths, args: SecretArgs) -> Result<(), CliError> {
    match args.command {
        SecretCommand::Set { name, value } => {
            let raw_value = match value {
                Some(v) => v,
                None => read_secret_from_stdin(&name)?,
            };

            let (canonical, backend) = store_named_secret(paths, &name, &raw_value)?;
            match backend {
                KeyBackend::SystemKeyring => {
                    println!(
                        "Segredo '{canonical}' gravado com sucesso no armazenamento de segredos do sistema."
                    );
                }
                KeyBackend::FileFallback => {
                    println!(
                        "Segredo '{canonical}' gravado com sucesso em {} ({OWNER_ONLY_NOTE}).",
                        paths.secret_file(canonical).display()
                    );
                }
            }
            Ok(())
        }
    }
}

fn read_secret_from_stdin(name: &str) -> Result<String, CliError> {
    if io::stdin().is_terminal() {
        eprint!(
            "Informe o valor do segredo '{}' ({}): ",
            name.trim(),
            KNOWN_EXTERNAL_SECRETS.join("/")
        );
        io::stderr().flush()?;
    }
    let mut buf = String::new();
    io::stdin().read_line(&mut buf)?;
    Ok(buf)
}
