//! Which `pfip serve` is running: the one of this directory, told by the lock it holds there
//! (docs/arquitetura/operacao.md, "Um serviço por diretório").

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::time::Duration;

use pfip_mcp::HealthResponse;
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::config::LISTEN_HOST;
use crate::error::CliError;
use crate::paths::PfipPaths;

const PROBE_TIMEOUT: Duration = Duration::from_millis(500);

/// The exclusive lock on `pfip.lock`, held by `pfip serve` while it runs and by the commands that
/// need the service stopped. The system releases it when the process ends, even in a crash.
#[derive(Debug)]
pub struct ServiceLock {
    _file: File,
}

impl ServiceLock {
    /// Takes the lock of the directory at `paths`, or returns `None` when another process has it.
    pub fn try_acquire(paths: &PfipPaths) -> Result<Option<Self>, CliError> {
        fs::create_dir_all(&paths.data_dir)?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(paths.service_lock_file())?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self { _file: file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(err)) => Err(err.into()),
        }
    }

    /// Whether another process holds the lock, or `None` when the file does not exist: no
    /// version with the lock has run here yet. Never creates the file.
    fn is_held(paths: &PfipPaths) -> Result<Option<bool>, CliError> {
        let file = match File::open(paths.service_lock_file()) {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err.into()),
        };
        // Shared, so two commands looking at the same time do not take each other for a service.
        match file.try_lock_shared() {
            Ok(()) => Ok(Some(false)),
            Err(TryLockError::WouldBlock) => Ok(Some(true)),
            Err(TryLockError::Error(err)) => Err(err.into()),
        }
    }
}

/// The service of a directory, seen from the command line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceState {
    /// Running and answering on the configured port.
    Running,
    /// Running without an answer there: starting up, or the port changed in `config.toml`.
    Unresponsive,
    /// Stopped, and the port is free.
    Stopped,
    /// Stopped, and another program, or the PFIP of another directory, uses the port.
    PortTaken,
}

/// State of the `pfip serve` of the directory at `paths`.
pub async fn service_state(paths: &PfipPaths, port: u16) -> Result<ServiceState, CliError> {
    let answers = answers_health(port).await;
    let running = match ServiceLock::is_held(paths)? {
        Some(held) => held,
        // A service started by a version without the lock wrote `pfip.pid`. A crash leaves that
        // file behind, so it only counts together with an answer on the port.
        None => answers && paths.pid_file().exists(),
    };
    Ok(match (running, answers) {
        (true, true) => ServiceState::Running,
        (true, false) => ServiceState::Unresponsive,
        (false, true) => ServiceState::PortTaken,
        (false, false) if port_accepts(port).await => ServiceState::PortTaken,
        (false, false) => ServiceState::Stopped,
    })
}

/// Whether the `pfip serve` of the directory at `paths` is running.
pub async fn is_service_running(paths: &PfipPaths, port: u16) -> Result<bool, CliError> {
    Ok(matches!(
        service_state(paths, port).await?,
        ServiceState::Running | ServiceState::Unresponsive
    ))
}

/// Refuses to proceed while the service of this directory runs. The returned lock keeps it from
/// starting until it is dropped.
pub async fn ensure_service_stopped(paths: &PfipPaths, port: u16) -> Result<ServiceLock, CliError> {
    if is_service_running(paths, port).await? {
        return Err(CliError::ServiceRunning { port });
    }
    ServiceLock::try_acquire(paths)?.ok_or(CliError::ServiceRunning { port })
}

/// Whether some PFIP, of any directory, answers `/health` on the port.
async fn answers_health(port: u16) -> bool {
    let Ok(client) = reqwest::Client::builder()
        .timeout(PROBE_TIMEOUT)
        .no_proxy()
        .build()
    else {
        return false;
    };
    let url = format!("http://{LISTEN_HOST}:{port}/health");
    let Ok(response) = client.get(url).send().await else {
        return false;
    };
    response.status().is_success()
        && response
            .json::<HealthResponse>()
            .await
            .is_ok_and(|body| body.status == "ok")
}

async fn port_accepts(port: u16) -> bool {
    matches!(
        timeout(PROBE_TIMEOUT, TcpStream::connect((LISTEN_HOST, port))).await,
        Ok(Ok(_))
    )
}
