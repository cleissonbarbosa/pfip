use clap::{Args, Subcommand, ValueEnum};
use pfip_app::token::generate_token;
use pfip_app::{NewApiToken, StoreExt, TokenProfile};

use crate::commands::{load_config_or_default, now_utc_iso, open_encrypted_store};
use crate::error::CliError;
use crate::paths::PfipPaths;
use crate::secrets::{OWNER_ONLY_NOTE, write_owner_only_file};

/// CLI representation of [`pfip_app::TokenProfile`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum TokenProfileArg {
    #[value(name = "full")]
    Full,
    #[value(name = "unattended")]
    Unattended,
    #[value(name = "read_only")]
    ReadOnly,
}

impl From<TokenProfileArg> for TokenProfile {
    fn from(value: TokenProfileArg) -> Self {
        match value {
            TokenProfileArg::Full => Self::Full,
            TokenProfileArg::Unattended => Self::Unattended,
            TokenProfileArg::ReadOnly => Self::ReadOnly,
        }
    }
}

/// Arguments for `pfip token`.
#[derive(Debug, Clone, Args)]
pub struct TokenArgs {
    #[command(subcommand)]
    pub command: TokenCommand,
}

/// Subcommands under `pfip token`.
#[derive(Debug, Clone, Subcommand)]
pub enum TokenCommand {
    /// Cria um novo token de cliente e mostra o valor bruto uma única vez.
    Create {
        /// Nome do cliente (registrado como autor na trilha de auditoria).
        #[arg(long)]
        name: String,

        /// Perfil de permissão do token (`full`, `unattended`, `read_only`).
        #[arg(long, default_value = "full")]
        profile: TokenProfileArg,

        /// Grava o token gerado em `bridge.token`, para uso pela ponte `pfip mcp`.
        #[arg(long)]
        write_bridge: bool,
    },
    /// Lista os tokens cadastrados (nome, perfil, criação, último uso e revogação).
    List,
    /// Revoga imediatamente um token pelo nome.
    Revoke {
        /// Nome do token a revogar.
        #[arg(long)]
        name: String,
    },
}

/// Reserved token name identifying active web dashboard sessions (`docs/arquitetura/api-http.md`).
pub const RESERVED_DASHBOARD_TOKEN_NAME: &str = "dashboard";

/// Executes `pfip token`.
pub async fn execute(paths: &PfipPaths, args: TokenArgs) -> Result<(), CliError> {
    let _ = load_config_or_default(paths)?;

    match args.command {
        TokenCommand::Create {
            name,
            profile,
            write_bridge,
        } => {
            let trimmed_name = name.trim().to_string();
            if trimmed_name.is_empty() {
                return Err(CliError::InvalidArgument(
                    "O nome do token (`--name`) não pode ser vazio.".to_string(),
                ));
            }
            if trimmed_name.eq_ignore_ascii_case(RESERVED_DASHBOARD_TOKEN_NAME) {
                return Err(CliError::InvalidArgument(
                    "O nome 'dashboard' é reservado às sessões do dashboard. Use `pfip open` para abrir o dashboard ou escolha outro nome de token."
                        .to_string(),
                ));
            }

            let (store, _, _) = open_encrypted_store(paths)?;
            let (raw_token, token_hash) = generate_token();
            let profile: TokenProfile = profile.into();
            let created_at = now_utc_iso();

            let inserted = store
                .with_write(false, move |tx| {
                    tx.insert_api_token(&NewApiToken {
                        name: trimmed_name,
                        token_hash,
                        profile,
                        created_at,
                    })
                })
                .await?;

            if write_bridge {
                let bridge_path = paths.bridge_token_file();
                write_owner_only_file(&bridge_path, format!("{raw_token}\n").as_bytes())?;
                println!(
                    "Token gravado para a ponte stdio em {} ({OWNER_ONLY_NOTE}).",
                    bridge_path.display()
                );
            }

            println!(
                "Token criado para '{}' (perfil: {}).",
                inserted.name,
                inserted.profile.as_str()
            );
            println!("TOKEN (exibido uma única vez — guarde no cliente de IA):");
            println!("{raw_token}");

            Ok(())
        }
        TokenCommand::List => {
            let (store, _, _) = open_encrypted_store(paths)?;
            let tokens = store.with_read(|r| r.list_api_tokens()).await?;
            let now_iso = now_utc_iso();
            let dashboard_sessions = store
                .with_read(move |r| r.list_active_dashboard_sessions(&now_iso))
                .await?;

            if tokens.is_empty() && dashboard_sessions.is_empty() {
                println!("Nenhum token cadastrado. Crie um com `pfip token create --name <nome>`.");
                return Ok(());
            }

            println!("NOME\tPERFIL\tCRIADO_EM\tULTIMO_USO\tSITUACAO");
            for token in tokens {
                let last_used = token.last_used_at.as_deref().unwrap_or("-");
                let status = match token.revoked_at.as_deref() {
                    Some(ts) => format!("revogado ({ts})"),
                    None => "ativo".to_string(),
                };
                println!(
                    "{}\t{}\t{}\t{}\t{}",
                    token.name,
                    token.profile.as_str(),
                    token.created_at,
                    last_used,
                    status
                );
            }
            for session in dashboard_sessions {
                println!(
                    "{}\tdashboard\t{}\t{}\tativo (expira {})",
                    RESERVED_DASHBOARD_TOKEN_NAME,
                    session.created_at,
                    session.last_seen_at,
                    session.expires_at
                );
            }

            Ok(())
        }
        TokenCommand::Revoke { name } => {
            let trimmed_name = name.trim().to_string();
            if trimmed_name.is_empty() {
                return Err(CliError::InvalidArgument(
                    "Informe um nome de token válido com `--name`.".to_string(),
                ));
            }

            let (store, _, _) = open_encrypted_store(paths)?;
            let revoked_at = now_utc_iso();

            if trimmed_name.eq_ignore_ascii_case(RESERVED_DASHBOARD_TOKEN_NAME) {
                let revoked_ts = revoked_at.clone();
                let count = store
                    .with_write(false, move |tx| {
                        tx.revoke_all_dashboard_sessions(&revoked_ts)
                    })
                    .await?;
                println!("Sessões do dashboard revogadas ({count} encerrada(s)) em {revoked_at}.");
                return Ok(());
            }

            let revoked = store
                .with_write(false, move |tx| {
                    tx.revoke_api_token(&trimmed_name, &revoked_at)
                })
                .await?;

            println!(
                "Token '{}' revogado em {}.",
                revoked.name,
                revoked.revoked_at.as_deref().unwrap_or("-")
            );

            Ok(())
        }
    }
}
