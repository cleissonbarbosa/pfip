use std::path::PathBuf;

use thiserror::Error;

/// Errors returned by `pfip` CLI commands, formatted with user-facing Portuguese diagnostics.
#[derive(Debug, Error)]
pub enum CliError {
    #[error("Erro de configuração: {0}")]
    Config(String),

    #[error("Erro de entrada/saída: {0}")]
    Io(#[from] std::io::Error),

    #[error("Erro da aplicação: {0}")]
    App(#[from] pfip_app::AppError),

    #[error("Erro na ponte MCP: {0}")]
    Bridge(#[from] pfip_mcp::BridgeError),

    #[error("Erro no armazenamento de segredos: {0}")]
    Secret(String),

    #[error(
        "O serviço PFIP está em execução em 127.0.0.1:{port}. Pare o serviço antes de executar esta operação offline."
    )]
    ServiceRunning { port: u16 },

    #[error(
        "A porta {port} de 127.0.0.1 está em uso por outro programa, ou pelo PFIP de outro diretório. Pare-o ou troque `port` em `[server]`, no `config.toml`."
    )]
    PortInUse { port: u16 },

    #[error(
        "O serviço PFIP está em execução em 127.0.0.1:{port}, e as rotinas rodam nele. Use **Executar agora** em Sistema, no dashboard, ou a ferramenta `routine_run`."
    )]
    RoutineInService { port: u16 },

    #[error("Arquivo ausente: {path}. Execute `pfip init` primeiro.")]
    MissingFile { path: PathBuf },

    #[error("Argumento inválido: {0}")]
    InvalidArgument(String),

    #[error("Falha na verificação: {0}")]
    VerificationFailed(String),

    #[error("Conexão recusada: {0}")]
    Connection(String),
}

impl CliError {
    /// Formats a `toml::de::Error` into a user-facing Portuguese configuration error.
    ///
    /// Only the line, the column and the parser's message are shown, never the source line:
    /// a malformed line may hold a credential, such as a node URL with a key.
    pub fn from_toml_de(err: toml::de::Error, raw: &str) -> Self {
        let message = redact_quoted(err.message().trim());
        match err.span() {
            Some(span) => {
                let before = raw.get(..span.start).unwrap_or(raw);
                let line = before.matches('\n').count() + 1;
                let column = before
                    .rsplit('\n')
                    .next()
                    .map_or(0, |tail| tail.chars().count())
                    + 1;
                Self::Config(format!(
                    "Falha ao interpretar `config.toml` na linha {line}, coluna {column}: {message}"
                ))
            }
            None => Self::Config(format!("Falha ao interpretar `config.toml`: {message}")),
        }
    }
}

/// Replaces the content of every double-quoted string in a parser message by `…`: a type error
/// quotes the value it got, and that value may be a credential.
fn redact_quoted(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut chars = message.chars();
    while let Some(c) = chars.next() {
        out.push(c);
        if c != '"' {
            continue;
        }
        let mut escaped = false;
        for inner in chars.by_ref() {
            if escaped {
                escaped = false;
            } else if inner == '\\' {
                escaped = true;
            } else if inner == '"' {
                break;
            }
        }
        out.push_str("…\"");
    }
    out
}
