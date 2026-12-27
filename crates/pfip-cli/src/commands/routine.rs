use std::sync::Arc;

use clap::{Args, Subcommand};
use pfip_app::capabilities::routines::{
    RoutineList, RoutineListInput, RoutineListOutput, RoutineRun, RoutineRunInput,
    RoutineRunOutput, RoutineView,
};
use pfip_app::{Actor, AppService, Store, TokenProfile};
use pfip_ingest::IngestImporterAdapter;
use pfip_scheduler::{FerrousHooks, RetryPolicy, RoutineExecutor};
use pfip_store::FerrousScenarioPort;

use crate::commands::{
    connect_adapter, load_config_or_default, market_adapter, open_encrypted_store,
};
use crate::error::CliError;
use crate::paths::PfipPaths;
use crate::service::ensure_service_stopped;

/// Arguments for `pfip routine`.
#[derive(Debug, Clone, Args)]
pub struct RoutineArgs {
    #[command(subcommand)]
    pub command: RoutineCommand,
}

/// Subcommands under `pfip routine`.
#[derive(Debug, Clone, Subcommand)]
pub enum RoutineCommand {
    /// Lista as rotinas com agenda, última e próxima execução e resultado.
    List {
        /// Imprime a saída em JSON.
        #[arg(long)]
        json: bool,
    },
    /// Executa uma rotina agora, com o serviço parado (com ele em execução, use o dashboard).
    Run {
        /// Nome da rotina (por exemplo `drift_check`).
        name: String,

        /// Imprime a saída em JSON.
        #[arg(long)]
        json: bool,
    },
}

/// Executes `pfip routine`.
pub async fn execute(paths: &PfipPaths, args: RoutineArgs) -> Result<(), CliError> {
    match args.command {
        RoutineCommand::List { json } => {
            let out = routine_list(paths).await?;
            if json {
                println!("{}", to_json(&out)?);
            } else {
                for line in render_routine_list(&out.items) {
                    println!("{line}");
                }
            }
            Ok(())
        }
        RoutineCommand::Run { name, json } => {
            let out = routine_run(paths, &name).await?;
            if json {
                println!("{}", to_json(&out)?);
            } else {
                for line in render_routine_run(&out) {
                    println!("{line}");
                }
            }
            Ok(())
        }
    }
}

/// `routine_list` through the capability, opening the database like the other commands.
pub async fn routine_list(paths: &PfipPaths) -> Result<RoutineListOutput, CliError> {
    let (store, _, _) = open_encrypted_store(paths)?;
    let _ = store.migrate()?;
    let service = AppService::with_system_clock(Arc::new(store) as Arc<dyn Store>);
    Ok(service
        .execute::<RoutineList>(Actor::cli(), TokenProfile::Full, RoutineListInput {})
        .await?)
}

/// `routine_run` through the capability, with the same hooks, market sources and connections
/// as `pfip serve`. Refused while the service runs: its scheduler owns the routines then.
pub async fn routine_run(paths: &PfipPaths, name: &str) -> Result<RoutineRunOutput, CliError> {
    let config = load_config_or_default(paths)?;
    let _service_lock = ensure_service_stopped(paths, config.server.port)
        .await
        .map_err(|err| match err {
            CliError::ServiceRunning { port } => CliError::RoutineInService { port },
            other => other,
        })?;

    let (store, _, _) = open_encrypted_store(paths)?;
    let _ = store.migrate()?;
    let store = Arc::new(store);
    let service = Arc::new(
        AppService::with_system_clock(Arc::clone(&store) as Arc<dyn Store>)
            .with_market_refresh(market_adapter(paths, &config)?)
            .with_importer(Arc::new(IngestImporterAdapter::new()))
            .with_connections(connect_adapter(paths, &config)?)
            .with_scenarios(Arc::new(FerrousScenarioPort::new(
                Arc::clone(&store),
                paths.scenarios_dir(),
            ))),
    );
    let hooks = Arc::new(FerrousHooks::new(
        Arc::clone(&store),
        Some(config.to_backup_config(paths)),
    ));
    let executor = Arc::new(RoutineExecutor::with_retry_policy(
        Arc::clone(&service),
        hooks,
        RetryPolicy::default(),
    ));
    executor.bind_to_service();

    Ok(service
        .execute::<RoutineRun>(
            Actor::cli(),
            TokenProfile::Full,
            RoutineRunInput {
                routine: name.to_string(),
            },
        )
        .await?)
}

/// One line per routine; never values, only names, times and results.
pub fn render_routine_list(items: &[RoutineView]) -> Vec<String> {
    let mut lines = vec![format!(
        "{:<22} {:<18} {:<6} {:<22} {:<10} {}",
        "Rotina", "Agenda", "Ativa", "Última execução", "Resultado", "Próxima"
    )];
    for item in items {
        lines.push(format!(
            "{:<22} {:<18} {:<6} {:<22} {:<10} {}",
            item.name,
            item.schedule,
            if item.enabled { "sim" } else { "não" },
            item.last_run_at.as_deref().unwrap_or("nunca"),
            item.last_status.as_deref().unwrap_or("-"),
            item.next_run_at.as_deref().unwrap_or("-"),
        ));
        if let Some(since) = &item.failing_since {
            lines.push(format!("  falhando desde {since}"));
        }
        if let Some(error) = &item.last_error {
            lines.push(format!("  último erro: {error}"));
        }
    }
    lines
}

pub fn render_routine_run(out: &RoutineRunOutput) -> Vec<String> {
    let mut lines = vec![format!(
        "Rotina {}: {} ({} tentativa(s)).",
        out.routine, out.status, out.attempts
    )];
    if let Some(error) = &out.error {
        lines.push(format!("Erro: {error}"));
    }
    if let Some(id) = out.run_id {
        lines.push(format!("Execução #{id} registrada em routine_run."));
    }
    lines
}

fn to_json<T: serde::Serialize>(value: &T) -> Result<String, CliError> {
    serde_json::to_string_pretty(value)
        .map_err(|err| CliError::Config(format!("Falha ao serializar saída JSON: {err}")))
}
