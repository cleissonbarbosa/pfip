use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::EnvFilter;

use crate::error::CliError;

/// Retention period for daily execution logs (`docs/arquitetura/operacao.md`).
pub const LOG_RETENTION_DAYS: usize = 30;

const LOG_FILE_PREFIX: &str = "pfip.log";

/// Guard keeping the non-blocking daily file log writer alive until process exit.
pub struct LogGuard {
    _worker_guard: Option<WorkerGuard>,
}

impl LogGuard {
    pub fn empty() -> Self {
        Self {
            _worker_guard: None,
        }
    }
}

/// Initializes `tracing-subscriber` with daily file rotation under `logs_dir` and 30-day retention.
///
/// Logs never record financial amounts, positions, document contents, or secrets.
pub fn init_logging(logs_dir: &Path, verbose: bool) -> Result<LogGuard, CliError> {
    fs::create_dir_all(logs_dir)?;
    let _ = prune_old_logs(logs_dir, LOG_RETENTION_DAYS);

    let file_appender = tracing_appender::rolling::daily(logs_dir, LOG_FILE_PREFIX);
    let (non_blocking, worker_guard) = tracing_appender::non_blocking(file_appender);

    let default_directive = if verbose {
        "info,pfip=debug,pfip_cli=debug,pfip_mcp=debug,pfip_app=debug,pfip_store=debug"
    } else {
        "info"
    };

    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(default_directive));

    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(non_blocking)
        .with_ansi(false)
        .json()
        .try_init();

    Ok(LogGuard {
        _worker_guard: Some(worker_guard),
    })
}

/// Deletes rotated log files older than `keep_days` from `logs_dir`.
pub fn prune_old_logs(logs_dir: &Path, keep_days: usize) -> Result<usize, CliError> {
    if !logs_dir.exists() {
        return Ok(0);
    }

    let cutoff = SystemTime::now()
        .checked_sub(Duration::from_secs(keep_days as u64 * 86_400))
        .unwrap_or(SystemTime::UNIX_EPOCH);

    let mut removed = 0usize;
    for entry in fs::read_dir(logs_dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with(LOG_FILE_PREFIX) {
            continue;
        }
        if let Ok(meta) = entry.metadata()
            && let Ok(modified) = meta.modified()
            && modified < cutoff
            && fs::remove_file(&path).is_ok()
        {
            removed += 1;
        }
    }

    Ok(removed)
}
