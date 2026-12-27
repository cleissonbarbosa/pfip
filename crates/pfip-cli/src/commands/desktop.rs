//! Local process discovery for the Linux desktop application.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::{SocketAddr, UnixListener as StdUnixListener};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UnixListener, UnixStream};
use tokio::sync::watch;
use tokio::time::timeout;

use super::load_required_config;
use crate::{CliError, PfipConfig, PfipPaths};

const PROBE_TIMEOUT: Duration = Duration::from_millis(350);

pub(crate) struct Endpoint {
    id: String,
    name: String,
    uid: u32,
}

#[derive(Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub(crate) enum Status {
    Starting,
    Ready { pid: i32 },
    Stopped,
    Conflict,
    Unknown,
    Uninitialized,
    InvalidConfig,
}

#[derive(Serialize)]
struct DesktopInfo<'a> {
    environment_id: &'a str,
    environment: String,
    #[serde(flatten)]
    status: Status,
}

impl Endpoint {
    pub(crate) fn new(paths: &PfipPaths) -> io::Result<Self> {
        let data_dir = canonical_layout(&paths.data_dir)?;
        let uid = fs::metadata("/proc/self")?.uid();
        let id = hex::encode(Sha256::digest(data_dir.as_os_str().as_bytes()));
        Ok(Self {
            name: format!("pfip-{uid}-{id}"),
            id,
            uid,
        })
    }

    pub(crate) fn bind(&self) -> io::Result<UnixListener> {
        let listener = StdUnixListener::bind_addr(&SocketAddr::from_abstract_name(&self.name)?)?;
        listener.set_nonblocking(true)?;
        UnixListener::from_std(listener)
    }

    pub(crate) async fn status(&self, config: &PfipConfig) -> Status {
        let name = [b"\0", self.name.as_bytes()].concat();
        let mut peer = match timeout(PROBE_TIMEOUT, UnixStream::connect(OsStr::from_bytes(&name)))
            .await
        {
            Ok(Ok(peer)) => peer,
            Ok(Err(err)) if err.kind() == io::ErrorKind::ConnectionRefused => {
                return match timeout(PROBE_TIMEOUT, TcpStream::connect(config.listen_addr())).await
                {
                    Ok(Ok(_)) => Status::Conflict,
                    Ok(Err(err)) if err.kind() == io::ErrorKind::ConnectionRefused => {
                        Status::Stopped
                    }
                    _ => Status::Unknown,
                };
            }
            _ => return Status::Unknown,
        };
        let Ok(credentials) = peer.peer_cred() else {
            return Status::Unknown;
        };
        let Some(pid) = credentials.pid().filter(|pid| *pid > 0) else {
            return Status::Unknown;
        };
        if credentials.uid() != self.uid {
            return Status::Conflict;
        }

        let mut port = [0; 2];
        match timeout(PROBE_TIMEOUT, peer.read_exact(&mut port)).await {
            Ok(Ok(_)) if u16::from_be_bytes(port) == config.server.port => Status::Ready { pid },
            Ok(Ok(_)) => Status::Conflict,
            Ok(Err(_)) => Status::Unknown,
            Err(_) => Status::Starting,
        }
    }
}

// Resolve symlinks even when `pfip init` has not created the full layout yet.
fn canonical_layout(path: &Path) -> io::Result<PathBuf> {
    let path = std::path::absolute(path)?;
    let mut missing = Vec::new();
    for ancestor in path.ancestors() {
        match ancestor.canonicalize() {
            Ok(mut resolved) => {
                for component in missing.into_iter().rev() {
                    resolved.push(component);
                }
                return Ok(resolved);
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                if let Some(component) = ancestor.file_name() {
                    missing.push(component);
                }
            }
            Err(err) => return Err(err),
        }
    }
    Ok(path)
}

pub(super) async fn advertise(
    listener: &UnixListener,
    port: u16,
    mut shutdown: watch::Receiver<bool>,
) {
    let port = port.to_be_bytes();
    loop {
        tokio::select! {
            biased;
            _ = shutdown.wait_for(|stopped| *stopped) => break,
            client = listener.accept() => match client {
                Ok((mut client, _)) => {
                    let _ = timeout(PROBE_TIMEOUT, client.write_all(&port)).await;
                }
                Err(_) => break,
            },
        }
    }
}

pub(crate) async fn execute(paths: &PfipPaths) -> Result<(), CliError> {
    let endpoint = Endpoint::new(paths)?;
    let status = match load_required_config(paths) {
        Ok(config) if config.server.port == 0 => Status::InvalidConfig,
        Ok(config) if paths.db_file().is_file() => endpoint.status(&config).await,
        Ok(_) | Err(CliError::MissingFile { .. }) => Status::Uninitialized,
        Err(_) => Status::InvalidConfig,
    };
    let environment = paths.home.as_ref().map_or_else(
        || "Ambiente padrão".to_string(),
        |path| path.to_string_lossy().into_owned(),
    );
    let info = DesktopInfo {
        environment_id: &endpoint.id,
        environment,
        status,
    };
    println!(
        "{}",
        serde_json::to_string(&info).map_err(io::Error::other)?
    );
    Ok(())
}
