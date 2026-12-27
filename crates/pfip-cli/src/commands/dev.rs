use std::path::PathBuf;
use std::sync::Arc;

use clap::{Args, Subcommand};
use pfip_store::FerrousStore;

use crate::config::PfipConfig;
use crate::error::CliError;
use crate::paths::PfipPaths;
use crate::secrets::{FileKeyStorage, KeyStorage, generate_db_key};
use crate::seed::{parse_demo_portfolio, seed_store};

/// Arguments for `pfip dev`.
#[derive(Debug, Clone, Args)]
pub struct DevArgs {
    #[command(subcommand)]
    pub command: DevCommand,
}

/// Subcommands under `pfip dev`.
#[derive(Debug, Clone, Subcommand)]
pub enum DevCommand {
    /// Cria um ambiente de demonstração isolado populado com dados sintéticos (`demo_portfolio.json`).
    Seed {
        /// Diretório raiz do ambiente isolado (substitui `PFIP_HOME` quando informado).
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

/// Executes `pfip dev`.
pub async fn execute(paths: &PfipPaths, args: DevArgs) -> Result<(), CliError> {
    match args.command {
        DevCommand::Seed { dir } => {
            let target_root = dir.clone();
            let target_paths = match &target_root {
                Some(root) => PfipPaths::from_home(root),
                None => paths.clone(),
            };

            if target_paths.db_file().exists() {
                return Err(CliError::Config(format!(
                    "Já existe um banco em {}. Use um diretório vazio com `--dir` para não sobrescrever dados.",
                    target_paths.db_file().display()
                )));
            }

            target_paths.ensure_dirs()?;

            if !target_paths.config_file().exists() {
                PfipConfig::write_default_file(&target_paths.config_file())?;
            }

            // Always isolate demo keys in the target directory's `db.key` (`0600`) so real user
            // OS keyring credentials are never touched by `pfip dev seed`.
            let key_storage = FileKeyStorage::new(target_paths.key_fallback_file());
            let key = generate_db_key();
            key_storage.store_db_key(key)?;

            let store = FerrousStore::open_encrypted(target_paths.db_file(), key)?;
            let _ = store.migrate()?;

            let portfolio = parse_demo_portfolio()?;
            let summary = seed_store(Arc::new(store), &portfolio).await?;

            println!("Ambiente de demonstração criado com sucesso (dados 100% sintéticos).");
            if let Some(root) = target_root {
                println!("Diretório isolado: {}", root.display());
            } else {
                println!("Diretório de dados: {}", target_paths.data_dir.display());
            }
            println!(
                "Populado em {}: {} instituições, {} contas, {} ativos, {} lançamentos, {} valores declarados, {} cotações, {} taxas PTAX, {} índices, {} feriados, {} retratos diários.",
                summary.as_of,
                summary.institutions,
                summary.accounts,
                summary.assets,
                summary.entries,
                summary.valuations,
                summary.prices,
                summary.fx_rates,
                summary.index_values,
                summary.holidays,
                summary.snapshots
            );
            println!(
                "Conexões de demonstração (respostas sintéticas, sem rede): {} leituras de saldo gravadas, {} lote(s) da rotina em conferência.",
                summary.wallet_readings, summary.connection_batches
            );

            Ok(())
        }
    }
}
