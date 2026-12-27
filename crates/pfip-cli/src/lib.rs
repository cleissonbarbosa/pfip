#![deny(clippy::float_arithmetic)]
#![deny(clippy::float_cmp)]

//! PFIP command-line interface binary (`pfip`) and reusable operational primitives.

pub mod commands;
pub mod config;
pub mod error;
pub mod logging;
pub mod paths;
pub mod secrets;
pub mod seed;
pub mod service;

use std::ffi::OsString;

use clap::{Parser, Subcommand};

pub use config::{LISTEN_HOST, PfipConfig};
pub use error::CliError;
pub use logging::{LOG_RETENTION_DAYS, LogGuard};
pub use paths::{ENV_PFIP_HOME, PfipPaths};
pub use secrets::{
    CliSecrets, ENV_KEY_BACKEND, FileKeyStorage, KeyBackend, KeyStorage, SecretValue,
    SystemKeyringStorage,
};
pub use seed::{DEMO_PORTFOLIO_JSON, DemoPortfolio, SeedSummary};

/// Top-level `pfip` CLI definition.
#[derive(Debug, Clone, Parser)]
#[command(
    name = "pfip",
    version,
    about = "PFIP — Plataforma Pessoal de Inteligência Financeira",
    propagate_version = true
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

/// CLI subcommands documented in `docs/arquitetura/operacao.md`.
#[derive(Debug, Clone, Subcommand)]
pub enum Command {
    /// Cria configuração, chave de criptografia e banco inicial.
    Init(commands::init::InitArgs),

    /// Inicia o serviço local (MCP, API HTTP, dashboard e agendador em `127.0.0.1`).
    Serve(commands::serve::ServeArgs),

    /// Abre o dashboard web no navegador já autenticado com código de uso único.
    Open(commands::open::OpenArgs),

    #[cfg(target_os = "linux")]
    #[command(hide = true)]
    DesktopInfo,

    /// Ponte de stdio para clientes MCP que iniciam servidores locais (ex.: Claude Desktop).
    Mcp(commands::mcp::McpArgs),

    /// Imprime a configuração pronta para copiar para um cliente de IA sem alterar arquivos.
    #[command(name = "mcp-config")]
    McpConfig(commands::mcp_config::McpConfigArgs),

    /// Gerencia tokens de autenticação de clientes de IA e sessões do dashboard.
    Token(commands::token::TokenArgs),

    /// Grava segredos de serviços externos (chaves de dados de mercado, do Telegram e do Alchemy).
    Secret(commands::secret::SecretArgs),

    /// Conexões só de leitura: guarda a chave da Coinbase depois de conferir as permissões, apaga-a, ou mostra a situação.
    Connect(commands::connect::ConnectArgs),

    /// Gerencia a chave de criptografia do banco de dados.
    Key(commands::key::KeyArgs),

    /// Registra um documento original e, quando reconhecido, cria lote em conferência (nunca confirma).
    Import(commands::import::ImportArgs),

    /// Cria, lista e verifica backups criptografados do banco.
    Backup(commands::backup::BackupArgs),

    /// Restaura um backup do banco (exige o serviço parado).
    Restore(commands::restore::RestoreArgs),

    /// Lista e restaura pontos de restauração do banco.
    #[command(name = "restore-point")]
    RestorePoint(commands::restore_point::RestorePointArgs),

    /// Testa o envio de avisos pelo Telegram.
    Notify(commands::notify::NotifyArgs),

    /// Lista e executa as rotinas determinísticas.
    Routine(commands::routine::RoutineArgs),

    /// Exportação lógica em arquivos JSONL (texto claro temporário).
    Export(commands::export::ExportArgs),

    /// Executa o diagnóstico completo da instalação (sem expor valores financeiros).
    Doctor(commands::doctor::DoctorArgs),

    /// Ferramentas de desenvolvimento e demonstração.
    Dev(commands::dev::DevArgs),
}

/// Parses CLI arguments from the process environment and executes the selected subcommand.
pub async fn run_from_env() -> Result<(), CliError> {
    let cli = Cli::parse();
    let paths = PfipPaths::resolve()?;
    run_with_paths(cli, &paths).await
}

/// Parses an explicit argument iterator and executes the selected subcommand using resolved paths.
pub async fn run<I, T>(args: I) -> Result<(), CliError>
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let cli =
        Cli::try_parse_from(args).map_err(|err| CliError::InvalidArgument(err.to_string()))?;
    let paths = PfipPaths::resolve()?;
    run_with_paths(cli, &paths).await
}

/// Executes a parsed [`Cli`] command against an explicit [`PfipPaths`] layout.
pub async fn run_with_paths(cli: Cli, paths: &PfipPaths) -> Result<(), CliError> {
    match cli.command {
        Command::Init(args) => commands::init::execute(paths, args).await,
        Command::Serve(args) => commands::serve::execute(paths, args).await,
        Command::Open(args) => commands::open::execute(paths, args).await,
        #[cfg(target_os = "linux")]
        Command::DesktopInfo => commands::desktop::execute(paths).await,
        Command::Mcp(args) => commands::mcp::execute(paths, args).await,
        Command::McpConfig(args) => commands::mcp_config::execute(paths, args).await,
        Command::Token(args) => commands::token::execute(paths, args).await,
        Command::Secret(args) => commands::secret::execute(paths, args).await,
        Command::Connect(args) => commands::connect::execute(paths, args).await,
        Command::Key(args) => commands::key::execute(paths, args).await,
        Command::Import(args) => commands::import::execute(paths, args).await,
        Command::Backup(args) => commands::backup::execute(paths, args).await,
        Command::Restore(args) => commands::restore::execute(paths, args).await,
        Command::RestorePoint(args) => commands::restore_point::execute(paths, args).await,
        Command::Notify(args) => commands::notify::execute(paths, args).await,
        Command::Routine(args) => commands::routine::execute(paths, args).await,
        Command::Export(args) => commands::export::execute(paths, args).await,
        Command::Doctor(args) => commands::doctor::execute(paths, args).await,
        Command::Dev(args) => commands::dev::execute(paths, args).await,
    }
}
