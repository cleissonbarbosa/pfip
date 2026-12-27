//! Telegram notifier tests. Every request goes to a local axum server on 127.0.0.1; no test
//! talks to the real Telegram. Token and chat id are fictitious.

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use pfip_app::{Notifier, NotifyError};
use pfip_notify::{
    DEFAULT_TELEGRAM_BASE_URL, TELEGRAM_CHANNEL, TELEGRAM_MAX_TEXT_CHARS, TelegramNotifier,
    fit_text,
};
use serde_json::{Value, json};
use tokio::net::TcpListener;

const TOKEN: &str = "123456789:TEST-fictitious_token_AbCdEfGh";
const CHAT_ID: &str = "-1009876543210";

// ============================================================================
// Local test server
// ============================================================================

#[derive(Debug, Clone)]
struct Recorded {
    method: Method,
    path: String,
    content_type: Option<String>,
    body: Vec<u8>,
}

#[derive(Clone)]
struct MockState {
    status: StatusCode,
    body: String,
    location: Option<String>,
    seen: Arc<Mutex<Vec<Recorded>>>,
}

async fn record_and_reply(
    State(state): State<MockState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    state.seen.lock().expect("lock").push(Recorded {
        method,
        path: uri.path().to_string(),
        content_type: headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string),
        body: body.to_vec(),
    });
    let mut response = (state.status, state.body.clone()).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    if let Some(location) = &state.location {
        response.headers_mut().insert(
            header::LOCATION,
            HeaderValue::from_str(location).expect("location header"),
        );
    }
    response
}

struct Server {
    base_url: String,
    seen: Arc<Mutex<Vec<Recorded>>>,
}

impl Server {
    fn requests(&self) -> Vec<Recorded> {
        self.seen.lock().expect("lock").clone()
    }
}

async fn spawn_server_with(status: u16, body: &str, redirect_path: Option<&str>) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let addr = listener.local_addr().expect("local addr");
    let base_url = format!("http://{addr}");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let state = MockState {
        status: StatusCode::from_u16(status).expect("status"),
        body: body.to_string(),
        location: redirect_path.map(|p| format!("{base_url}{p}")),
        seen: Arc::clone(&seen),
    };
    let app = Router::new().fallback(record_and_reply).with_state(state);
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("serve mock");
    });
    Server { base_url, seen }
}

async fn spawn_server(status: u16, body: &str) -> Server {
    spawn_server_with(status, body, None).await
}

fn notifier_for(server: &Server) -> TelegramNotifier {
    TelegramNotifier::new(TOKEN.to_string(), CHAT_ID.to_string()).with_base_url(&server.base_url)
}

/// A base URL on 127.0.0.1 where nothing listens.
fn refused_base_url() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    let addr = listener.local_addr().expect("local addr");
    drop(listener);
    format!("http://{addr}")
}

const OK_SEND: &str =
    r#"{"ok":true,"result":{"message_id":1,"date":0,"chat":{"id":1,"type":"private"},"text":"x"}}"#;
const OK_GET_ME: &str =
    r#"{"ok":true,"result":{"id":123456789,"is_bot":true,"first_name":"PFIP teste"}}"#;

fn assert_no_secrets(context: &str, haystack: &str) {
    assert!(
        !haystack.contains(TOKEN),
        "{context} exposes the bot token: {haystack}"
    );
    assert!(
        !haystack.contains("TEST-fictitious_token"),
        "{context} exposes part of the bot token: {haystack}"
    );
    assert!(
        !haystack.contains(CHAT_ID),
        "{context} exposes the chat id: {haystack}"
    );
}

fn assert_error_has_no_secrets(err: &NotifyError) {
    assert_no_secrets("Display", &err.to_string());
    assert_no_secrets("Debug", &format!("{err:?}"));
}

// ============================================================================
// Request shape
// ============================================================================

#[tokio::test]
async fn send_posts_plain_json_with_chat_id_and_text_to_send_message() {
    let server = spawn_server(200, OK_SEND).await;
    let notifier = notifier_for(&server);
    let text = "PFIP: a classe Exterior saiu da banda.\nAtual 27,4%, alvo 20%. Ação: conferir.";

    notifier.send(text).await.expect("send succeeds");

    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.method, Method::POST);
    assert_eq!(request.path, format!("/bot{TOKEN}/sendMessage"));
    assert!(
        request
            .content_type
            .as_deref()
            .is_some_and(|ct| ct.starts_with("application/json")),
        "content type was {:?}",
        request.content_type
    );
    let body: Value = serde_json::from_slice(&request.body).expect("JSON body");
    assert_eq!(body, json!({ "chat_id": CHAT_ID, "text": text }));
    let object = body.as_object().expect("JSON object");
    assert!(!object.contains_key("parse_mode"));
    assert_eq!(object.len(), 2);
}

#[tokio::test]
async fn check_posts_to_get_me_without_sending_a_message() {
    let server = spawn_server(200, OK_GET_ME).await;
    let notifier = notifier_for(&server);

    notifier.check().await.expect("check succeeds");

    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, Method::POST);
    assert_eq!(requests[0].path, format!("/bot{TOKEN}/getMe"));
    assert!(!String::from_utf8_lossy(&requests[0].body).contains("text"));
}

#[tokio::test]
async fn send_cuts_text_over_the_telegram_limit() {
    let server = spawn_server(200, OK_SEND).await;
    let notifier = notifier_for(&server);
    let long = "ç".repeat(TELEGRAM_MAX_TEXT_CHARS + 100);

    notifier.send(&long).await.expect("send succeeds");

    let requests = server.requests();
    let body: Value = serde_json::from_slice(&requests[0].body).expect("JSON body");
    let sent = body["text"].as_str().expect("text field");
    assert_eq!(sent.chars().count(), TELEGRAM_MAX_TEXT_CHARS);
    assert!(sent.ends_with('…'));
}

#[tokio::test]
async fn base_url_trailing_slash_is_ignored() {
    let server = spawn_server(200, OK_GET_ME).await;
    let notifier = TelegramNotifier::new(TOKEN.to_string(), CHAT_ID.to_string())
        .with_base_url(format!("{}/", server.base_url));

    notifier.check().await.expect("check succeeds");

    assert_eq!(server.requests()[0].path, format!("/bot{TOKEN}/getMe"));
}

#[test]
fn channel_is_telegram_and_default_base_url_is_the_bot_api() {
    let notifier = TelegramNotifier::new(TOKEN.to_string(), CHAT_ID.to_string());
    assert_eq!(notifier.channel(), "telegram");
    assert_eq!(TELEGRAM_CHANNEL, "telegram");
    assert_eq!(DEFAULT_TELEGRAM_BASE_URL, "https://api.telegram.org");
}

// ============================================================================
// Rate limiting
// ============================================================================

#[tokio::test]
async fn http_429_with_retry_after_is_rate_limited() {
    let server = spawn_server(
        429,
        r#"{"ok":false,"error_code":429,"description":"Too Many Requests: retry after 7","parameters":{"retry_after":7}}"#,
    )
    .await;
    let err = notifier_for(&server)
        .send("PFIP: 1 alerta de atenção.")
        .await
        .expect_err("rate limited");
    assert_eq!(
        err,
        NotifyError::RateLimited {
            retry_after_secs: Some(7)
        }
    );
}

#[tokio::test]
async fn http_429_without_parameters_is_rate_limited_without_hint() {
    let server = spawn_server(429, "Too Many Requests").await;
    let err = notifier_for(&server)
        .send("PFIP: 1 alerta de atenção.")
        .await
        .expect_err("rate limited");
    assert_eq!(
        err,
        NotifyError::RateLimited {
            retry_after_secs: None
        }
    );
}

#[tokio::test]
async fn error_code_429_in_body_is_rate_limited_even_on_http_200() {
    let server = spawn_server(
        200,
        r#"{"ok":false,"error_code":429,"description":"Too Many Requests: retry after 3","parameters":{"retry_after":3}}"#,
    )
    .await;
    let err = notifier_for(&server)
        .check()
        .await
        .expect_err("rate limited");
    assert_eq!(
        err,
        NotifyError::RateLimited {
            retry_after_secs: Some(3)
        }
    );
}

// ============================================================================
// Rejection
// ============================================================================

#[tokio::test]
async fn http_401_is_rejected_with_the_description() {
    let server = spawn_server(
        401,
        r#"{"ok":false,"error_code":401,"description":"Unauthorized"}"#,
    )
    .await;
    let err = notifier_for(&server).check().await.expect_err("rejected");
    assert_eq!(
        err,
        NotifyError::Rejected {
            status: Some(401),
            description: "Unauthorized".to_string(),
        }
    );
}

#[tokio::test]
async fn http_400_chat_not_found_is_rejected_with_the_description() {
    let server = spawn_server(
        400,
        r#"{"ok":false,"error_code":400,"description":"Bad Request: chat not found"}"#,
    )
    .await;
    let err = notifier_for(&server)
        .send("PFIP: teste.")
        .await
        .expect_err("rejected");
    assert_eq!(
        err,
        NotifyError::Rejected {
            status: Some(400),
            description: "Bad Request: chat not found".to_string(),
        }
    );
}

#[tokio::test]
async fn ok_false_on_http_200_is_rejected() {
    let server = spawn_server(
        200,
        r#"{"ok":false,"error_code":403,"description":"Forbidden: bot was blocked by the user"}"#,
    )
    .await;
    let err = notifier_for(&server)
        .send("PFIP: teste.")
        .await
        .expect_err("rejected");
    assert_eq!(
        err,
        NotifyError::Rejected {
            status: Some(403),
            description: "Forbidden: bot was blocked by the user".to_string(),
        }
    );
}

#[tokio::test]
async fn http_4xx_without_envelope_is_rejected_with_a_portuguese_description() {
    let server = spawn_server(404, "<html>Not Found</html>").await;
    let err = notifier_for(&server)
        .send("PFIP: teste.")
        .await
        .expect_err("rejected");
    match err {
        NotifyError::Rejected {
            status,
            description,
        } => {
            assert_eq!(status, Some(404));
            assert!(description.contains("Telegram"), "{description}");
            assert!(!description.contains("html"), "{description}");
        }
        other => panic!("expected Rejected, got {other:?}"),
    }
}

// ============================================================================
// Transport
// ============================================================================

#[tokio::test]
async fn http_500_is_transport() {
    let server = spawn_server(
        500,
        r#"{"ok":false,"error_code":500,"description":"Internal Server Error"}"#,
    )
    .await;
    let err = notifier_for(&server)
        .send("PFIP: teste.")
        .await
        .expect_err("transport");
    match err {
        NotifyError::Transport(detail) => assert!(detail.contains("500"), "{detail}"),
        other => panic!("expected Transport, got {other:?}"),
    }
}

#[tokio::test]
async fn http_502_with_html_body_is_transport() {
    let server = spawn_server(502, "<html>Bad Gateway</html>").await;
    let err = notifier_for(&server).check().await.expect_err("transport");
    assert!(matches!(err, NotifyError::Transport(_)), "{err:?}");
}

#[tokio::test]
async fn connection_refused_is_transport() {
    let notifier = TelegramNotifier::new(TOKEN.to_string(), CHAT_ID.to_string())
        .with_base_url(refused_base_url());
    let err = notifier.send("PFIP: teste.").await.expect_err("transport");
    assert!(matches!(err, NotifyError::Transport(_)), "{err:?}");
    assert_error_has_no_secrets(&err);
}

#[tokio::test]
async fn undecodable_success_body_is_transport() {
    let server = spawn_server(200, "not json").await;
    let err = notifier_for(&server)
        .send("PFIP: teste.")
        .await
        .expect_err("transport");
    assert!(matches!(err, NotifyError::Transport(_)), "{err:?}");
}

#[tokio::test]
async fn redirects_are_not_followed() {
    let server = spawn_server_with(307, "", Some("/elsewhere")).await;
    let err = notifier_for(&server)
        .send("PFIP: teste.")
        .await
        .expect_err("transport");
    assert!(matches!(err, NotifyError::Transport(_)), "{err:?}");
    assert_eq!(server.requests().len(), 1, "redirect was followed");
}

// ============================================================================
// Secrets never leak
// ============================================================================

#[tokio::test]
async fn errors_never_contain_the_token_or_the_chat_id() {
    // A hostile or broken server echoing the secrets back in the description.
    let echo = json!({
        "ok": false,
        "error_code": 400,
        "description": format!("Bad Request: bot{TOKEN} chat {CHAT_ID}"),
    })
    .to_string();

    for status in [400_u16, 200, 500] {
        let server = spawn_server(status, &echo).await;
        let notifier = notifier_for(&server);
        let err = notifier.send("PFIP: teste.").await.expect_err("error");
        assert_error_has_no_secrets(&err);
        let err = notifier.check().await.expect_err("error");
        assert_error_has_no_secrets(&err);
    }
}

#[test]
fn debug_output_redacts_the_token_and_the_chat_id() {
    let notifier = TelegramNotifier::new(TOKEN.to_string(), CHAT_ID.to_string());
    let debug = format!("{notifier:?}");
    assert_no_secrets("Debug", &debug);
    assert!(debug.contains("TelegramNotifier"), "{debug}");

    let pretty = format!("{:#?}", notifier.with_base_url("http://127.0.0.1:1"));
    assert_no_secrets("pretty Debug", &pretty);
}

// ============================================================================
// fit_text
// ============================================================================

#[test]
fn fit_text_limit_is_4096() {
    assert_eq!(TELEGRAM_MAX_TEXT_CHARS, 4096);
}

#[test]
fn fit_text_keeps_short_text() {
    assert_eq!(
        fit_text("PFIP: 1 alerta de atenção."),
        "PFIP: 1 alerta de atenção."
    );
    assert_eq!(fit_text(""), "");
}

#[test]
fn fit_text_keeps_exactly_4096_multibyte_chars() {
    let text = "ç".repeat(4096);
    assert_eq!(text.len(), 8192, "two bytes per char");
    let fitted = fit_text(&text);
    assert_eq!(fitted, text);
    assert!(!fitted.ends_with('…'));
}

#[test]
fn fit_text_cuts_4097_multibyte_chars_with_ellipsis() {
    let text = "ç".repeat(4097);
    let fitted = fit_text(&text);
    assert_eq!(fitted.chars().count(), 4096);
    assert!(fitted.ends_with('…'));
    assert_eq!(fitted, format!("{}…", "ç".repeat(4095)));
}

#[test]
fn fit_text_counts_ascii_by_chars_too() {
    let exact = "a".repeat(4096);
    assert_eq!(fit_text(&exact), exact);

    let long = "a".repeat(5000);
    let fitted = fit_text(&long);
    assert_eq!(fitted.chars().count(), 4096);
    assert_eq!(fitted, format!("{}…", "a".repeat(4095)));
}
