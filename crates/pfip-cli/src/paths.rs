use std::fs;
use std::path::{Path, PathBuf};

use crate::error::CliError;

/// Environment variable that overrides all XDG directories at once for isolated environments.
pub const ENV_PFIP_HOME: &str = "PFIP_HOME";

/// Resolved filesystem layout for PFIP configuration, data, and execution logs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PfipPaths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub logs_dir: PathBuf,
    /// The `PFIP_HOME` root this layout comes from, or `None` for the default (XDG) layout. It
    /// names this environment's entries in the OS secret store (docs/arquitetura/seguranca.md,
    /// "Um ambiente por diretório").
    pub home: Option<PathBuf>,
}

impl PfipPaths {
    /// Resolves PFIP paths from `PFIP_HOME` when set, or standard XDG directories otherwise.
    pub fn resolve() -> Result<Self, CliError> {
        if let Some(home) = std::env::var_os(ENV_PFIP_HOME)
            && !home.is_empty()
        {
            return Ok(Self::from_home(PathBuf::from(home)));
        }
        Self::from_xdg()
    }

    /// Resolves all directories under a single isolated root (`config/`, `data/`, `logs/`).
    pub fn from_home(home: impl AsRef<Path>) -> Self {
        let root = home.as_ref();
        Self {
            config_dir: root.join("config"),
            data_dir: root.join("data"),
            logs_dir: root.join("logs"),
            home: Some(root.to_path_buf()),
        }
    }

    /// Resolves standard XDG directories (`~/.config/pfip`, `~/.local/share/pfip`, `~/.local/state/pfip/logs`).
    pub fn from_xdg() -> Result<Self, CliError> {
        let home_fallback = dirs::home_dir().ok_or_else(|| {
            CliError::Config(
                "Não foi possível determinar o diretório do usuário. Defina PFIP_HOME.".to_string(),
            )
        })?;

        let config_dir = dirs::config_dir()
            .unwrap_or_else(|| home_fallback.join(".config"))
            .join("pfip");
        let data_dir = dirs::data_local_dir()
            .unwrap_or_else(|| home_fallback.join(".local/share"))
            .join("pfip");
        let logs_dir = dirs::state_dir()
            .unwrap_or_else(|| home_fallback.join(".local/state"))
            .join("pfip")
            .join("logs");

        Ok(Self {
            config_dir,
            data_dir,
            logs_dir,
            home: None,
        })
    }

    /// Directory of the "what if" scenario copies (`data/scenarios/`), outside the backups.
    pub fn scenarios_dir(&self) -> PathBuf {
        self.data_dir.join("scenarios")
    }

    /// Path to `config.toml`.
    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.toml")
    }

    /// Path to the stdio bridge Bearer token file (`bridge.token`).
    pub fn bridge_token_file(&self) -> PathBuf {
        self.config_dir.join("bridge.token")
    }

    /// Path to the fallback database encryption key file (`db.key`) used when system keyring is unavailable.
    pub fn key_fallback_file(&self) -> PathBuf {
        self.config_dir.join("db.key")
    }

    /// Directory holding owner-only (`0600`) fallback external API secret files (`config/secrets/`).
    pub fn secrets_dir(&self) -> PathBuf {
        self.config_dir.join("secrets")
    }

    /// Path to a named fallback external API secret file (`config/secrets/<name>.key`).
    pub fn secret_file(&self, name: &str) -> PathBuf {
        self.secrets_dir().join(format!("{name}.key"))
    }

    /// Path to the encrypted FerrousDB database file (`pfip.ferrous`).
    pub fn db_file(&self) -> PathBuf {
        self.data_dir.join("pfip.ferrous")
    }

    /// Path to the FerrousDB write-ahead log file (`pfip.ferrous.wal`).
    pub fn db_wal_file(&self) -> PathBuf {
        self.data_dir.join("pfip.ferrous.wal")
    }

    /// Path to the FerrousDB restore points directory (`pfip.ferrous.restore`).
    pub fn restore_points_dir(&self) -> PathBuf {
        self.data_dir.join("pfip.ferrous.restore")
    }

    /// Path to the FerrousDB branches directory (`pfip.ferrous.branches`).
    pub fn branches_dir(&self) -> PathBuf {
        self.data_dir.join("pfip.ferrous.branches")
    }

    /// Path to the backups directory (`backups/`).
    pub fn backups_dir(&self) -> PathBuf {
        self.data_dir.join("backups")
    }

    /// Path to the running daemon PID/metadata file (`pfip.pid`).
    pub fn pid_file(&self) -> PathBuf {
        self.data_dir.join("pfip.pid")
    }

    /// Path to the lock the running service holds (`pfip.lock`).
    pub fn service_lock_file(&self) -> PathBuf {
        self.data_dir.join("pfip.lock")
    }

    /// Ensures `config_dir`, `data_dir`, `backups_dir`, and `logs_dir` exist on disk.
    pub fn ensure_dirs(&self) -> Result<(), CliError> {
        for dir in [
            &self.config_dir,
            &self.data_dir,
            &self.backups_dir(),
            &self.logs_dir,
        ] {
            fs::create_dir_all(dir)?;
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for dir in [&self.config_dir, &self.data_dir] {
                fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
            }
        }

        Ok(())
    }
}
