use std::collections::BTreeMap;
use std::fs;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::path::{Path, PathBuf};

use jiff::civil::Time;
use pfip_domain::chain::network::Network;
use pfip_domain::{AlertSeverity, NotifyDetail, QuietHours};
use pfip_market::{BudgetPolicy, MarketSource};
use pfip_mcp::DEFAULT_MCP_PORT;
use pfip_scheduler::NotifySettings;
use pfip_store::BackupConfig;
use serde::{Deserialize, Serialize};

use crate::error::CliError;
use crate::paths::PfipPaths;
use crate::secrets::write_owner_only_file;

/// Loopback listen address is always hardcoded to `127.0.0.1` and never configurable.
pub const LISTEN_HOST: &str = "127.0.0.1";

const DEFAULT_CONFIG_TOML: &str = r#"# Configuração do PFIP (sem segredos; endereço de escuta fixo em 127.0.0.1)

[server]
port = 7341

[locale]
timezone = "America/Sao_Paulo"
base_currency = "BRL"

[documents]
max_size_mb = 20

[dashboard]
session_days = 30

[market.brapi]
enabled = true
monthly_budget = 900

[market.coingecko]
enabled = true
monthly_budget = 8000

[routines.price_refresh]
schedule = "weekdays 19:30"

[routines.backup]
schedule = "daily 20:30"

[backup]
# Entre aspas simples, o caminho do Windows vale como está: extra_dir = 'D:\Backups'
extra_dir = ""
keep_daily = 7
keep_weekly = 4
keep_monthly = 12

[notify.telegram]
enabled = false
detail = "percent_only"
min_severity = "attention"
quiet_hours = { from = "22:00", to = "07:00" }

# Nó próprio de uma rede, no lugar do provedor padrão. Só URL sem chave: usuário, senha,
# consulta ou chave no caminho são recusados. A chave do Alchemy vai em `pfip secret set alchemy`.
# [connections.rpc]
# bnb = "https://bsc-rpc.publicnode.com"
"#;

/// Top-level PFIP configuration loaded from `config.toml`.
///
/// Unknown fields are rejected strictly at parse time (`#[serde(deny_unknown_fields)]`),
/// and secrets are never stored in this file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct PfipConfig {
    pub server: ServerConfig,
    pub locale: LocaleConfig,
    pub documents: DocumentsConfig,
    pub dashboard: DashboardConfig,
    pub market: MarketConfig,
    pub routines: RoutinesConfig,
    pub backup: BackupSettings,
    pub notify: NotifyConfig,
    pub connections: ConnectionsConfig,
    /// `[crypto_scan]` of the removed crypto strategy (ADR 0032). A `config.toml` written
    /// before the removal still loads: the section is read, ignored and never written back.
    #[serde(rename = "crypto_scan", skip_serializing)]
    pub removed_crypto_scan: Option<RemovedSection>,
    /// `[crypto_signer]` of the removed crypto strategy (ADR 0032). Ignored the same way.
    #[serde(rename = "crypto_signer", skip_serializing)]
    pub removed_crypto_signer: Option<RemovedSection>,
}

/// A section of `config.toml` that belonged to a removed feature. Whatever it holds is
/// accepted and dropped, so only its presence is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemovedSection;

impl<'de> Deserialize<'de> for RemovedSection {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        serde::de::IgnoredAny::deserialize(deserializer).map(|_| Self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ServerConfig {
    pub port: u16,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            port: DEFAULT_MCP_PORT,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct LocaleConfig {
    pub timezone: String,
    pub base_currency: String,
}

impl Default for LocaleConfig {
    fn default() -> Self {
        Self {
            timezone: "America/Sao_Paulo".to_string(),
            base_currency: "BRL".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct DocumentsConfig {
    pub max_size_mb: u32,
}

impl Default for DocumentsConfig {
    fn default() -> Self {
        Self { max_size_mb: 20 }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct DashboardConfig {
    pub session_days: u32,
}

impl Default for DashboardConfig {
    fn default() -> Self {
        Self { session_days: 30 }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct MarketConfig {
    pub brapi: MarketProviderConfig,
    pub coingecko: MarketProviderConfig,
    pub twelvedata: MarketProviderConfig,
}

impl Default for MarketConfig {
    fn default() -> Self {
        Self {
            brapi: MarketProviderConfig {
                enabled: true,
                monthly_budget: 900,
            },
            coingecko: MarketProviderConfig {
                enabled: true,
                monthly_budget: 8000,
            },
            twelvedata: MarketProviderConfig {
                enabled: true,
                monthly_budget: 20_000,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct MarketProviderConfig {
    pub enabled: bool,
    pub monthly_budget: u32,
}

impl Default for MarketProviderConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            monthly_budget: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct RoutinesConfig {
    pub price_refresh: RoutineScheduleConfig,
    pub crypto_price_refresh: RoutineScheduleConfig,
    pub daily_snapshot: RoutineScheduleConfig,
    pub integrity_check: RoutineScheduleConfig,
    pub backup: RoutineScheduleConfig,
}

impl Default for RoutinesConfig {
    fn default() -> Self {
        Self {
            price_refresh: RoutineScheduleConfig {
                schedule: "weekdays 19:30".to_string(),
            },
            crypto_price_refresh: RoutineScheduleConfig {
                schedule: "daily 20:00".to_string(),
            },
            daily_snapshot: RoutineScheduleConfig {
                schedule: "daily 20:15".to_string(),
            },
            integrity_check: RoutineScheduleConfig {
                schedule: "weekly sun 21:00".to_string(),
            },
            backup: RoutineScheduleConfig {
                schedule: "daily 20:30".to_string(),
            },
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct RoutineScheduleConfig {
    pub schedule: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct BackupSettings {
    pub extra_dir: String,
    pub keep_daily: usize,
    pub keep_weekly: usize,
    pub keep_monthly: usize,
}

impl Default for BackupSettings {
    fn default() -> Self {
        Self {
            extra_dir: String::new(),
            keep_daily: 7,
            keep_weekly: 4,
            keep_monthly: 12,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct NotifyConfig {
    pub telegram: TelegramNotifyConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct TelegramNotifyConfig {
    pub enabled: bool,
    pub detail: String,
    pub min_severity: String,
    pub quiet_hours: QuietHoursConfig,
}

impl Default for TelegramNotifyConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            detail: "percent_only".to_string(),
            min_severity: "attention".to_string(),
            quiet_hours: QuietHoursConfig::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct QuietHoursConfig {
    pub from: String,
    pub to: String,
}

impl Default for QuietHoursConfig {
    fn default() -> Self {
        Self {
            from: "22:00".to_string(),
            to: "07:00".to_string(),
        }
    }
}

/// `[connections]`: read-only connections (Phase 8). Secrets never live here.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ConnectionsConfig {
    /// `[connections.rpc]`: a keyless node URL that replaces the default provider of a network.
    pub rpc: BTreeMap<String, String>,
}

/// Path segments at least this long, made only of hexadecimal digits, look like a key.
const KEY_LIKE_HEX_MIN_LEN: usize = 20;
/// Path segments at least this long, made only of Base58 characters with letters and digits,
/// look like a key.
const KEY_LIKE_BASE58_MIN_LEN: usize = 20;
/// Path segments at least this long, made of letters, digits, `-` and `_`, with letters and
/// digits, look like a key whatever the provider's format.
const KEY_LIKE_TOKEN_MIN_LEN: usize = 32;
/// Path segments after which a provider puts the key (`/v2/<key>`, `/v3/<key>`).
const KEY_PREFIX_SEGMENTS: [&str; 2] = ["v2", "v3"];

impl ConnectionsConfig {
    /// The validated `[connections.rpc]` overrides, by network.
    ///
    /// Refuses a network outside the closed list and any URL that may carry a credential:
    /// user information, a query, a fragment, or a path segment that looks like a key. The
    /// message names the network and never repeats the URL.
    pub fn rpc_overrides(&self) -> Result<BTreeMap<Network, String>, CliError> {
        let mut overrides = BTreeMap::new();
        for (raw_network, raw_url) in &self.rpc {
            let network = Network::parse(raw_network.trim()).ok_or_else(|| {
                CliError::Config(format!(
                    "Rede desconhecida em [connections.rpc]: '{}'. Redes aceitas: {}.",
                    raw_network.trim(),
                    Network::ALL
                        .iter()
                        .map(|n| n.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
            })?;
            let url = validate_rpc_url(network, raw_url)?;
            if overrides.insert(network, url).is_some() {
                return Err(CliError::Config(format!(
                    "A rede '{}' aparece mais de uma vez em [connections.rpc].",
                    network.as_str()
                )));
            }
        }
        Ok(overrides)
    }
}

/// Checks one `[connections.rpc]` URL. The error names the network only: the URL may carry a
/// key, so it is never echoed.
fn validate_rpc_url(network: Network, raw: &str) -> Result<String, CliError> {
    let refuse = |why: &str| {
        CliError::Config(format!(
            "A URL do nó da rede '{}' em [connections.rpc] foi recusada: {why}. Use a URL de um nó sem chave; a chave do Alchemy é guardada com `pfip secret set alchemy`.",
            network.as_str()
        ))
    };
    let trimmed = raw.trim();
    let url = reqwest::Url::parse(trimmed).map_err(|_| refuse("não é uma URL válida"))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none_or(str::is_empty) {
        return Err(refuse("use http:// ou https:// com o nome do servidor"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(refuse("tem usuário ou senha, que são credenciais"));
    }
    if url.query().is_some() || trimmed.contains('?') {
        return Err(refuse(
            "tem parâmetros de consulta, onde costuma ir a chave",
        ));
    }
    if url.fragment().is_some() || trimmed.contains('#') {
        return Err(refuse("tem fragmento"));
    }
    let segments: Vec<&str> = url
        .path_segments()
        .map(|s| s.filter(|seg| !seg.is_empty()).collect())
        .unwrap_or_default();
    let after_key_prefix = segments.windows(2).any(|pair| {
        KEY_PREFIX_SEGMENTS
            .iter()
            .any(|prefix| pair[0].eq_ignore_ascii_case(prefix))
    });
    if after_key_prefix || segments.iter().any(|seg| looks_like_key(seg)) {
        return Err(refuse("um trecho do caminho parece uma chave"));
    }
    Ok(trimmed.to_string())
}

/// Whether a URL path segment looks like an API key: a long hexadecimal or Base58 token, or a
/// long mix of letters and digits.
fn looks_like_key(segment: &str) -> bool {
    let body = segment
        .strip_prefix("0x")
        .or_else(|| segment.strip_prefix("0X"))
        .unwrap_or(segment);
    let has_digit = body.bytes().any(|b| b.is_ascii_digit());
    let has_letter = body.bytes().any(|b| b.is_ascii_alphabetic());
    let is_hex = body.len() >= KEY_LIKE_HEX_MIN_LEN && body.bytes().all(|b| b.is_ascii_hexdigit());
    let is_base58 = body.len() >= KEY_LIKE_BASE58_MIN_LEN
        && has_digit
        && has_letter
        && body
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() && !matches!(b, b'0' | b'O' | b'I' | b'l'));
    let is_token = body.len() >= KEY_LIKE_TOKEN_MIN_LEN
        && has_digit
        && has_letter
        && body
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    is_hex || is_base58 || is_token
}

impl PfipConfig {
    /// Returns the hardcoded loopback socket address `127.0.0.1:<port>`.
    pub fn listen_addr(&self) -> SocketAddr {
        SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.server.port))
    }

    /// Returns the local HTTP base URL (`http://127.0.0.1:<port>`).
    pub fn base_url(&self) -> String {
        format!("http://{LISTEN_HOST}:{}", self.server.port)
    }

    /// Builds a [`pfip_market::BudgetPolicy`] reflecting `[market.*]` configuration.
    pub fn to_budget_policy(&self) -> BudgetPolicy {
        let mut policy = BudgetPolicy::default();
        policy = policy.with_limit(
            MarketSource::Brapi,
            if self.market.brapi.enabled {
                self.market.brapi.monthly_budget
            } else {
                0
            },
        );
        policy = policy.with_limit(
            MarketSource::CoinGecko,
            if self.market.coingecko.enabled {
                self.market.coingecko.monthly_budget
            } else {
                0
            },
        );
        policy = policy.with_limit(
            MarketSource::TwelveData,
            if self.market.twelvedata.enabled {
                self.market.twelvedata.monthly_budget
            } else {
                0
            },
        );
        policy
    }

    /// Converts backup settings into a [`pfip_store::BackupConfig`].
    pub fn to_backup_config(&self, paths: &PfipPaths) -> BackupConfig {
        let extra_dir = if self.backup.extra_dir.trim().is_empty() {
            None
        } else {
            Some(PathBuf::from(self.backup.extra_dir.trim()))
        };
        BackupConfig {
            backups_dir: paths.backups_dir(),
            extra_dir,
            keep_daily: self.backup.keep_daily,
            keep_weekly: self.backup.keep_weekly,
            keep_monthly: self.backup.keep_monthly,
        }
    }

    /// Validates `[notify.telegram]` into the dispatcher settings. `quiet_hours` with the same
    /// `from` and `to` means no quiet hours.
    pub fn to_notify_settings(&self) -> Result<NotifySettings, CliError> {
        let telegram = &self.notify.telegram;
        let detail = NotifyDetail::parse_str(telegram.detail.trim()).map_err(|_| {
            CliError::Config(format!(
                "Valor inválido em [notify.telegram] detail: '{}'. Use minimal, percent_only ou full.",
                telegram.detail
            ))
        })?;
        let min_severity = AlertSeverity::parse_str(telegram.min_severity.trim())
            .ok()
            .filter(|s| *s != AlertSeverity::Info)
            .ok_or_else(|| {
                CliError::Config(format!(
                    "Valor inválido em [notify.telegram] min_severity: '{}'. Use attention ou urgent.",
                    telegram.min_severity
                ))
            })?;
        let from = parse_clock_time("from", &telegram.quiet_hours.from)?;
        let to = parse_clock_time("to", &telegram.quiet_hours.to)?;
        Ok(NotifySettings {
            enabled: telegram.enabled,
            detail,
            min_severity,
            quiet_hours: (from != to).then_some(QuietHours { from, to }),
        })
    }

    /// Renders the canonical default `config.toml` content.
    pub fn default_toml() -> String {
        DEFAULT_CONFIG_TOML.to_string()
    }

    /// Strictly parses a `config.toml` string, failing on any unknown key with line info.
    ///
    /// `[connections.rpc]` is validated here, so a URL with a credential is refused at
    /// start-up by every command.
    pub fn parse_toml(raw: &str) -> Result<Self, CliError> {
        let config = toml::from_str::<Self>(raw).map_err(|err| CliError::from_toml_de(err, raw))?;
        config.connections.rpc_overrides()?;
        for (section, present) in [
            ("crypto_scan", config.removed_crypto_scan.is_some()),
            ("crypto_signer", config.removed_crypto_signer.is_some()),
        ] {
            if present {
                tracing::warn!(
                    section,
                    "seção do Radar de criptoativos, removido da plataforma, ignorada no config.toml; ela pode ser apagada"
                );
            }
        }
        Ok(config)
    }

    /// Loads and strictly parses `config.toml` from disk.
    pub fn load_from_file(path: &Path) -> Result<Self, CliError> {
        if !path.exists() {
            return Err(CliError::MissingFile {
                path: path.to_path_buf(),
            });
        }
        let raw = fs::read_to_string(path)?;
        Self::parse_toml(&raw)
    }

    /// Writes the default `config.toml` to disk with owner-only permissions.
    pub fn write_default_file(path: &Path) -> Result<(), CliError> {
        write_owner_only_file(path, Self::default_toml().as_bytes())
    }
}

fn parse_clock_time(field: &str, raw: &str) -> Result<Time, CliError> {
    let invalid = || {
        CliError::Config(format!(
            "Horário inválido em [notify.telegram] quiet_hours.{field}: '{raw}'. Use HH:MM entre 00:00 e 23:59."
        ))
    };
    let (h, m) = raw.trim().split_once(':').ok_or_else(invalid)?;
    if h.len() != 2 || m.len() != 2 || !h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit()) {
        return Err(invalid());
    }
    let hour: i8 = h.parse().map_err(|_| invalid())?;
    let minute: i8 = m.parse().map_err(|_| invalid())?;
    Time::new(hour, minute, 0, 0).map_err(|_| invalid())
}
