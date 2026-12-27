//! Localhost security middlewares (`Host`, `Origin`, CSRF header, CSP) and
//! cookie-based dashboard session authentication (`/login`, `/logout`, `/api/v1/session`).

use std::str::FromStr;

use axum::Json;
use axum::extract::{Query, Request, State};
use axum::http::header::{
    CONTENT_SECURITY_POLICY, COOKIE, HOST, LOCATION, ORIGIN, REFERRER_POLICY, SET_COOKIE,
    X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use jiff::{SignedDuration, Timestamp};
use pfip_app::{DashboardSessionRecord, StoreExt};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use utoipa::ToSchema;

use crate::HttpState;
use crate::api::{HttpErrorBody, HttpErrorEnvelope};
use crate::assets::serve_spa_index;

/// Default local listening port for `pfip serve` (`docs/arquitetura/api-http.md`).
pub const DEFAULT_HTTP_PORT: u16 = 7341;

/// Default dashboard session inactivity lifetime in days (`docs/arquitetura/api-http.md`).
pub const DEFAULT_SESSION_DAYS: u32 = 30;

/// Name of the `HttpOnly; SameSite=Strict` dashboard session cookie.
pub const SESSION_COOKIE_NAME: &str = "pfip_session";

/// Custom header required on every dashboard API write/call and `/logout`
/// to prevent cross-site simple form submissions (`docs/arquitetura/api-http.md`).
pub const CSRF_HEADER_NAME: &str = "X-PFIP-Requested-With";

/// Expected value of [`CSRF_HEADER_NAME`].
pub const CSRF_HEADER_VALUE: &str = "pfip-web";

/// Restrictive Content-Security-Policy applied to all HTML dashboard responses.
pub const CSP_HEADER_VALUE: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; font-src 'self'; frame-ancestors 'none'; base-uri 'self'; form-action 'self'";

/// Configuration for the PFIP HTTP dashboard and API router.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpConfig {
    /// Expected listening port enforced by `Host` and `Origin` validation middlewares.
    ///
    /// - `Some(port)`: accepts only `127.0.0.1:<port>` and `localhost:<port>`.
    /// - `None`: accepts any loopback port (> 0) on `127.0.0.1` or `localhost`.
    pub expected_port: Option<u16>,
    /// Dashboard session inactivity expiration window in days (default: 30).
    pub session_days: u32,
    /// Database schema version reported by `GET /api/v1/session`.
    pub schema_version: u32,
    /// FerrousDB version reported by `GET /api/v1/session`.
    pub ferrousdb_version: String,
    /// Maximum upload size in bytes accepted by `POST /api/v1/documents` (default: 20 MB).
    pub max_document_size_bytes: usize,
}

impl Default for HttpConfig {
    fn default() -> Self {
        Self::for_port(DEFAULT_HTTP_PORT)
    }
}

impl HttpConfig {
    /// Creates an HTTP config restricted strictly to `127.0.0.1:<port>` and `localhost:<port>`.
    pub fn for_port(port: u16) -> Self {
        Self {
            expected_port: Some(port),
            session_days: DEFAULT_SESSION_DAYS,
            schema_version: pfip_store::CURRENT_SCHEMA_VERSION,
            ferrousdb_version: pfip_store::FERROUSDB_VERSION.to_string(),
            max_document_size_bytes: crate::documents::DEFAULT_MAX_DOCUMENT_SIZE_BYTES,
        }
    }

    /// Creates an HTTP config accepting any loopback port on `127.0.0.1` or `localhost`.
    pub fn any_loopback_port() -> Self {
        Self {
            expected_port: None,
            session_days: DEFAULT_SESSION_DAYS,
            schema_version: pfip_store::CURRENT_SCHEMA_VERSION,
            ferrousdb_version: pfip_store::FERROUSDB_VERSION.to_string(),
            max_document_size_bytes: crate::documents::DEFAULT_MAX_DOCUMENT_SIZE_BYTES,
        }
    }

    /// Overrides the dashboard session inactivity duration in days (minimum 1 day).
    pub fn with_session_days(mut self, days: u32) -> Self {
        self.session_days = days.max(1);
        self
    }

    /// Overrides the schema version reported by `GET /api/v1/session`.
    pub fn with_schema_version(mut self, version: u32) -> Self {
        self.schema_version = version;
        self
    }

    /// Overrides the maximum upload size in bytes accepted by `POST /api/v1/documents`.
    pub fn with_max_document_size_bytes(mut self, max_bytes: usize) -> Self {
        self.max_document_size_bytes = max_bytes.max(1);
        self
    }

    /// Session max-age in seconds.
    pub fn session_max_age_secs(&self) -> i64 {
        i64::from(self.session_days.max(1)) * 86_400
    }
}

/// Authenticated dashboard session attached to request extensions after cookie validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthenticatedSession {
    pub id: i64,
    pub created_at: String,
    pub last_seen_at: String,
    pub expires_at: String,
}

/// Response returned by `GET /api/v1/session`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SessionResponse {
    /// Sempre `true` quando a sessão do dashboard é válida.
    pub authenticated: bool,
    /// Identificador fixo do autor de ações originadas no dashboard (`"dashboard"`).
    pub actor: String,
    /// Instante UTC em que a sessão foi criada (`AAAA-MM-DDTHH:MM:SSZ`).
    pub created_at: String,
    /// Instante UTC de expiração por inatividade (`AAAA-MM-DDTHH:MM:SSZ`).
    pub expires_at: String,
    /// Versão da plataforma PFIP em execução.
    pub platform_version: String,
    /// Versão do banco FerrousDB embutido.
    pub ferrousdb_version: String,
    /// Versão atual do esquema (`PRAGMA user_version`).
    pub schema_version: u32,
}

/// Response returned by `POST /logout`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct LogoutResponse {
    /// Indica que a sessão do dashboard foi encerrada.
    pub logged_out: bool,
}

/// Optional query parameters accepted by `GET /login`.
#[derive(Debug, Default, Deserialize)]
pub struct LoginQuery {
    pub code: Option<String>,
}

/// Computes lowercase hex SHA-256 of a login code or session secret.
pub fn sha256_hex(secret: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(secret.as_bytes());
    hex::encode(hasher.finalize())
}

/// Generates a cryptographically random 32-byte lowercase hex secret and its SHA-256 hex digest.
pub fn generate_random_secret() -> (String, String) {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    let raw = hex::encode(bytes);
    let hash = sha256_hex(&raw);
    (raw, hash)
}

pub(crate) fn is_allowed_host(raw_host: &str, expected_port: Option<u16>) -> bool {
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

pub(crate) fn is_allowed_origin(raw_origin: &str, expected_port: Option<u16>) -> bool {
    let trimmed = raw_origin.trim().to_ascii_lowercase();
    let Some(authority) = trimmed.strip_prefix("http://") else {
        return false;
    };
    if authority.contains('/') || authority.contains('@') {
        return false;
    }
    is_allowed_host(authority, expected_port)
}

fn format_utc_iso(ts: Timestamp) -> String {
    ts.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()
}

fn compute_expires_at(now: Timestamp, max_age_secs: i64) -> String {
    let dur = SignedDuration::from_secs(max_age_secs);
    let expires = now.checked_add(dur).unwrap_or(now);
    format_utc_iso(expires)
}

fn is_session_expired(session: &DashboardSessionRecord, now_ts: Timestamp, now_iso: &str) -> bool {
    if session.revoked_at.is_some() {
        return true;
    }
    if let Ok(exp_ts) = Timestamp::from_str(&session.expires_at) {
        return exp_ts <= now_ts;
    }
    session.expires_at.as_str() <= now_iso
}

fn extract_session_cookie(req: &Request) -> Option<String> {
    for value in req.headers().get_all(COOKIE) {
        let Ok(raw) = value.to_str() else {
            continue;
        };
        for pair in raw.split(';') {
            let trimmed = pair.trim();
            if let Some((name, val)) = trimmed.split_once('=')
                && name.trim() == SESSION_COOKIE_NAME
            {
                let token = val.trim();
                if !token.is_empty() {
                    return Some(token.to_string());
                }
            }
        }
    }
    None
}

fn build_session_set_cookie(raw_token: &str, max_age_secs: i64) -> HeaderValue {
    let value = format!(
        "{SESSION_COOKIE_NAME}={raw_token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={max_age_secs}"
    );
    HeaderValue::from_str(&value).expect("hex session cookie value is valid ASCII")
}

fn build_clear_session_cookie() -> HeaderValue {
    HeaderValue::from_static("pfip_session=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0")
}

pub(crate) fn apply_html_security_headers(response: &mut Response) {
    let headers = response.headers_mut();
    headers.insert(
        CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CSP_HEADER_VALUE),
    );
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
}

fn forbidden_json(message: impl Into<String>, hint: Option<String>) -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(HttpErrorEnvelope {
            error: HttpErrorBody {
                code: "forbidden".to_string(),
                message: message.into(),
                field: None,
                hint,
                suggestions: Vec::new(),
            },
            quality: None,
        }),
    )
        .into_response()
}

fn unauthorized_json(message: impl Into<String>, hint: Option<String>) -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(HttpErrorEnvelope {
            error: HttpErrorBody {
                code: "unauthorized".to_string(),
                message: message.into(),
                field: None,
                hint,
                suggestions: Vec::new(),
            },
            quality: None,
        }),
    )
        .into_response()
}

/// Rejects DNS rebinding attempts by accepting only `127.0.0.1:<port>` and `localhost:<port>`.
pub async fn host_validation_middleware(
    State(config): State<HttpConfig>,
    req: Request,
    next: Next,
) -> Response {
    let valid = req
        .headers()
        .get(HOST)
        .and_then(|val| val.to_str().ok())
        .is_some_and(|host| is_allowed_host(host, config.expected_port));

    if !valid {
        return forbidden_json(
            "Cabeçalho `Host` recusado: o serviço PFIP aceita apenas requisições locais.",
            Some(
                "Acesse o dashboard via `http://127.0.0.1:7341` ou `http://localhost:7341`."
                    .to_string(),
            ),
        );
    }

    next.run(req).await
}

/// Rejects cross-origin requests on all non-GET methods (and any request with an invalid `Origin`).
pub async fn origin_validation_middleware(
    State(config): State<HttpConfig>,
    req: Request,
    next: Next,
) -> Response {
    if let Some(origin_header) = req.headers().get(ORIGIN) {
        let valid = origin_header
            .to_str()
            .ok()
            .is_some_and(|origin| is_allowed_origin(origin, config.expected_port));
        if !valid {
            return forbidden_json(
                "Cabeçalho `Origin` recusado: requisições entre origens não são permitidas.",
                None,
            );
        }
    } else if req.method() != Method::GET && req.method() != Method::HEAD {
        // Also reject explicit cross-site Sec-Fetch-Site headers even if Origin was stripped.
        if let Some(sec_fetch) = req
            .headers()
            .get("sec-fetch-site")
            .and_then(|v| v.to_str().ok())
            && !matches!(sec_fetch, "same-origin" | "none")
        {
            return forbidden_json(
                "Requisição entre origens recusada pelo serviço local PFIP.",
                None,
            );
        }
    }

    next.run(req).await
}

/// Requires `X-PFIP-Requested-With: pfip-web` on protected API and logout routes.
pub async fn csrf_header_middleware(req: Request, next: Next) -> Response {
    let valid = req
        .headers()
        .get(CSRF_HEADER_NAME)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .is_some_and(|v| v == CSRF_HEADER_VALUE);

    if !valid {
        return forbidden_json(
            format!(
                "Cabeçalho obrigatório `{CSRF_HEADER_NAME}: {CSRF_HEADER_VALUE}` ausente ou inválido."
            ),
            Some("Envie o cabeçalho `X-PFIP-Requested-With: pfip-web` em todas as chamadas da API do dashboard.".to_string()),
        );
    }

    next.run(req).await
}

/// Validates the `pfip_session` cookie against `dashboard_session`, refreshes sliding
/// expiration, and inserts [`AuthenticatedSession`] into request extensions.
pub async fn session_auth_middleware(
    State(state): State<HttpState>,
    mut req: Request,
    next: Next,
) -> Response {
    let Some(raw_token) = extract_session_cookie(&req) else {
        return unauthorized_json(
            "Sessão do dashboard ausente. Execute `pfip open` para abrir uma sessão autenticada.",
            Some(
                "Execute `pfip open` no terminal para gerar um novo código de acesso.".to_string(),
            ),
        );
    };

    let token_hash = sha256_hex(&raw_token);
    let lookup = state
        .service
        .store()
        // A session revoked by `pfip token revoke` in another process must fail at once.
        .with_fresh_read(move |r| r.get_dashboard_session_by_hash(&token_hash))
        .await;

    let session = match lookup {
        Ok(Some(rec)) => rec,
        Ok(None) => {
            return unauthorized_json(
                "Sessão do dashboard inválida ou encerrada.",
                Some("Execute `pfip open` no terminal para iniciar uma nova sessão.".to_string()),
            );
        }
        Err(err) => {
            tracing::warn!(
                status = err.code.as_str(),
                "dashboard_session lookup failed during authentication"
            );
            return unauthorized_json("Não foi possível validar a sessão do dashboard.", None);
        }
    };

    let now_ts = state.service.clock().now_utc();
    let now_iso = state.service.clock().now_utc_iso();
    if is_session_expired(&session, now_ts, &now_iso) {
        return unauthorized_json(
            "Sessão do dashboard expirada ou revogada.",
            Some("Execute `pfip open` no terminal para iniciar uma nova sessão.".to_string()),
        );
    }

    let new_expires_at = compute_expires_at(now_ts, state.config.session_max_age_secs());
    let session_id = session.id;
    let touch_now = now_iso.clone();
    let touch_expires = new_expires_at.clone();
    if let Err(err) = state
        .service
        .store()
        .with_write(false, move |tx| {
            tx.touch_dashboard_session(session_id, &touch_now, &touch_expires)
        })
        .await
    {
        tracing::warn!(
            status = err.code.as_str(),
            "failed to refresh dashboard_session.last_seen_at"
        );
    }

    req.extensions_mut().insert(AuthenticatedSession {
        id: session.id,
        created_at: session.created_at,
        last_seen_at: now_iso,
        expires_at: new_expires_at,
    });

    next.run(req).await
}

/// Handler for `GET /login` and `GET /login?code=<hex>`.
///
/// - Without `code`, serves the dashboard SPA so `/login` renders the logged-out screen.
/// - With `code`, atomically consumes the one-time login code, creates a `dashboard_session`,
///   sets the `HttpOnly; SameSite=Strict` session cookie, and responds `303 See Other` -> `/`.
pub async fn login_handler(
    State(state): State<HttpState>,
    Query(query): Query<LoginQuery>,
) -> Response {
    let Some(raw_code) = query
        .code
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty())
    else {
        return serve_spa_index();
    };

    let code_hash = sha256_hex(&raw_code);
    let now_ts = state.service.clock().now_utc();
    let now_iso = state.service.clock().now_utc_iso();
    let max_age_secs = state.config.session_max_age_secs();
    let expires_at = compute_expires_at(now_ts, max_age_secs);
    let (raw_session_token, session_token_hash) = generate_random_secret();

    let result = state
        .service
        .store()
        .with_write(false, move |tx| {
            let Some(_consumed) = tx.consume_login_code(&code_hash, &now_iso)? else {
                return Ok(None);
            };
            let session =
                tx.insert_dashboard_session(&session_token_hash, &now_iso, &expires_at)?;
            Ok(Some(session))
        })
        .await;

    match result {
        Ok(Some(_session)) => {
            let mut response = (StatusCode::SEE_OTHER, [(LOCATION, "/")]).into_response();
            response.headers_mut().insert(
                SET_COOKIE,
                build_session_set_cookie(&raw_session_token, max_age_secs),
            );
            response
        }
        Ok(None) => unauthorized_json(
            "Código de acesso inválido, expirado ou já utilizado.",
            Some(
                "Execute `pfip open` no terminal para gerar um novo código válido por 1 minuto."
                    .to_string(),
            ),
        ),
        Err(err) => {
            tracing::warn!(status = err.code.as_str(), "failed to consume login code");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(HttpErrorEnvelope {
                    error: HttpErrorBody {
                        code: err.code.as_str().to_string(),
                        message: err.message,
                        field: err.field,
                        hint: err.hint,
                        suggestions: err.suggestions,
                    },
                    quality: None,
                }),
            )
                .into_response()
        }
    }
}

/// Handler for `POST /logout`: revokes active dashboard sessions and clears the session cookie.
pub async fn logout_handler(State(state): State<HttpState>) -> Response {
    let now_iso = state.service.clock().now_utc_iso();
    if let Err(err) = state
        .service
        .store()
        .with_write(false, move |tx| tx.revoke_all_dashboard_sessions(&now_iso))
        .await
    {
        tracing::warn!(
            status = err.code.as_str(),
            "failed to revoke dashboard sessions on logout"
        );
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(HttpErrorEnvelope {
                error: HttpErrorBody {
                    code: err.code.as_str().to_string(),
                    message: err.message,
                    field: err.field,
                    hint: err.hint,
                    suggestions: err.suggestions,
                },
                quality: None,
            }),
        )
            .into_response();
    }

    let mut response = (StatusCode::OK, Json(LogoutResponse { logged_out: true })).into_response();
    response
        .headers_mut()
        .insert(SET_COOKIE, build_clear_session_cookie());
    response
}

/// Handler for `GET /api/v1/session`: returns metadata about the authenticated dashboard session.
pub async fn session_handler(
    State(state): State<HttpState>,
    axum::Extension(session): axum::Extension<AuthenticatedSession>,
) -> Json<SessionResponse> {
    Json(SessionResponse {
        authenticated: true,
        actor: "dashboard".to_string(),
        created_at: session.created_at,
        expires_at: session.expires_at,
        platform_version: env!("CARGO_PKG_VERSION").to_string(),
        ferrousdb_version: state.config.ferrousdb_version.clone(),
        schema_version: state.config.schema_version,
    })
}
