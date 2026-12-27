use std::process::{Command, Stdio};

use clap::Args;
use jiff::SignedDuration;
use pfip_app::{Clock, StoreExt, SystemClock};
use pfip_http::generate_random_secret;

use crate::commands::{load_required_config, open_encrypted_store};
use crate::config::LISTEN_HOST;
use crate::error::CliError;
use crate::paths::PfipPaths;
use crate::service::{ServiceState, service_state};

/// Environment variable suppressing automatic browser launch in `pfip open`.
pub const ENV_NO_BROWSER: &str = "PFIP_NO_BROWSER";

/// One-time dashboard login code lifetime in seconds (`docs/arquitetura/api-http.md`: 1 minute).
pub const LOGIN_CODE_TTL_SECS: i64 = 60;

/// Arguments for `pfip open`.
#[derive(Debug, Clone, Args)]
pub struct OpenArgs {
    /// Apenas imprime a URL de login de uso único sem tentar abrir o navegador.
    #[arg(long)]
    pub no_browser: bool,

    #[cfg(target_os = "linux")]
    #[arg(long, hide = true, conflicts_with = "no_browser")]
    pub desktop: bool,
}

/// Executes `pfip open`: generates a 32-byte one-time login code (TTL 60s), persists its SHA-256
/// digest in `dashboard_login_code`, prints the authenticated `/login?code=<hex>` URL, and
/// optionally opens the default browser.
pub async fn execute(paths: &PfipPaths, args: OpenArgs) -> Result<(), CliError> {
    let config = load_required_config(paths)?;

    #[cfg(target_os = "linux")]
    let desktop_peer = if args.desktop {
        use crate::commands::desktop::{Endpoint, Status};

        let endpoint = Endpoint::new(paths)?;
        let Status::Ready { pid } = endpoint.status(&config).await else {
            return Err(desktop_service_unavailable());
        };
        Some((endpoint, pid))
    } else {
        None
    };

    let port = config.server.port;
    let responding = match service_state(paths, port).await? {
        ServiceState::Running => true,
        ServiceState::Stopped | ServiceState::Unresponsive => false,
        // The login code would go to whoever holds the port.
        ServiceState::PortTaken => return Err(CliError::PortInUse { port }),
    };

    let (store, _, _) = open_encrypted_store(paths)?;

    let (raw_code, code_hash) = generate_random_secret();
    let now = SystemClock.now_utc();
    let created_at = now.strftime("%Y-%m-%dT%H:%M:%SZ").to_string();
    let expires_ts = now
        .checked_add(SignedDuration::from_secs(LOGIN_CODE_TTL_SECS))
        .unwrap_or(now);
    let expires_at = expires_ts.strftime("%Y-%m-%dT%H:%M:%SZ").to_string();

    store
        .with_write(false, move |tx| {
            tx.insert_login_code(&code_hash, &created_at, &expires_at)
        })
        .await?;

    let url = format!("http://{LISTEN_HOST}:{port}/login?code={raw_code}");

    #[cfg(target_os = "linux")]
    if let Some((endpoint, expected_pid)) = desktop_peer {
        use crate::commands::desktop::Status;

        if !matches!(endpoint.status(&config).await, Status::Ready { pid } if pid == expected_pid) {
            return Err(desktop_service_unavailable());
        }
        println!("{url}");
        return Ok(());
    }

    if !responding {
        eprintln!(
            "Aviso: o serviço PFIP não respondeu em http://{LISTEN_HOST}:{port}. Inicie com `pfip serve` antes de acessar o endereço."
        );
    }

    println!("Código de acesso de uso único gerado (válido por {LOGIN_CODE_TTL_SECS} segundos):");
    println!("{url}");

    if !args.no_browser && std::env::var(ENV_NO_BROWSER).is_err() {
        launch_browser(&url);
    }

    Ok(())
}

#[cfg(target_os = "linux")]
fn desktop_service_unavailable() -> CliError {
    CliError::VerificationFailed("O serviço do ambiente selecionado não está disponível.".into())
}

fn launch_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let spawn_result = Command::new("open")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();

    #[cfg(target_os = "windows")]
    let spawn_result = Command::new("cmd")
        .args(["/C", "start", "", url])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();

    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let spawn_result = Command::new("xdg-open")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();

    if let Err(err) = spawn_result {
        eprintln!(
            "Aviso: não foi possível abrir o navegador automaticamente ({err}). Abra o endereço acima manualmente."
        );
    }
}
