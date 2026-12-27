use std::fs;
use std::path::PathBuf;

use clap::Args;
use pfip_mcp::{BridgeConfig, run_stdio_bridge};

use crate::commands::load_config_or_default;
use crate::error::CliError;
use crate::paths::PfipPaths;
use crate::secrets::is_owner_only_permissions;

/// Arguments for `pfip mcp` (stdio <-> HTTP bridge).
#[derive(Debug, Clone, Default, Args)]
pub struct McpArgs {
    /// Arquivo de credencial da ponte. Por padrão, usa `bridge.token` do PFIP.
    #[arg(long, value_name = "CAMINHO")]
    pub token_file: Option<PathBuf>,
}

/// Executes `pfip mcp`.
pub async fn execute(paths: &PfipPaths, args: McpArgs) -> Result<(), CliError> {
    let config = load_config_or_default(paths)?;
    let setup_hint = if args.token_file.is_some() {
        "Verifique o arquivo indicado em `--token-file`."
    } else {
        "Gere um token com `pfip token create --name claude-desktop --write-bridge`."
    };
    let bridge_path = args.token_file.unwrap_or_else(|| paths.bridge_token_file());
    if !bridge_path.is_file() {
        return Err(CliError::Config(format!(
            "Arquivo de token da ponte não encontrado em {}. {setup_hint}",
            bridge_path.display()
        )));
    }

    if !is_owner_only_permissions(&bridge_path)? {
        return Err(CliError::Secret(format!(
            "O arquivo {} tem permissões amplas demais. Restrinja-o para somente leitura/escrita do usuário (`chmod 600 {}`).",
            bridge_path.display(),
            bridge_path.display()
        )));
    }

    let raw_token = fs::read_to_string(&bridge_path)?.trim().to_string();
    if raw_token.is_empty() {
        return Err(CliError::Config(format!(
            "O arquivo {} está vazio. {setup_hint}",
            bridge_path.display()
        )));
    }

    let bridge_config = BridgeConfig::for_local_port(config.server.port, raw_token);
    run_stdio_bridge(&bridge_config).await?;
    Ok(())
}
