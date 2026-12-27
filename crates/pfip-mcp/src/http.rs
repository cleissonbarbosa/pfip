//! Axum 0.8 Streamable HTTP server for PFIP MCP (`127.0.0.1:<port>/mcp` and `/health`)
//! with `Host`, `Origin`, and `Authorization: Bearer <token>` security middlewares.

use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::header::{AUTHORIZATION, HOST, ORIGIN, WWW_AUTHENTICATE};
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use pfip_app::{Actor, AppService, StoreExt, TokenProfile};
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::tower::{
    StreamableHttpServerConfig, StreamableHttpService,
};
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use tokio::sync::watch;

use crate::server::PfipMcpServer;

/// Default local port documented in `docs/ia/servidor-mcp.md` and `docs/arquitetura/operacao.md`.
pub const DEFAULT_MCP_PORT: u16 = 7341;

/// Authenticated caller identity attached to HTTP request extensions by the Bearer middleware.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthenticatedClient {
    pub token_id: i64,
    pub actor: Actor,
    pub profile: TokenProfile,
}

/// Response body returned by `GET /health` (strictly free of financial or personal data).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthResponse {
    pub status: String,
    pub version: String,
}

/// Configuration for the local Streamable HTTP MCP router.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpHttpConfig {
    /// Expected listening port enforced by the `Host` header validation middleware.
    ///
    /// When `Some(port)`, only `127.0.0.1:<port>` and `localhost:<port>` are accepted.
    /// When `None`, any loopback `127.0.0.1:<port>` or `localhost:<port>` authority is accepted.
    pub expected_port: Option<u16>,
}

impl Default for McpHttpConfig {
    fn default() -> Self {
        Self::for_port(DEFAULT_MCP_PORT)
    }
}

impl McpHttpConfig {
    /// Creates a config restricting `Host` strictly to `127.0.0.1:<port>` and `localhost:<port>`.
    pub fn for_port(port: u16) -> Self {
        Self {
            expected_port: Some(port),
        }
    }

    /// Creates a config accepting any loopback port on `127.0.0.1` or `localhost`.
    pub fn any_loopback_port() -> Self {
        Self {
            expected_port: None,
        }
    }
}

fn is_allowed_host(raw_host: &str, expected_port: Option<u16>) -> bool {
    let trimmed = raw_host.trim().to_ascii_lowercase();
    let Some((host, port_str)) = trimmed.split_once(':') else {
        return false;
    };
    if host != "127.0.0.1" && host != "localhost" {
        return false;
    }
    let Ok(port) = port_str.parse::<u16>() else {
        return false;
    };
    match expected_port {
        Some(expected) => port == expected,
        None => port > 0,
    }
}

fn is_allowed_origin(raw_origin: &str, expected_port: Option<u16>) -> bool {
    let trimmed = raw_origin.trim().to_ascii_lowercase();
    let Some(authority) = trimmed.strip_prefix("http://") else {
        return false;
    };
    // Reject paths, queries, or credentials in Origin
    if authority.contains('/') || authority.contains('@') {
        return false;
    }
    is_allowed_host(authority, expected_port)
}

async fn host_validation_middleware(
    State(config): State<McpHttpConfig>,
    req: Request,
    next: Next,
) -> Response {
    let valid = req
        .headers()
        .get(HOST)
        .and_then(|val| val.to_str().ok())
        .is_some_and(|host| is_allowed_host(host, config.expected_port));

    if !valid {
        return (
            StatusCode::FORBIDDEN,
            "Cabeçalho `Host` recusado: o serviço PFIP aceita apenas requisições locais.",
        )
            .into_response();
    }

    next.run(req).await
}

async fn origin_validation_middleware(
    State(config): State<McpHttpConfig>,
    req: Request,
    next: Next,
) -> Response {
    if let Some(origin_header) = req.headers().get(ORIGIN) {
        let valid = origin_header
            .to_str()
            .ok()
            .is_some_and(|origin| is_allowed_origin(origin, config.expected_port));
        if !valid {
            return (
                StatusCode::FORBIDDEN,
                "Cabeçalho `Origin` recusado: requisições entre origens não são permitidas.",
            )
                .into_response();
        }
    }

    next.run(req).await
}

fn unauthorized_response() -> Response {
    let mut response = (
        StatusCode::UNAUTHORIZED,
        "Autenticação obrigatória: informe um token válido em `Authorization: Bearer <token>`.",
    )
        .into_response();
    response.headers_mut().insert(
        WWW_AUTHENTICATE,
        HeaderValue::from_static("Bearer realm=\"pfip\""),
    );
    response
}

async fn bearer_auth_middleware(
    State(service): State<Arc<AppService>>,
    mut req: Request,
    next: Next,
) -> Response {
    let Some(raw_token) = req
        .headers()
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|t| !t.is_empty())
    else {
        return unauthorized_response();
    };

    let token_hash = pfip_app::token::hash_token(raw_token);
    let lookup = service
        .store()
        // A token revoked by `pfip token revoke` in another process must fail at once.
        .with_fresh_read(move |reader| reader.get_api_token_by_hash(&token_hash))
        .await;

    let token = match lookup {
        Ok(Some(token)) if token.revoked_at.is_none() => token,
        Ok(_) => return unauthorized_response(),
        Err(err) => {
            tracing::warn!(
                status = err.code.as_str(),
                "api_token lookup failed during bearer authentication"
            );
            return unauthorized_response();
        }
    };

    let token_id = token.id;
    let now_iso = service.clock().now_utc_iso();
    if let Err(err) = service
        .store()
        .with_write(false, move |tx| {
            tx.touch_api_token_last_used(token_id, &now_iso)
        })
        .await
    {
        tracing::warn!(
            status = err.code.as_str(),
            "failed to update api_token.last_used_at"
        );
    }

    req.extensions_mut().insert(AuthenticatedClient {
        token_id: token.id,
        actor: Actor::token(token.name),
        profile: token.profile,
    });

    next.run(req).await
}

async fn health_handler() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    })
}

/// Builds the Axum 0.8 router exposing `/health` and authenticated stateless Streamable HTTP `/mcp`.
pub fn build_router(service: Arc<AppService>, config: McpHttpConfig) -> Router {
    router_with_transport(service, config, StreamableHttpServerConfig::default())
}

/// Builds the MCP router and closes its transport streams at service shutdown.
pub fn build_router_with_shutdown(
    service: Arc<AppService>,
    config: McpHttpConfig,
    mut shutdown: watch::Receiver<bool>,
) -> Router {
    let transport = StreamableHttpServerConfig::default();
    let cancellation = transport.cancellation_token.clone();
    tokio::spawn(async move {
        let _ = shutdown.wait_for(|stopping| *stopping).await;
        cancellation.cancel();
    });
    router_with_transport(service, config, transport)
}

fn router_with_transport(
    service: Arc<AppService>,
    config: McpHttpConfig,
    transport: StreamableHttpServerConfig,
) -> Router {
    let rmcp_config = transport
        .with_legacy_session_mode(false)
        .with_json_response(true)
        // Strict Host and Origin checks are enforced across every route by our outer Axum
        // middlewares above, matching `127.0.0.1:<port>` / `localhost:<port>`.
        .disable_allowed_hosts()
        .disable_allowed_origins();

    let mcp_service = StreamableHttpService::new(
        {
            let service = Arc::clone(&service);
            move || Ok(PfipMcpServer::new(Arc::clone(&service)))
        },
        Arc::new(NeverSessionManager::default()),
        rmcp_config,
    );

    let mcp_router =
        Router::new()
            .route_service("/mcp", mcp_service)
            .layer(middleware::from_fn_with_state(
                service,
                bearer_auth_middleware,
            ));

    Router::new()
        .route("/health", get(health_handler))
        .merge(mcp_router)
        .layer(middleware::from_fn_with_state(
            config.clone(),
            origin_validation_middleware,
        ))
        .layer(middleware::from_fn_with_state(
            config,
            host_validation_middleware,
        ))
}

/// Serves the MCP HTTP router on an already-bound [`TcpListener`] until shutdown.
pub async fn serve_listener(
    service: Arc<AppService>,
    listener: TcpListener,
    config: McpHttpConfig,
) -> Result<(), io::Error> {
    let router = build_router(service, config);
    axum::serve(listener, router).await
}

/// Serves the MCP HTTP router on an already-bound [`TcpListener`] with graceful shutdown.
pub async fn serve_listener_with_shutdown<F>(
    service: Arc<AppService>,
    listener: TcpListener,
    config: McpHttpConfig,
    shutdown: F,
) -> Result<(), io::Error>
where
    F: Future<Output = ()> + Send + 'static,
{
    let router = build_router(service, config);
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown)
        .await
}

/// Binds a TCP listener on `addr` (loopback only) and serves the MCP HTTP router.
pub async fn serve_http(
    service: Arc<AppService>,
    addr: SocketAddr,
    mut config: McpHttpConfig,
) -> Result<(), io::Error> {
    if !addr.ip().is_loopback() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "O serviço PFIP escuta apenas em endereço loopback (127.0.0.1); endereço recusado: {addr}"
            ),
        ));
    }
    let listener = TcpListener::bind(addr).await?;
    let bound_port = listener.local_addr()?.port();
    if config.expected_port == Some(0) {
        config.expected_port = Some(bound_port);
    }
    serve_listener(service, listener, config).await
}
