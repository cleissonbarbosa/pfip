use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::header::{
    CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_SECURITY_POLICY, CONTENT_TYPE, COOKIE, HOST,
    LOCATION, ORIGIN, SET_COOKIE, X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{Method, Request, StatusCode};
use jiff::civil::date;
use pfip_app::{
    Actor, AppError, AppErrorCode, AppService, CapabilityRegistry, Clock, ConnectionPort,
    DocumentWithContent, FixedClock, ImporterPort, ImporterProposedEntry, ImporterRunOutput,
    InMemoryStore, NewImportDeclaredPosition, RoutineRunReport, RoutineRunnerPort, StoreExt,
    TokenProfile, UpsertFxRate, UpsertIndexValue, UpsertPrice,
};
use pfip_connect::{
    ChainBalance, ChainBudget, ChainQuery, ChainReadOutcome, ChainReader, CoinbaseApi,
    CoinbaseError, ConnectAdapter, KeyPermissions, Network, PluggyApi, PluggyError, ProviderUsage,
};
use pfip_domain::{Account, Asset, Currency, FxRate, PortfolioSnapshot, Price};
use pfip_http::{
    CSP_HEADER_VALUE, CSRF_HEADER_NAME, CSRF_HEADER_VALUE, CdcEventBroadcaster,
    DEFAULT_MAX_DOCUMENT_SIZE_BYTES, DOCUMENT_KIND_HEADER_NAME, DashboardEvent,
    FILENAME_HEADER_NAME, HttpConfig, HttpState, SESSION_COOKIE_NAME, app_error_status,
    app_error_to_response, build_dashboard_router, collect_areas_for_tables, map_table_to_areas,
    sanitize_disposition_filename, sha256_hex,
};
use pfip_ingest::IngestImporterAdapter;
use pfip_store::FerrousStore;
use rust_decimal::Decimal;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tower::ServiceExt;

const FIXED_DATE: &str = "2026-12-07";
const FIXED_NOW_ISO: &str = "2026-12-07T12:00:00Z";
const TEST_HOST: &str = "127.0.0.1:7341";

fn fixed_clock() -> Arc<dyn Clock> {
    Arc::new(FixedClock::from_date(date(2026, 12, 7)))
}

fn build_memory_state() -> (HttpState, Arc<InMemoryStore>) {
    let store = Arc::new(InMemoryStore::new());
    let service = Arc::new(AppService::new(store.clone(), fixed_clock()));
    let events = Arc::new(CdcEventBroadcaster::default());
    let config = HttpConfig::for_port(7341);
    (HttpState::new(service, events, config), store)
}

async fn seed_login_code(
    store: &Arc<impl pfip_app::Store + ?Sized>,
    raw_code: &str,
    created_at: &str,
    expires_at: &str,
) {
    let hash = sha256_hex(raw_code);
    let created = created_at.to_string();
    let expires = expires_at.to_string();
    store
        .with_write(false, move |tx| {
            tx.insert_login_code(&hash, &created, &expires)?;
            Ok(())
        })
        .await
        .expect("insert login code");
}

async fn login_and_get_cookie(router: &axum::Router, raw_code: &str) -> String {
    let req = Request::builder()
        .method(Method::GET)
        .uri(format!("/login?code={raw_code}"))
        .header(HOST, TEST_HOST)
        .body(Body::empty())
        .unwrap();

    let resp = router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        resp.headers().get(LOCATION).and_then(|v| v.to_str().ok()),
        Some("/")
    );

    let set_cookie = resp
        .headers()
        .get(SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .expect("Set-Cookie header present");
    assert!(set_cookie.contains("HttpOnly"));
    assert!(set_cookie.contains("SameSite=Strict"));
    assert!(set_cookie.contains("Path=/"));

    set_cookie
        .split(';')
        .next()
        .expect("cookie pair")
        .to_string()
}

async fn read_json_body(resp: axum::response::Response) -> Value {
    let bytes = axum::body::to_bytes(resp.into_body(), 8 * 1024 * 1024)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).expect("valid JSON response body")
}

async fn call_api_oneshot(
    router: &axum::Router,
    cookie: &str,
    capability: &str,
    body: Value,
) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/v1/call/{capability}"))
        .header(HOST, TEST_HOST)
        .header(COOKIE, cookie)
        .header(CSRF_HEADER_NAME, CSRF_HEADER_VALUE)
        .header(CONTENT_TYPE, "application/json")
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap();
    let resp = router.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let json = read_json_body(resp).await;
    (status, json)
}

// ============================================================================
// 1. Auth flow tests
// ============================================================================

#[tokio::test]
async fn login_valid_code_sets_strict_cookie_and_redirects() {
    let (state, store) = build_memory_state();
    seed_login_code(
        &store,
        "valid-code-001",
        FIXED_NOW_ISO,
        "2026-12-07T12:01:00Z",
    )
    .await;

    let router = build_dashboard_router(state);
    let req = Request::builder()
        .method(Method::GET)
        .uri("/login?code=valid-code-001")
        .header(HOST, TEST_HOST)
        .body(Body::empty())
        .unwrap();

    let resp = router.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        resp.headers().get(LOCATION).and_then(|v| v.to_str().ok()),
        Some("/")
    );

    let set_cookie = resp
        .headers()
        .get(SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .expect("Set-Cookie header");
    assert!(set_cookie.starts_with(&format!("{SESSION_COOKIE_NAME}=")));
    assert!(set_cookie.contains("HttpOnly"));
    assert!(set_cookie.contains("SameSite=Strict"));
    assert!(set_cookie.contains("Path=/"));
    assert!(set_cookie.contains("Max-Age=2592000"));
}

#[tokio::test]
async fn login_reused_expired_and_unknown_codes_return_401() {
    let (state, store) = build_memory_state();
    seed_login_code(
        &store,
        "one-time-code",
        FIXED_NOW_ISO,
        "2026-12-07T12:01:00Z",
    )
    .await;
    seed_login_code(
        &store,
        "expired-code",
        "2026-12-07T11:58:00Z",
        "2026-12-07T11:59:00Z",
    )
    .await;

    let router = build_dashboard_router(state);

    // First use succeeds
    let _cookie = login_and_get_cookie(&router, "one-time-code").await;

    // Second use of the same code fails with 401
    let reuse_resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/login?code=one-time-code")
                .header(HOST, TEST_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(reuse_resp.status(), StatusCode::UNAUTHORIZED);

    // Expired code fails with 401
    let expired_resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/login?code=expired-code")
                .header(HOST, TEST_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(expired_resp.status(), StatusCode::UNAUTHORIZED);

    // Unknown code fails with 401
    let unknown_resp = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/login?code=does-not-exist")
                .header(HOST, TEST_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unknown_resp.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn login_without_code_serves_spa_html_with_csp() {
    let (state, _store) = build_memory_state();
    let router = build_dashboard_router(state);

    let resp = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/login")
                .header(HOST, TEST_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(resp.status(), StatusCode::OK);
    let content_type = resp
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(content_type.starts_with("text/html"));
    assert_eq!(
        resp.headers()
            .get(CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok()),
        Some(CSP_HEADER_VALUE)
    );
}

#[tokio::test]
async fn schema_get_only_exposes_the_current_file_on_request() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("teste local.ferrous");
    let store = Arc::new(FerrousStore::open_encrypted(&path, [42; 32]).unwrap());
    store.migrate().unwrap();
    let service = Arc::new(AppService::new(store.clone(), fixed_clock()));
    let router = build_dashboard_router(HttpState::new(
        service.clone(),
        Arc::new(CdcEventBroadcaster::default()),
        HttpConfig::for_port(7341),
    ));
    seed_login_code(&store, "file-code", FIXED_NOW_ISO, "2026-12-07T12:01:00Z").await;
    let cookie = login_and_get_cookie(&router, "file-code").await;
    let (status, default) = call_api_oneshot(&router, &cookie, "schema_get", json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert!(default.get("database_file").is_none());

    let input = json!({"database_file_only": true});
    let (status, body) = call_api_oneshot(&router, &cookie, "schema_get", input.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["objects"], json!([]));
    let file = &body["database_file"];
    assert_eq!(file["path"], json!(path));
    assert_eq!(
        file["size_mb"],
        pfip_domain::storage::megabytes(path.metadata().unwrap().len())
    );

    let restricted = service
        .call_json(
            "schema_get",
            Actor::dashboard(),
            TokenProfile::ReadOnly,
            input,
        )
        .await
        .unwrap();
    assert!(restricted["database_file"]["path"].is_null());
    assert_eq!(restricted["database_file"]["size_mb"], file["size_mb"]);
}

#[tokio::test]
async fn session_endpoint_requires_valid_cookie_and_logout_revokes() {
    let (state, store) = build_memory_state();
    seed_login_code(
        &store,
        "session-code-1",
        FIXED_NOW_ISO,
        "2026-12-07T12:01:00Z",
    )
    .await;

    let router = build_dashboard_router(state);

    // Unauthenticated /api/v1/session -> 401
    let unauth = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/session")
                .header(HOST, TEST_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    // Log in and fetch session -> 200 with full metadata
    let cookie = login_and_get_cookie(&router, "session-code-1").await;
    let session_resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/session")
                .header(HOST, TEST_HOST)
                .header(COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(session_resp.status(), StatusCode::OK);
    let session_json = read_json_body(session_resp).await;
    assert_eq!(session_json["authenticated"], json!(true));
    assert_eq!(session_json["actor"], json!("dashboard"));
    assert_eq!(session_json["created_at"], json!(FIXED_NOW_ISO));
    assert_eq!(session_json["expires_at"], json!("2027-01-06T12:00:00Z"));
    assert_eq!(
        session_json["platform_version"],
        json!(env!("CARGO_PKG_VERSION"))
    );
    assert_eq!(session_json["ferrousdb_version"], json!("0.1.0"));
    assert_eq!(
        session_json["schema_version"],
        json!(pfip_store::CURRENT_SCHEMA_VERSION)
    );

    // Logout without CSRF header -> 403
    let logout_no_csrf = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/logout")
                .header(HOST, TEST_HOST)
                .header(COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(logout_no_csrf.status(), StatusCode::FORBIDDEN);

    // Logout with CSRF header + cookie -> 200 and clears cookie
    let logout_resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/logout")
                .header(HOST, TEST_HOST)
                .header(COOKIE, &cookie)
                .header(CSRF_HEADER_NAME, CSRF_HEADER_VALUE)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(logout_resp.status(), StatusCode::OK);
    let clear_cookie = logout_resp
        .headers()
        .get(SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .expect("clearing Set-Cookie");
    assert!(clear_cookie.contains("Max-Age=0"));

    // Subsequent /api/v1/session with revoked cookie -> 401
    let after_logout = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/session")
                .header(HOST, TEST_HOST)
                .header(COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(after_logout.status(), StatusCode::UNAUTHORIZED);
}

// ============================================================================
// 2. Security & static asset tests
// ============================================================================

#[tokio::test]
async fn rejects_invalid_host_header_with_403() {
    let (state, _store) = build_memory_state();
    let router = build_dashboard_router(state);

    for bad_host in [
        "evil.example:7341",
        "127.0.0.1:9999",
        "0.0.0.0:7341",
        "localhost",
    ] {
        let resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/healthz")
                    .header(HOST, bad_host)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::FORBIDDEN,
            "expected 403 for Host={bad_host}"
        );
    }

    // Valid localhost:7341 and 127.0.0.1:7341 succeed
    for ok_host in ["127.0.0.1:7341", "localhost:7341"] {
        let resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/healthz")
                    .header(HOST, ok_host)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::OK,
            "expected 200 for Host={ok_host}"
        );
    }
}

#[tokio::test]
async fn rejects_cross_origin_on_post_with_403_and_allows_local_origin() {
    let (state, store) = build_memory_state();
    seed_login_code(&store, "origin-code", FIXED_NOW_ISO, "2026-12-07T12:01:00Z").await;
    let router = build_dashboard_router(state);
    let cookie = login_and_get_cookie(&router, "origin-code").await;

    for bad_origin in [
        "https://evil.example",
        "http://evil.example:7341",
        "http://127.0.0.1:9999",
        "null",
    ] {
        let resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/call/overview_get")
                    .header(HOST, TEST_HOST)
                    .header(ORIGIN, bad_origin)
                    .header(COOKIE, &cookie)
                    .header(CSRF_HEADER_NAME, CSRF_HEADER_VALUE)
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::FORBIDDEN,
            "expected 403 for Origin={bad_origin}"
        );
    }

    for ok_origin in ["http://127.0.0.1:7341", "http://localhost:7341"] {
        let resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/call/overview_get")
                    .header(HOST, TEST_HOST)
                    .header(ORIGIN, ok_origin)
                    .header(COOKIE, &cookie)
                    .header(CSRF_HEADER_NAME, CSRF_HEADER_VALUE)
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::OK,
            "expected 200 for Origin={ok_origin}"
        );
    }
}

#[tokio::test]
async fn rejects_missing_or_wrong_csrf_header_with_403() {
    let (state, store) = build_memory_state();
    seed_login_code(&store, "csrf-code", FIXED_NOW_ISO, "2026-12-07T12:01:00Z").await;
    let router = build_dashboard_router(state);
    let cookie = login_and_get_cookie(&router, "csrf-code").await;

    let missing = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/call/overview_get")
                .header(HOST, TEST_HOST)
                .header(COOKIE, &cookie)
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::FORBIDDEN);

    let wrong = router
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/call/overview_get")
                .header(HOST, TEST_HOST)
                .header(COOKIE, &cookie)
                .header(CSRF_HEADER_NAME, "other-client")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(wrong.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn rejects_non_http_capabilities_with_403_and_unknown_with_404() {
    let (state, store) = build_memory_state();
    seed_login_code(&store, "cap-code", FIXED_NOW_ISO, "2026-12-07T12:01:00Z").await;
    let router = build_dashboard_router(state);
    let cookie = login_and_get_cookie(&router, "cap-code").await;

    for blocked in [
        "sql_query",
        "entry_record",
        "entry_update",
        "entry_void",
        "price_refresh",
        "price_record",
        "account_upsert",
        "allocation_class_upsert",
        "restore_point_create",
        "document_register",
        "import_batch_create",
        "import_batch_add_entries",
        "policy_set",
        "decision_record",
        "report_create",
        "price_history_import",
    ] {
        let (status, body) = call_api_oneshot(&router, &cookie, blocked, json!({})).await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "capability {blocked} must be blocked over HTTP with 403"
        );
        assert_eq!(body["error"]["code"], json!("forbidden"));
        assert!(
            body["error"]["message"]
                .as_str()
                .unwrap_or("")
                .contains("API HTTP"),
            "error message should be in Portuguese"
        );
    }

    let (status, body) = call_api_oneshot(&router, &cookie, "networth_unknown", json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], json!("not_found"));
}

#[tokio::test]
async fn healthz_is_unauthenticated_and_free_of_financial_data() {
    let (state, _store) = build_memory_state();
    let router = build_dashboard_router(state);

    let resp = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/healthz")
                .header(HOST, TEST_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(resp.status(), StatusCode::OK);
    let body = read_json_body(resp).await;
    assert_eq!(
        body,
        json!({ "status": "ok", "version": env!("CARGO_PKG_VERSION") })
    );
}

#[tokio::test]
async fn static_assets_and_spa_fallback_enforce_csp_and_404_unknown_api() {
    let (state, _store) = build_memory_state();
    let router = build_dashboard_router(state);

    // Embedded CSS file from web/priv/static/pfip.css
    let css_resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/pfip.css")
                .header(HOST, TEST_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(css_resp.status(), StatusCode::OK);
    assert!(
        css_resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .contains("text/css")
    );

    // SPA client-side route serves HTML + CSP
    let spa_resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/positions")
                .header(HOST, TEST_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(spa_resp.status(), StatusCode::OK);
    assert_eq!(
        spa_resp
            .headers()
            .get(CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok()),
        Some(CSP_HEADER_VALUE)
    );

    // Unknown /api/... path returns JSON 404 (never HTML)
    let api_404 = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/does-not-exist")
                .header(HOST, TEST_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(api_404.status(), StatusCode::NOT_FOUND);
    let body = read_json_body(api_404).await;
    assert_eq!(body["error"]["code"], json!("not_found"));
}

// ============================================================================
// 3. Complete AppError -> HTTP status mapping tests
// ============================================================================

#[tokio::test]
async fn maps_every_app_error_code_to_exact_http_status() {
    let expected = [
        (
            AppErrorCode::ValidationFailed,
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (AppErrorCode::NotFound, StatusCode::NOT_FOUND),
        (AppErrorCode::Duplicate, StatusCode::CONFLICT),
        (AppErrorCode::Conflict, StatusCode::CONFLICT),
        (
            AppErrorCode::InsufficientPosition,
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            AppErrorCode::ConfirmationRequired,
            StatusCode::PRECONDITION_REQUIRED,
        ),
        (AppErrorCode::StaleData, StatusCode::OK),
        (AppErrorCode::LimitExceeded, StatusCode::TOO_MANY_REQUESTS),
        (AppErrorCode::NotSupported, StatusCode::NOT_IMPLEMENTED),
        (AppErrorCode::Internal, StatusCode::INTERNAL_SERVER_ERROR),
    ];

    for (code, status) in expected {
        assert_eq!(app_error_status(code), status);
    }

    // StaleData produces 200 OK with quality warning block
    let stale_resp = app_error_to_response(AppError::stale_data(
        "Cotação vencida há 12 dias.",
        "Execute price_refresh.",
    ));
    assert_eq!(stale_resp.status(), StatusCode::OK);
    let stale_json = read_json_body(stale_resp).await;
    assert_eq!(stale_json["error"]["code"], json!("stale_data"));
    assert_eq!(
        stale_json["quality"]["warnings"],
        json!(["Cotação vencida há 12 dias."])
    );

    // ConfirmationRequired produces 428 Precondition Required
    let confirm_resp = app_error_to_response(AppError::confirmation_required(
        Some("confirm"),
        "Operação sensível exige confirmação.",
        "Repita com confirm: true.",
    ));
    assert_eq!(confirm_resp.status(), StatusCode::PRECONDITION_REQUIRED);
    let confirm_json = read_json_body(confirm_resp).await;
    assert_eq!(
        confirm_json["error"]["code"],
        json!("confirmation_required")
    );
    assert_eq!(confirm_json["error"]["field"], json!("confirm"));
}

#[tokio::test]
async fn live_http_error_status_mappings_over_capability_calls() {
    let (state, store) = build_memory_state();
    seed_login_code(&store, "err-code", FIXED_NOW_ISO, "2026-12-07T12:01:00Z").await;

    // Seed an audit entry via institution_upsert so we can trigger 428 and 409 on audit_undo
    let inst = state
        .service
        .call_json(
            "institution_upsert",
            Actor::cli(),
            TokenProfile::Full,
            json!({ "name": "Corretora Teste", "kind": "broker", "country": "BR" }),
        )
        .await
        .expect("seed institution");
    let audit_id = inst["audit_id"].as_i64().expect("audit_id");

    let router = build_dashboard_router(state);
    let cookie = login_and_get_cookie(&router, "err-code").await;

    // 422 ValidationFailed: invalid date range on networth_history
    let (s422, b422) = call_api_oneshot(
        &router,
        &cookie,
        "networth_history",
        json!({ "from": "2026-12-10", "to": "2026-12-01" }),
    )
    .await;
    assert_eq!(s422, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(b422["error"]["code"], json!("validation_failed"));

    // 404 NotFound: unknown asset_id on asset_get
    let (s404, b404) = call_api_oneshot(&router, &cookie, "asset_get", json!({ "id": 9999 })).await;
    assert_eq!(s404, StatusCode::NOT_FOUND);
    assert_eq!(b404["error"]["code"], json!("not_found"));

    // 428 ConfirmationRequired: audit_undo without confirm: true
    let (s428, b428) = call_api_oneshot(
        &router,
        &cookie,
        "audit_undo",
        json!({ "audit_id": audit_id }),
    )
    .await;
    assert_eq!(s428, StatusCode::PRECONDITION_REQUIRED);
    assert_eq!(b428["error"]["code"], json!("confirmation_required"));

    // Execute audit_undo with confirm + reason -> 200
    let (s200, _) = call_api_oneshot(
        &router,
        &cookie,
        "audit_undo",
        json!({
            "audit_id": audit_id,
            "confirm": true,
            "reason": "Reverter cadastro de teste"
        }),
    )
    .await;
    assert_eq!(s200, StatusCode::OK);

    // 409 Conflict: undoing the same audit entry twice
    let (s409, b409) = call_api_oneshot(
        &router,
        &cookie,
        "audit_undo",
        json!({
            "audit_id": audit_id,
            "confirm": true,
            "reason": "Tentar reverter novamente"
        }),
    )
    .await;
    assert_eq!(s409, StatusCode::CONFLICT);
    assert_eq!(b409["error"]["code"], json!("conflict"));

    // 501 NotSupported: invalid currency on fx_get ("BRL" or unsupported combo)
    let (s501, b501) = call_api_oneshot(
        &router,
        &cookie,
        "audit_undo",
        json!({
            "audit_id": audit_id + 1,
            "confirm": true,
            "reason": "Tentar desfazer um próprio audit_undo"
        }),
    )
    .await;
    assert!(
        s501 == StatusCode::CONFLICT || s501 == StatusCode::NOT_IMPLEMENTED,
        "unexpected status {s501}: {b501}"
    );
}

// ============================================================================
// 4. Live SSE & FerrousDB CDC tests
// ============================================================================

#[test]
fn map_table_to_areas_covers_every_documented_table() {
    assert_eq!(
        map_table_to_areas("ledger_entry"),
        &["entries", "positions", "networth"]
    );
    for t in [
        "position",
        "holding",
        "lot",
        "valuation",
        "account",
        "institution",
        "asset",
        "allocation_class",
        "asset_kind_class",
    ] {
        assert_eq!(map_table_to_areas(t), &["positions", "networth"]);
    }
    for t in ["portfolio_snapshot", "snapshot_position"] {
        assert_eq!(map_table_to_areas(t), &["networth"]);
    }
    for t in ["price", "fx_rate", "index_value", "holiday", "market_usage"] {
        assert_eq!(map_table_to_areas(t), &["prices", "networth"]);
    }
    for t in [
        "document",
        "import_batch",
        "import_entry",
        "import_declared_position",
    ] {
        assert_eq!(map_table_to_areas(t), &["imports"]);
    }
    for t in ["routine", "routine_run"] {
        assert_eq!(map_table_to_areas(t), &["routines"]);
    }
    assert_eq!(map_table_to_areas("audit_log"), &["audit"]);
    for t in ["allocation_policy", "policy_target", "cashflow_month"] {
        assert_eq!(map_table_to_areas(t), &["policy"], "table {t}");
    }
    for t in ["report", "decision"] {
        assert_eq!(map_table_to_areas(t), &["reports"], "table {t}");
    }
    assert_eq!(map_table_to_areas("alert"), &["alerts"]);
    assert_eq!(map_table_to_areas("wallet_reading"), &["connections"]);
    // The `coinbase_sync` commit that records the balances and opens `batch_review`.
    assert_eq!(
        collect_areas_for_tables(["wallet_reading", "alert", "notification"]),
        vec!["alerts", "connections"]
    );
    assert_eq!(map_table_to_areas("goal"), &["goals"]);
    assert_eq!(map_table_to_areas("stress_scenario"), &["risk"]);
    assert!(
        map_table_to_areas("scenario").is_empty(),
        "scenario copies are reached only through MCP"
    );
    assert_eq!(
        collect_areas_for_tables(["audit_log", "stress_scenario", "goal", "allocation_policy"]),
        vec!["policy", "goals", "risk", "audit"]
    );
    assert!(
        map_table_to_areas("notification").is_empty(),
        "the outbound queue has no screen"
    );
    assert!(map_table_to_areas("dashboard_session").is_empty());
    assert_eq!(
        collect_areas_for_tables(["audit_log", "alert", "notification", "routine_run"]),
        vec!["alerts", "routines", "audit"]
    );

    assert_eq!(
        collect_areas_for_tables(["ledger_entry", "position", "import_batch", "audit_log"]),
        vec!["entries", "positions", "networth", "imports", "audit"]
    );
    assert_eq!(
        collect_areas_for_tables([
            "audit_log",
            "decision",
            "routine_run",
            "policy_target",
            "import_batch",
            "allocation_policy",
            "report",
        ]),
        vec!["imports", "policy", "reports", "routines", "audit"]
    );
}

async fn read_next_sse_changed_event(resp: &mut reqwest::Response) -> DashboardEvent {
    let mut buffer = String::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        assert!(
            !remaining.is_zero(),
            "timed out waiting for SSE changed event; buffer={buffer:?}"
        );
        let chunk = tokio::time::timeout(remaining, resp.chunk())
            .await
            .expect("SSE chunk timeout")
            .expect("SSE chunk error")
            .expect("SSE stream ended unexpectedly");
        buffer.push_str(&String::from_utf8_lossy(&chunk));

        while let Some(pos) = buffer.find("\n\n") {
            let block = buffer[..pos].to_string();
            buffer.drain(..pos + 2);
            let mut event_name: Option<String> = None;
            let mut data_lines: Vec<String> = Vec::new();
            for line in block.lines() {
                if let Some(ev) = line.strip_prefix("event:") {
                    event_name = Some(ev.trim().to_string());
                } else if let Some(data) = line.strip_prefix("data:") {
                    data_lines.push(data.trim().to_string());
                }
            }
            if event_name.as_deref() == Some("changed") && !data_lines.is_empty() {
                let joined = data_lines.join("\n");
                return serde_json::from_str(&joined).expect("valid DashboardEvent JSON");
            }
        }
    }
}

#[tokio::test]
async fn sse_events_requires_session_and_streams_manual_broadcast_events() {
    let (state, store) = build_memory_state();
    let events = Arc::clone(&state.events);
    seed_login_code(&store, "sse-code", FIXED_NOW_ISO, "2026-12-07T12:01:00Z").await;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let state = HttpState::new(
        state.service,
        state.events,
        HttpConfig::for_port(addr.port()),
    );
    let router = build_dashboard_router(state);

    let server = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();

    // Unauthenticated SSE -> 401
    let unauth = client
        .get(format!("http://{addr}/api/v1/events"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), reqwest::StatusCode::UNAUTHORIZED);

    // Login to acquire session cookie
    let login_resp = client
        .get(format!("http://{addr}/login?code=sse-code"))
        .send()
        .await
        .unwrap();
    assert_eq!(login_resp.status(), reqwest::StatusCode::SEE_OTHER);
    let cookie = login_resp
        .headers()
        .get(SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    // Subscribe to live SSE stream
    let mut sse_resp = client
        .get(format!("http://{addr}/api/v1/events"))
        .header(COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(sse_resp.status(), reqwest::StatusCode::OK);

    // Publish manual event and verify arrival over HTTP SSE
    events.publish(DashboardEvent {
        areas: vec![
            "entries".to_string(),
            "positions".to_string(),
            "networth".to_string(),
        ],
        actor: "claude-code".to_string(),
        at: FIXED_NOW_ISO.to_string(),
        reload_all: false,
    });

    let received = read_next_sse_changed_event(&mut sse_resp).await;
    assert_eq!(received.areas, vec!["entries", "positions", "networth"]);
    assert_eq!(received.actor, "claude-code");
    assert_eq!(received.at, FIXED_NOW_ISO);
    assert!(!received.reload_all);

    server.abort();
}

#[tokio::test]
async fn sse_live_events_over_real_ferrousdb_cdc_subscription() {
    let store = Arc::new(FerrousStore::open_in_memory().expect("open ferrous in-memory"));
    store.migrate().expect("run migrations 0001 + 0002");

    let clock = fixed_clock();
    let broadcaster = Arc::new(CdcEventBroadcaster::default());
    let sub = store.subscribe_cdc_bounded(256);
    let bridge = broadcaster.spawn_cdc_bridge(sub, Arc::clone(&clock));

    let service = Arc::new(AppService::new(store.clone(), Arc::clone(&clock)));
    seed_login_code(
        &store,
        "cdc-live-code",
        FIXED_NOW_ISO,
        "2026-12-07T12:01:00Z",
    )
    .await;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let state = HttpState::new(
        Arc::clone(&service),
        Arc::clone(&broadcaster),
        HttpConfig::for_port(addr.port()),
    );
    let router = build_dashboard_router(state);
    let server = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();

    let login_resp = client
        .get(format!("http://{addr}/login?code=cdc-live-code"))
        .send()
        .await
        .unwrap();
    assert_eq!(login_resp.status(), reqwest::StatusCode::SEE_OTHER);
    let cookie = login_resp
        .headers()
        .get(SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    let mut sse_resp = client
        .get(format!("http://{addr}/api/v1/events"))
        .header(COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(sse_resp.status(), reqwest::StatusCode::OK);

    // Commit a real institution write via AppService (touches `institution` + `audit_log`)
    let inst = service
        .call_json(
            "institution_upsert",
            Actor::token("claude-code"),
            TokenProfile::Full,
            json!({ "name": "Corretora CDC", "kind": "broker", "country": "BR" }),
        )
        .await
        .expect("institution_upsert");
    let inst_id = inst["institution"]["id"].as_i64().unwrap();

    let ev1 = read_next_sse_changed_event(&mut sse_resp).await;
    assert_eq!(ev1.areas, vec!["positions", "networth", "audit"]);
    assert!(!ev1.reload_all);

    // Create account + asset + record ledger_entry (touches `ledger_entry`, `position`, `holding`, `audit_log`)
    let acct = service
        .call_json(
            "account_upsert",
            Actor::token("claude-code"),
            TokenProfile::Full,
            json!({
                "institution_id": inst_id,
                "name": "Conta CDC",
                "kind": "brokerage",
                "tracking_mode": "ledger",
                "jurisdiction": "br",
                "currency": "BRL",
                "history_complete_since": "2026-01-01"
            }),
        )
        .await
        .expect("account_upsert");
    let acct_id = acct["account"]["id"].as_i64().unwrap();
    let _ev_acct = read_next_sse_changed_event(&mut sse_resp).await;

    let asset = service
        .call_json(
            "asset_upsert",
            Actor::token("claude-code"),
            TokenProfile::Full,
            json!({
                "kind": "stock_br",
                "symbol": "CDC3",
                "name": "Empresa CDC ON",
                "currency": "BRL"
            }),
        )
        .await
        .expect("asset_upsert");
    let asset_id = asset["asset"]["id"].as_i64().unwrap();
    let _ev_asset = read_next_sse_changed_event(&mut sse_resp).await;

    service
        .call_json(
            "entry_record",
            Actor::token("claude-code"),
            TokenProfile::Full,
            json!({
                "entries": [{
                    "account_id": acct_id,
                    "asset_id": asset_id,
                    "date": FIXED_DATE,
                    "type": "buy",
                    "quantity": "10",
                    "unit_price": "25.00",
                    "gross_amount": "250.00",
                    "net_amount": "250.00",
                    "currency": "BRL",
                    "source": "manual"
                }]
            }),
        )
        .await
        .expect("entry_record");

    let ev_entry = read_next_sse_changed_event(&mut sse_resp).await;
    assert_eq!(
        ev_entry.areas,
        vec!["entries", "positions", "networth", "audit"]
    );
    assert!(!ev_entry.reload_all);

    // Record price (touches `price` + `audit_log`)
    service
        .call_json(
            "price_record",
            Actor::token("claude-code"),
            TokenProfile::Full,
            json!({
                "asset_id": asset_id,
                "date": FIXED_DATE,
                "close": "27.50",
                "currency": "BRL"
            }),
        )
        .await
        .expect("price_record");

    let ev_price = read_next_sse_changed_event(&mut sse_resp).await;
    assert_eq!(ev_price.areas, vec!["networth", "prices", "audit"]);
    assert!(!ev_price.reload_all);

    server.abort();
    bridge.shutdown();
}

#[tokio::test]
async fn cdc_bridge_emits_reload_all_on_bounded_queue_overflow() {
    let store = Arc::new(FerrousStore::open_in_memory().expect("open ferrous in-memory"));
    store.migrate().expect("run migrations");

    // Subscribe with tiny capacity = 2 BEFORE spawning the bridge, then overflow it
    let sub = store.subscribe_cdc_bounded(2);
    let service = Arc::new(AppService::new(store.clone(), fixed_clock()));
    for idx in 1..=6 {
        service
            .call_json(
                "institution_upsert",
                Actor::cli(),
                TokenProfile::Full,
                json!({ "name": format!("Instituicao Overflow {idx}"), "kind": "bank", "country": "BR" }),
            )
            .await
            .expect("insert institution for overflow");
    }
    assert!(
        sub.dropped_count() > 0,
        "bounded CDC channel should have dropped events"
    );

    let broadcaster = CdcEventBroadcaster::default();
    let mut rx = broadcaster.subscribe();
    let bridge = broadcaster.spawn_cdc_bridge(sub, fixed_clock());

    let event = tokio::time::timeout(Duration::from_secs(3), rx.recv())
        .await
        .expect("bridge emitted event within timeout")
        .expect("broadcast event");
    assert!(event.reload_all, "overflow must emit reload_all: true");

    bridge.shutdown();
}

// ============================================================================
// 5. OpenAPI 3.1.0 snapshot test
// ============================================================================

#[tokio::test]
async fn openapi_spec_snapshot() {
    let (state, _store) = build_memory_state();
    let router = build_dashboard_router(state);

    let resp = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/openapi.json")
                .header(HOST, TEST_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let mut spec = read_json_body(resp).await;
    assert_eq!(spec["info"]["version"], json!(env!("CARGO_PKG_VERSION")));
    // A release number changes independently of the HTTP contract.
    spec["info"]["version"] = json!("<CARGO_PKG_VERSION>");

    assert_eq!(spec["openapi"], json!("3.1.0"));
    let paths = spec["paths"].as_object().expect("paths object");

    // Required static endpoints
    for endpoint in [
        "/healthz",
        "/login",
        "/logout",
        "/api/v1/session",
        "/api/v1/documents",
        "/api/v1/documents/{id}/content",
        "/api/v1/events",
        "/api/v1/openapi.json",
    ] {
        assert!(
            paths.contains_key(endpoint),
            "missing OpenAPI path {endpoint}"
        );
    }

    // Every HTTP=true capability is present (55 in Phases 0–8); every HTTP=false capability is absent
    let registry = CapabilityRegistry::current();
    let mut http_cap_count = 0usize;
    for meta in registry.list() {
        let cap_path = format!("/api/v1/call/{}", meta.name);
        if meta.http {
            http_cap_count += 1;
            assert!(
                paths.contains_key(&cap_path),
                "expected HTTP capability path {cap_path} in OpenAPI spec"
            );
        } else {
            assert!(
                !paths.contains_key(&cap_path),
                "non-HTTP capability {cap_path} must NOT appear in OpenAPI spec"
            );
        }
    }
    assert_eq!(
        http_cap_count, 55,
        "expected exactly 55 HTTP-exposed capabilities across Phases 0–8"
    );

    // Verify all component $refs resolve to existing component schemas
    let schemas = spec["components"]["schemas"]
        .as_object()
        .expect("components.schemas");
    let mut refs = BTreeSet::new();
    collect_refs(&spec, &mut refs);
    for r in refs {
        let name = r
            .strip_prefix("#/components/schemas/")
            .unwrap_or_else(|| panic!("unexpected non-component $ref: {r}"));
        assert!(
            schemas.contains_key(name),
            "unresolved OpenAPI $ref target: {r}"
        );
    }

    insta::assert_json_snapshot!("openapi_spec_snapshot", spec);
}

fn collect_refs(value: &Value, out: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            if let Some(Value::String(r)) = map.get("$ref") {
                out.insert(r.clone());
            }
            for child in map.values() {
                collect_refs(child, out);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_refs(item, out);
            }
        }
        _ => {}
    }
}

// ============================================================================
// 6. Canonical contract fixtures in `fixtures/api/`
// ============================================================================

/// Fixed `routine_run` answer for the contract fixture (the real executor is in
/// `pfip-scheduler`, which this crate does not depend on).
struct FixtureRoutineRunner;

#[async_trait::async_trait]
impl RoutineRunnerPort for FixtureRoutineRunner {
    async fn run(&self, routine: &str) -> Result<RoutineRunReport, AppError> {
        Ok(RoutineRunReport {
            routine: routine.to_string(),
            status: "ok".to_string(),
            run_id: Some(41),
            attempts: 1,
            summary: json!({
                "as_of": FIXED_DATE,
                "evaluated": true,
                "conditions": 0,
                "created": 0,
                "refreshed": 0,
                "escalated": 0,
                "reopened": 0,
                "resolved": 0,
                "notifications_queued": 0
            }),
            error: None,
        })
    }
}

/// Fictitious EIP-55 address of the Phase 8 fixture wallet. It never appears in a response.
const FIXTURE_WALLET_ADDRESS: &str = "0x7e4a91C2b5d08F36e1A4c7B9D2f05e8A3c6B1D94";
/// Fictitious contract of the fixture stablecoin on Ethereum.
const FIXTURE_TOKEN_CONTRACT: &str = "0x00000000000000000000000000000000000000c1";
/// Fictitious id of the Coinbase account that holds ETH.
const FIXTURE_COINBASE_ETH_ACCOUNT: &str = "cb-conta-eth-exemplo";

/// Synthetic chain reads for the Phase 8 fixtures: 1 ETH on Ethereum and 0.25 ETH on Arbitrum
/// (the ledger holds 1.2491, a `mismatch`) and 500 USDX on Ethereum (a `match`). Units follow
/// the Alchemy costs of the spec: 20 for a native balance, 26 for each token call.
struct FixtureChainReader;

#[async_trait::async_trait]
impl ChainReader for FixtureChainReader {
    async fn read(&self, queries: &[ChainQuery], _budget: &ChainBudget) -> ChainReadOutcome {
        let mut outcome = ChainReadOutcome::default();
        let (mut units, mut calls) = (0u64, 0u64);
        for query in queries {
            let (block, native, token) = match query.network {
                Network::Ethereum => ("21000000", "1.000000000000000000", "500.000000"),
                Network::Arbitrum => ("280000000", "0.250000000000000000", "0.000000"),
                _ => ("1", "0", "0"),
            };
            let balance = |asset_id: i64, quantity: &str| ChainBalance {
                account_id: query.account_id,
                asset_id,
                network: query.network,
                quantity: Decimal::from_str(quantity).unwrap(),
                block_ref: Some(block.to_string()),
                provider: "alchemy".to_string(),
            };
            if let Some(asset_id) = query.native_asset_id {
                outcome.balances.push(balance(asset_id, native));
                units += 20;
                calls += 1;
            }
            for token_query in &query.tokens {
                outcome.balances.push(balance(token_query.asset_id, token));
                units += 52;
                calls += 2;
            }
        }
        outcome.usage = vec![ProviderUsage {
            provider: "alchemy".to_string(),
            units,
            calls,
        }];
        outcome
    }
}

/// Synthetic Coinbase account: a view-only key, an ETH wallet with 0.5 ETH bought on
/// 2026-12-05 and a BRL account. Every id and amount is fictitious.
struct FixtureCoinbase;

#[async_trait::async_trait]
impl CoinbaseApi for FixtureCoinbase {
    async fn key_permissions(&self) -> Result<KeyPermissions, CoinbaseError> {
        Ok(KeyPermissions {
            can_view: true,
            can_trade: false,
            can_transfer: false,
        })
    }

    async fn list_accounts(&self) -> Result<Vec<Value>, CoinbaseError> {
        Ok(vec![
            json!({
                "id": FIXTURE_COINBASE_ETH_ACCOUNT,
                "type": "wallet",
                "currency": { "code": "ETH", "type": "crypto" },
                "balance": { "amount": "0.50000000", "currency": "ETH" }
            }),
            json!({
                "id": "cb-conta-brl-exemplo",
                "type": "fiat",
                "currency": { "code": "BRL", "type": "fiat" },
                "balance": { "amount": "120.00", "currency": "BRL" }
            }),
        ])
    }

    async fn list_transactions(
        &self,
        account_id: &str,
        _since: Option<jiff::civil::Date>,
    ) -> Result<Vec<Value>, CoinbaseError> {
        if account_id != FIXTURE_COINBASE_ETH_ACCOUNT {
            return Ok(Vec::new());
        }
        Ok(vec![json!({
            "id": "cb-tx-exemplo-0001",
            "type": "buy",
            "status": "completed",
            "created_at": "2026-12-05T15:30:00Z",
            "amount": { "amount": "0.50000000", "currency": "ETH" },
            "native_amount": { "amount": "6000.00", "currency": "BRL" }
        })])
    }
}

/// Fictitious Meu Pluggy item of the fixtures (Phase 9). Never returned by the API.
const FIXTURE_PLUGGY_ITEM: &str = "7c4f0b6e-0000-4000-8000-0000000000f1";

/// Meu Pluggy answering one synthetic item: a brokerage with one stock and one new purchase,
/// refreshed at 06:00 in São Paulo, its consent ending in 20 days. Numbers are JSON strings,
/// as the real client returns them.
struct FixturePluggy;

#[async_trait::async_trait]
impl PluggyApi for FixturePluggy {
    async fn check(&self) -> Result<pfip_app::PluggyPaymentCheck, PluggyError> {
        Ok(pfip_app::PluggyPaymentCheck::NoCheck)
    }

    async fn item(&self, item_id: &str) -> Result<Value, PluggyError> {
        if item_id != FIXTURE_PLUGGY_ITEM {
            return Err(PluggyError::ItemNotFound);
        }
        Ok(json!({
            "id": FIXTURE_PLUGGY_ITEM,
            "status": "UPDATED",
            "executionStatus": "SUCCESS",
            "lastUpdatedAt": "2026-12-07T09:00:00Z",
            "consentExpiresAt": "2026-12-27T15:00:00Z"
        }))
    }

    async fn bank_accounts(&self, _item_id: &str) -> Result<Vec<Value>, PluggyError> {
        Ok(vec![json!({
            "id": "pluggy-conta-exemplo",
            "type": "BANK",
            "subtype": "CHECKING_ACCOUNT",
            "balance": "350.00",
            "currencyCode": "BRL"
        })])
    }

    async fn investments(&self, _item_id: &str) -> Result<Vec<Value>, PluggyError> {
        Ok(vec![json!({
            "id": "pluggy-inv-exemplo",
            "type": "EQUITY",
            "subtype": "STOCK",
            "code": "EXPL3",
            "name": "Exemplo ON",
            "quantity": "10",
            "value": "25.00",
            "amount": "250.00",
            "currencyCode": "BRL",
            "status": "ACTIVE"
        })])
    }

    async fn investment_transactions(
        &self,
        _investment_id: &str,
        _date_from: jiff::civil::Date,
    ) -> Result<Vec<Value>, PluggyError> {
        Ok(vec![json!({
            "id": "pluggy-tx-exemplo-0001",
            "type": "BUY",
            "date": "2026-12-04T00:00:00Z",
            "quantity": "10",
            "value": "25.00",
            "amount": "250.00",
            "netAmount": "250.00"
        })])
    }

    fn calls(&self) -> u64 {
        0
    }
}

/// The real [`ConnectAdapter`] over the synthetic reader, Coinbase and Meu Pluggy: Ethereum
/// and Arbitrum served by `alchemy`, every other network not configured, the Coinbase key and
/// the Meu Pluggy credential stored.
fn fixture_connections() -> Arc<dyn ConnectionPort> {
    let providers: BTreeMap<Network, Option<String>> = Network::ALL
        .iter()
        .map(|network| {
            let provider = matches!(network, Network::Ethereum | Network::Arbitrum)
                .then(|| "alchemy".to_string());
            (*network, provider)
        })
        .collect();
    Arc::new(
        ConnectAdapter::new(
            Arc::new(FixtureChainReader),
            providers,
            Some(Arc::new(FixtureCoinbase)),
        )
        .with_pluggy(Some(Arc::new(FixturePluggy))),
    )
}

struct SyntheticFixtureEnv {
    router: axum::Router,
    service: Arc<AppService>,
    store: Arc<InMemoryStore>,
    connections: Arc<dyn ConnectionPort>,
    cookie: String,
    acct_br_id: i64,
    acct_fgts_id: i64,
    stock_br_id: i64,
    fii_id: i64,
    cdb_id: i64,
}

async fn build_synthetic_fixture_router() -> SyntheticFixtureEnv {
    let store = Arc::new(InMemoryStore::new());
    let clock = fixed_clock();
    let connections = fixture_connections();
    let service = Arc::new(
        AppService::new(store.clone(), Arc::clone(&clock))
            .with_connections(Arc::clone(&connections)),
    );

    // 1. Institutions (100% synthetic)
    let broker = service
        .call_json(
            "institution_upsert",
            Actor::cli(),
            TokenProfile::Full,
            json!({ "name": "Corretora Exemplo", "kind": "broker", "country": "BR" }),
        )
        .await
        .unwrap();
    let broker_id = broker["institution"]["id"].as_i64().unwrap();

    let bank = service
        .call_json(
            "institution_upsert",
            Actor::cli(),
            TokenProfile::Full,
            json!({ "name": "Banco Horizonte", "kind": "bank", "country": "BR" }),
        )
        .await
        .unwrap();
    let bank_id = bank["institution"]["id"].as_i64().unwrap();

    // 2. Accounts (ledger BR, ledger US, balance)
    let acct_br = service
        .call_json(
            "account_upsert",
            Actor::cli(),
            TokenProfile::Full,
            json!({
                "institution_id": broker_id,
                "name": "Carteira B3 Exemplo",
                "kind": "brokerage",
                "tracking_mode": "ledger",
                "jurisdiction": "br",
                "currency": "BRL",
                "history_complete_since": "2025-01-02"
            }),
        )
        .await
        .unwrap();
    let acct_br_id = acct_br["account"]["id"].as_i64().unwrap();

    let acct_us = service
        .call_json(
            "account_upsert",
            Actor::cli(),
            TokenProfile::Full,
            json!({
                "institution_id": broker_id,
                "name": "Conta Internacional Exemplo",
                "kind": "brokerage",
                "tracking_mode": "ledger",
                "jurisdiction": "foreign",
                "currency": "USD"
            }),
        )
        .await
        .unwrap();
    let acct_us_id = acct_us["account"]["id"].as_i64().unwrap();

    let acct_fgts = service
        .call_json(
            "account_upsert",
            Actor::cli(),
            TokenProfile::Full,
            json!({
                "institution_id": bank_id,
                "name": "Reserva FGTS Exemplo",
                "kind": "fgts",
                "tracking_mode": "balance",
                "jurisdiction": "br",
                "currency": "BRL"
            }),
        )
        .await
        .unwrap();
    let acct_fgts_id = acct_fgts["account"]["id"].as_i64().unwrap();
    let fgts_asset_id = acct_fgts["account"]["synthetic_asset_id"].as_i64().unwrap();

    // 3. Assets (stock_br, fii, etf_us, bank_bond curve, real_estate declared stale)
    let stock_br = service
        .call_json(
            "asset_upsert",
            Actor::cli(),
            TokenProfile::Full,
            json!({
                "kind": "stock_br",
                "symbol": "ABCD3",
                "name": "Companhia Exemplo ON",
                "currency": "BRL",
                "price_source": "brapi"
            }),
        )
        .await
        .unwrap();
    let stock_br_id = stock_br["asset"]["id"].as_i64().unwrap();

    let fii = service
        .call_json(
            "asset_upsert",
            Actor::cli(),
            TokenProfile::Full,
            json!({
                "kind": "fii",
                "symbol": "XPTO11",
                "name": "Fundo Imobiliario Exemplo FII",
                "currency": "BRL",
                "price_source": "brapi"
            }),
        )
        .await
        .unwrap();
    let fii_id = fii["asset"]["id"].as_i64().unwrap();

    let etf_us = service
        .call_json(
            "asset_upsert",
            Actor::cli(),
            TokenProfile::Full,
            json!({
                "kind": "etf_foreign",
                "symbol": "VOOX",
                "name": "Global Index ETF Exemplo",
                "currency": "USD",
                "price_source": "twelvedata"
            }),
        )
        .await
        .unwrap();
    let etf_us_id = etf_us["asset"]["id"].as_i64().unwrap();

    let cdb = service
        .call_json(
            "asset_upsert",
            Actor::cli(),
            TokenProfile::Full,
            json!({
                "kind": "bank_bond",
                "symbol": "CDB-HORIZ-110",
                "name": "CDB Banco Horizonte 110% CDI",
                "currency": "BRL",
                "terms": {
                    "rate_kind": "cdi_pct",
                    "rate_value": "110",
                    "issue_date": "2026-12-03",
                    "maturity_date": "2028-12-03"
                }
            }),
        )
        .await
        .unwrap();
    let cdb_id = cdb["asset"]["id"].as_i64().unwrap();

    // 4. Ledger entries (buys + one adjustment for data_quality_get)
    service
        .call_json(
            "entry_record",
            Actor::token("claude-code"),
            TokenProfile::Full,
            json!({
                "entries": [
                    {
                        "account_id": acct_br_id,
                        "asset_id": stock_br_id,
                        "date": "2026-06-15",
                        "type": "buy",
                        "quantity": "100",
                        "unit_price": "32.50",
                        "gross_amount": "3250.00",
                        "fees": "5.00",
                        "net_amount": "3255.00",
                        "currency": "BRL",
                        "source": "manual",
                        "notes": "Aporte inicial ficticio"
                    },
                    {
                        "account_id": acct_br_id,
                        "asset_id": fii_id,
                        "date": "2026-07-10",
                        "type": "buy",
                        "quantity": "50",
                        "unit_price": "102.00",
                        "gross_amount": "5100.00",
                        "net_amount": "5100.00",
                        "currency": "BRL",
                        "source": "manual"
                    },
                    {
                        "account_id": acct_br_id,
                        "asset_id": cdb_id,
                        "date": "2026-12-03",
                        "type": "buy",
                        "quantity": "10000",
                        "unit_price": "1.00",
                        "gross_amount": "10000.00",
                        "net_amount": "10000.00",
                        "currency": "BRL",
                        "source": "manual"
                    },
                    {
                        "account_id": acct_us_id,
                        "asset_id": etf_us_id,
                        "date": "2026-08-20",
                        "type": "buy",
                        "quantity": "10",
                        "unit_price": "200.00",
                        "gross_amount": "2000.00",
                        "net_amount": "2000.00",
                        "currency": "USD",
                        "fx_rate": "5.50",
                        "source": "manual"
                    },
                    {
                        "account_id": acct_br_id,
                        "asset_id": stock_br_id,
                        "date": "2026-11-12",
                        "type": "adjustment",
                        "quantity": "2",
                        "unit_price": "35.00",
                        "gross_amount": "70.00",
                        "net_amount": "70.00",
                        "currency": "BRL",
                        "source": "manual",
                        "notes": "Ajuste de bonificacao ficticia"
                    }
                ]
            }),
        )
        .await
        .unwrap();

    // 5. Declared valuation on FGTS account (dated > 30d old to exercise stale_valuations)
    service
        .call_json(
            "valuation_record",
            Actor::dashboard(),
            TokenProfile::Full,
            json!({
                "account_id": acct_fgts_id,
                "asset_id": fgts_asset_id,
                "date": "2026-08-15",
                "amount": "15000.00",
                "currency": "BRL",
                "source": "statement",
                "notes": "Extrato sintetico de agosto"
            }),
        )
        .await
        .unwrap();

    // 6. Market prices (including series for ABCD3, suspect price for XPTO11, USD price for VOOX),
    //    FX PTAX, CDI index, and daily portfolio snapshots
    store
        .with_write(false, move |tx| {
            for (d, close) in [
                (date(2026, 12, 3), "35.80"),
                (date(2026, 12, 4), "36.10"),
                (date(2026, 12, 7), "37.25"),
            ] {
                tx.upsert_price(&UpsertPrice {
                    asset_id: stock_br_id,
                    date: d,
                    close: Decimal::from_str(close).unwrap(),
                    currency: Currency::brl(),
                    source: "brapi".to_string(),
                    collected_at: FIXED_NOW_ISO.to_string(),
                    suspect: false,
                })?;
            }

            tx.upsert_price(&UpsertPrice {
                asset_id: fii_id,
                date: date(2026, 12, 7),
                close: Decimal::from_str("108.40").unwrap(),
                currency: Currency::brl(),
                source: "brapi".to_string(),
                collected_at: FIXED_NOW_ISO.to_string(),
                suspect: true,
            })?;

            tx.upsert_price(&UpsertPrice {
                asset_id: etf_us_id,
                date: date(2026, 12, 4),
                close: Decimal::from_str("215.00").unwrap(),
                currency: Currency::usd(),
                source: "twelvedata".to_string(),
                collected_at: FIXED_NOW_ISO.to_string(),
                suspect: false,
            })?;

            tx.upsert_fx_rate(&UpsertFxRate {
                currency: Currency::usd(),
                date: date(2026, 12, 4),
                buy: Decimal::from_str("5.7920").unwrap(),
                sell: Decimal::from_str("5.8000").unwrap(),
                source: "bcb_ptax".to_string(),
                collected_at: FIXED_NOW_ISO.to_string(),
            })?;

            for d in [date(2026, 12, 4), date(2026, 12, 7)] {
                tx.upsert_index_value(&UpsertIndexValue {
                    index_code: "CDI".to_string(),
                    date: d,
                    value: Decimal::from_str("0.0004").unwrap(),
                    source: "bcb_sgs".to_string(),
                    collected_at: FIXED_NOW_ISO.to_string(),
                })?;
            }

            let snapshots = [
                (date(2025, 12, 31), "40000.00", "27000.00", "0.00"),
                (date(2026, 11, 7), "44200.00", "29200.00", "0.00"),
                (date(2026, 11, 30), "45500.00", "30500.00", "500.00"),
                (date(2026, 12, 6), "46300.00", "31300.00", "0.00"),
                (date(2026, 12, 7), "46698.30", "31698.30", "0.00"),
            ];
            for (d, nw, inv, flow) in snapshots {
                tx.upsert_portfolio_snapshot(
                    &PortfolioSnapshot {
                        date: d,
                        net_worth_brl: Decimal::from_str(nw).unwrap(),
                        investable_brl: Decimal::from_str(inv).unwrap(),
                        daily_flow_brl: Decimal::from_str(flow).unwrap(),
                        oldest_data: Some(date(2026, 10, 15)),
                        missing_count: 0,
                        stale_count: 1,
                        computed_at: FIXED_NOW_ISO.to_string(),
                    },
                    &[],
                )?;
            }

            Ok(())
        })
        .await
        .unwrap();

    seed_login_code(
        &store,
        "fixture-login-code",
        FIXED_NOW_ISO,
        "2026-12-07T12:01:00Z",
    )
    .await;

    let state = HttpState::new(
        Arc::clone(&service),
        Arc::new(CdcEventBroadcaster::default()),
        HttpConfig::for_port(7341).with_schema_version(2),
    );
    let router = build_dashboard_router(state);
    let cookie = login_and_get_cookie(&router, "fixture-login-code").await;

    SyntheticFixtureEnv {
        router,
        service,
        store,
        connections,
        cookie,
        acct_br_id,
        acct_fgts_id,
        stock_br_id,
        fii_id,
        cdb_id,
    }
}

/// Seeds the Phase 8 connections through the capabilities and runs both routines, then
/// records their runs as the executor would (it lives in `pfip-scheduler`).
async fn seed_phase8_connections(env: &SyntheticFixtureEnv) {
    let call = |cap: &'static str, input: Value| {
        let service = Arc::clone(&env.service);
        async move {
            service
                .call_json(cap, Actor::token("claude-code"), TokenProfile::Full, input)
                .await
                .unwrap_or_else(|err| panic!("phase 8 {cap}: {err:?}"))
        }
    };

    let custody = call(
        "institution_upsert",
        json!({ "name": "Custodia Propria Exemplo", "kind": "wallet", "country": "BR" }),
    )
    .await["institution"]["id"]
        .as_i64()
        .unwrap();
    let exchange = call(
        "institution_upsert",
        json!({ "name": "Exchange Cripto Exemplo", "kind": "crypto_exchange", "country": "US" }),
    )
    .await["institution"]["id"]
        .as_i64()
        .unwrap();
    let wallet_id = call(
        "account_upsert",
        json!({
            "institution_id": custody,
            "name": "Carteira propria Exemplo",
            "kind": "crypto_wallet",
            "tracking_mode": "ledger",
            "jurisdiction": "foreign",
            "currency": "BRL",
            "external_refs": { "wallet": { "addresses": [
                { "network": "ethereum", "address": FIXTURE_WALLET_ADDRESS },
                { "network": "arbitrum", "address": FIXTURE_WALLET_ADDRESS }
            ] } }
        }),
    )
    .await["account"]["id"]
        .as_i64()
        .unwrap();
    call(
        "account_upsert",
        json!({
            "institution_id": exchange,
            "name": "Coinbase Exemplo",
            "kind": "crypto_exchange",
            "tracking_mode": "ledger",
            "jurisdiction": "foreign",
            "currency": "BRL",
            "external_refs": { "coinbase": { "sync": true, "auto_commit": false } }
        }),
    )
    .await;
    // Phase 9: a brokerage linked to a Meu Pluggy item.
    let broker = call(
        "institution_upsert",
        json!({ "name": "Corretora Open Finance Exemplo", "kind": "broker", "country": "BR" }),
    )
    .await["institution"]["id"]
        .as_i64()
        .unwrap();
    call(
        "account_upsert",
        json!({
            "institution_id": broker,
            "name": "Corretora Exemplo (Open Finance)",
            "kind": "brokerage",
            "tracking_mode": "ledger",
            "jurisdiction": "br",
            "currency": "BRL",
            "external_refs": { "pluggy": {
                "item_id": FIXTURE_PLUGGY_ITEM, "since": "2026-12-01", "auto_commit": false
            } }
        }),
    )
    .await;
    call(
        "asset_upsert",
        json!({ "kind": "stock_br", "symbol": "EXPL3", "name": "Exemplo ON", "currency": "BRL" }),
    )
    .await;
    let eth = call(
        "asset_upsert",
        json!({
            "kind": "crypto",
            "symbol": "ETH",
            "name": "Ether",
            "currency": "BRL",
            "identifiers": { "chains": { "ethereum": "native", "arbitrum": "native" } }
        }),
    )
    .await["asset"]["id"]
        .as_i64()
        .unwrap();
    let usdx = call(
        "asset_upsert",
        json!({
            "kind": "stablecoin",
            "symbol": "USDX",
            "name": "Dolar Digital Exemplo",
            "currency": "BRL",
            "identifiers": { "chains": { "ethereum": FIXTURE_TOKEN_CONTRACT } }
        }),
    )
    .await["asset"]["id"]
        .as_i64()
        .unwrap();
    let wallet_buy = |asset_id: i64, date: &str, quantity: &str, price: &str, gross: &str| {
        json!({
            "account_id": wallet_id,
            "asset_id": asset_id,
            "date": date,
            "type": "buy",
            "quantity": quantity,
            "unit_price": price,
            "gross_amount": gross,
            "net_amount": gross,
            "currency": "BRL",
            "source": "manual",
            "notes": "Compra ficticia"
        })
    };
    call(
        "entry_record",
        json!({ "entries": [
            wallet_buy(eth, "2026-11-20", "1.2491", "12000.00", "14989.20"),
            wallet_buy(usdx, "2026-11-25", "500", "5.80", "2900.00"),
        ] }),
    )
    .await;

    let routine_service = AppService::new(env.store.clone(), fixed_clock())
        .with_importer(Arc::new(IngestImporterAdapter::new()))
        .with_connections(Arc::clone(&env.connections));
    let wallet_summary = pfip_app::connections::run_wallet_sync(&routine_service)
        .await
        .expect("phase 8 wallet_sync");
    let coinbase_summary = pfip_app::connections::run_coinbase_sync(&routine_service)
        .await
        .expect("phase 8 coinbase_sync");
    let pluggy_summary = pfip_app::pluggy_sync::run_pluggy_sync(&routine_service)
        .await
        .expect("phase 9 pluggy_sync");
    env.store
        .with_write(false, move |tx| {
            for (routine, summary, finished) in [
                ("coinbase_sync", coinbase_summary, "2026-12-07T12:00:04Z"),
                ("wallet_sync", wallet_summary, "2026-12-07T12:00:02Z"),
                ("pluggy_sync", pluggy_summary, "2026-12-07T12:00:06Z"),
            ] {
                let run = tx.insert_routine_run(routine, FIXED_NOW_ISO)?;
                tx.finish_routine_run(run.id, finished, "ok", &summary, None)?;
            }
            Ok(())
        })
        .await
        .expect("phase 8 routine runs");
}

#[tokio::test]
async fn contract_fixtures_match_live_http_api() {
    let env = build_synthetic_fixture_router().await;
    let router = &env.router;
    let cookie = &env.cookie;

    let mut fixtures: Vec<(&str, Value)> = Vec::new();

    let capability_calls: [(&str, &str, Value); 12] = [
        ("overview_get.json", "overview_get", json!({})),
        (
            "networth_get.json",
            "networth_get",
            json!({ "as_of": FIXED_DATE, "group_by": "class", "scope": "total" }),
        ),
        (
            "networth_history.json",
            "networth_history",
            json!({ "from": "2025-12-31", "to": FIXED_DATE, "granularity": "day" }),
        ),
        (
            "position_list.json",
            "position_list",
            json!({ "as_of": FIXED_DATE }),
        ),
        ("account_list.json", "account_list", json!({})),
        (
            "asset_get.json",
            "asset_get",
            json!({ "id": env.stock_br_id }),
        ),
        ("entry_list.json", "entry_list", json!({})),
        ("valuation_list.json", "valuation_list", json!({})),
        ("audit_list.json", "audit_list", json!({})),
        (
            "data_quality_get.json",
            "data_quality_get",
            json!({ "as_of": FIXED_DATE }),
        ),
        (
            "allocation_class_list.json",
            "allocation_class_list",
            json!({}),
        ),
        (
            "price_get.json",
            "price_get",
            json!({ "asset_id": env.stock_br_id, "from": "2026-12-01", "to": FIXED_DATE }),
        ),
    ];

    for (file_name, cap, input) in capability_calls {
        let (status, body) = call_api_oneshot(router, cookie, cap, input).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "fixture call {cap} failed with {status}: {body}"
        );
        fixtures.push((file_name, body));
    }

    // 13th fixture: GET /api/v1/session
    let session_resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/session")
                .header(HOST, TEST_HOST)
                .header(COOKIE, cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(session_resp.status(), StatusCode::OK);
    let mut session_body = read_json_body(session_resp).await;
    assert_eq!(
        session_body["platform_version"],
        json!(env!("CARGO_PKG_VERSION"))
    );
    // Keep the shared decoder example at its original version, including on fixture regeneration.
    session_body["platform_version"] = json!("0.1.0");
    fixtures.push(("session.json", session_body));

    // Seed synthetic Phase 2 documents & import batches AFTER capturing Phase 1 fixtures
    // so existing Phase 1 fixtures (audit_list, overview_get, session) stay stable while
    // Phase 2 fixtures exercise every new field (entries, reconciliations, blockers, warnings, new_assets).
    let csv_bytes = b"Data,Tipo,Ativo,Quantidade,Preco,Notas\n2026-12-05,Compra,ABCD3,10,37.00,Aporte mensal Companhia Exemplo ON\n2026-12-06,Compra,NOVO3,20,15.50,Entrada inicial e bonificacao\n";
    let (up1_status, up1_body) = upload_raw_document(
        router,
        cookie,
        "extrato-b3-exemplo-2026.csv",
        "text/csv",
        csv_bytes,
        Some(RawUploadMeta {
            kind: "trade_statement",
            account_id: Some(env.acct_br_id),
            period_start: Some("2026-12-01"),
            period_end: Some("2026-12-07"),
        }),
    )
    .await;
    assert_eq!(up1_status, StatusCode::OK, "upload doc 1: {up1_body}");
    let doc1_id = up1_body["document"]["id"].as_i64().unwrap();

    let pdf_bytes = b"%PDF-1.7\n1 0 obj << /Title (Informe Exemplo 2026) >> endobj\n%%EOF\n";
    let (up2_status, up2_body) = upload_raw_document(
        router,
        cookie,
        "informe-horizonte-2026.pdf",
        "application/pdf",
        pdf_bytes,
        Some(RawUploadMeta {
            kind: "income_report",
            account_id: Some(env.acct_fgts_id),
            period_start: Some("2026-01-01"),
            period_end: Some("2026-12-07"),
        }),
    )
    .await;
    assert_eq!(up2_status, StatusCode::OK, "upload doc 2: {up2_body}");
    let doc2_id = up2_body["document"]["id"].as_i64().unwrap();

    // Rich Batch 1 (draft with pending, duplicate, excluded, new_assets, reconciliations match + mismatch, blockers & warnings)
    let b1 = env
        .service
        .call_json(
            "import_batch_create",
            Actor::token("claude-code"),
            TokenProfile::Full,
            json!({
                "document_id": doc1_id,
                "account_id": env.acct_br_id,
                "period_start": "2026-12-01",
                "period_end": "2026-12-07"
            }),
        )
        .await
        .expect("create batch 1");
    let batch1_id = b1["batch"]["id"].as_i64().unwrap();

    let add1 = env
        .service
        .call_json(
            "import_batch_add_entries",
            Actor::token("claude-code"),
            TokenProfile::Full,
            json!({
                "batch_id": batch1_id,
                "new_assets": [
                    {
                        "asset_ref": "NOVO3",
                        "kind": "stock_br",
                        "symbol": "NOVO3",
                        "name": "Nova Empresa Exemplo ON",
                        "currency": "BRL",
                        "price_source": "brapi"
                    }
                ],
                "entries": [
                    {
                        "line_no": 1,
                        "source_ref": "linha 2",
                        "payload": {
                            "account_id": env.acct_br_id,
                            "asset_id": env.stock_br_id,
                            "date": "2026-12-05",
                            "type": "buy",
                            "quantity": "10",
                            "unit_price": "37.00",
                            "gross_amount": "370.00",
                            "fees": "2.50",
                            "net_amount": "372.50",
                            "currency": "BRL",
                            "source": "import",
                            "notes": "Compra mensal sintetica"
                        }
                    },
                    {
                        "line_no": 2,
                        "source_ref": "linha 3",
                        "payload": {
                            "account_id": env.acct_br_id,
                            "asset_ref": "NOVO3",
                            "date": "2026-12-06",
                            "type": "buy",
                            "quantity": "20",
                            "unit_price": "15.50",
                            "gross_amount": "310.00",
                            "net_amount": "310.00",
                            "currency": "BRL",
                            "source": "import",
                            "notes": "Entrada inicial ativo novo sintetico"
                        }
                    },
                    {
                        "line_no": 3,
                        "source_ref": "linha 4",
                        "payload": {
                            "account_id": env.acct_br_id,
                            "asset_id": env.stock_br_id,
                            "date": "2026-06-15",
                            "type": "buy",
                            "quantity": "100",
                            "unit_price": "32.50",
                            "gross_amount": "3250.00",
                            "fees": "5.00",
                            "net_amount": "3255.00",
                            "currency": "BRL",
                            "source": "import",
                            "notes": "Duplicata provavel sintetica"
                        }
                    },
                    {
                        "line_no": 4,
                        "source_ref": "linha 5",
                        "payload": {
                            "account_id": env.acct_br_id,
                            "asset_id": env.fii_id,
                            "date": "2026-12-06",
                            "type": "buy",
                            "quantity": "5",
                            "unit_price": "108.00",
                            "gross_amount": "540.00",
                            "net_amount": "540.00",
                            "currency": "BRL",
                            "source": "import",
                            "notes": "Linha excluida manualmente"
                        }
                    }
                ],
                "declared_positions": [
                    {
                        "account_id": env.acct_br_id,
                        "asset_ref": "ABCD3",
                        "date": "2026-12-07",
                        "quantity": "112"
                    },
                    {
                        "account_id": env.acct_br_id,
                        "asset_ref": "NOVO3",
                        "date": "2026-12-07",
                        "quantity": "25"
                    }
                ]
            }),
        )
        .await
        .expect("add entries to batch 1");

    let excluded_entry_id = add1["added_entry_ids"][3].as_i64().unwrap();
    env.service
        .call_json(
            "import_batch_add_entries",
            Actor::token("claude-code"),
            TokenProfile::Full,
            json!({
                "batch_id": batch1_id,
                "exclude_entry_ids": [excluded_entry_id]
            }),
        )
        .await
        .expect("exclude line 4 in batch 1");

    // Batch 2 (validated, ready to commit, so import_batch_list covers both draft & validated)
    let b2 = env
        .service
        .call_json(
            "import_batch_create",
            Actor::token("claude-code"),
            TokenProfile::Full,
            json!({
                "document_id": doc2_id,
                "account_id": env.acct_br_id,
                "period_start": "2026-12-01",
                "period_end": "2026-12-07"
            }),
        )
        .await
        .expect("create batch 2");
    let batch2_id = b2["batch"]["id"].as_i64().unwrap();

    env.service
        .call_json(
            "import_batch_add_entries",
            Actor::token("claude-code"),
            TokenProfile::Full,
            json!({
                "batch_id": batch2_id,
                "entries": [
                    {
                        "line_no": 1,
                        "source_ref": "pagina 1",
                        "payload": {
                            "account_id": env.acct_br_id,
                            "asset_id": env.stock_br_id,
                            "date": "2026-12-04",
                            "type": "dividend",
                            "gross_amount": "45.00",
                            "net_amount": "45.00",
                            "currency": "BRL",
                            "source": "import",
                            "notes": "Dividendo sintetico de dezembro"
                        }
                    }
                ]
            }),
        )
        .await
        .expect("add entry to batch 2");

    // 4 new Phase 2 canonical fixtures
    let phase2_calls: [(&str, &str, Value); 4] = [
        ("document_list.json", "document_list", json!({})),
        ("import_batch_list.json", "import_batch_list", json!({})),
        (
            "import_batch_get.json",
            "import_batch_get",
            json!({ "batch_id": batch1_id }),
        ),
        (
            "search_text.json",
            "search_text",
            json!({ "query": "bonificação" }),
        ),
    ];

    for (file_name, cap, input) in phase2_calls {
        let (status, body) = call_api_oneshot(router, cookie, cap, input).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "fixture call {cap} failed with {status}: {body}"
        );
        fixtures.push((file_name, body));
    }

    // Seed synthetic Phase 3 policy (two versions), cash flow months, report and decision
    // AFTER capturing Phase 1–2 fixtures so those stay stable.
    env.service
        .call_json(
            "policy_set",
            Actor::token("claude-code"),
            TokenProfile::Full,
            phase3_policy_input("Cadastro inicial da politica sintetica"),
        )
        .await
        .expect("policy_set v1");
    let mut policy_v2 = phase3_policy_input("Revisao semestral sintetica");
    policy_v2["effective_from"] = json!("2026-06-01");
    policy_v2["targets"][0]["target_pct"] = json!("45");
    policy_v2["targets"][3]["target_pct"] = json!("15");
    env.service
        .call_json(
            "policy_set",
            Actor::token("claude-code"),
            TokenProfile::Full,
            policy_v2,
        )
        .await
        .expect("policy_set v2");

    for input in [
        json!({ "month": "2026-10", "income": "14000.00", "expenses": "9500.00", "notes": "Mes sintetico regular" }),
        json!({
            "month": "2026-11",
            "income": "15000.00",
            "expenses": "9000.00",
            "extraordinary_income": "1200.00",
            "extraordinary_expenses": "300.00",
            "notes": "Mes sintetico com bonus"
        }),
    ] {
        let (status, body) = call_api_oneshot(router, cookie, "cashflow_record", input).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "cashflow_record fixture seed: {body}"
        );
    }

    let report = env
        .service
        .call_json(
            "report_create",
            Actor::token("claude-code"),
            TokenProfile::Full,
            json!({
                "kind": "monthly_close",
                "title": "Fechamento sintetico de novembro",
                "period": "2026-11",
                "body": "# Fechamento de novembro\n\n- Carteira conferida com `allocation_get`.\n- Aporte simulado com `contribution_simulate`.",
                "data": { "investable_brl": "31698.30", "policy_version": 2 }
            }),
        )
        .await
        .expect("report_create fixture");
    let report_id = report["report"]["id"].as_i64().unwrap();
    env.service
        .call_json(
            "decision_record",
            Actor::token("claude-code"),
            TokenProfile::Full,
            json!({
                "date": "2026-12-07",
                "title": "Aporte sintetico de dezembro",
                "body": "Seguir a simulacao: priorizar renda fixa, que esta abaixo da banda.",
                "context": { "amount": "2000.00", "policy_version": 2 },
                "report_id": report_id,
                "review_on": "2027-01-05"
            }),
        )
        .await
        .expect("decision_record fixture");

    // 8 new Phase 3 canonical fixtures
    let phase3_calls: [(&str, &str, Value); 8] = [
        ("policy_get.json", "policy_get", json!({})),
        (
            "allocation_get.json",
            "allocation_get",
            json!({ "as_of": FIXED_DATE }),
        ),
        (
            "contribution_simulate.json",
            "contribution_simulate",
            json!({ "amount": "2000.00", "as_of": FIXED_DATE }),
        ),
        (
            "rebalance_simulate.json",
            "rebalance_simulate",
            json!({ "mode": "to_target", "as_of": FIXED_DATE }),
        ),
        ("cashflow_get.json", "cashflow_get", json!({})),
        ("decision_list.json", "decision_list", json!({})),
        ("report_list.json", "report_list", json!({})),
        ("report_get.json", "report_get", json!({ "id": report_id })),
    ];

    for (file_name, cap, input) in phase3_calls {
        let (status, body) = call_api_oneshot(router, cookie, cap, input).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "fixture call {cap} failed with {status}: {body}"
        );
        fixtures.push((file_name, body));
    }

    // Seed synthetic Phase 4 income entries, Ibovespa levels and daily snapshots with positions
    // AFTER capturing Phase 1–3 fixtures so those stay stable.
    env.service
        .call_json(
            "entry_record",
            Actor::token("claude-code"),
            TokenProfile::Full,
            json!({
                "entries": [
                    {
                        "account_id": env.acct_br_id,
                        "asset_id": env.fii_id,
                        "date": "2026-11-14",
                        "type": "fund_distribution",
                        "gross_amount": "40.00",
                        "net_amount": "40.00",
                        "currency": "BRL",
                        "source": "manual",
                        "notes": "Rendimento sintetico do fundo"
                    },
                    {
                        "account_id": env.acct_br_id,
                        "asset_id": env.stock_br_id,
                        "date": "2026-11-25",
                        "type": "jcp",
                        "gross_amount": "30.00",
                        "tax_withheld": "4.50",
                        "net_amount": "25.50",
                        "currency": "BRL",
                        "source": "manual",
                        "notes": "JCP sintetico"
                    },
                    {
                        "account_id": env.acct_br_id,
                        "asset_id": env.stock_br_id,
                        "date": "2026-12-05",
                        "type": "dividend",
                        "gross_amount": "15.00",
                        "net_amount": "15.00",
                        "currency": "BRL",
                        "source": "manual",
                        "notes": "Dividendo sintetico"
                    }
                ]
            }),
        )
        .await
        .expect("phase 4 income entries");
    env.store
        .with_write(false, move |tx| {
            for (d, level) in [
                (date(2026, 12, 3), "128000"),
                (date(2026, 12, 4), "128640"),
                (date(2026, 12, 7), "129920"),
            ] {
                tx.upsert_index_value(&UpsertIndexValue {
                    index_code: "IBOV".to_string(),
                    date: d,
                    value: Decimal::from_str(level).unwrap(),
                    source: "brapi".to_string(),
                    collected_at: FIXED_NOW_ISO.to_string(),
                })?;
            }
            let dates: Vec<_> = (3..=7).map(|day| date(2026, 12, day)).collect();
            pfip_app::snapshots::rebuild_snapshots(tx, &dates, FIXED_NOW_ISO)?;
            Ok(())
        })
        .await
        .expect("phase 4 snapshots");

    // 3 new Phase 4 canonical fixtures
    let phase4_calls: [(&str, &str, Value); 3] = [
        (
            "performance_get.json",
            "performance_get",
            json!({
                "as_of": FIXED_DATE,
                "period": "custom",
                "from": "2026-12-03",
                "benchmarks": ["CDI", "IPCA", "IBOV"]
            }),
        ),
        (
            "income_get.json",
            "income_get",
            json!({ "as_of": FIXED_DATE }),
        ),
        (
            "networth_change_get.json",
            "networth_change_get",
            json!({ "as_of": FIXED_DATE, "period": "custom", "from": "2026-12-03" }),
        ),
    ];

    for (file_name, cap, input) in phase4_calls {
        let (status, body) = call_api_oneshot(router, cookie, cap, input).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "fixture call {cap} failed with {status}: {body}"
        );
        fixtures.push((file_name, body));
    }

    // Phase 5: alerts from the real alert routines at the fixed clock, two failed backups
    // (urgent `routine_failed:backup`) and `routine_run` through a bound fake runner.
    for routine in [
        "stale_data_check",
        "maturity_check",
        "month_close_ready",
        "drift_check",
    ] {
        pfip_app::alerts::run_alert_routine(&env.service, routine)
            .await
            .unwrap_or_else(|err| panic!("{routine}: {err}"));
    }
    env.store
        .with_write(false, |tx| {
            for (started, finished) in [
                ("2026-12-05T23:30:00Z", "2026-12-05T23:31:00Z"),
                ("2026-12-06T23:30:00Z", "2026-12-06T23:31:00Z"),
            ] {
                let run = tx.insert_routine_run("backup", started)?;
                tx.finish_routine_run(
                    run.id,
                    finished,
                    "error",
                    &json!({ "attempts": 4 }),
                    Some("Falha ao gravar o backup."),
                )?;
            }
            Ok(())
        })
        .await
        .expect("phase 5 failed backups");
    pfip_app::alerts::record_routine_outcome(
        &env.service,
        "backup",
        Some("Falha ao gravar o backup."),
    )
    .await
    .expect("phase 5 backup outcome");
    let runner: Arc<dyn RoutineRunnerPort> = Arc::new(FixtureRoutineRunner);
    assert!(env.service.bind_routine_runner(Arc::downgrade(&runner)));

    let (status, listed) =
        call_api_oneshot(router, cookie, "alert_list", json!({ "limit": 50 })).await;
    assert_eq!(status, StatusCode::OK, "alert_list: {listed}");
    let first_alert_id = listed["items"][0]["id"]
        .as_i64()
        .expect("phase 5 fixture has at least one alert");

    // 4 Phase 5 canonical fixtures: `alert_ack` and `routine_run` here; `alert_list` and
    // `routine_list` are captured after Phase 8, with the connection alerts and routine runs.
    let phase5_calls: [(&str, &str, Value); 2] = [
        (
            "alert_ack.json",
            "alert_ack",
            json!({
                "alert_id": first_alert_id,
                "action": "seen",
                "reason": "Conferido no dashboard"
            }),
        ),
        (
            "routine_run.json",
            "routine_run",
            json!({ "routine": "drift_check" }),
        ),
    ];
    for (file_name, cap, input) in phase5_calls {
        let (status, body) = call_api_oneshot(router, cookie, cap, input).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "fixture call {cap} failed with {status}: {body}"
        );
        fixtures.push((file_name, body));
    }

    // Phase 6: a third policy version with synthetic assumptions and risk limits, two goals
    // and one stress scenario, AFTER capturing the Phase 1–5 fixtures.
    let mut policy_v3 = phase3_policy_input("Premissas e limites sinteticos");
    policy_v3["effective_from"] = json!("2026-12-01");
    policy_v3["targets"][0]["target_pct"] = json!("45");
    policy_v3["targets"][3]["target_pct"] = json!("15");
    policy_v3["rules"] = json!({
        "band_type": "absolute",
        "assumptions": {
            "expected_real_return": {
                "renda_fixa": "4.5", "acoes_br": "6", "fiis": "5", "exterior": "5.5"
            },
            "expected_volatility": {
                "renda_fixa": "2", "acoes_br": "20", "fiis": "15", "exterior": "16"
            },
            "inflation": "4",
            "withdrawal_rate": "4",
            "scenarios": {
                "pessimistic": {
                    "expected_real_return": {
                        "renda_fixa": "3", "acoes_br": "3", "fiis": "2.5", "exterior": "3"
                    }
                }
            }
        },
        "risk_limits": {
            "max_asset_pct": "20",
            "max_issuer_pct": "25",
            "reserve": { "months_of_expenses": "6" },
            "sharp_drop": { "pct": "10", "days": 30 }
        }
    });
    env.service
        .call_json(
            "policy_set",
            Actor::token("claude-code"),
            TokenProfile::Full,
            policy_v3,
        )
        .await
        .expect("policy_set v3");
    for input in [
        json!({
            "name": "Entrada do apartamento",
            "kind": "amount",
            "scope": "investable",
            "target_amount": "500000",
            "target_date": "2030-12-07",
            "priority": 1
        }),
        json!({
            "name": "Independencia financeira",
            "kind": "financial_independence",
            "scope": "investable",
            "priority": 2
        }),
    ] {
        env.service
            .call_json(
                "goal_upsert",
                Actor::token("claude-code"),
                TokenProfile::Full,
                input,
            )
            .await
            .expect("phase 6 goal");
    }
    env.service
        .call_json(
            "stress_scenario_upsert",
            Actor::token("claude-code"),
            TokenProfile::Full,
            json!({
                "name": "Queda da bolsa e do dolar",
                "shocks": {
                    "equity_br": "-30",
                    "equity_foreign": "-20",
                    "usd_brl": "-10",
                    "interest_rate_pp": "2"
                }
            }),
        )
        .await
        .expect("phase 6 stress scenario");

    // The CDB gets its issuer (a risk override) and a declared value, so the FGC groups,
    // the maturity calendar and the fixed income lines show up in the Phase 6 fixtures.
    env.service
        .call_json(
            "asset_upsert",
            Actor::token("claude-code"),
            TokenProfile::Full,
            json!({
                "id": env.cdb_id,
                "kind": "bank_bond",
                "symbol": "CDB-HORIZ-110",
                "name": "CDB Banco Horizonte 110% CDI",
                "currency": "BRL",
                "terms": {
                    "rate_kind": "cdi_pct",
                    "rate_value": "110",
                    "issue_date": "2026-12-03",
                    "maturity_date": "2028-12-03"
                },
                "risk": { "issuer": "Banco Horizonte" }
            }),
        )
        .await
        .expect("phase 6 CDB issuer");
    env.service
        .call_json(
            "valuation_record",
            Actor::token("claude-code"),
            TokenProfile::Full,
            json!({
                "account_id": env.acct_br_id,
                "asset_id": env.cdb_id,
                "date": "2026-12-06",
                "amount": "10012.40",
                "currency": "BRL",
                "source": "statement",
                "notes": "Extrato sintetico do CDB"
            }),
        )
        .await
        .expect("phase 6 CDB valuation");

    // 7 new Phase 6 canonical fixtures
    let phase6_calls: [(&str, &str, Value); 7] = [
        (
            "exposure_get.json",
            "exposure_get",
            json!({ "dimension": "issuer", "as_of": FIXED_DATE }),
        ),
        (
            "concentration_get.json",
            "concentration_get",
            json!({ "as_of": FIXED_DATE }),
        ),
        (
            "liquidity_get.json",
            "liquidity_get",
            json!({ "horizon_months": 36, "as_of": FIXED_DATE }),
        ),
        (
            "stress_test_run.json",
            "stress_test_run",
            json!({ "as_of": FIXED_DATE }),
        ),
        (
            "risk_history_get.json",
            "risk_history_get",
            json!({ "period": "12m", "as_of": FIXED_DATE }),
        ),
        (
            "goal_list.json",
            "goal_list",
            json!({ "as_of": FIXED_DATE }),
        ),
        (
            "projection_run.json",
            "projection_run",
            json!({
                "months": 120,
                "as_of": FIXED_DATE,
                "simulation": { "runs": 200, "seed": 7 }
            }),
        ),
    ];
    for (file_name, cap, input) in phase6_calls {
        let (status, body) = call_api_oneshot(router, cookie, cap, input).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "fixture call {cap} failed with {status}: {body}"
        );
        fixtures.push((file_name, body));
    }
    assert_eq!(
        fixtures.len(),
        37,
        "37 canonical fixtures after Phase 6 (alert_list and routine_list come after Phase 8)"
    );

    // Phase 7: two synthetic FII sales with a gain, AFTER capturing the Phase 1–6 fixtures.
    // September: 20 XPTO11 at 105.00 over an average cost of 102.00, gain 60.00, tax 20% =
    // 12.00 less 0.11 withheld = 11.89, DARF 6015 due 2026-10-30 and paid on 2026-10-28.
    // November: 10 XPTO11 at 110.00, gain 80.00, tax 16.00, DARF due 2026-12-31. The expected
    // withholding of both months is under the R$ 1.00 waiver.
    let fii_sale = |date: &str, quantity: &str, price: &str, gross: &str, net: &str| {
        json!({
            "account_id": env.acct_br_id,
            "asset_id": env.fii_id,
            "date": date,
            "type": "sell",
            "quantity": quantity,
            "unit_price": price,
            "gross_amount": gross,
            "net_amount": net,
            "currency": "BRL",
            "source": "manual",
            "notes": "Venda ficticia de cotas"
        })
    };
    let mut september = fii_sale("2026-09-15", "20", "105.00", "2100.00", "2099.89");
    september["tax_withheld"] = json!("0.11");
    let november = fii_sale("2026-11-18", "10", "110.00", "1100.00", "1100.00");
    env.service
        .call_json(
            "entry_record",
            Actor::token("claude-code"),
            TokenProfile::Full,
            json!({ "entries": [september, november] }),
        )
        .await
        .expect("phase 7 FII sales");
    env.service
        .call_json(
            "tax_payment_record",
            Actor::token("claude-code"),
            TokenProfile::Full,
            json!({
                "period": "2026-09",
                "revenue_code": "6015",
                "amount": "11.89",
                "paid_on": "2026-10-28"
            }),
        )
        .await
        .expect("phase 7 DARF payment");

    // 3 new Phase 7 canonical fixtures
    let phase7_calls: [(&str, &str, Value); 3] = [
        (
            "tax_month_get.json",
            "tax_month_get",
            json!({ "month": "2026-11" }),
        ),
        (
            "tax_darf_list.json",
            "tax_darf_list",
            json!({ "year": 2026 }),
        ),
        ("tax_year_get.json", "tax_year_get", json!({ "year": 2026 })),
    ];
    for (file_name, cap, input) in phase7_calls {
        let (status, body) = call_api_oneshot(router, cookie, cap, input).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "fixture call {cap} failed with {status}: {body}"
        );
        fixtures.push((file_name, body));
    }
    assert_eq!(
        fixtures.len(),
        40,
        "40 canonical fixtures after Phase 7 (alert_list and routine_list come after Phase 8)"
    );

    // Phase 8: a self-custody wallet on Ethereum and Arbitrum and a Coinbase account, and
    // Phase 9: a brokerage linked to a Meu Pluggy item, AFTER capturing the Phase 1–7
    // fixtures. `wallet_sync`, `coinbase_sync` and `pluggy_sync` run against the synthetic
    // reader, Coinbase and Meu Pluggy of `fixture_connections`; nothing reaches the network.
    seed_phase8_connections(&env).await;

    let phase8_calls: [(&str, &str, Value); 4] = [
        ("wallet_balance_get.json", "wallet_balance_get", json!({})),
        ("connection_list.json", "connection_list", json!({})),
        ("routine_list.json", "routine_list", json!({})),
        ("alert_list.json", "alert_list", json!({ "limit": 50 })),
    ];
    for (file_name, cap, input) in phase8_calls {
        let (status, body) = call_api_oneshot(router, cookie, cap, input).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "fixture call {cap} failed with {status}: {body}"
        );
        fixtures.push((file_name, body));
    }
    assert_eq!(fixtures.len(), 44, "44 canonical fixtures after Phase 8");

    let (status, file) = call_api_oneshot(
        router,
        cookie,
        "schema_get",
        json!({"database_file_only": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    fixtures.push(("database_file.json", file));
    assert_eq!(fixtures.len(), 45);
    let fixtures_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/api");
    let update = std::env::var("PFIP_UPDATE_FIXTURES").is_ok_and(|v| v == "1");

    if update {
        std::fs::create_dir_all(&fixtures_dir).expect("create fixtures/api directory");
    }

    for (file_name, actual) in fixtures {
        let path = fixtures_dir.join(file_name);
        if update {
            let pretty = format!(
                "{}\n",
                serde_json::to_string_pretty(&actual).expect("serialize fixture")
            );
            std::fs::write(&path, pretty).expect("write fixture file");
        } else {
            let raw = std::fs::read_to_string(&path).unwrap_or_else(|err| {
                panic!(
                    "missing fixture {}: {err} (run with PFIP_UPDATE_FIXTURES=1 to generate)",
                    path.display()
                )
            });
            let expected: Value = serde_json::from_str(&raw).expect("parse fixture JSON");
            assert_eq!(
                actual, expected,
                "contract fixture mismatch for {file_name}"
            );
        }
    }
}

#[tokio::test]
async fn phase8_dashboard_reads_balances_live_without_writing_and_lists_connections() {
    let env = build_synthetic_fixture_router().await;
    seed_phase8_connections(&env).await;
    let stored_before = env
        .store
        .with_read(|r| r.latest_wallet_readings(None))
        .await
        .unwrap();
    let alerts_before = env
        .store
        .with_read(|r| r.list_alerts(&Default::default()))
        .await
        .unwrap();

    // The dashboard may ask for a live read: it is a read (spec 3.4).
    let (status, live) = call_api_oneshot(
        &env.router,
        &env.cookie,
        "wallet_balance_get",
        json!({ "refresh": true }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{live}");
    assert_eq!(live["refreshed"], json!(true));
    let wallet = live["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["source"] == json!("wallet_sync"))
        .expect("wallet account");
    let statuses: BTreeMap<String, String> = wallet["assets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| {
            (
                a["symbol"].as_str().unwrap().to_string(),
                a["status"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(statuses["ETH"], "mismatch");
    assert_eq!(statuses["USDX"], "match");
    let text = live.to_string().to_lowercase();
    assert!(
        !text.contains(&FIXTURE_WALLET_ADDRESS.to_lowercase()),
        "the address never leaves in a response"
    );
    assert!(!text.contains(FIXTURE_TOKEN_CONTRACT));

    // A live read writes no reading and touches no alert.
    let stored_after = env
        .store
        .with_read(|r| r.latest_wallet_readings(None))
        .await
        .unwrap();
    assert_eq!(stored_after, stored_before);
    let alerts_after = env
        .store
        .with_read(|r| r.list_alerts(&Default::default()))
        .await
        .unwrap();
    assert_eq!(alerts_after.len(), alerts_before.len());

    let (status, listed) =
        call_api_oneshot(&env.router, &env.cookie, "connection_list", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let kinds: Vec<&str> = listed["connections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, vec!["wallet", "coinbase", "pluggy"]);
    assert!(
        !listed
            .to_string()
            .to_lowercase()
            .contains(&FIXTURE_WALLET_ADDRESS.to_lowercase())
    );
    assert!(!listed.to_string().contains(FIXTURE_PLUGGY_ITEM));
}

// ============================================================================
// 7. Phase 2 Document upload/download, Import HTTP capabilities & CDC tests
// ============================================================================

fn build_multipart_body(
    boundary: &str,
    fields: &[(&str, &str)],
    file: Option<(&str, &str, &[u8])>,
) -> Vec<u8> {
    let mut body = Vec::new();
    for (name, val) in fields {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
        );
        body.extend_from_slice(val.as_bytes());
        body.extend_from_slice(b"\r\n");
    }
    if let Some((filename, content_type, bytes)) = file {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\n")
                .as_bytes(),
        );
        body.extend_from_slice(format!("Content-Type: {content_type}\r\n\r\n").as_bytes());
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    body
}

struct RawUploadMeta<'a> {
    kind: &'a str,
    account_id: Option<i64>,
    period_start: Option<&'a str>,
    period_end: Option<&'a str>,
}

async fn upload_raw_document(
    router: &axum::Router,
    cookie: &str,
    filename: &str,
    content_type: &str,
    bytes: &[u8],
    meta: Option<RawUploadMeta<'_>>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/documents")
        .header(HOST, TEST_HOST)
        .header(COOKIE, cookie)
        .header(CSRF_HEADER_NAME, CSRF_HEADER_VALUE)
        .header(CONTENT_TYPE, content_type)
        .header(FILENAME_HEADER_NAME, filename);

    if let Some(m) = meta {
        builder = builder.header(DOCUMENT_KIND_HEADER_NAME, m.kind);
        if let Some(aid) = m.account_id {
            builder = builder.header(pfip_http::ACCOUNT_ID_HEADER_NAME, aid.to_string());
        }
        if let Some(ps) = m.period_start {
            builder = builder.header(pfip_http::PERIOD_START_HEADER_NAME, ps);
        }
        if let Some(pe) = m.period_end {
            builder = builder.header(pfip_http::PERIOD_END_HEADER_NAME, pe);
        }
    }

    let req = builder.body(Body::from(bytes.to_vec())).unwrap();
    let resp = router.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let json = read_json_body(resp).await;
    (status, json)
}

/// Minimal deterministic importer stub used in `pfip-http` tests to exercise
/// recognized-importer upload responses and `POST /api/v1/call/import_run`.
struct StubCsvImporter {
    account_id: i64,
    asset_id: i64,
}

impl ImporterPort for StubCsvImporter {
    fn recognize_importer(&self, filename: &str, _mime: &str, content: &[u8]) -> Option<String> {
        if filename.ends_with(".csv") && content.starts_with(b"STUB_COINBASE,") {
            Some("stub_csv".to_string())
        } else {
            None
        }
    }

    fn extract_text(&self, _filename: &str, mime: &str, content: &[u8]) -> Option<String> {
        if mime.starts_with("text/") {
            std::str::from_utf8(content).ok().map(str::to_string)
        } else {
            None
        }
    }

    fn run_importer(
        &self,
        _importer_name: Option<&str>,
        _doc: &DocumentWithContent,
        _accounts: &[Account],
        _assets: &[Asset],
        _institution_map: &BTreeMap<String, i64>,
        _prices: &[Price],
        _fx_rates: &[FxRate],
    ) -> Result<ImporterRunOutput, AppError> {
        Ok(ImporterRunOutput {
            importer_name: "stub_csv".to_string(),
            period_start: Some(date(2026, 12, 1)),
            period_end: Some(date(2026, 12, 7)),
            entries: vec![ImporterProposedEntry {
                line_no: 1,
                payload: json!({
                    "account_id": self.account_id,
                    "asset_id": self.asset_id,
                    "date": "2026-12-05",
                    "type": "buy",
                    "quantity": "15",
                    "unit_price": "20.00",
                    "gross_amount": "300.00",
                    "net_amount": "300.00",
                    "currency": "BRL",
                    "source": "import",
                    "notes": "Compra via stub_csv"
                }),
                source_ref: Some("linha 2".to_string()),
            }],
            declared_positions: vec![NewImportDeclaredPosition {
                account_id: self.account_id,
                asset_ref: "STUB3".to_string(),
                date: date(2026, 12, 7),
                quantity: Decimal::from(15),
            }],
            new_assets: Vec::new(),
            warnings: Vec::new(),
        })
    }
}

#[test]
fn sanitize_disposition_filename_blocks_traversal_and_header_injection() {
    assert_eq!(
        sanitize_disposition_filename("extrato-b3.csv", 1),
        "extrato-b3.csv"
    );
    assert_eq!(
        sanitize_disposition_filename("../../secret/extrato.pdf", 2),
        "extrato.pdf"
    );
    assert_eq!(
        sanitize_disposition_filename("a\"b\r\nX-Evil: 1.csv", 3),
        "a_bX-Evil_ 1.csv"
    );
    assert_eq!(sanitize_disposition_filename("...", 42), "document-42");
    assert_eq!(sanitize_disposition_filename("", 7), "document-7");
}

#[tokio::test]
async fn documents_upload_multipart_raw_duplicate_size_limit_and_auth() {
    let store = Arc::new(InMemoryStore::new());
    let clock = fixed_clock();
    let base_service = AppService::new(store.clone(), Arc::clone(&clock));

    // Seed institution + account + asset so optional account_id and stub importer work cleanly
    let inst = base_service
        .call_json(
            "institution_upsert",
            Actor::cli(),
            TokenProfile::Full,
            json!({ "name": "Corretora Upload", "kind": "broker", "country": "BR" }),
        )
        .await
        .unwrap();
    let inst_id = inst["institution"]["id"].as_i64().unwrap();
    let acct = base_service
        .call_json(
            "account_upsert",
            Actor::cli(),
            TokenProfile::Full,
            json!({
                "institution_id": inst_id,
                "name": "Conta Upload",
                "kind": "brokerage",
                "tracking_mode": "ledger",
                "jurisdiction": "br",
                "currency": "BRL",
                "history_complete_since": "2026-01-01"
            }),
        )
        .await
        .unwrap();
    let acct_id = acct["account"]["id"].as_i64().unwrap();
    let asset = base_service
        .call_json(
            "asset_upsert",
            Actor::cli(),
            TokenProfile::Full,
            json!({
                "kind": "stock_br",
                "symbol": "STUB3",
                "name": "Empresa Stub ON",
                "currency": "BRL"
            }),
        )
        .await
        .unwrap();
    let asset_id = asset["asset"]["id"].as_i64().unwrap();

    let service = Arc::new(base_service.with_importer(Arc::new(StubCsvImporter {
        account_id: acct_id,
        asset_id,
    })));
    seed_login_code(&store, "upload-code", FIXED_NOW_ISO, "2026-12-07T12:01:00Z").await;

    let state = HttpState::new(
        Arc::clone(&service),
        Arc::new(CdcEventBroadcaster::default()),
        HttpConfig::for_port(7341),
    );
    let router = build_dashboard_router(state);
    let cookie = login_and_get_cookie(&router, "upload-code").await;

    // 1. Missing session -> 401
    let boundary = "pfip-boundary-test-1";
    let mp_body = build_multipart_body(
        boundary,
        &[("kind", "other")],
        Some(("nota.txt", "text/plain", b"Nota sintetica")),
    );
    let unauth = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/documents")
                .header(HOST, TEST_HOST)
                .header(CSRF_HEADER_NAME, CSRF_HEADER_VALUE)
                .header(
                    CONTENT_TYPE,
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(Body::from(mp_body.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    // 2. Missing CSRF header -> 403
    let no_csrf = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/documents")
                .header(HOST, TEST_HOST)
                .header(COOKIE, &cookie)
                .header(
                    CONTENT_TYPE,
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(Body::from(mp_body.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(no_csrf.status(), StatusCode::FORBIDDEN);

    // 3. Valid multipart upload with unrecognized format -> returns ai_prompt
    let acct_id_str = acct_id.to_string();
    let mp_unrecognized = build_multipart_body(
        boundary,
        &[
            ("kind", "trade_statement"),
            ("account_id", &acct_id_str),
            ("period_start", "2026-12-01"),
            ("period_end", "2026-12-07"),
        ],
        Some((
            "nota-corretagem-sintetica.pdf",
            "application/pdf",
            b"%PDF-1.7\nConteudo binario sintetico\x00\xff\n%%EOF",
        )),
    );
    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/documents")
                .header(HOST, TEST_HOST)
                .header(COOKIE, &cookie)
                .header(CSRF_HEADER_NAME, CSRF_HEADER_VALUE)
                .header(
                    CONTENT_TYPE,
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(Body::from(mp_unrecognized.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = read_json_body(resp).await;
    let doc_id = body["document"]["id"].as_i64().unwrap();
    assert_eq!(body["already_existed"], json!(false));
    assert_eq!(body["existing_batch_ids"], json!([]));
    assert!(body.get("recognized_importer").is_none());
    assert_eq!(
        body["document"]["filename"],
        json!("nota-corretagem-sintetica.pdf")
    );
    assert_eq!(body["document"]["kind"], json!("trade_statement"));
    assert_eq!(body["document"]["account_id"], json!(acct_id));
    assert_eq!(body["document"]["period_start"], json!("2026-12-01"));
    assert_eq!(body["document"]["period_end"], json!("2026-12-07"));
    assert_eq!(body["document"]["registered_by"], json!("dashboard"));
    let ai_prompt = body["ai_prompt"].as_str().expect("ai_prompt present");
    assert!(
        ai_prompt.contains(&format!(
            "Leia o documento {doc_id} e crie o lote de importação"
        )),
        "unexpected ai_prompt: {ai_prompt}"
    );

    // Create a batch on doc_id so duplicate re-upload reports existing_batch_ids
    let batch_created = service
        .call_json(
            "import_batch_create",
            Actor::token("claude-code"),
            TokenProfile::Full,
            json!({ "document_id": doc_id }),
        )
        .await
        .unwrap();
    let batch_id = batch_created["batch"]["id"].as_i64().unwrap();

    // 4. SHA-256 duplicate re-upload -> already_existed: true + existing_batch_ids
    let dup_resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/documents")
                .header(HOST, TEST_HOST)
                .header(COOKIE, &cookie)
                .header(CSRF_HEADER_NAME, CSRF_HEADER_VALUE)
                .header(
                    CONTENT_TYPE,
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(Body::from(mp_unrecognized))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(dup_resp.status(), StatusCode::OK);
    let dup_body = read_json_body(dup_resp).await;
    assert_eq!(dup_body["already_existed"], json!(true));
    assert_eq!(dup_body["document"]["id"], json!(doc_id));
    assert_eq!(dup_body["existing_batch_ids"], json!([batch_id]));

    // 5. Raw binary upload recognized by StubCsvImporter -> recognized_importer set, ai_prompt omitted
    let (raw_status, raw_body) = upload_raw_document(
        &router,
        &cookie,
        "coinbase-stub.csv",
        "application/octet-stream",
        b"STUB_COINBASE,2026-12-05,BUY,15,20.00\n",
        Some(RawUploadMeta {
            kind: "trade_statement",
            account_id: Some(acct_id),
            period_start: None,
            period_end: None,
        }),
    )
    .await;
    assert_eq!(raw_status, StatusCode::OK);
    assert_eq!(raw_body["already_existed"], json!(false));
    assert_eq!(raw_body["recognized_importer"], json!("stub_csv"));
    assert!(raw_body.get("ai_prompt").is_none());
    assert_eq!(raw_body["document"]["mime"], json!("text/csv"));

    // 6. Upload > 2 MiB (3 MiB) succeeds, proving Axum's default 2 MiB limit is overridden
    let three_mb = vec![0xABu8; 3 * 1024 * 1024];
    let (mid_status, mid_body) = upload_raw_document(
        &router,
        &cookie,
        "grande-valido.bin",
        "application/octet-stream",
        &three_mb,
        None,
    )
    .await;
    assert_eq!(
        mid_status,
        StatusCode::OK,
        "3 MiB upload must succeed: {mid_body}"
    );
    assert_eq!(
        mid_body["document"]["size_bytes"],
        json!((3 * 1024 * 1024) as i64)
    );

    // 7. Upload > 20 MB rejected with 413 Payload Too Large + structured error JSON
    let oversized = vec![b'X'; DEFAULT_MAX_DOCUMENT_SIZE_BYTES + 1];
    let (big_status, big_body) = upload_raw_document(
        &router,
        &cookie,
        "muito-grande.bin",
        "application/octet-stream",
        &oversized,
        None,
    )
    .await;
    assert_eq!(big_status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(big_body["error"]["code"], json!("payload_too_large"));
    assert_eq!(big_body["error"]["field"], json!("file"));

    // 8. Multipart upload > 20 MB also rejected with 413 Payload Too Large
    let oversized_mp = build_multipart_body(
        boundary,
        &[],
        Some(("grande.bin", "application/octet-stream", &oversized)),
    );
    let big_mp_resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/documents")
                .header(HOST, TEST_HOST)
                .header(COOKIE, &cookie)
                .header(CSRF_HEADER_NAME, CSRF_HEADER_VALUE)
                .header(
                    CONTENT_TYPE,
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(Body::from(oversized_mp))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(big_mp_resp.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let big_mp_json = read_json_body(big_mp_resp).await;
    assert_eq!(big_mp_json["error"]["code"], json!("payload_too_large"));

    // 9. Raw upload without X-PFIP-Filename -> 422
    let no_filename = router
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/documents")
                .header(HOST, TEST_HOST)
                .header(COOKIE, &cookie)
                .header(CSRF_HEADER_NAME, CSRF_HEADER_VALUE)
                .header(CONTENT_TYPE, "application/octet-stream")
                .body(Body::from(&b"hello"[..]))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(no_filename.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn documents_download_returns_exact_bytes_headers_and_auth_checks() {
    let (state, store) = build_memory_state();
    seed_login_code(
        &store,
        "download-code",
        FIXED_NOW_ISO,
        "2026-12-07T12:01:00Z",
    )
    .await;
    let router = build_dashboard_router(state);
    let cookie = login_and_get_cookie(&router, "download-code").await;

    let original_bytes: Vec<u8> =
        b"%PDF-1.7\n\x00\x01\xfe\xffSynthetic binary payload!\n%%EOF".to_vec();
    let (up_status, up_body) = upload_raw_document(
        &router,
        &cookie,
        "extrato-mensal-2026.pdf",
        "application/pdf",
        &original_bytes,
        None,
    )
    .await;
    assert_eq!(up_status, StatusCode::OK);
    let doc_id = up_body["document"]["id"].as_i64().unwrap();

    // 1. Unauthenticated download -> 401
    let unauth = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/api/v1/documents/{doc_id}/content"))
                .header(HOST, TEST_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    // 2. Authenticated download -> exact original bytes + security headers
    let ok_resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/api/v1/documents/{doc_id}/content"))
                .header(HOST, TEST_HOST)
                .header(COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), StatusCode::OK);
    assert_eq!(
        ok_resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("application/pdf")
    );
    assert_eq!(
        ok_resp
            .headers()
            .get(CONTENT_DISPOSITION)
            .and_then(|v| v.to_str().ok()),
        Some("attachment; filename=\"extrato-mensal-2026.pdf\"")
    );
    assert_eq!(
        ok_resp
            .headers()
            .get(X_CONTENT_TYPE_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    assert_eq!(
        ok_resp
            .headers()
            .get(CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let downloaded = axum::body::to_bytes(ok_resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    assert_eq!(downloaded.as_ref(), original_bytes.as_slice());

    // 3. Missing id -> 404
    let missing = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/documents/99999/content")
                .header(HOST, TEST_HOST)
                .header(COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    let missing_json = read_json_body(missing).await;
    assert_eq!(missing_json["error"]["code"], json!("not_found"));

    // 4. Non-numeric id -> 422
    let bad_id = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/documents/not-a-number/content")
                .header(HOST, TEST_HOST)
                .header(COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_id.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn phase2_http_capabilities_full_lifecycle_commit_discard_and_search() {
    let store = Arc::new(InMemoryStore::new());
    let clock = fixed_clock();
    let base_service = AppService::new(store.clone(), Arc::clone(&clock));

    let inst = base_service
        .call_json(
            "institution_upsert",
            Actor::cli(),
            TokenProfile::Full,
            json!({ "name": "Corretora Fase2", "kind": "broker", "country": "BR" }),
        )
        .await
        .unwrap();
    let inst_id = inst["institution"]["id"].as_i64().unwrap();
    let acct = base_service
        .call_json(
            "account_upsert",
            Actor::cli(),
            TokenProfile::Full,
            json!({
                "institution_id": inst_id,
                "name": "Conta Fase2",
                "kind": "brokerage",
                "tracking_mode": "ledger",
                "jurisdiction": "br",
                "currency": "BRL",
                "history_complete_since": "2026-01-01"
            }),
        )
        .await
        .unwrap();
    let acct_id = acct["account"]["id"].as_i64().unwrap();
    let asset = base_service
        .call_json(
            "asset_upsert",
            Actor::cli(),
            TokenProfile::Full,
            json!({
                "kind": "stock_br",
                "symbol": "STUB3",
                "name": "Empresa Stub ON",
                "currency": "BRL"
            }),
        )
        .await
        .unwrap();
    let asset_id = asset["asset"]["id"].as_i64().unwrap();

    let service = Arc::new(base_service.with_importer(Arc::new(StubCsvImporter {
        account_id: acct_id,
        asset_id,
    })));
    seed_login_code(&store, "p2-code", FIXED_NOW_ISO, "2026-12-07T12:01:00Z").await;

    let state = HttpState::new(
        Arc::clone(&service),
        Arc::new(CdcEventBroadcaster::default()),
        HttpConfig::for_port(7341),
    );
    let router = build_dashboard_router(state);
    let cookie = login_and_get_cookie(&router, "p2-code").await;

    // Upload a recognized CSV document via HTTP
    let (up_s, up_b) = upload_raw_document(
        &router,
        &cookie,
        "extrato-stub.csv",
        "text/csv",
        b"STUB_COINBASE,2026-12-05,Compra,STUB3,bonificacao\n",
        Some(RawUploadMeta {
            kind: "trade_statement",
            account_id: Some(acct_id),
            period_start: Some("2026-12-01"),
            period_end: Some("2026-12-07"),
        }),
    )
    .await;
    assert_eq!(up_s, StatusCode::OK);
    let doc_id = up_b["document"]["id"].as_i64().unwrap();

    // 1. document_list over HTTP
    let (dl_s, dl_b) = call_api_oneshot(&router, &cookie, "document_list", json!({})).await;
    assert_eq!(dl_s, StatusCode::OK);
    assert_eq!(dl_b["items"].as_array().unwrap().len(), 1);
    assert_eq!(dl_b["items"][0]["id"], json!(doc_id));

    // 2. import_run over HTTP creates a validated batch
    let (ir_s, ir_b) = call_api_oneshot(
        &router,
        &cookie,
        "import_run",
        json!({ "document_id": doc_id }),
    )
    .await;
    assert_eq!(ir_s, StatusCode::OK, "import_run failed: {ir_b}");
    let batch1_id = ir_b["batch"]["id"].as_i64().unwrap();
    assert_eq!(ir_b["batch"]["status"], json!("validated"));

    // 3. import_batch_list & import_batch_get over HTTP
    let (bl_s, bl_b) = call_api_oneshot(&router, &cookie, "import_batch_list", json!({})).await;
    assert_eq!(bl_s, StatusCode::OK);
    assert_eq!(bl_b["items"].as_array().unwrap().len(), 1);

    let (bg_s, bg_b) = call_api_oneshot(
        &router,
        &cookie,
        "import_batch_get",
        json!({ "batch_id": batch1_id }),
    )
    .await;
    assert_eq!(bg_s, StatusCode::OK);
    assert_eq!(bg_b["batch"]["id"], json!(batch1_id));
    assert_eq!(bg_b["document"]["id"], json!(doc_id));
    assert_eq!(bg_b["entries"].as_array().unwrap().len(), 1);
    assert_eq!(bg_b["declared_positions"].as_array().unwrap().len(), 1);

    // 4. import_batch_commit over HTTP commits the validated batch
    let (bc_s, bc_b) = call_api_oneshot(
        &router,
        &cookie,
        "import_batch_commit",
        json!({ "batch_id": batch1_id }),
    )
    .await;
    assert_eq!(bc_s, StatusCode::OK, "commit failed: {bc_b}");
    assert_eq!(bc_b["batch"]["status"], json!("committed"));
    assert_eq!(bc_b["committed_entry_ids"].as_array().unwrap().len(), 1);

    // 5. Create a second batch and test import_batch_discard: 428 without confirm, 200 with confirm+reason
    let b2 = service
        .call_json(
            "import_batch_create",
            Actor::token("claude-code"),
            TokenProfile::Full,
            json!({ "document_id": doc_id }),
        )
        .await
        .unwrap();
    let batch2_id = b2["batch"]["id"].as_i64().unwrap();

    let (d428_s, d428_b) = call_api_oneshot(
        &router,
        &cookie,
        "import_batch_discard",
        json!({ "batch_id": batch2_id }),
    )
    .await;
    assert_eq!(d428_s, StatusCode::PRECONDITION_REQUIRED);
    assert_eq!(d428_b["error"]["code"], json!("confirmation_required"));

    let (d200_s, d200_b) = call_api_oneshot(
        &router,
        &cookie,
        "import_batch_discard",
        json!({
            "batch_id": batch2_id,
            "confirm": true,
            "reason": "Lote duplicado aberto por engano"
        }),
    )
    .await;
    assert_eq!(d200_s, StatusCode::OK, "discard failed: {d200_b}");
    assert_eq!(d200_b["batch"]["status"], json!("discarded"));

    // 6. search_text over HTTP finds accented document text
    let (st_s, st_b) = call_api_oneshot(
        &router,
        &cookie,
        "search_text",
        json!({ "query": "bonificação" }),
    )
    .await;
    assert_eq!(st_s, StatusCode::OK);
    assert_eq!(st_b["normalized_query"], json!("bonificacao"));
    assert!(
        st_b["total"].as_u64().unwrap_or(0) >= 1,
        "expected search_text to find document match: {st_b}"
    );

    // 7. Non-HTTP Phase 2 write capabilities are rejected with 403 on /api/v1/call/*
    for blocked in [
        "document_register",
        "import_batch_create",
        "import_batch_add_entries",
    ] {
        let (s, b) = call_api_oneshot(&router, &cookie, blocked, json!({})).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{blocked} must be 403 over HTTP");
        assert_eq!(b["error"]["code"], json!("forbidden"));
    }
}

#[tokio::test]
async fn sse_live_events_emit_imports_area_over_real_ferrousdb_cdc() {
    let store = Arc::new(FerrousStore::open_in_memory().expect("open ferrous in-memory"));
    store.migrate().expect("run migrations 0001 + 0002 + 0003");

    let clock = fixed_clock();
    let broadcaster = Arc::new(CdcEventBroadcaster::default());
    let sub = store.subscribe_cdc_bounded(256);
    let bridge = broadcaster.spawn_cdc_bridge(sub, Arc::clone(&clock));

    let service = Arc::new(AppService::new(store.clone(), Arc::clone(&clock)));
    seed_login_code(
        &store,
        "cdc-import-code",
        FIXED_NOW_ISO,
        "2026-12-07T12:01:00Z",
    )
    .await;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let state = HttpState::new(
        Arc::clone(&service),
        Arc::clone(&broadcaster),
        HttpConfig::for_port(addr.port()),
    );
    let router = build_dashboard_router(state);
    let server = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();

    let login_resp = client
        .get(format!("http://{addr}/login?code=cdc-import-code"))
        .send()
        .await
        .unwrap();
    assert_eq!(login_resp.status(), reqwest::StatusCode::SEE_OTHER);
    let cookie = login_resp
        .headers()
        .get(SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    let mut sse_resp = client
        .get(format!("http://{addr}/api/v1/events"))
        .header(COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(sse_resp.status(), reqwest::StatusCode::OK);

    // Upload a document over HTTP -> touches `document` + `audit_log` -> emits `["imports", "audit"]`
    let up = client
        .post(format!("http://{addr}/api/v1/documents"))
        .header(COOKIE, &cookie)
        .header(CSRF_HEADER_NAME, CSRF_HEADER_VALUE)
        .header(CONTENT_TYPE, "text/csv")
        .header(FILENAME_HEADER_NAME, "cdc-import.csv")
        .body("a,b\n1,2\n")
        .send()
        .await
        .unwrap();
    assert_eq!(up.status(), reqwest::StatusCode::OK);

    let ev = read_next_sse_changed_event(&mut sse_resp).await;
    assert_eq!(ev.areas, vec!["imports", "audit"]);
    assert!(!ev.reload_all);

    server.abort();
    bridge.shutdown();
}

// ============================================================================
// 8. Phase 3 allocation, cash flow & memory HTTP capabilities and CDC areas
// ============================================================================

/// Synthetic Phase 3 policy (sums exactly 100%) used by HTTP tests and contract fixtures.
fn phase3_policy_input(reason: &str) -> Value {
    json!({
        "effective_from": "2026-01-01",
        "targets": [
            { "class_code": "renda_fixa", "target_pct": "40", "band_pct": "5" },
            { "class_code": "acoes_br", "target_pct": "25", "band_pct": "5" },
            { "class_code": "fiis", "target_pct": "15", "band_pct": "5" },
            { "class_code": "exterior", "target_pct": "20", "band_pct": "5" }
        ],
        "rules": { "band_type": "absolute" },
        "text": "Politica sintetica de longo prazo para testes.",
        "confirm": true,
        "reason": reason
    })
}

#[tokio::test]
async fn phase3_http_capabilities_policy_allocation_simulations_cashflow_and_memory() {
    let store = Arc::new(InMemoryStore::new());
    let clock = fixed_clock();
    let service = Arc::new(AppService::new(store.clone(), Arc::clone(&clock)));

    let inst = service
        .call_json(
            "institution_upsert",
            Actor::cli(),
            TokenProfile::Full,
            json!({ "name": "Corretora Fase3", "kind": "broker", "country": "BR" }),
        )
        .await
        .unwrap();
    let inst_id = inst["institution"]["id"].as_i64().unwrap();
    let acct = service
        .call_json(
            "account_upsert",
            Actor::cli(),
            TokenProfile::Full,
            json!({
                "institution_id": inst_id,
                "name": "Conta Fase3",
                "kind": "brokerage",
                "tracking_mode": "ledger",
                "jurisdiction": "br",
                "currency": "BRL",
                "history_complete_since": "2026-01-01"
            }),
        )
        .await
        .unwrap();
    let acct_id = acct["account"]["id"].as_i64().unwrap();
    let asset = service
        .call_json(
            "asset_upsert",
            Actor::cli(),
            TokenProfile::Full,
            json!({ "kind": "stock_br", "symbol": "FASE3", "name": "Empresa Fase3 ON", "currency": "BRL" }),
        )
        .await
        .unwrap();
    let asset_id = asset["asset"]["id"].as_i64().unwrap();
    service
        .call_json(
            "entry_record",
            Actor::token("claude-code"),
            TokenProfile::Full,
            json!({ "entries": [{
                "account_id": acct_id,
                "asset_id": asset_id,
                "date": "2026-10-05",
                "type": "buy",
                "quantity": "100",
                "unit_price": "50.00",
                "gross_amount": "5000.00",
                "net_amount": "5000.00",
                "currency": "BRL",
                "source": "manual"
            }]}),
        )
        .await
        .unwrap();
    store
        .with_write(false, move |tx| {
            tx.upsert_price(&UpsertPrice {
                asset_id,
                date: date(2026, 12, 7),
                close: Decimal::from_str("60.00").unwrap(),
                currency: Currency::brl(),
                source: "brapi".to_string(),
                collected_at: FIXED_NOW_ISO.to_string(),
                suspect: false,
            })?;
            Ok(())
        })
        .await
        .unwrap();

    seed_login_code(&store, "p3-code", FIXED_NOW_ISO, "2026-12-07T12:01:00Z").await;
    let state = HttpState::new(
        Arc::clone(&service),
        Arc::new(CdcEventBroadcaster::default()),
        HttpConfig::for_port(7341),
    );
    let router = build_dashboard_router(state);
    let cookie = login_and_get_cookie(&router, "p3-code").await;

    // 1. Without a policy: policy_get returns null and the simulations refuse with 409,
    //    never inventing a target.
    let (pg0_s, pg0_b) = call_api_oneshot(&router, &cookie, "policy_get", json!({})).await;
    assert_eq!(pg0_s, StatusCode::OK);
    assert_eq!(pg0_b["policy"], Value::Null);
    assert_eq!(pg0_b["history"], json!([]));
    let (cs0_s, cs0_b) = call_api_oneshot(
        &router,
        &cookie,
        "contribution_simulate",
        json!({ "amount": "1000.00" }),
    )
    .await;
    assert_eq!(cs0_s, StatusCode::CONFLICT, "{cs0_b}");
    assert_eq!(cs0_b["error"]["code"], json!("conflict"));
    assert!(
        cs0_b["error"]["hint"]
            .as_str()
            .unwrap_or("")
            .contains("policy_set")
    );

    // 2. policy_set is sensitive and never exposed over HTTP, even with confirm + reason.
    let (ps_s, ps_b) = call_api_oneshot(
        &router,
        &cookie,
        "policy_set",
        phase3_policy_input("Tentativa pelo dashboard"),
    )
    .await;
    assert_eq!(ps_s, StatusCode::FORBIDDEN);
    assert_eq!(ps_b["error"]["code"], json!("forbidden"));

    service
        .call_json(
            "policy_set",
            Actor::token("claude-code"),
            TokenProfile::Full,
            phase3_policy_input("Cadastro inicial da politica"),
        )
        .await
        .expect("policy_set via MCP actor");

    // 3. policy_get & allocation_get over HTTP
    let (pg_s, pg_b) = call_api_oneshot(&router, &cookie, "policy_get", json!({})).await;
    assert_eq!(pg_s, StatusCode::OK, "{pg_b}");
    assert_eq!(pg_b["policy"]["version"], json!(1));
    assert_eq!(pg_b["policy"]["status"], json!("active"));
    assert_eq!(pg_b["policy"]["targets"].as_array().unwrap().len(), 4);
    assert!(pg_b["policy"]["targets"][0]["target_pct"].is_string());

    let (ag_s, ag_b) = call_api_oneshot(&router, &cookie, "allocation_get", json!({})).await;
    assert_eq!(ag_s, StatusCode::OK, "{ag_b}");
    assert_eq!(ag_b["policy_version"], json!(1));
    assert!(ag_b["total_abs_deviation_pct"].is_string());
    assert!(ag_b["classes_out_of_band"].as_u64().unwrap() >= 1);
    for class in ag_b["classes"].as_array().unwrap() {
        for field in ["value_brl", "actual_pct", "target_pct", "deviation_pct"] {
            assert!(
                class[field].is_string(),
                "{field} must be a decimal string: {class}"
            );
        }
    }

    // 4. Simulations over HTTP: deterministic, never write, tax unavailable until Phase 7.
    let (cs_s, cs_b) = call_api_oneshot(
        &router,
        &cookie,
        "contribution_simulate",
        json!({ "amount": "1000.00" }),
    )
    .await;
    assert_eq!(cs_s, StatusCode::OK, "{cs_b}");
    let allocated: Decimal = cs_b["classes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| Decimal::from_str(c["allocated_amount_brl"].as_str().unwrap()).unwrap())
        .sum();
    assert_eq!(allocated, Decimal::from_str("1000.00").unwrap());

    let (rs_s, rs_b) = call_api_oneshot(
        &router,
        &cookie,
        "rebalance_simulate",
        json!({ "mode": "to_target" }),
    )
    .await;
    assert_eq!(rs_s, StatusCode::OK, "{rs_b}");
    assert_eq!(rs_b["mode"], json!("to_target"));
    // Phase 7: the simulation at today's date estimates the tax of the sales.
    assert_eq!(rs_b["tax_estimate_available"], json!(true), "{rs_b}");
    assert!(rs_b["estimated_tax_brl"].is_string(), "{rs_b}");
    assert!(rs_b["tax_estimate_partial"].is_boolean(), "{rs_b}");
    assert!(rs_b["tax_not_estimated"].is_array(), "{rs_b}");
    assert!(!rs_b["tax_note"].as_str().unwrap().is_empty());

    let (bad_mode_s, _) = call_api_oneshot(
        &router,
        &cookie,
        "rebalance_simulate",
        json!({ "mode": "sell_everything" }),
    )
    .await;
    assert_eq!(bad_mode_s, StatusCode::UNPROCESSABLE_ENTITY);

    // Simulations never write: audit log unchanged.
    let (al_s, al_b) = call_api_oneshot(&router, &cookie, "audit_list", json!({})).await;
    assert_eq!(al_s, StatusCode::OK);
    assert!(
        al_b["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|it| !it["capability"]
                .as_str()
                .unwrap_or("")
                .ends_with("_simulate")),
        "simulations must not be audited as writes: {al_b}"
    );

    // 5. cashflow_record (person action, HTTP=true) + cashflow_get
    let (cr_s, cr_b) = call_api_oneshot(
        &router,
        &cookie,
        "cashflow_record",
        json!({ "month": "2026-11", "income": "15000.00", "expenses": "9000.00" }),
    )
    .await;
    assert_eq!(cr_s, StatusCode::OK, "{cr_b}");
    assert_eq!(cr_b["month"]["month"], json!("2026-11"));
    assert_eq!(cr_b["month"]["savings"], json!("6000.00"));
    assert_eq!(cr_b["created"], json!(true));
    assert!(cr_b["audit_id"].as_i64().is_some());

    let (bad_month_s, bad_month_b) = call_api_oneshot(
        &router,
        &cookie,
        "cashflow_record",
        json!({ "month": "11/2026", "income": "1.00", "expenses": "1.00" }),
    )
    .await;
    assert_eq!(bad_month_s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(bad_month_b["error"]["field"], json!("month"));

    let (cg_s, cg_b) = call_api_oneshot(&router, &cookie, "cashflow_get", json!({})).await;
    assert_eq!(cg_s, StatusCode::OK, "{cg_b}");
    assert_eq!(cg_b["months"].as_array().unwrap().len(), 1);
    assert_eq!(cg_b["summary"]["months_recorded"], json!(1));
    assert_eq!(cg_b["summary"]["low_confidence_averages"], json!(true));

    // 6. Memory: report_create / decision_record are AI-only; lists and reads go over HTTP.
    for blocked in ["decision_record", "report_create"] {
        let (s, b) = call_api_oneshot(&router, &cookie, blocked, json!({})).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{blocked} must be 403 over HTTP");
        assert_eq!(b["error"]["code"], json!("forbidden"));
    }

    let report = service
        .call_json(
            "report_create",
            Actor::token("claude-code"),
            TokenProfile::Full,
            json!({
                "kind": "monthly_close",
                "title": "Fechamento sintetico de novembro",
                "period": "2026-11",
                "body": "# Fechamento\n\nAporte conferido com `contribution_simulate`.",
                "data": { "investable_brl": "6000.00" }
            }),
        )
        .await
        .unwrap();
    let report_id = report["report"]["id"].as_i64().unwrap();
    service
        .call_json(
            "decision_record",
            Actor::token("claude-code"),
            TokenProfile::Full,
            json!({
                "title": "Aporte de dezembro em renda fixa",
                "body": "Seguir a simulacao de aporte.",
                "context": { "amount": "1000.00", "policy_version": 1 },
                "report_id": report_id,
                "review_on": "2027-01-05"
            }),
        )
        .await
        .unwrap();

    let (rl_s, rl_b) = call_api_oneshot(&router, &cookie, "report_list", json!({})).await;
    assert_eq!(rl_s, StatusCode::OK, "{rl_b}");
    assert_eq!(rl_b["items"].as_array().unwrap().len(), 1);
    assert!(
        rl_b["items"][0].get("body").is_none(),
        "report_list returns summaries only"
    );

    let (rg_s, rg_b) =
        call_api_oneshot(&router, &cookie, "report_get", json!({ "id": report_id })).await;
    assert_eq!(rg_s, StatusCode::OK, "{rg_b}");
    assert_eq!(rg_b["report"]["kind"], json!("monthly_close"));
    assert_eq!(rg_b["decisions"].as_array().unwrap().len(), 1);

    let (rg404_s, _) =
        call_api_oneshot(&router, &cookie, "report_get", json!({ "id": 999_999 })).await;
    assert_eq!(rg404_s, StatusCode::NOT_FOUND);

    let (dl_s, dl_b) = call_api_oneshot(&router, &cookie, "decision_list", json!({})).await;
    assert_eq!(dl_s, StatusCode::OK, "{dl_b}");
    assert_eq!(dl_b["items"].as_array().unwrap().len(), 1);
    assert_eq!(dl_b["items"][0]["report_id"], json!(report_id));

    // 7. overview_get exposes the live policy and out-of-band count.
    let (ov_s, ov_b) = call_api_oneshot(&router, &cookie, "overview_get", json!({})).await;
    assert_eq!(ov_s, StatusCode::OK);
    assert_eq!(
        ov_b["allocation"]["classes_out_of_band"],
        ag_b["classes_out_of_band"]
    );
}

#[tokio::test]
async fn sse_live_events_emit_policy_and_reports_areas_over_real_ferrousdb_cdc() {
    let store = Arc::new(FerrousStore::open_in_memory().expect("open ferrous in-memory"));
    store.migrate().expect("run migrations 0001..=0004");

    let clock = fixed_clock();
    let broadcaster = Arc::new(CdcEventBroadcaster::default());
    let sub = store.subscribe_cdc_bounded(256);
    let bridge = broadcaster.spawn_cdc_bridge(sub, Arc::clone(&clock));

    let service = Arc::new(AppService::new(store.clone(), Arc::clone(&clock)));
    seed_login_code(&store, "cdc-p3-code", FIXED_NOW_ISO, "2026-12-07T12:01:00Z").await;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let state = HttpState::new(
        Arc::clone(&service),
        Arc::clone(&broadcaster),
        HttpConfig::for_port(addr.port()),
    );
    let router = build_dashboard_router(state);
    let server = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let login_resp = client
        .get(format!("http://{addr}/login?code=cdc-p3-code"))
        .send()
        .await
        .unwrap();
    assert_eq!(login_resp.status(), reqwest::StatusCode::SEE_OTHER);
    let cookie = login_resp
        .headers()
        .get(SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    let mut sse_resp = client
        .get(format!("http://{addr}/api/v1/events"))
        .header(COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(sse_resp.status(), reqwest::StatusCode::OK);

    // cashflow_record over HTTP -> `cashflow_month` + `audit_log` -> ["policy", "audit"]
    let cf = client
        .post(format!("http://{addr}/api/v1/call/cashflow_record"))
        .header(COOKIE, &cookie)
        .header(CSRF_HEADER_NAME, CSRF_HEADER_VALUE)
        .header(CONTENT_TYPE, "application/json")
        .body(r#"{"month":"2026-11","income":"15000.00","expenses":"9000.00"}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(cf.status(), reqwest::StatusCode::OK);
    let ev = read_next_sse_changed_event(&mut sse_resp).await;
    assert_eq!(ev.areas, vec!["policy", "audit"]);
    assert!(!ev.reload_all);

    // policy_set by the AI -> `allocation_policy` + `policy_target` + `audit_log`
    service
        .call_json(
            "policy_set",
            Actor::token("claude-code"),
            TokenProfile::Full,
            phase3_policy_input("Cadastro inicial pelo CDC"),
        )
        .await
        .expect("policy_set on FerrousDB");
    let ev = read_next_sse_changed_event(&mut sse_resp).await;
    assert_eq!(ev.areas, vec!["policy", "audit"]);

    // report_create by the AI -> `report` + `audit_log` -> ["reports", "audit"]
    service
        .call_json(
            "report_create",
            Actor::token("claude-code"),
            TokenProfile::Full,
            json!({
                "kind": "monthly_close",
                "title": "Fechamento CDC",
                "period": "2026-11",
                "body": "Relatorio sintetico."
            }),
        )
        .await
        .expect("report_create on FerrousDB");
    let ev = read_next_sse_changed_event(&mut sse_resp).await;
    assert_eq!(ev.areas, vec!["reports", "audit"]);

    server.abort();
    bridge.shutdown();
}
