//! Meu Pluggy client against a local HTTP server with synthetic answers
//! (`fase-9-open-finance.md`, sections 2.1, 2.3 and 5). No real network: the
//! client id, the secret, the API keys, the item and investment ids and every
//! amount are fictitious.

use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use jiff::civil::date;
use pfip_app::{AppErrorCode, ConnectionPort, PluggyPaymentCheck};
use pfip_connect::{
    ChainBudget, ChainQuery, ChainReadOutcome, ChainReader, ConnectAdapter,
    DEFAULT_PLUGGY_BASE_URL, MAX_RATE_LIMIT_RETRIES, PluggyApi, PluggyClient, PluggyCredentials,
    PluggyError, pluggy_app_error,
};
use pfip_domain::decimal_from_number_text;
use rust_decimal::Decimal;
use serde_json::{Value, json};
use tokio::net::TcpListener;

const CLIENT_ID: &str = "0f1e2d3c-0000-4000-8000-00000000c1d1";
const CLIENT_SECRET: &str = "fake-client-secret-not-real-0001";
const API_KEY: &str = "fake-api-key-0001";
const API_KEY_2: &str = "fake-api-key-0002";
const ITEM_ID: &str = "7c4f0b6e-0000-4000-8000-000000000001";
const INVESTMENT_ID: &str = "7c4f0b6e-0000-4000-8000-0000000000a1";
/// A provider message that echoes what must never reach an error.
const PROVIDER_MESSAGE: &str = "provider says: item 7c4f0b6e-0000-4000-8000-000000000001 secret fake-client-secret-not-real-0001";

// ---------------------------------------------------------------------------
// Mock server
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Req {
    method: Method,
    path: String,
    query: String,
    api_key: Option<String>,
    content_type: Option<String>,
    user_agent: Option<String>,
    body: String,
}

impl Req {
    fn is_auth(&self) -> bool {
        self.method == Method::POST && self.path == "/auth"
    }

    /// `METHOD path?query`, for assertions on the order of requests.
    fn line(&self) -> String {
        if self.query.is_empty() {
            format!("{} {}", self.method, self.path)
        } else {
            format!("{} {}?{}", self.method, self.path, self.query)
        }
    }
}

struct Reply {
    status: u16,
    /// Raw text: number literals stay exactly as written here.
    body: String,
    retry_after: Option<&'static str>,
}

fn raw(status: u16, body: &str) -> Reply {
    Reply {
        status,
        body: body.to_string(),
        retry_after: None,
    }
}

fn ok(body: Value) -> Reply {
    raw(200, &body.to_string())
}

fn error_body(status: u16, code_description: &str) -> Reply {
    raw(
        status,
        &json!({
            "code": status,
            "codeDescription": code_description,
            "message": PROVIDER_MESSAGE,
            "providerMessage": PROVIDER_MESSAGE,
        })
        .to_string(),
    )
}

fn limited(retry_after: &'static str) -> Reply {
    Reply {
        status: 429,
        body: json!({"code": 429, "message": "Too many requests"}).to_string(),
        retry_after: Some(retry_after),
    }
}

type Responder = Arc<dyn Fn(&Req) -> Reply + Send + Sync>;

#[derive(Clone)]
struct Mock {
    responder: Responder,
    requests: Arc<Mutex<Vec<Req>>>,
}

async fn handle(
    State(mock): State<Mock>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    };
    let req = Req {
        method,
        path: uri.path().to_string(),
        query: uri.query().unwrap_or_default().to_string(),
        api_key: header("x-api-key"),
        content_type: header("content-type"),
        user_agent: header("user-agent"),
        body: String::from_utf8_lossy(&body).to_string(),
    };
    mock.requests.lock().unwrap().push(req.clone());
    let reply = (mock.responder)(&req);
    let mut response = (
        StatusCode::from_u16(reply.status).unwrap(),
        [("content-type", "application/json")],
        reply.body,
    )
        .into_response();
    if let Some(retry_after) = reply.retry_after {
        response
            .headers_mut()
            .insert("retry-after", HeaderValue::from_static(retry_after));
    }
    response
}

struct Harness {
    client: PluggyClient,
    base_url: String,
    requests: Arc<Mutex<Vec<Req>>>,
}

impl Harness {
    fn requests(&self) -> Vec<Req> {
        self.requests.lock().unwrap().clone()
    }

    fn lines(&self) -> Vec<String> {
        self.requests().iter().map(Req::line).collect()
    }

    fn auth_count(&self) -> usize {
        self.requests().iter().filter(|r| r.is_auth()).count()
    }
}

fn credentials() -> PluggyCredentials {
    PluggyCredentials::new(CLIENT_ID, CLIENT_SECRET).unwrap()
}

async fn spawn(responder: impl Fn(&Req) -> Reply + Send + Sync + 'static) -> Harness {
    let mock = Mock {
        responder: Arc::new(responder),
        requests: Arc::new(Mutex::new(Vec::new())),
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let requests = mock.requests.clone();
    let app = Router::new().fallback(handle).with_state(mock);
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let base_url = format!("http://{addr}");
    let client = PluggyClient::new(credentials(), base_url.clone())
        .unwrap()
        .with_rate_limit_wait_cap(Duration::from_millis(5));
    Harness {
        client,
        base_url,
        requests,
    }
}

/// Answers `POST /auth` with [`API_KEY`] and refuses any data call without it;
/// every other request goes to `data`.
fn with_auth(
    data: impl Fn(&Req) -> Reply + Send + Sync + 'static,
) -> impl Fn(&Req) -> Reply + Send + Sync + 'static {
    move |req| {
        if req.is_auth() {
            return ok(json!({ "apiKey": API_KEY }));
        }
        if req.api_key.as_deref() != Some(API_KEY) {
            return error_body(401, "UNAUTHORIZED");
        }
        data(req)
    }
}

fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).unwrap()
}

fn ids(values: &[Value]) -> Vec<&str> {
    values.iter().map(|v| v["id"].as_str().unwrap()).collect()
}

// ---------------------------------------------------------------------------
// Credentials and construction
// ---------------------------------------------------------------------------

#[test]
fn credentials_hide_both_values_and_refuse_empty_ones() {
    let creds = PluggyCredentials::new(format!("  {CLIENT_ID}\n"), CLIENT_SECRET).unwrap();
    let text = format!("{creds:?}");
    assert!(!text.contains(CLIENT_ID), "{text}");
    assert!(!text.contains(CLIENT_SECRET), "{text}");
    assert!(text.contains("[REDACTED]"));

    for (id, secret) in [("", CLIENT_SECRET), (CLIENT_ID, "  "), (" ", "")] {
        assert_eq!(
            PluggyCredentials::new(id, secret).unwrap_err(),
            PluggyError::EmptyCredentials
        );
    }
}

#[test]
fn base_url_must_be_a_bare_http_origin() {
    let client = PluggyClient::new(credentials(), DEFAULT_PLUGGY_BASE_URL).unwrap();
    let text = format!("{client:?}");
    assert!(!text.contains(CLIENT_ID), "{text}");
    assert!(!text.contains(CLIENT_SECRET), "{text}");
    assert!(PluggyClient::new(credentials(), "http://127.0.0.1:8080/").is_ok());
    for bad in [
        "api.pluggy.ai",
        "ftp://api.pluggy.ai",
        "https://api.pluggy.ai/v2",
        "https://user:pass@api.pluggy.ai",
        "https://api.pluggy.ai?x=1",
        "https://api.pluggy.ai#x",
        "",
    ] {
        assert_eq!(
            PluggyClient::new(credentials(), bad).unwrap_err(),
            PluggyError::InvalidBaseUrl,
            "{bad}"
        );
    }
}

// ---------------------------------------------------------------------------
// Authentication and the payment check (section 2.1)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn check_authenticates_and_has_no_payment_query() {
    let harness = spawn(with_auth(|req| {
        panic!("only POST /auth is expected, got {}", req.line())
    }))
    .await;

    assert_eq!(
        harness.client.check().await.unwrap(),
        PluggyPaymentCheck::NoCheck
    );

    let requests = harness.requests();
    assert_eq!(requests.len(), 1);
    let auth = &requests[0];
    assert_eq!(auth.line(), "POST /auth");
    assert_eq!(
        auth.user_agent.as_deref(),
        Some(concat!("pfip/", env!("CARGO_PKG_VERSION")))
    );
    assert!(
        auth.content_type
            .as_deref()
            .is_some_and(|c| c.starts_with("application/json"))
    );
    let body: Value = serde_json::from_str(&auth.body).unwrap();
    assert_eq!(
        body,
        json!({ "clientId": CLIENT_ID, "clientSecret": CLIENT_SECRET })
    );
    assert_eq!(auth.api_key, None, "the auth call carries no API key");
    assert_eq!(harness.client.calls(), 1);
}

#[tokio::test]
async fn check_always_authenticates_again() {
    let harness = spawn(with_auth(|req| panic!("unexpected {}", req.line()))).await;
    harness.client.check().await.unwrap();
    harness.client.check().await.unwrap();
    assert_eq!(harness.lines(), vec!["POST /auth", "POST /auth"]);
    assert_eq!(harness.client.calls(), 2);
}

#[tokio::test]
async fn only_post_is_the_authentication() {
    // A whole read: check, item, accounts, investments, transactions.
    let harness = spawn(with_auth(|req| match req.path.as_str() {
        "/accounts" => ok(json!({ "page": 1, "total": 0, "totalPages": 1, "results": [] })),
        p if p.starts_with("/items/") => ok(json!({ "id": ITEM_ID, "status": "UPDATED" })),
        _ => ok(json!({ "results": [], "next": null })),
    }))
    .await;
    harness.client.check().await.unwrap();
    harness.client.item(ITEM_ID).await.unwrap();
    harness.client.bank_accounts(ITEM_ID).await.unwrap();
    harness.client.investments(ITEM_ID).await.unwrap();
    harness
        .client
        .investment_transactions(INVESTMENT_ID, date(2026, 12, 1))
        .await
        .unwrap();
    for req in harness.requests() {
        assert!(
            req.method == Method::GET || req.is_auth(),
            "only GET besides POST /auth: {}",
            req.line()
        );
        assert!(!req.path.contains("payment"), "{}", req.line());
        assert!(!req.path.contains("smart-transfer"), "{}", req.line());
    }
}

#[tokio::test]
async fn wrong_client_keys_are_refused() {
    let harness = spawn(|_| error_body(401, "CLIENT_KEYS_UNAUTHORIZED")).await;
    let error = harness.client.check().await.unwrap_err();
    assert_eq!(error, PluggyError::CredentialsRefused { status: 401 });
    assert!(!error.is_retryable());
    assert_eq!(
        harness.client.calls(),
        1,
        "no retry of a refused credential"
    );
}

#[tokio::test]
async fn disabled_client_is_refused() {
    let harness = spawn(|_| error_body(401, "CLIENT_DISABLED")).await;
    assert_eq!(
        harness.client.check().await.unwrap_err(),
        PluggyError::CredentialsRefused { status: 401 }
    );
}

#[tokio::test]
async fn expired_secret_is_its_own_error() {
    let harness = spawn(|_| error_body(401, "CLIENT_SECRET_EXPIRED")).await;
    let error = harness.client.check().await.unwrap_err();
    assert_eq!(error, PluggyError::SecretExpired);
    assert!(!error.is_retryable());
}

#[tokio::test]
async fn ip_outside_the_allow_list_is_its_own_error() {
    let harness = spawn(|_| error_body(403, "CLIENT_IP_NOT_ALLOWED")).await;
    assert_eq!(
        harness.client.check().await.unwrap_err(),
        PluggyError::IpNotAllowed
    );
}

#[tokio::test]
async fn auth_without_an_api_key_is_malformed() {
    let harness = spawn(|_| ok(json!({ "accessToken": "x" }))).await;
    assert!(matches!(
        harness.client.check().await.unwrap_err(),
        PluggyError::Malformed { .. }
    ));
    let harness = spawn(|_| ok(json!({ "apiKey": "" }))).await;
    assert!(matches!(
        harness.client.check().await.unwrap_err(),
        PluggyError::Malformed { .. }
    ));
}

#[tokio::test]
async fn auth_server_error_is_retryable() {
    let harness = spawn(|_| error_body(503, "SERVICE_UNAVAILABLE")).await;
    let error = harness.client.check().await.unwrap_err();
    assert!(matches!(error, PluggyError::Http { status: 503, .. }));
    assert!(error.is_retryable());
}

// ---------------------------------------------------------------------------
// The API key: cached, renewed by age and once on 401
// ---------------------------------------------------------------------------

#[tokio::test]
async fn the_api_key_is_sent_and_reused() {
    let harness = spawn(with_auth(|_| {
        ok(json!({ "id": ITEM_ID, "status": "UPDATED" }))
    }))
    .await;
    harness.client.item(ITEM_ID).await.unwrap();
    harness.client.item(ITEM_ID).await.unwrap();
    let requests = harness.requests();
    assert_eq!(
        harness.lines(),
        vec![
            "POST /auth".to_string(),
            format!("GET /items/{ITEM_ID}"),
            format!("GET /items/{ITEM_ID}")
        ]
    );
    assert_eq!(requests[1].api_key.as_deref(), Some(API_KEY));
    assert_eq!(requests[2].api_key.as_deref(), Some(API_KEY));
    assert_eq!(harness.client.calls(), 3);
}

#[tokio::test]
async fn check_renews_the_key_used_by_reads() {
    let auths = Arc::new(AtomicUsize::new(0));
    let counter = auths.clone();
    let harness = spawn(move |req| {
        if req.is_auth() {
            let n = counter.fetch_add(1, Ordering::SeqCst);
            return ok(json!({ "apiKey": if n == 0 { API_KEY } else { API_KEY_2 } }));
        }
        ok(json!({ "id": ITEM_ID, "seen_key": req.api_key }))
    })
    .await;
    harness.client.check().await.unwrap();
    assert_eq!(
        harness.client.item(ITEM_ID).await.unwrap()["seen_key"],
        API_KEY
    );
    harness.client.check().await.unwrap();
    assert_eq!(
        harness.client.item(ITEM_ID).await.unwrap()["seen_key"],
        API_KEY_2
    );
    assert_eq!(harness.auth_count(), 2);
}

#[tokio::test]
async fn an_old_key_is_renewed_before_use() {
    let harness = spawn(with_auth(|_| ok(json!({ "id": ITEM_ID })))).await;
    // Every key counts as older than the limit.
    let client = PluggyClient::new(credentials(), harness.base_url.clone())
        .unwrap()
        .with_key_max_age(Duration::ZERO);
    client.item(ITEM_ID).await.unwrap();
    client.item(ITEM_ID).await.unwrap();
    assert_eq!(
        harness.lines(),
        vec![
            "POST /auth".to_string(),
            format!("GET /items/{ITEM_ID}"),
            "POST /auth".to_string(),
            format!("GET /items/{ITEM_ID}")
        ]
    );
}

#[tokio::test]
async fn a_401_renews_the_key_once() {
    let auths = Arc::new(AtomicUsize::new(0));
    let counter = auths.clone();
    let harness = spawn(move |req| {
        if req.is_auth() {
            let n = counter.fetch_add(1, Ordering::SeqCst);
            return ok(json!({ "apiKey": if n == 0 { API_KEY } else { API_KEY_2 } }));
        }
        // The first key "expired" on the server side.
        if req.api_key.as_deref() == Some(API_KEY_2) {
            ok(json!({ "id": ITEM_ID, "status": "UPDATED" }))
        } else {
            error_body(401, "UNAUTHORIZED")
        }
    })
    .await;
    let item = harness.client.item(ITEM_ID).await.unwrap();
    assert_eq!(item["status"], "UPDATED");
    assert_eq!(
        harness.lines(),
        vec![
            "POST /auth".to_string(),
            format!("GET /items/{ITEM_ID}"),
            "POST /auth".to_string(),
            format!("GET /items/{ITEM_ID}")
        ]
    );
    // The new key stays: no third authentication.
    harness.client.item(ITEM_ID).await.unwrap();
    assert_eq!(harness.auth_count(), 2);
    assert_eq!(harness.client.calls(), 5);
}

#[tokio::test]
async fn a_second_401_is_an_error() {
    let harness = spawn(|req| {
        if req.is_auth() {
            ok(json!({ "apiKey": API_KEY }))
        } else {
            error_body(401, "UNAUTHORIZED")
        }
    })
    .await;
    let error = harness.client.item(ITEM_ID).await.unwrap_err();
    assert!(matches!(error, PluggyError::Http { status: 401, .. }));
    assert_eq!(harness.auth_count(), 2, "one renewal, not a loop");
    assert_eq!(harness.requests().len(), 4);
}

#[tokio::test]
async fn an_expired_secret_on_renewal_stops_the_read() {
    let auths = Arc::new(AtomicUsize::new(0));
    let counter = auths.clone();
    let harness = spawn(move |req| {
        if req.is_auth() {
            return if counter.fetch_add(1, Ordering::SeqCst) == 0 {
                ok(json!({ "apiKey": API_KEY }))
            } else {
                error_body(401, "CLIENT_SECRET_EXPIRED")
            };
        }
        error_body(401, "UNAUTHORIZED")
    })
    .await;
    assert_eq!(
        harness.client.item(ITEM_ID).await.unwrap_err(),
        PluggyError::SecretExpired
    );
}

// ---------------------------------------------------------------------------
// Item (section 2.3)
// ---------------------------------------------------------------------------

fn item_body(status: &str, execution_status: &str, error: Value) -> String {
    format!(
        r#"{{"id": "{ITEM_ID}", "status": "{status}", "executionStatus": "{execution_status}",
            "lastUpdatedAt": "2026-12-10T02:30:00.000Z", "consentExpiresAt": "2027-06-01T00:00:00.000Z",
            "statusDetail": {{"investments": {{"isUpdated": true, "lastUpdatedAt": null, "warnings": []}}}},
            "error": {error}, "connector": {{"id": 200, "name": "MeuPluggy"}}}}"#
    )
}

#[tokio::test]
async fn item_is_returned_as_sent_for_every_status() {
    let cases = [
        ("UPDATED", "SUCCESS", Value::Null),
        ("UPDATED", "PARTIAL_SUCCESS", Value::Null),
        ("UPDATING", "LOGIN_IN_PROGRESS", Value::Null),
        (
            "LOGIN_ERROR",
            "USER_AUTHORIZATION_EXPIRED",
            json!({"code": "USER_AUTHORIZATION_EXPIRED", "message": "x"}),
        ),
        (
            "OUTDATED",
            "ERROR",
            json!({"code": "SITE_NOT_AVAILABLE", "message": "x", "providerMessage": "y"}),
        ),
        ("WAITING_USER_INPUT", "WAITING_USER_MFA", Value::Null),
    ];
    for (status, execution_status, error) in cases {
        let body = item_body(status, execution_status, error.clone());
        let harness = spawn(with_auth(move |req| {
            assert_eq!(req.path, format!("/items/{ITEM_ID}"));
            raw(200, &body)
        }))
        .await;
        let item = harness.client.item(ITEM_ID).await.unwrap();
        assert_eq!(item["status"], status);
        assert_eq!(item["executionStatus"], execution_status);
        assert_eq!(item["lastUpdatedAt"], "2026-12-10T02:30:00.000Z");
        assert_eq!(item["consentExpiresAt"], "2027-06-01T00:00:00.000Z");
        assert_eq!(item["statusDetail"]["investments"]["isUpdated"], true);
        assert_eq!(item["error"], error);
        // The connector id is a JSON number: it comes back as its text.
        assert_eq!(item["connector"]["id"], "200");
    }
}

#[tokio::test]
async fn missing_item_is_not_found() {
    let harness = spawn(with_auth(|_| error_body(404, "ITEM_NOT_FOUND"))).await;
    let error = harness.client.item(ITEM_ID).await.unwrap_err();
    assert_eq!(error, PluggyError::ItemNotFound);
    assert!(!error.is_retryable());
}

#[tokio::test]
async fn item_that_is_not_an_object_is_malformed() {
    let harness = spawn(with_auth(|_| ok(json!([1, 2])))).await;
    assert!(matches!(
        harness.client.item(ITEM_ID).await.unwrap_err(),
        PluggyError::Malformed { .. }
    ));
}

// ---------------------------------------------------------------------------
// Accounts: page/totalPages, only BANK
// ---------------------------------------------------------------------------

#[tokio::test]
async fn bank_accounts_follow_every_page_and_keep_only_bank() {
    let harness = spawn(with_auth(|req| {
        assert_eq!(req.path, "/accounts");
        let query: BTreeMap<&str, &str> = req
            .query
            .split('&')
            .filter_map(|kv| kv.split_once('='))
            .collect();
        assert_eq!(query["itemId"], ITEM_ID);
        assert_eq!(query["type"], "BANK");
        match query["page"] {
            "1" => raw(
                200,
                r#"{"page": 1, "total": 3, "totalPages": 2, "results": [
                    {"id": "acc-1", "type": "BANK", "subtype": "CHECKING_ACCOUNT", "balance": 1520.35, "currencyCode": "BRL"},
                    {"id": "card-1", "type": "CREDIT", "subtype": "CREDIT_CARD", "balance": 999.99}
                ]}"#,
            ),
            "2" => raw(
                200,
                r#"{"page": 2, "total": 3, "totalPages": 2, "results": [
                    {"id": "acc-2", "type": "BANK", "subtype": "SAVINGS_ACCOUNT", "balance": -212.45, "currencyCode": "BRL"}
                ]}"#,
            ),
            other => panic!("unexpected page {other}"),
        }
    }))
    .await;

    let accounts = harness.client.bank_accounts(ITEM_ID).await.unwrap();
    assert_eq!(ids(&accounts), vec!["acc-1", "acc-2"]);
    assert_eq!(accounts[0]["balance"], "1520.35");
    assert_eq!(accounts[1]["balance"], "-212.45");
    assert_eq!(
        harness.lines(),
        vec![
            "POST /auth".to_string(),
            format!("GET /accounts?itemId={ITEM_ID}&type=BANK&page=1"),
            format!("GET /accounts?itemId={ITEM_ID}&type=BANK&page=2"),
        ]
    );
}

#[tokio::test]
async fn accounts_without_total_pages_are_malformed() {
    let harness = spawn(with_auth(|_| ok(json!({ "results": [] })))).await;
    assert!(matches!(
        harness.client.bank_accounts(ITEM_ID).await.unwrap_err(),
        PluggyError::Malformed { .. }
    ));
}

#[tokio::test]
async fn accounts_with_too_many_pages_are_malformed_before_reading_them() {
    let harness = spawn(with_auth(|_| {
        ok(json!({ "page": 1, "totalPages": 1_000_000, "results": [] }))
    }))
    .await;
    assert!(matches!(
        harness.client.bank_accounts(ITEM_ID).await.unwrap_err(),
        PluggyError::Malformed { .. }
    ));
    assert_eq!(harness.requests().len(), 2);
}

// ---------------------------------------------------------------------------
// Investments and their transactions: cursor `next`
// ---------------------------------------------------------------------------

#[tokio::test]
async fn investments_follow_the_cursor() {
    let harness = spawn(with_auth(|req| {
        assert_eq!(req.path, "/v2/investments");
        match req.query.as_str() {
            q if q == format!("itemId={ITEM_ID}") => raw(
                200,
                &format!(
                    r#"{{"results": [{{"id": "inv-3", "type": "FIXED_INCOME", "subtype": "CDB", "balance": 10432.18, "quantity": 10}}],
                        "next": "?itemId={ITEM_ID}&after=cursor-a"}}"#
                ),
            ),
            q if q == format!("itemId={ITEM_ID}&after=cursor-a") => raw(
                200,
                &format!(
                    r#"{{"results": [{{"id": "inv-2", "type": "EQUITY", "quantity": 100}}, {{"id": "inv-1", "type": "MUTUAL_FUND", "quantity": 0.1}}],
                        "next": "?itemId={ITEM_ID}&after=cursor-b"}}"#
                ),
            ),
            q if q == format!("itemId={ITEM_ID}&after=cursor-b") => {
                raw(200, r#"{"results": [], "next": null}"#)
            }
            other => panic!("unexpected query {other}"),
        }
    }))
    .await;

    let investments = harness.client.investments(ITEM_ID).await.unwrap();
    assert_eq!(ids(&investments), vec!["inv-3", "inv-2", "inv-1"]);
    assert_eq!(investments[0]["balance"], "10432.18");
    assert_eq!(investments[0]["quantity"], "10");
    assert_eq!(investments[2]["quantity"], "0.1");
    assert_eq!(harness.requests().len(), 4);
}

#[tokio::test]
async fn transactions_send_date_from_and_follow_the_cursor() {
    let base = format!("/v2/investments/{INVESTMENT_ID}/transactions");
    let harness = spawn(with_auth(move |req| {
        assert_eq!(req.path, base);
        match req.query.as_str() {
            "dateFrom=2026-12-03" => raw(
                200,
                r#"{"results": [
                    {"id": "tx-2", "type": "BUY", "date": "2026-12-08T00:00:00.000Z", "amount": 1000, "quantity": 0.5, "value": 2000.00}
                ], "next": "?createdAtFrom=2026-12-03T00:00:00.000Z&after=cursor-t"}"#,
            ),
            "createdAtFrom=2026-12-03T00:00:00.000Z&after=cursor-t" => raw(
                200,
                r#"{"results": [
                    {"id": "tx-1", "type": "SELL", "date": "2026-12-04T00:00:00.000Z", "amount": -212.45, "expenses": {"brokerageFee": 1e-7}}
                ], "next": ""}"#,
            ),
            other => panic!("unexpected query {other}"),
        }
    }))
    .await;

    let transactions = harness
        .client
        .investment_transactions(INVESTMENT_ID, date(2026, 12, 3))
        .await
        .unwrap();
    assert_eq!(ids(&transactions), vec!["tx-2", "tx-1"]);
    assert_eq!(
        transactions[0]["value"], "2000.00",
        "the text, trailing zeros and all"
    );
    assert_eq!(transactions[1]["amount"], "-212.45");
    assert_eq!(transactions[1]["expenses"]["brokerageFee"], "1e-7");
    assert_eq!(
        harness.lines()[1],
        format!("GET /v2/investments/{INVESTMENT_ID}/transactions?dateFrom=2026-12-03")
    );
}

#[tokio::test]
async fn a_repeated_cursor_is_malformed() {
    let harness = spawn(with_auth(|_| {
        raw(200, r#"{"results": [], "next": "?itemId=x&after=same"}"#)
    }))
    .await;
    assert!(matches!(
        harness.client.investments(ITEM_ID).await.unwrap_err(),
        PluggyError::Malformed { .. }
    ));
    // The first page, then the cursor once; the repetition is not requested.
    assert_eq!(harness.requests().len(), 3);
}

#[tokio::test]
async fn a_cursor_that_is_not_a_query_string_is_not_followed() {
    for next in [
        "https://other.example.test/v2/investments?after=x",
        "/v2/investments?after=x",
        "//other.example.test?after=x",
        "?after=x#y",
        "?after=x y",
        "?after=x\\y",
    ] {
        let body = json!({ "results": [], "next": next }).to_string();
        let harness = spawn(with_auth(move |_| raw(200, &body))).await;
        assert!(
            matches!(
                harness.client.investments(ITEM_ID).await.unwrap_err(),
                PluggyError::Malformed { .. }
            ),
            "{next}"
        );
        assert_eq!(harness.requests().len(), 2, "{next}");
    }
}

#[tokio::test]
async fn a_listing_without_results_is_malformed() {
    let harness = spawn(with_auth(|_| ok(json!({ "next": null })))).await;
    assert!(matches!(
        harness.client.investments(ITEM_ID).await.unwrap_err(),
        PluggyError::Malformed { .. }
    ));
    let harness = spawn(with_auth(|_| ok(json!({ "results": [], "next": 5 })))).await;
    assert!(matches!(
        harness.client.investments(ITEM_ID).await.unwrap_err(),
        PluggyError::Malformed { .. }
    ));
}

// ---------------------------------------------------------------------------
// Ids in paths
// ---------------------------------------------------------------------------

#[tokio::test]
async fn ids_outside_letters_digits_and_hyphen_are_not_sent() {
    let harness = spawn(with_auth(|req| {
        panic!("no request expected: {}", req.line())
    }))
    .await;
    for bad in [
        "",
        "../payments/requests",
        "a/b",
        "a?b",
        "a b",
        "a_b",
        "a%2Fb",
        "ação",
    ] {
        assert_eq!(
            harness.client.item(bad).await.unwrap_err(),
            PluggyError::InvalidId,
            "{bad}"
        );
        assert_eq!(
            harness.client.bank_accounts(bad).await.unwrap_err(),
            PluggyError::InvalidId
        );
        assert_eq!(
            harness.client.investments(bad).await.unwrap_err(),
            PluggyError::InvalidId
        );
        assert_eq!(
            harness
                .client
                .investment_transactions(bad, date(2026, 12, 1))
                .await
                .unwrap_err(),
            PluggyError::InvalidId
        );
    }
    let too_long = "a".repeat(129);
    assert_eq!(
        harness.client.item(&too_long).await.unwrap_err(),
        PluggyError::InvalidId
    );
    assert!(harness.requests().is_empty());
    assert_eq!(harness.client.calls(), 0);
}

// ---------------------------------------------------------------------------
// Numbers as text (section 2.3)
// ---------------------------------------------------------------------------

/// Cases checked by hand: each value comes back as the exact text it was sent
/// with, and that text gives the exact decimal.
#[tokio::test]
async fn numbers_come_back_as_their_original_text() {
    let harness = spawn(with_auth(|_| {
        raw(
            200,
            r#"{"page": 1, "total": 2, "totalPages": 1, "results": [
                {"id": "acc-1", "type": "BANK", "balance": 1520.35,
                 "bankData": {"automaticallyInvestedBalance": 0.1, "closingBalance": 1e-7, "overdraftContractedLimit": 100}},
                {"id": "acc-2", "type": "BANK", "balance": -212.45,
                 "bankData": {"closingBalance": 1.5E+3, "overdraftUsedLimit": 0}}
            ]}"#,
        )
    }))
    .await;
    let accounts = harness.client.bank_accounts(ITEM_ID).await.unwrap();

    let cases = [
        (&accounts[0]["balance"], "1520.35", "1520.35"),
        (
            &accounts[0]["bankData"]["automaticallyInvestedBalance"],
            "0.1",
            "0.1",
        ),
        // 1 × 10^-7
        (
            &accounts[0]["bankData"]["closingBalance"],
            "1e-7",
            "0.0000001",
        ),
        (
            &accounts[0]["bankData"]["overdraftContractedLimit"],
            "100",
            "100",
        ),
        (&accounts[1]["balance"], "-212.45", "-212.45"),
        // 1.5 × 10^3
        (&accounts[1]["bankData"]["closingBalance"], "1.5E+3", "1500"),
        (&accounts[1]["bankData"]["overdraftUsedLimit"], "0", "0"),
    ];
    for (value, text, exact) in cases {
        assert_eq!(value, &json!(text));
        assert_eq!(
            decimal_from_number_text(value.as_str().unwrap()).unwrap(),
            dec(exact)
        );
    }
}

#[tokio::test]
async fn a_number_too_large_for_a_decimal_keeps_its_text() {
    let harness = spawn(with_auth(|_| {
        raw(
            200,
            r#"{"results": [{"id": "inv-1", "balance": 100000000000000000000000000000000}], "next": null}"#,
        )
    }))
    .await;
    let investments = harness.client.investments(ITEM_ID).await.unwrap();
    // The field that reads it reports `out_of_range`; the client only keeps the text.
    assert_eq!(
        investments[0]["balance"],
        "100000000000000000000000000000000"
    );
}

#[tokio::test]
async fn malformed_bodies() {
    for body in [
        "not json",
        r#"{"results": [01], "next": null}"#,
        r#"{"results": [1.], "next": null}"#,
        r#"{"results": [-], "next": null}"#,
        r#"{"results": ["#,
        "",
    ] {
        let text = body.to_string();
        let harness = spawn(with_auth(move |_| raw(200, &text))).await;
        let error = harness.client.investments(ITEM_ID).await.unwrap_err();
        assert!(
            matches!(error, PluggyError::Malformed { .. }),
            "{body}: {error:?}"
        );
        assert!(!error.is_retryable());
        assert!(error.to_string().contains("investimentos"), "{error}");
    }
}

// ---------------------------------------------------------------------------
// Rate limit (section 2.3)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn rate_limit_waits_and_retries() {
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = hits.clone();
    let harness = spawn(with_auth(move |_| {
        if counter.fetch_add(1, Ordering::SeqCst) == 0 {
            limited("1")
        } else {
            ok(json!({ "id": ITEM_ID, "status": "UPDATED" }))
        }
    }))
    .await;
    let client = PluggyClient::new(credentials(), harness.base_url.clone())
        .unwrap()
        .with_rate_limit_wait_cap(Duration::from_millis(40));

    let started = Instant::now();
    let item = client.item(ITEM_ID).await.unwrap();
    assert_eq!(item["status"], "UPDATED");
    // `Retry-After: 1` is honoured up to the cap.
    assert!(started.elapsed() >= Duration::from_millis(40));
    assert_eq!(
        harness.lines(),
        vec![
            "POST /auth".to_string(),
            format!("GET /items/{ITEM_ID}"),
            format!("GET /items/{ITEM_ID}")
        ]
    );
    assert_eq!(client.calls(), 3, "the retry counts as a call");
}

#[tokio::test]
async fn rate_limit_on_authentication_is_retried_too() {
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = hits.clone();
    let harness = spawn(move |req| {
        assert!(req.is_auth());
        if counter.fetch_add(1, Ordering::SeqCst) == 0 {
            limited("2")
        } else {
            ok(json!({ "apiKey": API_KEY }))
        }
    })
    .await;
    assert_eq!(
        harness.client.check().await.unwrap(),
        PluggyPaymentCheck::NoCheck
    );
    assert_eq!(harness.client.calls(), 2);
}

#[tokio::test]
async fn rate_limit_gives_up_after_the_retries() {
    let harness = spawn(with_auth(|_| limited("7"))).await;
    let error = harness.client.item(ITEM_ID).await.unwrap_err();
    assert_eq!(
        error,
        PluggyError::RateLimited {
            retry_after_secs: Some(7)
        }
    );
    assert!(error.is_retryable());
    let expected = 1 + 1 + usize::try_from(MAX_RATE_LIMIT_RETRIES).unwrap();
    assert_eq!(harness.requests().len(), expected);
    assert_eq!(harness.client.calls(), u64::try_from(expected).unwrap());
}

// ---------------------------------------------------------------------------
// Transport and server errors
// ---------------------------------------------------------------------------

#[tokio::test]
async fn server_error_is_retryable_and_says_what_was_read() {
    let harness = spawn(with_auth(|_| error_body(500, "INTERNAL_ERROR"))).await;
    let error = harness
        .client
        .investment_transactions(INVESTMENT_ID, date(2026, 12, 1))
        .await
        .unwrap_err();
    assert!(matches!(error, PluggyError::Http { status: 500, .. }));
    assert!(error.is_retryable());
    assert!(error.to_string().contains("movimentações"), "{error}");
}

#[tokio::test]
async fn unreachable_server_is_a_transport_error() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let client = PluggyClient::new(credentials(), base.clone()).unwrap();
    let error = client.check().await.unwrap_err();
    assert!(matches!(error, PluggyError::Transport { .. }));
    assert!(error.is_retryable());
    let text = format!("{error} {error:?}");
    assert!(!text.contains(&base));
    assert!(!text.contains("127.0.0.1"));
    assert_eq!(client.calls(), 1);
}

// ---------------------------------------------------------------------------
// Privacy of errors
// ---------------------------------------------------------------------------

fn every_error() -> Vec<PluggyError> {
    vec![
        PluggyError::EmptyCredentials,
        PluggyError::CredentialsRefused { status: 401 },
        PluggyError::CredentialsRefused { status: 403 },
        PluggyError::SecretExpired,
        PluggyError::IpNotAllowed,
        PluggyError::ItemNotFound,
        PluggyError::Http {
            status: 400,
            resource: "os investimentos",
        },
        PluggyError::RateLimited {
            retry_after_secs: Some(30),
        },
        PluggyError::RateLimited {
            retry_after_secs: None,
        },
        PluggyError::Malformed {
            resource: "as contas",
            detail: "JSON inválido",
        },
        PluggyError::OutOfRange {
            resource: "as contas",
        },
        PluggyError::Transport {
            resource: "a autenticação",
            kind: "falha de conexão",
        },
        PluggyError::InvalidId,
        PluggyError::InvalidBaseUrl,
        PluggyError::HttpClient,
    ]
}

fn assert_private(text: &str) {
    for secret in [
        CLIENT_ID,
        CLIENT_SECRET,
        API_KEY,
        API_KEY_2,
        ITEM_ID,
        INVESTMENT_ID,
        PROVIDER_MESSAGE,
        "provider says",
        "http://",
        "127.0.0.1",
        "api.pluggy.ai",
    ] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
}

#[test]
fn no_error_carries_an_id_a_secret_or_a_provider_message() {
    for error in every_error() {
        let display = error.to_string();
        assert!(!display.is_empty());
        assert_private(&display);
        assert_private(&format!("{error:?}"));
    }
}

#[tokio::test]
async fn errors_from_the_server_do_not_echo_what_it_sent() {
    for (status, code) in [
        (401, "CLIENT_KEYS_UNAUTHORIZED"),
        (401, "CLIENT_SECRET_EXPIRED"),
        (403, "CLIENT_IP_NOT_ALLOWED"),
        (404, "ITEM_NOT_FOUND"),
        (400, "INVALID_PARAMETERS"),
        (500, "INTERNAL_ERROR"),
    ] {
        let harness = spawn(move |req| {
            if req.is_auth() && status != 404 && status != 400 && status != 500 {
                return error_body(status, code);
            }
            if req.is_auth() {
                return ok(json!({ "apiKey": API_KEY }));
            }
            error_body(status, code)
        })
        .await;
        let mut errors = vec![
            harness.client.item(ITEM_ID).await.unwrap_err(),
            harness.client.bank_accounts(ITEM_ID).await.unwrap_err(),
            harness.client.investments(ITEM_ID).await.unwrap_err(),
            harness
                .client
                .investment_transactions(INVESTMENT_ID, date(2026, 12, 1))
                .await
                .unwrap_err(),
        ];
        if let Err(error) = harness.client.check().await {
            errors.push(error);
        }
        for error in errors {
            assert_private(&format!("{error} {error:?}"));
            assert_private(&pluggy_app_error(&error).message);
        }
    }
}

// ---------------------------------------------------------------------------
// Adapter: `ConnectionPort` and the mapping to `AppError`
// ---------------------------------------------------------------------------

struct NoChain;

#[async_trait]
impl ChainReader for NoChain {
    async fn read(&self, _queries: &[ChainQuery], _budget: &ChainBudget) -> ChainReadOutcome {
        ChainReadOutcome::default()
    }
}

fn adapter(pluggy: Option<Arc<dyn PluggyApi>>) -> ConnectAdapter {
    ConnectAdapter::new(Arc::new(NoChain), BTreeMap::new(), None).with_pluggy(pluggy)
}

#[tokio::test]
async fn adapter_without_the_credential_is_not_supported() {
    let adapter = adapter(None);
    assert!(!adapter.pluggy_configured());
    assert_eq!(adapter.pluggy_calls(), 0);
    let errors = [
        adapter.pluggy_check().await.map(|_| ()).unwrap_err(),
        adapter.pluggy_item(ITEM_ID).await.map(|_| ()).unwrap_err(),
        adapter
            .pluggy_bank_accounts(ITEM_ID)
            .await
            .map(|_| ())
            .unwrap_err(),
        adapter
            .pluggy_investments(ITEM_ID)
            .await
            .map(|_| ())
            .unwrap_err(),
        adapter
            .pluggy_investment_transactions(INVESTMENT_ID, date(2026, 12, 1))
            .await
            .map(|_| ())
            .unwrap_err(),
    ];
    for error in errors {
        assert_eq!(error.code, AppErrorCode::NotSupported);
        assert_eq!(
            error.message,
            "As credenciais do Meu Pluggy não estão guardadas."
        );
        assert_eq!(
            error.hint.as_deref(),
            Some("Guarde-as com `pfip connect pluggy`.")
        );
    }
    assert!(format!("{adapter:?}").contains("pluggy_configured: false"));
}

#[tokio::test]
async fn adapter_reads_through_the_client() {
    let harness = spawn(with_auth(|req| match req.path.as_str() {
        "/accounts" => raw(
            200,
            r#"{"page": 1, "total": 1, "totalPages": 1, "results": [{"id": "acc-1", "type": "BANK", "balance": 1520.35}]}"#,
        ),
        "/v2/investments" => raw(
            200,
            r#"{"results": [{"id": "inv-1", "balance": 0.1}], "next": null}"#,
        ),
        p if p.starts_with("/v2/investments/") => raw(
            200,
            r#"{"results": [{"id": "tx-1", "amount": -212.45}], "next": null}"#,
        ),
        _ => raw(200, &item_body("UPDATED", "SUCCESS", Value::Null)),
    }))
    .await;
    let client: Arc<dyn PluggyApi> = Arc::new(harness.client);
    let adapter = adapter(Some(client.clone()));
    assert!(adapter.pluggy_configured());
    assert!(format!("{adapter:?}").contains("pluggy_configured: true"));

    assert_eq!(
        adapter.pluggy_check().await.unwrap(),
        PluggyPaymentCheck::NoCheck
    );
    assert_eq!(
        adapter.pluggy_item(ITEM_ID).await.unwrap()["status"],
        "UPDATED"
    );
    assert_eq!(
        adapter.pluggy_bank_accounts(ITEM_ID).await.unwrap()[0]["balance"],
        "1520.35"
    );
    assert_eq!(
        adapter.pluggy_investments(ITEM_ID).await.unwrap()[0]["balance"],
        "0.1"
    );
    assert_eq!(
        adapter
            .pluggy_investment_transactions(INVESTMENT_ID, date(2026, 12, 1))
            .await
            .unwrap()[0]["amount"],
        "-212.45"
    );
    // check (1 auth) + item + accounts + investments + transactions.
    assert_eq!(adapter.pluggy_calls(), 5);
    assert_eq!(adapter.pluggy_calls(), client.calls());
}

#[tokio::test]
async fn adapter_maps_a_live_rate_limit_to_internal() {
    let harness = spawn(with_auth(|_| limited("3"))).await;
    let adapter = adapter(Some(Arc::new(harness.client)));
    let error = adapter.pluggy_item(ITEM_ID).await.unwrap_err();
    assert_eq!(error.code, AppErrorCode::Internal);
    assert!(
        error.message.contains("pluggy-transient"),
        "{}",
        error.message
    );
    assert_private(&error.message);
}

#[test]
fn every_error_maps_to_internal_or_not_supported() {
    const CREDENTIALS_HINT: &str = "Confira o identificador e o segredo do cliente no painel da Pluggy e guarde-os de novo com `pfip connect pluggy`.";
    const SECRET_HINT: &str =
        "Gere outro segredo no painel da Pluggy e rode `pfip connect pluggy`.";
    const LATER_HINT: &str = "A leitura não gravou nada. Rode de novo mais tarde.";

    for error in every_error() {
        let app = pluggy_app_error(&error);
        if error.is_retryable() {
            assert_eq!(app.code, AppErrorCode::Internal, "{error:?}");
            assert!(app.message.starts_with(&error.to_string()));
            assert!(app.message.contains("pluggy-transient"));
            continue;
        }
        assert_eq!(app.code, AppErrorCode::NotSupported, "{error:?}");
        assert_eq!(app.message, error.to_string());
        assert_eq!(app.field, None);
        let hint = app.hint.unwrap();
        match error {
            PluggyError::EmptyCredentials | PluggyError::CredentialsRefused { .. } => {
                assert_eq!(hint, CREDENTIALS_HINT);
            }
            PluggyError::SecretExpired => assert_eq!(hint, SECRET_HINT),
            PluggyError::IpNotAllowed => assert!(hint.contains("IPs permitidos"), "{hint}"),
            PluggyError::ItemNotFound => assert!(hint.contains("item_id"), "{hint}"),
            _ => assert_eq!(hint, LATER_HINT, "{error:?}"),
        }
    }

    // The transient ones.
    for error in [
        PluggyError::RateLimited {
            retry_after_secs: None,
        },
        PluggyError::Transport {
            resource: "as contas",
            kind: "tempo esgotado",
        },
        PluggyError::Http {
            status: 502,
            resource: "as contas",
        },
    ] {
        assert!(error.is_retryable());
        assert_eq!(pluggy_app_error(&error).code, AppErrorCode::Internal);
    }
    assert!(
        !PluggyError::Http {
            status: 404,
            resource: "as contas"
        }
        .is_retryable()
    );
}
