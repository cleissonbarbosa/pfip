//! `stdio <-> HTTP` bridge powering the `pfip mcp` CLI subcommand.
//!
//! Reads newline-delimited JSON-RPC messages from an async reader (stdin), forwards them over
//! Streamable HTTP to the running local `pfip serve` daemon with Bearer authentication, and
//! writes responses to an async writer (stdout).

use reqwest::StatusCode;
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use serde_json::Value;
use thiserror::Error;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};

const HEADER_MCP_PROTOCOL_VERSION: &str = "MCP-Protocol-Version";
const HEADER_MCP_METHOD: &str = "Mcp-Method";
const HEADER_MCP_NAME: &str = "Mcp-Name";
const PROTOCOL_STANDARD_HEADERS_MIN: &str = "2026-07-28";

/// Configuration for the `stdio <-> HTTP` MCP bridge. `Debug` hides the bearer token.
#[derive(Clone, PartialEq, Eq)]
pub struct BridgeConfig {
    /// Target MCP Streamable HTTP endpoint (e.g., `"http://127.0.0.1:7341/mcp"`).
    pub endpoint_url: String,
    /// Raw Bearer token read from the user-only bridge token file.
    pub bearer_token: String,
}

impl BridgeConfig {
    /// Creates a new bridge configuration for an explicit endpoint URL and Bearer token.
    pub fn new(endpoint_url: impl Into<String>, bearer_token: impl Into<String>) -> Self {
        Self {
            endpoint_url: endpoint_url.into(),
            bearer_token: bearer_token.into(),
        }
    }

    /// Creates a bridge configuration targeting `http://127.0.0.1:<port>/mcp`.
    pub fn for_local_port(port: u16, bearer_token: impl Into<String>) -> Self {
        Self::new(format!("http://127.0.0.1:{port}/mcp"), bearer_token)
    }
}

impl std::fmt::Debug for BridgeConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BridgeConfig")
            .field("endpoint_url", &self.endpoint_url)
            .field("bearer_token", &"[REDACTED]")
            .finish()
    }
}

/// Errors produced by the `stdio <-> HTTP` bridge, with user-facing Portuguese diagnostics.
#[derive(Debug, Error)]
pub enum BridgeError {
    #[error(
        "Serviço PFIP indisponível em {endpoint}. Inicie o serviço com `pfip serve` antes de conectar pela ponte `pfip mcp`. Detalhe: {detail}"
    )]
    ServiceUnreachable { endpoint: String, detail: String },

    #[error(
        "Autenticação recusada pelo serviço PFIP (HTTP 401). Verifique o token configurado em `bridge.token` ou gere um novo com `pfip token create`."
    )]
    Unauthorized,

    #[error("Erro HTTP {status} ao comunicar com o serviço PFIP: {detail}")]
    HttpStatus { status: u16, detail: String },

    #[error("Erro de entrada/saída na ponte stdio do MCP: {0}")]
    Io(#[from] std::io::Error),
}

/// Extracts `MCP-Protocol-Version` and SEP-2243 standard routing headers (`Mcp-Method`,
/// `Mcp-Name`) when explicitly carried by a 2026-07-28 per-request `_meta` block or an
/// `initialize` request, ensuring header/body parity required by `rmcp`.
fn extract_mcp_headers(raw_json: &str) -> Vec<(&'static str, String)> {
    let Ok(parsed) = serde_json::from_str::<Value>(raw_json) else {
        return Vec::new();
    };
    let method = parsed.get("method").and_then(Value::as_str);

    let protocol_version = parsed
        .pointer("/params/_meta/io.modelcontextprotocol~1protocolVersion")
        .and_then(Value::as_str)
        .or_else(|| {
            if method == Some("initialize") {
                parsed
                    .pointer("/params/protocolVersion")
                    .and_then(Value::as_str)
            } else {
                None
            }
        });

    let Some(version) = protocol_version else {
        return Vec::new();
    };

    let mut headers = vec![(HEADER_MCP_PROTOCOL_VERSION, version.to_string())];

    if version >= PROTOCOL_STANDARD_HEADERS_MIN
        && let Some(method_name) = method
    {
        headers.push((HEADER_MCP_METHOD, method_name.to_string()));
        let mcp_name = match method_name {
            "tools/call" | "prompts/get" => parsed.pointer("/params/name").and_then(Value::as_str),
            "resources/read" | "resources/subscribe" | "resources/unsubscribe" => {
                parsed.pointer("/params/uri").and_then(Value::as_str)
            }
            "tasks/get" | "tasks/update" | "tasks/cancel" => {
                parsed.pointer("/params/taskId").and_then(Value::as_str)
            }
            _ => None,
        };
        if let Some(name) = mcp_name {
            headers.push((HEADER_MCP_NAME, name.to_string()));
        }
    }

    headers
}

fn compact_json_line(payload: &str) -> String {
    let trimmed = payload.trim();
    match serde_json::from_str::<Value>(trimmed) {
        Ok(val) => serde_json::to_string(&val).unwrap_or_else(|_| trimmed.replace('\n', " ")),
        Err(_) => trimmed.replace('\n', " "),
    }
}

fn extract_sse_data_messages(sse_body: &str) -> Vec<String> {
    let mut messages = Vec::new();
    let mut current_data = Vec::new();

    for raw_line in sse_body.lines() {
        let line = raw_line.trim_end_matches('\r');
        if line.is_empty() {
            if !current_data.is_empty() {
                let joined = current_data.join("\n");
                if !joined.trim().is_empty() {
                    messages.push(compact_json_line(&joined));
                }
                current_data.clear();
            }
            continue;
        }
        if let Some(data) = line.strip_prefix("data:") {
            current_data.push(data.trim_start().to_string());
        }
    }

    if !current_data.is_empty() {
        let joined = current_data.join("\n");
        if !joined.trim().is_empty() {
            messages.push(compact_json_line(&joined));
        }
    }

    messages
}

async fn write_json_line<W: AsyncWrite + Unpin>(
    writer: &mut W,
    line: &str,
) -> Result<(), BridgeError> {
    writer.write_all(line.as_bytes()).await?;
    writer.write_all(b"\n").await?;
    writer.flush().await?;
    Ok(())
}

/// Runs the JSON-RPC `stdio <-> HTTP` bridge over arbitrary async streams using a caller-supplied
/// [`reqwest::Client`].
pub async fn run_bridge_io_with_client<R, W>(
    client: &reqwest::Client,
    config: &BridgeConfig,
    mut reader: R,
    mut writer: W,
) -> Result<(), BridgeError>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut line = String::new();
    loop {
        line.clear();
        let bytes_read = reader.read_line(&mut line).await?;
        if bytes_read == 0 {
            break;
        }

        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let mut req = client
            .post(&config.endpoint_url)
            .bearer_auth(&config.bearer_token)
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "application/json, text/event-stream")
            .body(trimmed.to_string());

        for (header_name, header_value) in extract_mcp_headers(trimmed) {
            req = req.header(header_name, header_value);
        }

        let resp = req
            .send()
            .await
            .map_err(|err| BridgeError::ServiceUnreachable {
                endpoint: config.endpoint_url.clone(),
                detail: err.to_string(),
            })?;

        let status = resp.status();
        if status == StatusCode::UNAUTHORIZED {
            return Err(BridgeError::Unauthorized);
        }
        if status == StatusCode::ACCEPTED || status == StatusCode::NO_CONTENT {
            continue;
        }

        let content_type = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();

        let body = resp
            .text()
            .await
            .map_err(|err| BridgeError::ServiceUnreachable {
                endpoint: config.endpoint_url.clone(),
                detail: err.to_string(),
            })?;

        if status.is_success() {
            if content_type.starts_with("text/event-stream") {
                for msg in extract_sse_data_messages(&body) {
                    write_json_line(&mut writer, &msg).await?;
                }
            } else if !body.trim().is_empty() {
                let compact = compact_json_line(&body);
                write_json_line(&mut writer, &compact).await?;
            }
            continue;
        }

        // Forward JSON-RPC error payloads returned over HTTP 4xx/5xx directly to the MCP client.
        if let Ok(val) = serde_json::from_str::<Value>(body.trim())
            && val.get("jsonrpc").is_some()
            && val.get("error").is_some()
        {
            let compact = compact_json_line(&body);
            write_json_line(&mut writer, &compact).await?;
            continue;
        }

        return Err(BridgeError::HttpStatus {
            status: status.as_u16(),
            detail: body.trim().to_string(),
        });
    }

    Ok(())
}

/// Runs the JSON-RPC `stdio <-> HTTP` bridge over arbitrary async streams (testable in-memory).
pub async fn run_bridge_io<R, W>(
    config: &BridgeConfig,
    reader: R,
    writer: W,
) -> Result<(), BridgeError>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let client = reqwest::Client::new();
    run_bridge_io_with_client(&client, config, reader, writer).await
}

/// Runs the JSON-RPC `stdio <-> HTTP` bridge attached to process `stdin` and `stdout`.
pub async fn run_stdio_bridge(config: &BridgeConfig) -> Result<(), BridgeError> {
    let reader = BufReader::new(tokio::io::stdin());
    let writer = tokio::io::stdout();
    run_bridge_io(config, reader, writer).await
}
