use clap::{Args, ValueEnum};

use crate::commands::load_config_or_default;
use crate::config::LISTEN_HOST;
use crate::error::CliError;
use crate::paths::PfipPaths;
use crate::secrets::OWNER_ONLY_NOTE;

/// Supported AI client targets for `pfip mcp-config`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum McpClientArg {
    #[value(name = "claude-code")]
    ClaudeCode,
    #[value(name = "claude-desktop")]
    ClaudeDesktop,
    #[value(name = "all")]
    All,
}

/// Arguments for `pfip mcp-config <client>`.
#[derive(Debug, Clone, Args)]
pub struct McpConfigArgs {
    /// Cliente de IA alvo (`claude-code`, `claude-desktop` ou `all`).
    pub client: McpClientArg,
}

/// Renders the ready-to-copy configuration snippet for `client` without modifying any file.
pub fn render_snippet(client: McpClientArg, port: u16) -> String {
    let claude_code = format!(
        "claude mcp add --transport http pfip http://{LISTEN_HOST}:{port}/mcp --header \"Authorization: Bearer <token>\""
    );
    let claude_desktop = r#"{
  "mcpServers": {
    "pfip": {
      "command": "pfip",
      "args": ["mcp"]
    }
  }
}"#;

    match client {
        McpClientArg::ClaudeCode => format!("{claude_code}\n"),
        McpClientArg::ClaudeDesktop => format!("{claude_desktop}\n"),
        McpClientArg::All => format!(
            "# Claude Code (Streamable HTTP):\n{claude_code}\n\n# Claude Desktop (ponte stdio — exige `bridge.token`, {OWNER_ONLY_NOTE}):\n{claude_desktop}\n"
        ),
    }
}

/// Executes `pfip mcp-config`.
pub async fn execute(paths: &PfipPaths, args: McpConfigArgs) -> Result<(), CliError> {
    let config = load_config_or_default(paths)?;
    print!("{}", render_snippet(args.client, config.server.port));
    Ok(())
}
