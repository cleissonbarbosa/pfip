pub mod backup;
pub mod connect;
#[cfg(target_os = "linux")]
pub(crate) mod desktop;
pub mod dev;
pub mod doctor;
pub mod export;
pub mod import;
pub mod init;
pub mod key;
pub mod mcp;
pub mod mcp_config;
pub mod notify;
pub mod open;
pub mod restore;
pub mod restore_point;
pub mod routine;
pub mod secret;
pub mod serve;
pub mod token;

use std::sync::Arc;

use jiff::civil::Date;
use pfip_app::{Clock, Notifier, SystemClock};
use pfip_connect::{
    ChainProviderConfig, CoinbaseApi, CoinbaseClient, CoinbaseCredentials, ConnectAdapter,
    DEFAULT_COINBASE_BASE_URL, DEFAULT_PLUGGY_BASE_URL, HttpChainReader, PluggyApi, PluggyClient,
    PluggyCredentials, SecretString,
};
use pfip_market::{MarketClient, MarketProviderConfig, MarketRefreshAdapter};
use pfip_notify::TelegramNotifier;
use pfip_store::FerrousStore;

use crate::config::PfipConfig;
use crate::error::CliError;
use crate::paths::PfipPaths;
use crate::secrets::{
    CliSecrets, KeyBackend, SECRET_ALCHEMY, SECRET_COINBASE_KEY_NAME, SECRET_COINBASE_PRIVATE_KEY,
    SECRET_PLUGGY_CLIENT_ID, SECRET_PLUGGY_CLIENT_SECRET, SECRET_TELEGRAM_BOT_TOKEN,
    SECRET_TELEGRAM_CHAT_ID, load_named_secret, resolve_key_storage,
};

/// Replaces the Coinbase API address, for tests against a local server only. Any host other
/// than the loopback is refused, so the signed calls never go anywhere but Coinbase.
pub const ENV_COINBASE_BASE_URL: &str = "PFIP_COINBASE_BASE_URL";

/// Replaces the Meu Pluggy API address, for tests against a local server only (phase 9,
/// section 3.3). Any host other than the loopback is refused.
pub const ENV_PLUGGY_BASE_URL: &str = "PFIP_PLUGGY_BASE_URL";

/// Loads `config.toml` strictly if present, or returns defaults when not yet initialized.
pub(crate) fn load_config_or_default(paths: &PfipPaths) -> Result<PfipConfig, CliError> {
    let config_path = paths.config_file();
    if config_path.exists() {
        PfipConfig::load_from_file(&config_path)
    } else {
        Ok(PfipConfig::default())
    }
}

/// Loads `config.toml` strictly, returning [`CliError::MissingFile`] if absent.
pub(crate) fn load_required_config(paths: &PfipPaths) -> Result<PfipConfig, CliError> {
    PfipConfig::load_from_file(&paths.config_file())
}

/// Loads the stored 32-byte encryption key and opens the encrypted [`FerrousStore`].
pub(crate) fn open_encrypted_store(
    paths: &PfipPaths,
) -> Result<(FerrousStore, [u8; 32], KeyBackend), CliError> {
    let db_path = paths.db_file();
    if !db_path.exists() {
        return Err(CliError::MissingFile { path: db_path });
    }

    let storage = resolve_key_storage(paths)?;
    let backend = storage.backend();
    let key = storage.load_db_key()?.ok_or_else(|| {
        CliError::Secret(
            "Chave de criptografia do banco não encontrada. Execute `pfip init` ou `pfip init --restore`."
                .to_string(),
        )
    })?;

    let store = FerrousStore::open_encrypted(&db_path, key)?;
    Ok((store, key, backend))
}

pub(crate) fn now_utc_iso() -> String {
    SystemClock.now_utc_iso()
}

pub(crate) fn today_sao_paulo() -> Date {
    SystemClock.today_sao_paulo()
}

/// Market sources with the stored API keys and the configured monthly budgets.
pub(crate) fn market_adapter(
    paths: &PfipPaths,
    config: &PfipConfig,
) -> Result<Arc<MarketRefreshAdapter>, CliError> {
    let cli_secrets = CliSecrets::new(paths.clone());
    let provider_config = MarketProviderConfig::default()
        .with_budget_policy(config.to_budget_policy())
        .with_secrets(&cli_secrets);
    let market_client = Arc::new(MarketClient::new(provider_config).map_err(|err| {
        CliError::Config(format!("Falha ao configurar fontes de mercado: {err}"))
    })?);
    Ok(Arc::new(MarketRefreshAdapter::new(market_client)))
}

/// The Telegram channel when both secrets are stored; `None` otherwise.
pub(crate) fn telegram_notifier(paths: &PfipPaths) -> Option<Arc<dyn Notifier>> {
    let token = load_named_secret(paths, SECRET_TELEGRAM_BOT_TOKEN)?;
    let chat_id = load_named_secret(paths, SECRET_TELEGRAM_CHAT_ID)?;
    Some(Arc::new(TelegramNotifier::new(
        token.into_exposed(),
        chat_id.into_exposed(),
    )))
}

/// The Coinbase API address: the real one, or a loopback override (tests only).
pub(crate) fn coinbase_base_url(override_url: Option<&str>) -> Result<String, CliError> {
    loopback_base_url(
        ENV_COINBASE_BASE_URL,
        DEFAULT_COINBASE_BASE_URL,
        override_url,
    )
}

/// The Meu Pluggy API address: the real one, or a loopback override (tests only).
pub(crate) fn pluggy_base_url(override_url: Option<&str>) -> Result<String, CliError> {
    loopback_base_url(ENV_PLUGGY_BASE_URL, DEFAULT_PLUGGY_BASE_URL, override_url)
}

fn loopback_base_url(
    env_name: &str,
    default: &str,
    override_url: Option<&str>,
) -> Result<String, CliError> {
    let Some(raw) = override_url.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(default.to_string());
    };
    let refuse = || {
        CliError::Config(format!(
            "{env_name} só aceita um servidor local (http://127.0.0.1:<porta>), para testes."
        ))
    };
    let url = reqwest::Url::parse(raw).map_err(|_| refuse())?;
    let host = url.host_str().unwrap_or_default();
    let loopback = host.eq_ignore_ascii_case("localhost")
        || host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    if !loopback {
        return Err(refuse());
    }
    Ok(raw.trim_end_matches('/').to_string())
}

/// The read-only connections (Phase 8) as `pfip serve` wires them: the chain reader with the
/// Alchemy key and the `[connections.rpc]` nodes, and the Coinbase client when both of its
/// secrets are stored. Secrets are read once, here: a change needs a restart.
pub(crate) fn connect_adapter(
    paths: &PfipPaths,
    config: &PfipConfig,
) -> Result<Arc<ConnectAdapter>, CliError> {
    let chain_config = ChainProviderConfig {
        alchemy_api_key: load_named_secret(paths, SECRET_ALCHEMY)
            .map(|key| SecretString::new(key.into_exposed())),
        rpc_overrides: config.connections.rpc_overrides()?,
        ..ChainProviderConfig::default()
    };
    let chain = HttpChainReader::new(chain_config)
        .map_err(|err| CliError::Config(format!("Falha ao preparar as conexões: {err}")))?;
    let base_url_override = std::env::var(ENV_COINBASE_BASE_URL).ok();
    let coinbase = coinbase_client(paths, base_url_override.as_deref())?;
    let pluggy_override = std::env::var(ENV_PLUGGY_BASE_URL).ok();
    let pluggy = pluggy_client(paths, pluggy_override.as_deref())?;
    Ok(Arc::new(
        ConnectAdapter::from_http(chain, coinbase).with_pluggy(pluggy),
    ))
}

/// The Meu Pluggy client when both secrets are stored (phase 9). Secrets are read once, here:
/// a change needs a restart.
pub(crate) fn pluggy_client(
    paths: &PfipPaths,
    base_url_override: Option<&str>,
) -> Result<Option<Arc<dyn PluggyApi>>, CliError> {
    let client_id = load_named_secret(paths, SECRET_PLUGGY_CLIENT_ID);
    let client_secret = load_named_secret(paths, SECRET_PLUGGY_CLIENT_SECRET);
    let (Some(client_id), Some(client_secret)) = (client_id, client_secret) else {
        return Ok(None);
    };
    let credentials =
        match PluggyCredentials::new(client_id.into_exposed(), client_secret.into_exposed()) {
            Ok(credentials) => credentials,
            Err(_) => {
                tracing::warn!("stored pluggy credential is unusable; pluggy_sync stays off");
                return Ok(None);
            }
        };
    let client =
        PluggyClient::new(credentials, pluggy_base_url(base_url_override)?).map_err(|err| {
            CliError::Config(format!("Falha ao preparar a conexão do Meu Pluggy: {err}"))
        })?;
    Ok(Some(Arc::new(client)))
}

/// The Coinbase client when both secrets are stored. A stored key that no longer parses is
/// logged, without detail, and the connection stays off.
fn coinbase_client(
    paths: &PfipPaths,
    base_url_override: Option<&str>,
) -> Result<Option<Arc<dyn CoinbaseApi>>, CliError> {
    let key_name = load_named_secret(paths, SECRET_COINBASE_KEY_NAME);
    let private_key = load_named_secret(paths, SECRET_COINBASE_PRIVATE_KEY);
    let (Some(key_name), Some(private_key)) = (key_name, private_key) else {
        return Ok(None);
    };
    let credentials =
        match CoinbaseCredentials::new(key_name.into_exposed(), private_key.into_exposed()) {
            Ok(credentials) => credentials,
            Err(_) => {
                tracing::warn!("stored coinbase key is unusable; coinbase_sync stays off");
                return Ok(None);
            }
        };
    let client =
        CoinbaseClient::new(credentials, coinbase_base_url(base_url_override)?).map_err(|err| {
            CliError::Config(format!("Falha ao preparar a conexão da Coinbase: {err}"))
        })?;
    Ok(Some(Arc::new(client)))
}
