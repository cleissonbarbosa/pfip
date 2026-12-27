#![deny(clippy::float_arithmetic)]
#![deny(clippy::float_cmp)]

//! HTTP API, SSE live events over FerrousDB CDC, OpenAPI 3.1.0 schema,
//! cookie-based localhost authentication, and embedded dashboard assets.

pub mod api;
pub mod assets;
pub mod auth;
pub mod documents;
pub mod events;
pub mod openapi;

use std::sync::Arc;

use axum::extract::DefaultBodyLimit;
use axum::routing::{get, post};
use axum::{Router, middleware};
use pfip_app::AppService;
use tokio::sync::watch;

pub use api::{
    HealthResponse, HttpErrorBody, HttpErrorEnvelope, app_error_status, app_error_to_response,
};
pub use assets::DashboardAssets;
pub use auth::{
    AuthenticatedSession, CSP_HEADER_VALUE, CSRF_HEADER_NAME, CSRF_HEADER_VALUE, DEFAULT_HTTP_PORT,
    DEFAULT_SESSION_DAYS, HttpConfig, LogoutResponse, SESSION_COOKIE_NAME, SessionResponse,
    generate_random_secret, host_validation_middleware, origin_validation_middleware, sha256_hex,
};
pub use documents::{
    ACCOUNT_ID_HEADER_NAME, DEFAULT_MAX_DOCUMENT_SIZE_BYTES, DOCUMENT_KIND_HEADER_NAME,
    DocumentUploadResponse, FILENAME_HEADER_NAME, PERIOD_END_HEADER_NAME, PERIOD_START_HEADER_NAME,
    sanitize_disposition_filename,
};
pub use events::{
    CdcBridgeHandle, CdcEventBroadcaster, DEFAULT_EVENT_BROADCAST_CAPACITY, DashboardEvent,
    SSE_KEEP_ALIVE_SECS, collect_areas_for_tables, map_table_to_areas,
};
pub use openapi::generate_openapi_spec;

/// Shared state for the PFIP HTTP dashboard and API router.
#[derive(Clone)]
pub struct HttpState {
    pub service: Arc<AppService>,
    pub events: Arc<CdcEventBroadcaster>,
    pub config: HttpConfig,
    shutdown: Option<watch::Receiver<bool>>,
}

impl HttpState {
    /// Creates a new [`HttpState`] pairing the application service, CDC broadcaster, and HTTP config.
    pub fn new(
        service: Arc<AppService>,
        events: Arc<CdcEventBroadcaster>,
        config: HttpConfig,
    ) -> Self {
        Self {
            service,
            events,
            config,
            shutdown: None,
        }
    }

    /// Ends long-lived dashboard streams when their owning service starts shutting down.
    pub fn with_shutdown(mut self, shutdown: watch::Receiver<bool>) -> Self {
        self.shutdown = Some(shutdown);
        self
    }
}

/// Builds the Axum 0.8 router for the PFIP dashboard and HTTP API:
/// - `GET /healthz` (unauthenticated liveness probe, zero financial data)
/// - `GET /login` (one-time code exchange -> `HttpOnly; SameSite=Strict` cookie + `303 /`, or SPA view)
/// - `POST /logout` (requires valid session cookie + `X-PFIP-Requested-With: pfip-web`)
/// - `GET /api/v1/session` (requires valid session cookie)
/// - `POST /api/v1/call/{capability}` (requires valid session cookie + `X-PFIP-Requested-With: pfip-web`)
/// - `POST /api/v1/documents` (requires valid session cookie + `X-PFIP-Requested-With: pfip-web`; multipart or binary upload up to 20 MB)
/// - `GET /api/v1/documents/{id}/content` (requires valid session cookie; downloads original document bytes)
/// - `GET /api/v1/events` (requires valid session cookie; SSE over FerrousDB CDC)
/// - `GET /api/v1/openapi.json` (OpenAPI 3.1.0 specification generated from code)
/// - Fallback: embedded dashboard static assets (`web/priv/static`) and SPA `index.html` with CSP.
///
/// Designed to compose cleanly with `pfip-mcp`'s `/mcp` and `/health` routes on a single server.
pub fn build_dashboard_router(state: HttpState) -> Router {
    let config = state.config.clone();

    // Document upload route disables Axum's default 2 MiB body limit so the handler
    // enforces `config.max_document_size_bytes` (default 20 MB) with structured JSON errors.
    let document_upload_route = Router::new()
        .route(
            "/api/v1/documents",
            post(documents::upload_document_handler),
        )
        .layer(DefaultBodyLimit::disable());

    // Protected API calls, document upload, and logout: require BOTH valid session cookie AND CSRF custom header.
    let csrf_and_session_routes = Router::new()
        .route(
            "/api/v1/call/{capability}",
            post(api::call_capability_handler),
        )
        .route("/logout", post(auth::logout_handler))
        .merge(document_upload_route)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            auth::session_auth_middleware,
        ))
        .layer(middleware::from_fn(auth::csrf_header_middleware));

    // Session-authenticated GET endpoints (session info, document binary download, & SSE stream).
    let session_get_routes = Router::new()
        .route("/api/v1/session", get(auth::session_handler))
        .route(
            "/api/v1/documents/{id}/content",
            get(documents::download_document_content_handler),
        )
        .route("/api/v1/events", get(events::events_handler))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            auth::session_auth_middleware,
        ));

    Router::new()
        .route("/healthz", get(api::healthz_handler))
        .route("/login", get(auth::login_handler))
        .route("/api/v1/openapi.json", get(openapi::openapi_handler))
        .merge(csrf_and_session_routes)
        .merge(session_get_routes)
        .fallback(assets::serve_asset_or_spa)
        .with_state(state)
        .layer(middleware::from_fn_with_state(
            config.clone(),
            auth::origin_validation_middleware,
        ))
        .layer(middleware::from_fn_with_state(
            config,
            auth::host_validation_middleware,
        ))
}
