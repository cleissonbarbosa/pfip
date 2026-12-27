//! `pfip connect`: the read-only connections of Phase 8 (spec section 3.3).
//!
//! - `pfip connect coinbase` reads the key name and the private key from standard input, never
//!   from the command line, checks the key permissions with Coinbase and stores the key only
//!   when it can view and can neither trade nor transfer.
//! - `pfip connect coinbase --remove` deletes both secrets.
//! - `pfip connect pluggy` reads the client id and the client secret of the Meu Pluggy from
//!   standard input, authenticates, makes the payment check and stores the credential only
//!   when it passes (Phase 9, section 3.3). `--remove` deletes both secrets.
//! - `pfip connect status` prints the content of `connection_list`.
//!
//! Nothing here prints a secret, a wallet address or a financial value.

use std::io::{self, BufRead, IsTerminal, Write};
use std::sync::Arc;

use clap::{Args, Subcommand};
use p256::elliptic_curve::zeroize::Zeroize;
use pfip_app::capabilities::connections::{
    ConnectionKind, ConnectionList, ConnectionListInput, ConnectionListOutput, ConnectionView,
};
use pfip_app::connections::record_coinbase_permissions;
use pfip_app::pluggy_sync::{record_payment_check, record_secret_registered};
use pfip_app::{
    Actor, AppService, Clock, CoinbasePermissions, PluggyPaymentCheck, Store, StoreExt,
    SystemClock, TokenProfile,
};
use pfip_connect::{
    CoinbaseApi, CoinbaseClient, CoinbaseCredentials, KeyPermissions, PluggyApi, PluggyClient,
    PluggyCredentials,
};

use crate::commands::{
    ENV_COINBASE_BASE_URL, ENV_PLUGGY_BASE_URL, coinbase_base_url, connect_adapter,
    load_config_or_default, now_utc_iso, open_encrypted_store, pluggy_base_url,
};
use crate::error::CliError;
use crate::paths::PfipPaths;
use crate::secrets::{
    KeyBackend, OWNER_ONLY_NOTE, SECRET_COINBASE_KEY_NAME, SECRET_COINBASE_PRIVATE_KEY,
    SECRET_PLUGGY_CLIENT_ID, SECRET_PLUGGY_CLIENT_SECRET, delete_named_secret,
    store_connection_secret,
};
use crate::service::is_service_running;

/// Marker of the last line of a PEM block.
const PEM_BEGIN_MARKER: &str = "-----BEGIN";
const PEM_END_MARKER: &str = "-----END";

/// Arguments for `pfip connect`.
#[derive(Debug, Clone, Args)]
pub struct ConnectArgs {
    #[command(subcommand)]
    pub command: ConnectCommand,
}

/// Subcommands under `pfip connect`.
#[derive(Debug, Clone, Subcommand)]
pub enum ConnectCommand {
    /// Guarda a chave da Coinbase depois de conferir que ela é só de leitura. O nome da chave e a chave privada (PEM) são lidos da entrada padrão, nunca da linha de comando.
    Coinbase {
        /// Apaga a chave guardada (o nome e a chave privada).
        #[arg(long)]
        remove: bool,

        /// Endereço da API da Coinbase, só para testes num servidor local.
        #[arg(long, hide = true, env = ENV_COINBASE_BASE_URL, hide_env = true)]
        base_url: Option<String>,
    },
    /// Guarda a credencial do Meu Pluggy depois de autenticar e conferir que a aplicação não pode iniciar pagamento. O identificador e o segredo do cliente são lidos da entrada padrão, nunca da linha de comando.
    Pluggy {
        /// Apaga a credencial guardada (o identificador e o segredo do cliente). A data do cadastro fica registrada.
        #[arg(long)]
        remove: bool,

        /// Endereço da API do Meu Pluggy, só para testes num servidor local.
        #[arg(long, hide = true, env = ENV_PLUGGY_BASE_URL, hide_env = true)]
        base_url: Option<String>,
    },
    /// Mostra as conexões (carteira, Coinbase e Open Finance), com o mesmo conteúdo de `connection_list`.
    Status {
        /// Imprime a saída em JSON.
        #[arg(long)]
        json: bool,
    },
}

/// Executes `pfip connect`.
pub async fn execute(paths: &PfipPaths, args: ConnectArgs) -> Result<(), CliError> {
    match args.command {
        ConnectCommand::Coinbase {
            remove: true,
            base_url: _,
        } => {
            let removed = disconnect_coinbase(paths).await?;
            for line in render_coinbase_removed(&removed) {
                println!("{line}");
            }
            Ok(())
        }
        ConnectCommand::Coinbase {
            remove: false,
            base_url,
        } => {
            let stdin = io::stdin();
            let interactive = stdin.is_terminal();
            let mut input = stdin.lock();
            let connected =
                connect_coinbase(paths, &mut input, interactive, base_url.as_deref()).await?;
            for line in render_coinbase_connected(paths, &connected) {
                println!("{line}");
            }
            Ok(())
        }
        ConnectCommand::Pluggy {
            remove: true,
            base_url: _,
        } => {
            let removed = disconnect_pluggy(paths).await?;
            for line in render_pluggy_removed(&removed) {
                println!("{line}");
            }
            Ok(())
        }
        ConnectCommand::Pluggy {
            remove: false,
            base_url,
        } => {
            let stdin = io::stdin();
            let interactive = stdin.is_terminal();
            let mut input = stdin.lock();
            let connected =
                connect_pluggy(paths, &mut input, interactive, base_url.as_deref()).await?;
            for line in render_pluggy_connected(paths, &connected) {
                println!("{line}");
            }
            Ok(())
        }
        ConnectCommand::Status { json } => {
            let out = connection_status(paths).await?;
            if json {
                let text = serde_json::to_string_pretty(&out).map_err(|err| {
                    CliError::InvalidArgument(format!("Falha ao gerar o JSON: {err}"))
                })?;
                println!("{text}");
            } else {
                for line in render_connection_list(&out) {
                    println!("{line}");
                }
            }
            Ok(())
        }
    }
}

/// Result of a successful `pfip connect coinbase`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoinbaseConnected {
    /// The permissions Coinbase confirmed: view only.
    pub permissions: KeyPermissions,
    /// Where the two secrets were stored.
    pub backend: KeyBackend,
    /// UTC instant of the check, also written to `coinbase_key_permissions`.
    pub checked_at: String,
    /// Whether `pfip serve` was running: it reads the key at start-up only.
    pub service_running: bool,
}

/// Result of `pfip connect coinbase --remove`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoinbaseRemoved {
    /// Whether any of the two secrets existed.
    pub removed: bool,
    /// Whether `pfip serve` was running: it keeps the key it read until restarted.
    pub service_running: bool,
}

/// `pfip connect coinbase`: reads the key from `input`, checks its permissions against the
/// Coinbase API at `base_url_override` (tests only, loopback) or the real one, and stores it only
/// when it is view-only. On any refusal or failure nothing is stored.
pub async fn connect_coinbase(
    paths: &PfipPaths,
    input: &mut dyn BufRead,
    interactive: bool,
    base_url_override: Option<&str>,
) -> Result<CoinbaseConnected, CliError> {
    let config = load_config_or_default(paths)?;
    let service_running = is_service_running(paths, config.server.port).await?;
    let base_url = coinbase_base_url(base_url_override)?;
    // The database must exist before the key is read: the check is recorded in it.
    let (store, _, _) = open_encrypted_store(paths)?;
    let _ = store.migrate()?;

    let (mut key_name, mut private_key) = read_coinbase_key(input, interactive)?;
    let checked = check_permissions(&key_name, &private_key, base_url).await;
    let permissions = match checked {
        Ok(permissions) => permissions,
        Err(err) => {
            key_name.zeroize();
            private_key.zeroize();
            return Err(err);
        }
    };

    let checked_at = now_utc_iso();
    let confirmed = CoinbasePermissions {
        can_view: permissions.can_view,
        can_trade: permissions.can_trade,
        can_transfer: permissions.can_transfer,
    };
    let setting_at = checked_at.clone();
    let recorded = store
        .with_write(false, move |tx| {
            record_coinbase_permissions(tx, &confirmed, &setting_at)
        })
        .await;
    let stored = match recorded {
        Ok(()) => store_coinbase_secrets(paths, &key_name, &private_key),
        Err(err) => Err(err.into()),
    };
    key_name.zeroize();
    private_key.zeroize();
    let backend = stored?;

    Ok(CoinbaseConnected {
        permissions,
        backend,
        checked_at,
        service_running,
    })
}

/// Result of a successful `pfip connect pluggy`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluggyConnected {
    /// The payment check: `payments_not_allowed` or `no_check`.
    pub check: PluggyPaymentCheck,
    /// Where the two secrets were stored.
    pub backend: KeyBackend,
    /// São Paulo date written to `pluggy_secret_registered_on`.
    pub registered_on: jiff::civil::Date,
    /// UTC instant of the check, also written to `pluggy_payment_check`.
    pub checked_at: String,
    /// Whether `pfip serve` was running: it reads the credential at start-up only.
    pub service_running: bool,
}

/// Result of `pfip connect pluggy --remove`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PluggyRemoved {
    /// Whether any of the two secrets existed.
    pub removed: bool,
    /// Whether `pfip serve` was running: it keeps the credential it read until restarted.
    pub service_running: bool,
}

/// `pfip connect pluggy`: reads the credential from `input`, authenticates against the Meu
/// Pluggy API at `base_url_override` (tests only, loopback) or the real one, makes the payment
/// check and stores the credential and the date only when the check passes. On any refusal or
/// failure nothing is stored.
pub async fn connect_pluggy(
    paths: &PfipPaths,
    input: &mut dyn BufRead,
    interactive: bool,
    base_url_override: Option<&str>,
) -> Result<PluggyConnected, CliError> {
    let config = load_config_or_default(paths)?;
    let service_running = is_service_running(paths, config.server.port).await?;
    let base_url = pluggy_base_url(base_url_override)?;
    // The database must exist before the credential is read: the check and the date go in it.
    let (store, _, _) = open_encrypted_store(paths)?;
    let _ = store.migrate()?;

    let (mut client_id, mut client_secret) = read_pluggy_credential(input, interactive)?;
    let checked = match PluggyCredentials::new(client_id.clone(), client_secret.clone())
        .and_then(|credentials| PluggyClient::new(credentials, base_url))
    {
        Ok(client) => client.check().await.map_err(|err| {
            let app = pfip_connect::pluggy_app_error(&err);
            CliError::Connection(match app.hint {
                Some(hint) => format!("{} {hint}", app.message),
                None => app.message,
            })
        }),
        Err(err) => Err(CliError::Connection(err.to_string())),
    };
    let check = match checked {
        Ok(check) if check.accepts() => check,
        Ok(_) => {
            client_id.zeroize();
            client_secret.zeroize();
            return Err(CliError::Connection(
                "A conferência da Pluggy mostrou que a aplicação pode iniciar pagamento. Nada foi guardado. Peça ao suporte do Meu Pluggy para retirar a iniciação de pagamento da aplicação.".to_string(),
            ));
        }
        Err(err) => {
            client_id.zeroize();
            client_secret.zeroize();
            return Err(err);
        }
    };

    let stored = store_pluggy_secrets(paths, &client_id, &client_secret);
    client_id.zeroize();
    client_secret.zeroize();
    let backend = stored?;

    let checked_at = now_utc_iso();
    let registered_on = SystemClock.today_sao_paulo();
    let setting_at = checked_at.clone();
    let recorded = store
        .with_write(false, move |tx| {
            record_payment_check(tx, check, &setting_at)?;
            record_secret_registered(tx, registered_on, &setting_at)
        })
        .await;
    if let Err(err) = recorded {
        let _ = delete_named_secret(paths, SECRET_PLUGGY_CLIENT_ID);
        let _ = delete_named_secret(paths, SECRET_PLUGGY_CLIENT_SECRET);
        return Err(err.into());
    }

    Ok(PluggyConnected {
        check,
        backend,
        registered_on,
        checked_at,
        service_running,
    })
}

/// `pfip connect pluggy --remove`: deletes the client id and the client secret. The date of
/// the registration stays.
pub async fn disconnect_pluggy(paths: &PfipPaths) -> Result<PluggyRemoved, CliError> {
    let config = load_config_or_default(paths)?;
    let service_running = is_service_running(paths, config.server.port).await?;
    let id_removed = delete_named_secret(paths, SECRET_PLUGGY_CLIENT_ID)?;
    let secret_removed = delete_named_secret(paths, SECRET_PLUGGY_CLIENT_SECRET)?;
    Ok(PluggyRemoved {
        removed: id_removed || secret_removed,
        service_running,
    })
}

/// Stores both Pluggy secrets, or neither.
fn store_pluggy_secrets(
    paths: &PfipPaths,
    client_id: &str,
    client_secret: &str,
) -> Result<KeyBackend, CliError> {
    store_connection_secret(paths, SECRET_PLUGGY_CLIENT_ID, client_id)?;
    match store_connection_secret(paths, SECRET_PLUGGY_CLIENT_SECRET, client_secret) {
        Ok((_, backend)) => Ok(backend),
        Err(err) => {
            let _ = delete_named_secret(paths, SECRET_PLUGGY_CLIENT_ID);
            Err(err)
        }
    }
}

/// Reads the client id (the first non-empty line, visible) and the client secret (one line,
/// ended by Enter, without echo on a terminal). Neither has a marker line: the reading never
/// waits for one (phase 8, defect 9).
pub fn read_pluggy_credential(
    input: &mut dyn BufRead,
    interactive: bool,
) -> Result<(String, String), CliError> {
    if interactive {
        eprint!("Identificador do cliente (Client ID) da aplicação do Meu Pluggy: ");
        io::stderr().flush()?;
    }
    let mut line = String::with_capacity(512);
    let mut client_id = String::new();
    loop {
        line.zeroize();
        line.clear();
        if input.read_line(&mut line)? == 0 {
            break;
        }
        if !line.trim().is_empty() {
            client_id = line.trim().to_string();
            break;
        }
    }
    if client_id.is_empty() {
        line.zeroize();
        return Err(CliError::InvalidArgument(
            "O identificador do cliente do Meu Pluggy não foi informado na entrada padrão."
                .to_string(),
        ));
    }

    let _echo = interactive.then(EchoGuard::disable);
    if interactive {
        eprint!("Segredo do cliente (Client Secret), não aparece na tela: ");
        io::stderr().flush()?;
    }
    let mut client_secret = String::new();
    loop {
        line.zeroize();
        line.clear();
        if input.read_line(&mut line)? == 0 {
            break;
        }
        if !line.trim().is_empty() {
            client_secret = line.trim().to_string();
            break;
        }
    }
    line.zeroize();
    if interactive {
        eprintln!();
    }
    if client_secret.is_empty() {
        client_id.zeroize();
        return Err(CliError::InvalidArgument(
            "O segredo do cliente do Meu Pluggy não foi informado na entrada padrão.".to_string(),
        ));
    }
    Ok((client_id, client_secret))
}

/// `pfip connect coinbase --remove`: deletes the key name and the private key.
pub async fn disconnect_coinbase(paths: &PfipPaths) -> Result<CoinbaseRemoved, CliError> {
    let config = load_config_or_default(paths)?;
    let service_running = is_service_running(paths, config.server.port).await?;
    let name_removed = delete_named_secret(paths, SECRET_COINBASE_KEY_NAME)?;
    let key_removed = delete_named_secret(paths, SECRET_COINBASE_PRIVATE_KEY)?;
    Ok(CoinbaseRemoved {
        removed: name_removed || key_removed,
        service_running,
    })
}

/// `pfip connect status`: `connection_list` through the capability, with the connections the
/// service would build from the configuration and the stored secrets.
pub async fn connection_status(paths: &PfipPaths) -> Result<ConnectionListOutput, CliError> {
    let config = load_config_or_default(paths)?;
    let connections = connect_adapter(paths, &config)?;
    let (store, _, _) = open_encrypted_store(paths)?;
    let _ = store.migrate()?;
    let service = AppService::with_system_clock(Arc::new(store) as Arc<dyn Store>)
        .with_connections(connections);
    Ok(service
        .execute::<ConnectionList>(Actor::cli(), TokenProfile::Full, ConnectionListInput {})
        .await?)
}

async fn check_permissions(
    key_name: &str,
    private_key: &str,
    base_url: String,
) -> Result<KeyPermissions, CliError> {
    let credentials = CoinbaseCredentials::new(key_name.to_string(), private_key.to_string())
        .map_err(|err| CliError::Connection(err.to_string()))?;
    let client = CoinbaseClient::new(credentials, base_url)
        .map_err(|err| CliError::Connection(err.to_string()))?;
    let permissions = client
        .key_permissions()
        .await
        .map_err(|err| CliError::Connection(err.to_string()))?;
    permissions
        .ensure_read_only()
        .map_err(|err| CliError::Connection(err.to_string()))?;
    Ok(permissions)
}

/// Stores both secrets, or neither: when the second fails, the first is deleted again.
fn store_coinbase_secrets(
    paths: &PfipPaths,
    key_name: &str,
    private_key: &str,
) -> Result<KeyBackend, CliError> {
    store_connection_secret(paths, SECRET_COINBASE_KEY_NAME, key_name)?;
    match store_connection_secret(paths, SECRET_COINBASE_PRIVATE_KEY, private_key) {
        Ok((_, backend)) => Ok(backend),
        Err(err) => {
            let _ = delete_named_secret(paths, SECRET_COINBASE_KEY_NAME);
            Err(err)
        }
    }
}

/// Reads the key name (the first non-empty line) and the private key.
///
/// A PEM is read up to the line with `-----END`, or to the end of the input. A PEM copied from
/// the JSON file Coinbase offers, on one line with literal `\n`, ends on that same line. Any
/// other key, one whose first line does not start with `-----BEGIN` (such as the base64 Ed25519
/// secret the Coinbase portal creates by default), is that one line: the reading never waits
/// for an END line that will not come. Whether the key is accepted is decided afterwards.
///
/// On a terminal the private key is not echoed.
pub fn read_coinbase_key(
    input: &mut dyn BufRead,
    interactive: bool,
) -> Result<(String, String), CliError> {
    if interactive {
        eprint!("Nome da chave da Coinbase (organizations/…/apiKeys/…): ");
        io::stderr().flush()?;
    }

    // Room for a whole PEM up front, so no reallocation leaves a copy of the key behind.
    let mut line = String::with_capacity(4096);
    let mut key_name = String::new();
    loop {
        line.zeroize();
        line.clear();
        if input.read_line(&mut line)? == 0 {
            break;
        }
        if !line.trim().is_empty() {
            key_name = line.trim().to_string();
            break;
        }
    }
    if key_name.is_empty() {
        line.zeroize();
        return Err(CliError::InvalidArgument(
            "O nome da chave da Coinbase não foi informado na entrada padrão.".to_string(),
        ));
    }

    let _echo = interactive.then(EchoGuard::disable);
    if interactive {
        eprint!(
            "Cole a chave privada e tecle Enter (não aparece na tela; uma chave em PEM termina na linha -----END EC PRIVATE KEY-----): "
        );
        io::stderr().flush()?;
    }
    let mut private_key = String::with_capacity(4096);
    loop {
        line.zeroize();
        line.clear();
        if input.read_line(&mut line)? == 0 {
            break;
        }
        let content = line.trim_end_matches(['\r', '\n']);
        if private_key.is_empty() && content.trim().is_empty() {
            continue;
        }
        let first_line = private_key.is_empty();
        if !first_line {
            private_key.push('\n');
        }
        private_key.push_str(content);
        let not_pem = first_line && !content.trim_start().starts_with(PEM_BEGIN_MARKER);
        if not_pem || content.contains(PEM_END_MARKER) {
            break;
        }
    }
    line.zeroize();
    if interactive {
        eprintln!();
    }

    if private_key.trim().is_empty() {
        key_name.zeroize();
        return Err(CliError::InvalidArgument(
            "A chave privada da Coinbase não foi informada na entrada padrão.".to_string(),
        ));
    }
    Ok((key_name, private_key))
}

/// Turns terminal echo off while the key is typed or pasted, and back on when dropped.
struct EchoGuard {
    active: bool,
}

impl EchoGuard {
    fn disable() -> Self {
        Self {
            active: set_terminal_echo(false),
        }
    }
}

impl Drop for EchoGuard {
    fn drop(&mut self) {
        if self.active {
            set_terminal_echo(true);
        }
    }
}

#[cfg(unix)]
fn set_terminal_echo(on: bool) -> bool {
    std::process::Command::new("stty")
        .arg(if on { "echo" } else { "-echo" })
        .stdin(std::process::Stdio::inherit())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(not(unix))]
fn set_terminal_echo(_on: bool) -> bool {
    false
}

fn yes_no(flag: bool) -> &'static str {
    if flag { "sim" } else { "não" }
}

fn restart_hint() -> String {
    "O serviço está em execução e lê a chave só ao iniciar: reinicie o `pfip serve` para a rotina `coinbase_sync` usar a mudança.".to_string()
}

fn pluggy_restart_hint() -> String {
    "O serviço está em execução e lê a credencial só ao iniciar: reinicie o `pfip serve` para a rotina `pluggy_sync` usar a mudança.".to_string()
}

fn payment_check_text(check: &str) -> &'static str {
    match PluggyPaymentCheck::parse_str(check) {
        Some(PluggyPaymentCheck::PaymentsNotAllowed) => {
            "a Pluggy recusou a consulta de pagamentos: a aplicação não inicia pagamento"
        }
        Some(PluggyPaymentCheck::NoCheck) => {
            "a API não tem consulta só de leitura que confira o pagamento; vale a confirmação por escrito da Pluggy"
        }
        Some(PluggyPaymentCheck::PaymentsAllowed) => {
            "a aplicação pode iniciar pagamento: a rotina não lê nada"
        }
        None => "resultado desconhecido",
    }
}

/// Confirmation of `pfip connect pluggy`, without the credential.
pub fn render_pluggy_connected(paths: &PfipPaths, connected: &PluggyConnected) -> Vec<String> {
    let mut lines = vec![
        format!(
            "Credencial do Meu Pluggy conferida em {}: {}.",
            connected.checked_at,
            payment_check_text(connected.check.as_str())
        ),
        match connected.backend {
            KeyBackend::SystemKeyring => {
                "Credencial guardada no armazenamento de segredos do sistema.".to_string()
            }
            KeyBackend::FileFallback => format!(
                "Credencial guardada em {} ({OWNER_ONLY_NOTE}).",
                paths.secrets_dir().display()
            ),
        },
        format!(
            "Cadastro registrado em {}. O segredo do cliente vale 180 dias; o alerta `connection_attention` avisa com 165.",
            connected.registered_on
        ),
        "Para a rotina `pluggy_sync` ler uma instituição, ligue a conta ao item do Meu Pluggy em `external_refs.pluggy` (ferramenta `account_upsert`).".to_string(),
    ];
    if connected.service_running {
        lines.push(pluggy_restart_hint());
    }
    lines
}

/// Result of `pfip connect pluggy --remove`.
pub fn render_pluggy_removed(removed: &PluggyRemoved) -> Vec<String> {
    let mut lines = vec![if removed.removed {
        "Credencial do Meu Pluggy apagada (o identificador e o segredo do cliente). A data do cadastro fica registrada.".to_string()
    } else {
        "Nenhuma credencial do Meu Pluggy estava guardada.".to_string()
    }];
    if removed.removed && removed.service_running {
        lines.push(pluggy_restart_hint());
    }
    lines
}

/// Confirmation of `pfip connect coinbase`, without the key.
pub fn render_coinbase_connected(paths: &PfipPaths, connected: &CoinbaseConnected) -> Vec<String> {
    let p = connected.permissions;
    let mut lines = vec![
        format!(
            "Chave da Coinbase conferida em {}: só leitura (ver: {}, negociar: {}, transferir: {}).",
            connected.checked_at,
            yes_no(p.can_view),
            yes_no(p.can_trade),
            yes_no(p.can_transfer)
        ),
        match connected.backend {
            KeyBackend::SystemKeyring => {
                "Chave guardada no armazenamento de segredos do sistema.".to_string()
            }
            KeyBackend::FileFallback => format!(
                "Chave guardada em {} ({OWNER_ONLY_NOTE}).",
                paths.secrets_dir().display()
            ),
        },
        "Para a rotina `coinbase_sync` ler as operações, a conta da Coinbase precisa de `external_refs.coinbase.sync = true` (ferramenta `account_upsert`).".to_string(),
    ];
    if connected.service_running {
        lines.push(restart_hint());
    }
    lines
}

/// Result of `pfip connect coinbase --remove`.
pub fn render_coinbase_removed(removed: &CoinbaseRemoved) -> Vec<String> {
    let mut lines = vec![if removed.removed {
        "Chave da Coinbase apagada (o nome e a chave privada).".to_string()
    } else {
        "Nenhuma chave da Coinbase estava guardada.".to_string()
    }];
    if removed.removed && removed.service_running {
        lines.push(restart_hint());
    }
    lines
}

/// `connection_list` for the terminal, in Portuguese. Only names, counts, dates and results:
/// never a secret, an address or a value.
pub fn render_connection_list(out: &ConnectionListOutput) -> Vec<String> {
    if out.connections.is_empty() {
        return vec![
            "Nenhuma conexão cadastrada.".to_string(),
            "Carteira: guarde a chave do Alchemy com `pfip secret set alchemy` e cadastre os endereços públicos em `external_refs.wallet` da conta (`account_upsert`). Coinbase: guarde uma chave só de leitura com `pfip connect coinbase`. Open Finance: guarde a credencial do Meu Pluggy com `pfip connect pluggy` e ligue a conta ao item em `external_refs.pluggy`.".to_string(),
        ];
    }
    let mut lines = vec!["Conexões só de leitura (sem segredos nem endereços):".to_string()];
    for connection in &out.connections {
        lines.extend(render_connection(connection));
    }
    lines
}

fn render_connection(c: &ConnectionView) -> Vec<String> {
    let (label, routine) = match c.kind {
        ConnectionKind::Wallet => ("Carteira", "wallet_sync"),
        ConnectionKind::Coinbase => ("Coinbase", "coinbase_sync"),
        ConnectionKind::Pluggy => ("Open Finance (Meu Pluggy)", "pluggy_sync"),
    };
    let account = match (&c.account_name, c.account_id, c.kind) {
        (Some(name), Some(id), _) => format!("conta {id}, {name}"),
        (_, _, ConnectionKind::Wallet) => {
            "sem conta `crypto_wallet` com endereço cadastrado".to_string()
        }
        (_, _, ConnectionKind::Coinbase) => {
            "sem conta marcada com `external_refs.coinbase.sync = true`".to_string()
        }
        (_, _, ConnectionKind::Pluggy) => {
            "sem conta ligada a um item em `external_refs.pluggy`".to_string()
        }
    };
    let mut lines = vec![format!(
        "- {label} ({account}): {}.",
        if c.configured {
            "configurada"
        } else {
            "não configurada"
        }
    )];

    if c.kind == ConnectionKind::Wallet {
        let networks: Vec<String> = c
            .networks
            .iter()
            .map(|n| match &n.provider {
                Some(provider) => format!("{} ({provider})", n.network),
                None => format!("{} (sem provedor)", n.network),
            })
            .collect();
        lines.push(format!("  Redes: {}.", networks.join(", ")));
        if c.networks.iter().any(|n| n.provider.is_none()) {
            lines.push("  Rede sem provedor: guarde a chave do Alchemy com `pfip secret set alchemy` ou configure um nó em [connections.rpc].".to_string());
        }
    }
    if c.kind == ConnectionKind::Coinbase {
        if !c.configured {
            lines.push("  Chave não guardada: use `pfip connect coinbase`.".to_string());
        }
        match &c.permissions {
            Some(p) => lines.push(format!(
                "  Permissões conferidas em {}: ver {}, negociar {}, transferir {}.",
                p.checked_at,
                yes_no(p.can_view),
                yes_no(p.can_trade),
                yes_no(p.can_transfer)
            )),
            None => lines.push("  Permissões ainda não conferidas.".to_string()),
        }
        if let Some(auto_commit) = c.auto_commit {
            lines.push(format!(
                "  Confirmação automática dos lotes da rotina: {}.",
                yes_no(auto_commit)
            ));
        }
    }
    if c.kind == ConnectionKind::Pluggy {
        if !c.configured {
            lines.push("  Credencial não guardada: use `pfip connect pluggy`.".to_string());
        }
        if let Some(p) = &c.pluggy {
            match (&p.secret_registered_on, p.secret_age_days) {
                (Some(on), Some(age)) => lines.push(format!(
                    "  Credencial cadastrada em {on}, há {age} dia(s); o segredo vale 180."
                )),
                _ => lines.push("  Data do cadastro da credencial não registrada.".to_string()),
            }
            match (&p.payment_check, &p.payment_checked_at) {
                (Some(check), Some(at)) => lines.push(format!(
                    "  Conferência de pagamento em {at}: {}.",
                    payment_check_text(check)
                )),
                _ => lines.push("  Conferência de pagamento ainda não feita.".to_string()),
            }
            match &p.item {
                Some(item) => lines.push(format!(
                    "  Item na última execução: {} ({}); dados atualizados em {}; autorização vence em {}.",
                    item.item_status.as_deref().unwrap_or("não lido"),
                    item.outcome,
                    item.last_updated_at.as_deref().unwrap_or("data desconhecida"),
                    item.consent_expires_at.as_deref().unwrap_or("data desconhecida"),
                )),
                None if c.account_id.is_some() => {
                    lines.push("  Item ainda não lido pela rotina.".to_string());
                }
                None => {}
            }
        }
        if let Some(auto_commit) = c.auto_commit {
            lines.push(format!(
                "  Confirmação automática dos lotes da rotina: {}.",
                yes_no(auto_commit)
            ));
        }
    }
    match &c.last_run {
        Some(run) => lines.push(format!(
            "  Última execução de `{routine}`: {} em {}.",
            run.status,
            run.finished_at.as_deref().unwrap_or(&run.started_at)
        )),
        None => lines.push(format!("  `{routine}` ainda não foi executada.")),
    }
    let alerts = c.open_alerts;
    if alerts.wallet_mismatch == 0 && alerts.batch_review == 0 && alerts.connection_attention == 0 {
        lines.push("  Nenhum alerta pendente.".to_string());
    } else {
        let mut parts = Vec::new();
        if alerts.wallet_mismatch > 0 {
            parts.push(format!(
                "{} diferença(s) de saldo (`wallet_mismatch`)",
                alerts.wallet_mismatch
            ));
        }
        if alerts.batch_review > 0 {
            parts.push(format!(
                "{} lote(s) em conferência (`batch_review`)",
                alerts.batch_review
            ));
        }
        if alerts.connection_attention > 0 {
            parts.push(format!(
                "{} aviso(s) da conexão (`connection_attention`)",
                alerts.connection_attention
            ));
        }
        lines.push(format!("  Alertas pendentes: {}.", parts.join("; ")));
    }
    lines
}
