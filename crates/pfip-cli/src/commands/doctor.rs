use std::str::FromStr;

use clap::Args;
use jiff::Timestamp;
use pfip_app::connections::COINBASE_PERMISSIONS_SETTING;
use pfip_app::pluggy_sync::{ItemState, secret_registered_on, stored_item_states};
use pfip_app::{Clock, StoreExt, SystemClock};
use pfip_store::{CURRENT_SCHEMA_VERSION, FerrousStore};
use serde_json::Value;

use crate::commands::backup::SETTING_LAST_BACKUP_VERIFY_AT;
use crate::commands::key::SETTING_KEY_SAVED_AT;
use crate::config::PfipConfig;
use crate::error::CliError;
use crate::paths::PfipPaths;
use crate::secrets::{
    KeyBackend, SECRET_ALCHEMY, SECRET_COINBASE_KEY_NAME, SECRET_COINBASE_PRIVATE_KEY,
    SECRET_PLUGGY_CLIENT_ID, SECRET_PLUGGY_CLIENT_SECRET, has_named_secret,
    is_owner_only_permissions, resolve_key_storage,
};
use crate::service::{ServiceState, service_state};

const BACKUP_VERIFY_MAX_AGE_DAYS: i64 = 90;
const BACKUP_MAX_AGE_DAYS: i64 = 2;

/// Status level reported for an individual `pfip doctor` check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckStatus {
    Ok,
    /// Something optional that is not set up; counts as neither a warning nor a failure.
    Info,
    Warn,
    Fail,
}

impl CheckStatus {
    fn label(self) -> &'static str {
        match self {
            Self::Ok => "OK",
            Self::Info => "INFO",
            Self::Warn => "AVISO",
            Self::Fail => "FALHA",
        }
    }
}

/// Single diagnostic finding produced by `pfip doctor` (never contains financial values).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctorCheck {
    pub name: String,
    pub status: CheckStatus,
    pub message: String,
}

impl DoctorCheck {
    fn ok(name: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            status: CheckStatus::Ok,
            message: message.into(),
        }
    }

    fn info(name: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            status: CheckStatus::Info,
            message: message.into(),
        }
    }

    fn warn(name: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            status: CheckStatus::Warn,
            message: message.into(),
        }
    }

    fn fail(name: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            status: CheckStatus::Fail,
            message: message.into(),
        }
    }
}

/// Arguments for `pfip doctor`.
#[derive(Debug, Clone, Args)]
pub struct DoctorArgs {
    /// Reconstrói todas as tabelas derivadas (`position`, `holding`, `lot`) a partir dos lançamentos.
    #[arg(long)]
    pub rebuild: bool,

    /// Ensaia migrações pendentes numa cópia isolada sem tocar no banco principal.
    #[arg(long)]
    pub rehearse_migration: bool,
}

/// Executes `pfip doctor`.
///
/// Output strictly NEVER includes financial values, quantities, or asset tickers.
pub async fn execute(paths: &PfipPaths, args: DoctorArgs) -> Result<(), CliError> {
    // Strictly parse config.toml first so typos/unknown keys fail immediately.
    let config_path = paths.config_file();
    let config = if config_path.exists() {
        PfipConfig::load_from_file(&config_path)?
    } else {
        PfipConfig::default()
    };

    let mut checks: Vec<DoctorCheck> = Vec::new();
    let now = SystemClock.now_utc();

    // 1. Service health
    let port = config.server.port;
    checks.push(match service_state(paths, port).await? {
        ServiceState::Running => DoctorCheck::ok(
            "servico",
            format!("Serviço respondendo em 127.0.0.1:{port}."),
        ),
        ServiceState::Unresponsive => DoctorCheck::warn(
            "servico",
            format!(
                "Serviço em execução neste diretório, sem resposta em 127.0.0.1:{port}. Ele pode estar iniciando, ou a porta mudou no `config.toml` depois da partida."
            ),
        ),
        ServiceState::Stopped => DoctorCheck::warn(
            "servico",
            format!("Serviço parado em 127.0.0.1:{port}. Inicie com `pfip serve`."),
        ),
        ServiceState::PortTaken => DoctorCheck::warn(
            "servico",
            format!(
                "Serviço parado, e a porta {port} está em uso por outro programa, ou pelo PFIP de outro diretório. Troque `port` em `[server]`, no `config.toml`, ou pare o outro."
            ),
        ),
    });

    // 2. Key storage & availability
    let storage = resolve_key_storage(paths)?;
    let backend = storage.backend();
    let loaded_key = match storage.load_db_key() {
        Ok(Some(key)) => {
            match backend {
                KeyBackend::SystemKeyring => checks.push(DoctorCheck::ok(
                    "chave",
                    "Chave do banco acessível no armazenamento de segredos do sistema.",
                )),
                KeyBackend::FileFallback => checks.push(DoctorCheck::warn(
                    "chave",
                    "Chave do banco armazenada em arquivo fallback (proteção menor que o cofre do sistema).",
                )),
            }
            Some(key)
        }
        Ok(None) => {
            checks.push(DoctorCheck::fail(
                "chave",
                "Chave do banco ausente. Execute `pfip init` ou `pfip init --restore`.",
            ));
            None
        }
        Err(err) => {
            checks.push(DoctorCheck::fail(
                "chave",
                format!("Armazenamento de segredos indisponível: {err}"),
            ));
            None
        }
    };

    // 3. File permissions (`0600` on Unix)
    let mut insecure_files: Vec<String> = Vec::new();
    let mut sensitive_paths = vec![
        paths.config_file(),
        paths.bridge_token_file(),
        paths.key_fallback_file(),
    ];
    if let Ok(entries) = std::fs::read_dir(paths.secrets_dir()) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() {
                sensitive_paths.push(path);
            }
        }
    }
    for sensitive in sensitive_paths {
        if sensitive.exists() && !is_owner_only_permissions(&sensitive)? {
            insecure_files.push(sensitive.display().to_string());
        }
    }
    if cfg!(not(unix)) {
        checks.push(DoctorCheck::info(
            "permissoes",
            format!(
                "Permissões de arquivos não conferidas neste sistema: os arquivos herdam as da pasta {}.",
                paths.config_dir.display()
            ),
        ));
    } else if insecure_files.is_empty() {
        checks.push(DoctorCheck::ok(
            "permissoes",
            "Permissões de arquivos sensíveis restritas ao usuário (0600).",
        ));
    } else {
        checks.push(DoctorCheck::warn(
            "permissoes",
            format!(
                "Arquivos legíveis por outros usuários (ajuste para chmod 600): {}",
                insecure_files.join(", ")
            ),
        ));
    }

    // 3b. Read-only connections (Phase 8): presence only, never a secret or an address.
    let coinbase_configured = has_named_secret(paths, SECRET_COINBASE_KEY_NAME)
        && has_named_secret(paths, SECRET_COINBASE_PRIVATE_KEY);
    let pluggy_configured = has_named_secret(paths, SECRET_PLUGGY_CLIENT_ID)
        && has_named_secret(paths, SECRET_PLUGGY_CLIENT_SECRET);
    checks.extend(connection_checks(paths, &config));

    // 4-7. Database checks (when key & db file are available)
    let db_path = paths.db_file();
    if let Some(key) = loaded_key
        && db_path.exists()
    {
        match FerrousStore::open_encrypted(&db_path, key) {
            Ok(store) => {
                if args.rebuild {
                    let rebuilt = store.rebuild_derived()?;
                    checks.push(DoctorCheck::ok(
                        "reconstrucao",
                        format!(
                            "Tabelas derivadas reconstruídas ({} posições, {} custódias, {} lotes).",
                            rebuilt.positions.len(),
                            rebuilt.holdings.len(),
                            rebuilt.lots.len()
                        ),
                    ));
                }

                if args.rehearse_migration {
                    let rehearsal = store.rehearse_migrations()?;
                    if rehearsal.integrity_ok && rehearsal.foreign_key_violations == 0 {
                        checks.push(DoctorCheck::ok(
                            "ensaio_migracao",
                            format!(
                                "Ensaio de migração em cópia isolada concluído (v{} -> v{}, integridade OK).",
                                rehearsal.from_version, rehearsal.to_version
                            ),
                        ));
                    } else {
                        checks.push(DoctorCheck::fail(
                            "ensaio_migracao",
                            format!(
                                "Ensaio de migração falhou (integridade={}, violacoes_fk={}).",
                                rehearsal.integrity_ok, rehearsal.foreign_key_violations
                            ),
                        ));
                    }
                }

                // DB integrity & derived coherence
                let integrity = store.check_integrity()?;
                if integrity.integrity_ok && integrity.foreign_key_violations == 0 {
                    checks.push(DoctorCheck::ok(
                        "integridade",
                        format!(
                            "Integridade física e referencial do banco OK ({} páginas).",
                            integrity.physical_total_pages
                        ),
                    ));
                } else {
                    checks.push(DoctorCheck::fail(
                        "integridade",
                        format!(
                            "Falha de integridade do banco (integridade={}, violacoes_fk={}).",
                            integrity.integrity_ok, integrity.foreign_key_violations
                        ),
                    ));
                }

                if integrity.derived_consistent {
                    checks.push(DoctorCheck::ok(
                        "derivados",
                        "Tabelas derivadas coerentes com os lançamentos de origem.",
                    ));
                } else {
                    checks.push(DoctorCheck::fail(
                        "derivados",
                        "Divergência entre lançamentos e tabelas derivadas. Execute `pfip doctor --rebuild`.",
                    ));
                }

                // Schema version
                let version = store.schema_version()?;
                if version == CURRENT_SCHEMA_VERSION {
                    checks.push(DoctorCheck::ok(
                        "esquema",
                        format!("Esquema atualizado na versão v{version}."),
                    ));
                } else if version < CURRENT_SCHEMA_VERSION {
                    checks.push(DoctorCheck::warn(
                        "esquema",
                        format!(
                            "Migração pendente: banco na v{version}, binário espera v{CURRENT_SCHEMA_VERSION}."
                        ),
                    ));
                } else {
                    checks.push(DoctorCheck::fail(
                        "esquema",
                        format!(
                            "Banco em versão v{version} mais nova que este binário (v{CURRENT_SCHEMA_VERSION})."
                        ),
                    ));
                }

                // Key saved confirmation setting
                let key_saved = store
                    .with_read(|r| r.get_setting(SETTING_KEY_SAVED_AT))
                    .await?;
                if let Some(record) = key_saved {
                    checks.push(DoctorCheck::ok(
                        "chave_guardada",
                        format!(
                            "Cópia offline da chave confirmada em {}.",
                            record.updated_at
                        ),
                    ));
                } else {
                    checks.push(DoctorCheck::warn(
                        "chave_guardada",
                        "Chave ainda não confirmada como guardada fora da máquina. Execute `pfip key export --confirm-saved`.",
                    ));
                }

                // Coinbase key permissions, as last confirmed by Coinbase
                if coinbase_configured {
                    let permissions = store
                        .with_read(|r| r.get_setting(COINBASE_PERMISSIONS_SETTING))
                        .await?;
                    if let Some(record) = permissions {
                        checks.push(coinbase_permissions_check(
                            &record.value,
                            &record.updated_at,
                        ));
                    }
                }

                // Meu Pluggy (Phase 9): the age of the secret and the items of the last run.
                if pluggy_configured {
                    let (registered_on, states) = store
                        .with_read(|r| Ok((secret_registered_on(r)?, stored_item_states(r)?)))
                        .await?;
                    let today = SystemClock.today_sao_paulo();
                    checks.push(pluggy_secret_check(registered_on, today));
                    if !states.is_empty() {
                        checks.push(pluggy_items_check(&states));
                    }
                }

                // Last backup verify setting
                let last_verify = store
                    .with_read(|r| r.get_setting(SETTING_LAST_BACKUP_VERIFY_AT))
                    .await?;
                match last_verify {
                    Some(record) => {
                        let verified_str =
                            record.value.as_str().unwrap_or(record.updated_at.as_str());
                        if let Some(age_days) = age_in_days(verified_str, now) {
                            if age_days <= BACKUP_VERIFY_MAX_AGE_DAYS {
                                checks.push(DoctorCheck::ok(
                                    "teste_restauracao",
                                    format!(
                                        "Último `pfip backup verify` executado há {age_days} dia(s) ({verified_str})."
                                    ),
                                ));
                            } else {
                                checks.push(DoctorCheck::warn(
                                    "teste_restauracao",
                                    format!(
                                        "Último `pfip backup verify` tem {age_days} dias (limite: {BACKUP_VERIFY_MAX_AGE_DAYS}). Execute `pfip backup verify`."
                                    ),
                                ));
                            }
                        } else {
                            checks.push(DoctorCheck::warn(
                                "teste_restauracao",
                                "Data do último `pfip backup verify` inválida; execute novamente.",
                            ));
                        }
                    }
                    None => {
                        checks.push(DoctorCheck::warn(
                            "teste_restauracao",
                            "Nenhum teste de restauração registrado. Execute `pfip backup verify`.",
                        ));
                    }
                }
            }
            Err(err) => {
                checks.push(DoctorCheck::fail(
                    "banco",
                    format!("Falha ao abrir banco criptografado: {err}"),
                ));
            }
        }
    } else if !db_path.exists() {
        checks.push(DoctorCheck::fail(
            "banco",
            format!(
                "Arquivo do banco não encontrado em {}. Execute `pfip init`.",
                db_path.display()
            ),
        ));
    }

    // 8. Last backup
    match FerrousStore::list_backups(paths.backups_dir()) {
        Ok(backups) => match backups.first() {
            Some(latest) => {
                if let Some(age_days) = age_in_days(&latest.manifest.created_at, now)
                    && age_days <= BACKUP_MAX_AGE_DAYS
                {
                    checks.push(DoctorCheck::ok(
                        "backup",
                        format!(
                            "Último backup recente: {} ({}).",
                            latest.manifest.filename, latest.manifest.created_at
                        ),
                    ));
                } else {
                    checks.push(DoctorCheck::warn(
                        "backup",
                        format!(
                            "Último backup atrasado: {} ({}). Execute `pfip backup now`.",
                            latest.manifest.filename, latest.manifest.created_at
                        ),
                    ));
                }
            }
            None => {
                checks.push(DoctorCheck::warn(
                    "backup",
                    "Nenhum backup encontrado. Execute `pfip backup now`.",
                ));
            }
        },
        Err(err) => {
            checks.push(DoctorCheck::warn(
                "backup",
                format!("Não foi possível inspecionar backups: {err}"),
            ));
        }
    }

    // 9. Off-machine backup copy (`extra_dir`)
    if config.backup.extra_dir.trim().is_empty() {
        checks.push(DoctorCheck::warn(
            "copia_fora_da_maquina",
            "`backup.extra_dir` está vazio; configure uma cópia fora da máquina em `config.toml`.",
        ));
    } else {
        let extra = std::path::Path::new(config.backup.extra_dir.trim());
        if extra.exists() {
            checks.push(DoctorCheck::ok(
                "copia_fora_da_maquina",
                format!("`backup.extra_dir` configurado em {}.", extra.display()),
            ));
        } else {
            checks.push(DoctorCheck::warn(
                "copia_fora_da_maquina",
                format!(
                    "`backup.extra_dir` aponta para diretório inexistente: {}.",
                    extra.display()
                ),
            ));
        }
    }

    // 10. System clock & timezone
    let system_tz = jiff::tz::TimeZone::system();
    let system_tz_name = system_tz.iana_name().unwrap_or("desconhecido");
    if system_tz_name == config.locale.timezone {
        checks.push(DoctorCheck::ok(
            "fuso_horario",
            format!("Fuso do sistema coincide com o configurado ({system_tz_name})."),
        ));
    } else {
        checks.push(DoctorCheck::warn(
            "fuso_horario",
            format!(
                "Fuso do sistema ({system_tz_name}) difere do configurado em `config.toml` ({}).",
                config.locale.timezone
            ),
        ));
    }

    // Print human-readable diagnostic report (zero financial data!)
    println!("Diagnóstico PFIP (sem valores financeiros):");
    let mut fail_count = 0usize;
    let mut warn_count = 0usize;
    for check in &checks {
        match check.status {
            CheckStatus::Ok | CheckStatus::Info => {}
            CheckStatus::Warn => warn_count += 1,
            CheckStatus::Fail => fail_count += 1,
        }
        println!(
            "[{}] {}: {}",
            check.status.label(),
            check.name,
            check.message
        );
    }
    println!("Resumo: {} falha(s), {} aviso(s).", fail_count, warn_count);

    if fail_count > 0 {
        return Err(CliError::VerificationFailed(format!(
            "O diagnóstico encontrou {fail_count} falha(s)."
        )));
    }

    Ok(())
}

/// Whether each connection is configured: the Alchemy key, the Coinbase key and the
/// `[connections.rpc]` nodes, these by network only. Never a value, a URL or an address.
fn connection_checks(paths: &PfipPaths, config: &PfipConfig) -> Vec<DoctorCheck> {
    let mut checks = Vec::new();
    if has_named_secret(paths, SECRET_ALCHEMY) {
        checks.push(DoctorCheck::ok(
            "conexao_alchemy",
            "Chave do Alchemy configurada (redes EVM e Solana da carteira).",
        ));
    } else {
        checks.push(DoctorCheck::info(
            "conexao_alchemy",
            "Chave do Alchemy não configurada: as redes EVM e a Solana só são lidas por um nó em [connections.rpc]. Guarde-a com `pfip secret set alchemy`.",
        ));
    }

    match (
        has_named_secret(paths, SECRET_COINBASE_KEY_NAME),
        has_named_secret(paths, SECRET_COINBASE_PRIVATE_KEY),
    ) {
        (true, true) => checks.push(DoctorCheck::ok(
            "conexao_coinbase",
            "Chave da Coinbase configurada.",
        )),
        (false, false) => checks.push(DoctorCheck::info(
            "conexao_coinbase",
            "Chave da Coinbase não configurada. Guarde uma chave só de leitura com `pfip connect coinbase`.",
        )),
        _ => checks.push(DoctorCheck::warn(
            "conexao_coinbase",
            "Chave da Coinbase incompleta: falta o nome ou a chave privada. Execute `pfip connect coinbase --remove` e depois `pfip connect coinbase`.",
        )),
    }

    match (
        has_named_secret(paths, SECRET_PLUGGY_CLIENT_ID),
        has_named_secret(paths, SECRET_PLUGGY_CLIENT_SECRET),
    ) {
        (true, true) => checks.push(DoctorCheck::ok(
            "conexao_pluggy",
            "Credencial do Meu Pluggy configurada (Open Finance).",
        )),
        (false, false) => checks.push(DoctorCheck::info(
            "conexao_pluggy",
            "Credencial do Meu Pluggy não configurada. Para o Open Finance, guarde-a com `pfip connect pluggy`.",
        )),
        _ => checks.push(DoctorCheck::warn(
            "conexao_pluggy",
            "Credencial do Meu Pluggy incompleta: falta o identificador ou o segredo do cliente. Execute `pfip connect pluggy --remove` e depois `pfip connect pluggy`.",
        )),
    }

    match config.connections.rpc_overrides() {
        Ok(overrides) if overrides.is_empty() => checks.push(DoctorCheck::info(
            "conexao_rpc",
            "Nenhum nó próprio em [connections.rpc]; cada rede usa o provedor padrão.",
        )),
        Ok(overrides) => checks.push(DoctorCheck::ok(
            "conexao_rpc",
            format!(
                "Nó próprio configurado em [connections.rpc] para: {}.",
                overrides
                    .keys()
                    .map(|n| n.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        )),
        Err(err) => checks.push(DoctorCheck::fail("conexao_rpc", err.to_string())),
    }
    checks
}

/// The age of the Meu Pluggy client secret, which lasts 180 days (phase 9, section 2.1).
fn pluggy_secret_check(
    registered_on: Option<jiff::civil::Date>,
    today: jiff::civil::Date,
) -> DoctorCheck {
    let Some(registered_on) = registered_on else {
        return DoctorCheck::warn(
            "segredo_pluggy",
            "A data do cadastro da credencial do Meu Pluggy não está registrada. Rode `pfip connect pluggy` de novo para registrá-la.",
        );
    };
    let days = today
        .since(registered_on)
        .map(|span| i64::from(span.get_days()))
        .unwrap_or(0);
    if days >= pfip_domain::SECRET_WARNING_DAYS {
        DoctorCheck::warn(
            "segredo_pluggy",
            format!(
                "O segredo do Meu Pluggy foi cadastrado em {registered_on}, há {days} dia(s), e vale 180. Gere outro no painel da Pluggy e rode `pfip connect pluggy`."
            ),
        )
    } else {
        DoctorCheck::ok(
            "segredo_pluggy",
            format!(
                "Segredo do Meu Pluggy cadastrado em {registered_on}, há {days} dia(s); vale 180."
            ),
        )
    }
}

/// The items of the last `pluggy_sync`, by outcome. Never an item id.
fn pluggy_items_check(states: &std::collections::BTreeMap<i64, ItemState>) -> DoctorCheck {
    let mut counts: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for state in states.values() {
        *counts.entry(state.outcome.as_str()).or_insert(0) += 1;
    }
    let text = counts
        .iter()
        .map(|(k, v)| format!("{k} = {v}"))
        .collect::<Vec<_>>()
        .join(", ");
    if counts.keys().all(|k| *k == "read") {
        DoctorCheck::ok(
            "itens_pluggy",
            format!("Itens do Meu Pluggy na última execução de `pluggy_sync`: {text}."),
        )
    } else {
        DoctorCheck::warn(
            "itens_pluggy",
            format!(
                "Itens do Meu Pluggy na última execução de `pluggy_sync`: {text}. Veja `pfip connect status` e os alertas `connection_attention`."
            ),
        )
    }
}

/// The permissions Coinbase confirmed at the last check (`coinbase_key_permissions`).
fn coinbase_permissions_check(value: &Value, updated_at: &str) -> DoctorCheck {
    let flag = |key: &str| value.get(key).and_then(Value::as_bool);
    let checked_at = value
        .get("checked_at")
        .and_then(Value::as_str)
        .unwrap_or(updated_at);
    if flag("can_view") == Some(true)
        && flag("can_trade") == Some(false)
        && flag("can_transfer") == Some(false)
    {
        DoctorCheck::ok(
            "permissoes_coinbase",
            format!("Chave da Coinbase conferida em {checked_at}: só leitura."),
        )
    } else {
        DoctorCheck::warn(
            "permissoes_coinbase",
            format!(
                "A conferência de {checked_at} não achou uma chave só de leitura. Apague-a com `pfip connect coinbase --remove` e guarde uma só com a permissão View."
            ),
        )
    }
}

fn age_in_days(iso_timestamp: &str, now: Timestamp) -> Option<i64> {
    let parsed = Timestamp::from_str(iso_timestamp).ok()?;
    let secs = now.duration_since(parsed).as_secs();
    if secs < 0 {
        Some(0)
    } else {
        Some(secs / 86_400)
    }
}
