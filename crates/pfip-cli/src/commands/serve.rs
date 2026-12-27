use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::Arc;

use clap::Args;
use pfip_app::{AppService, Clock, Store, SystemClock};
use pfip_http::{
    CdcEventBroadcaster, DEFAULT_EVENT_BROADCAST_CAPACITY, HttpConfig, HttpState,
    build_dashboard_router,
};
use pfip_ingest::IngestImporterAdapter;
use pfip_mcp::{McpHttpConfig, build_router_with_shutdown as build_mcp_router};
use pfip_scheduler::{
    FerrousHooks, NotificationDispatcher, RetryPolicy, RoutineExecutor, Scheduler,
};
use pfip_store::FerrousScenarioPort;
use tokio::net::TcpListener;
use tokio::sync::watch;

use crate::commands::{
    connect_adapter, load_required_config, market_adapter, open_encrypted_store, telegram_notifier,
};
use crate::error::CliError;
use crate::logging::init_logging;
use crate::paths::PfipPaths;
use crate::service::ensure_service_stopped;

/// Arguments for `pfip serve`.
#[derive(Debug, Clone, Args)]
pub struct ServeArgs {
    /// Aumenta o detalhamento dos registros de execução (sem valores financeiros).
    #[arg(long)]
    pub verbose: bool,
}

/// Best-effort PID file guard removed automatically when `pfip serve` exits.
struct PidFileGuard {
    path: PathBuf,
}

impl PidFileGuard {
    fn acquire(path: PathBuf) -> Result<Self, CliError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, format!("{}\n", std::process::id()))?;
        Ok(Self { path })
    }
}

impl Drop for PidFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Executes `pfip serve`.
///
/// Wires together on `127.0.0.1:<port>`:
/// - `MarketClient` (with `CliSecrets` and configured monthly budgets) behind `MarketRefreshAdapter`
/// - the read-only connections (`pfip-connect`: chain reader and Coinbase client) behind
///   `ConnectAdapter`, read once from the configuration and the stored secrets
/// - `CdcEventBroadcaster` bridged to `store.subscribe_cdc_bounded(256)` for live SSE events
/// - Single Axum router composing `pfip-mcp` (`/mcp`, `/health`) and `pfip-http`
///   (`/`, `/login`, `/logout`, `/healthz`, `/api/v1/*`)
/// - Background `pfip-scheduler::Scheduler` (missed-run startup catch-up + scheduling loop),
///   bound to `routine_run`, with the Telegram notification dispatcher
pub async fn execute(paths: &PfipPaths, args: ServeArgs) -> Result<(), CliError> {
    #[cfg(unix)]
    let terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;

    let config = load_required_config(paths)?;
    let notify_settings = config.to_notify_settings()?;

    // Held until the service exits: it is how the other commands know this directory is served.
    let _service_lock = ensure_service_stopped(paths, config.server.port).await?;
    #[cfg(target_os = "linux")]
    let desktop_listener = super::desktop::Endpoint::new(paths)?.bind()?;
    let listen_addr = config.listen_addr();
    let listener = TcpListener::bind(listen_addr)
        .await
        .map_err(|err| match err.kind() {
            ErrorKind::AddrInUse => CliError::PortInUse {
                port: config.server.port,
            },
            _ => err.into(),
        })?;
    let _log_guard = init_logging(&paths.logs_dir, args.verbose)?;

    let (store, _key, backend) = open_encrypted_store(paths)?;
    let migration = store.migrate()?;
    if !migration.applied.is_empty() {
        tracing::info!(
            from_version = migration.from_version,
            to_version = migration.to_version,
            applied_count = migration.applied.len(),
            "database migrations applied on startup"
        );
    }
    if migration.rebuild_required {
        let _ = store.rebuild_derived()?;
        tracing::info!("derived tables rebuilt after migration");
    }

    if backend.is_fallback() {
        tracing::warn!("database encryption key loaded from fallback file backend");
    }

    let _pid_guard = PidFileGuard::acquire(paths.pid_file())?;

    let store = Arc::new(store);
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);

    // 1. Wire MarketClient (with CliSecrets & monthly budgets) -> MarketRefreshAdapter, and the
    //    read-only connections (chain reader and Coinbase client) -> ConnectAdapter
    let market_adapter = market_adapter(paths, &config)?;
    let connections = connect_adapter(paths, &config)?;

    let store_port: Arc<dyn Store> = Arc::clone(&store) as Arc<dyn Store>;
    let importer = Arc::new(IngestImporterAdapter::new());
    let service = Arc::new(
        AppService::new(store_port, Arc::clone(&clock))
            .with_market_refresh(market_adapter)
            .with_importer(importer)
            .with_connections(connections)
            .with_scenarios(Arc::new(FerrousScenarioPort::new(
                Arc::clone(&store),
                paths.scenarios_dir(),
            ))),
    );

    // 2. Wire FerrousDB CDC -> CdcEventBroadcaster for live SSE (`/api/v1/events`)
    let cdc_subscription = store.subscribe_cdc_bounded(DEFAULT_EVENT_BROADCAST_CAPACITY);
    let events = Arc::new(CdcEventBroadcaster::new(DEFAULT_EVENT_BROADCAST_CAPACITY));
    let cdc_bridge = events.spawn_cdc_bridge(cdc_subscription, Arc::clone(&clock));

    // 3. Compose `pfip-http` (dashboard + HTTP API) and `pfip-mcp` (`/mcp` + `/health`)
    let max_doc_bytes = usize::try_from(config.documents.max_size_mb.max(1))
        .unwrap_or(20)
        .saturating_mul(1024 * 1024);
    let dashboard_config = HttpConfig::for_port(config.server.port)
        .with_session_days(config.dashboard.session_days)
        .with_schema_version(migration.to_version)
        .with_max_document_size_bytes(max_doc_bytes);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let dashboard_state =
        HttpState::new(Arc::clone(&service), Arc::clone(&events), dashboard_config)
            .with_shutdown(shutdown_rx.clone());
    let mcp_config = McpHttpConfig::for_port(config.server.port);

    let router = build_dashboard_router(dashboard_state).merge(build_mcp_router(
        Arc::clone(&service),
        mcp_config,
        shutdown_rx.clone(),
    ));

    // 4. Spawn deterministic routine scheduler with startup catch-up and graceful shutdown
    let hooks = Arc::new(FerrousHooks::new(
        Arc::clone(&store),
        Some(config.to_backup_config(paths)),
    ));
    let executor = Arc::new(RoutineExecutor::with_retry_policy(
        Arc::clone(&service),
        hooks,
        RetryPolicy::default(),
    ));
    // `routine_run` (MCP and dashboard) goes through this executor.
    executor.bind_to_service();

    // 5. Notification dispatch: at start-up and every minute, in the scheduler loop.
    let notifier = telegram_notifier(paths);
    if notify_settings.enabled && notifier.is_none() {
        tracing::warn!(
            "telegram notifications enabled but bot token or chat id missing; notices are skipped"
        );
    }
    let dispatcher = Arc::new(NotificationDispatcher::new(
        Arc::clone(&service),
        notifier,
        notify_settings,
    ));
    let scheduler = Arc::new(Scheduler::new(executor).with_dispatcher(dispatcher));

    let scheduler_for_catchup = Arc::clone(&scheduler);
    let mut catchup_shutdown = shutdown_rx.clone();
    let catchup_handle = tokio::spawn(async move {
        tokio::select! {
            res = scheduler_for_catchup.run_startup_catchup() => {
                match res {
                    Ok(outcomes) => {
                        tracing::info!(
                            executed = outcomes.len(),
                            "startup routine catch-up completed"
                        );
                    }
                    Err(err) => {
                        tracing::warn!(
                            code = %err.code.as_str(),
                            "startup routine catch-up failed"
                        );
                    }
                }
            }
            _ = catchup_shutdown.changed() => {
                tracing::info!("startup routine catch-up cancelled by shutdown");
            }
        }
    });
    let scheduler_handle = Arc::clone(&scheduler).spawn_loop(shutdown_rx.clone());

    tracing::info!(
        listen_addr = %listen_addr,
        schema_version = migration.to_version,
        "pfip service started"
    );

    let server = axum::serve(listener, router).with_graceful_shutdown(async move {
        shutdown_signal(
            #[cfg(unix)]
            terminate,
        )
        .await;
        let _ = shutdown_tx.send(true);
    });
    #[cfg(target_os = "linux")]
    let (serve_result, ()) = tokio::join!(
        server,
        super::desktop::advertise(&desktop_listener, config.server.port, shutdown_rx),
    );
    #[cfg(not(target_os = "linux"))]
    let serve_result = server.await;

    let _ = catchup_handle.await;
    let _ = scheduler_handle.await;
    cdc_bridge.shutdown();

    serve_result?;
    tracing::info!("pfip service stopped cleanly");
    Ok(())
}

async fn shutdown_signal(#[cfg(unix)] mut terminate: tokio::signal::unix::Signal) {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        terminate.recv().await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
}
