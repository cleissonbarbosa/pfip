//! Log privacy of the Telegram notifier. Kept in its own test binary: `tracing` caches
//! callsite interest process-wide, and a scoped subscriber set while other tests hit the same
//! callsites in parallel can miss events. Alone here, the capture is reliable.
//!
//! Every request goes to a local axum server on 127.0.0.1. Token and chat id are fictitious.

use std::io;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use pfip_app::Notifier;
use pfip_notify::TelegramNotifier;
use tokio::net::TcpListener;

const TOKEN: &str = "123456789:TEST-fictitious_token_AbCdEfGh";
const CHAT_ID: &str = "-1009876543210";

async fn spawn_server(status: u16, body: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let addr = listener.local_addr().expect("local addr");
    let status = StatusCode::from_u16(status).expect("status");
    let app = Router::new().fallback(move || async move {
        let mut response: Response = (status, body).into_response();
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        response
    });
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("serve mock");
    });
    format!("http://{addr}")
}

fn refused_base_url() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    let addr = listener.local_addr().expect("local addr");
    drop(listener);
    format!("http://{addr}")
}

fn notifier(base_url: String) -> TelegramNotifier {
    TelegramNotifier::new(TOKEN.to_string(), CHAT_ID.to_string()).with_base_url(base_url)
}

#[derive(Clone, Default)]
struct LogBuffer(Arc<Mutex<Vec<u8>>>);

impl io::Write for LogBuffer {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().expect("lock").extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogBuffer {
    type Writer = LogBuffer;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

#[tokio::test]
async fn logs_hold_only_channel_outcome_and_status() {
    let buffer = LogBuffer::default();
    let subscriber = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::new("trace,axum=off"))
        .with_writer(buffer.clone())
        .with_ansi(false)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let secret_text = "PFIP: MENSAGEM-PRIVADA-ç R$ 1.234,56";

    let ok = spawn_server(
        200,
        r#"{"ok":true,"result":{"message_id":1,"date":0,"chat":{"id":1,"type":"private"}}}"#,
    )
    .await;
    notifier(ok).send(secret_text).await.expect("sent");

    let rejected = spawn_server(
        400,
        r#"{"ok":false,"error_code":400,"description":"Bad Request: chat not found"}"#,
    )
    .await;
    notifier(rejected)
        .send(secret_text)
        .await
        .expect_err("rejected");

    notifier(refused_base_url())
        .send(secret_text)
        .await
        .expect_err("transport");

    let logs = String::from_utf8(buffer.0.lock().expect("lock").clone()).expect("utf-8 logs");
    assert!(logs.contains("channel=\"telegram\""), "no channel: {logs}");
    assert!(logs.contains("outcome=\"ok\""), "no ok outcome: {logs}");
    assert!(logs.contains("outcome=\"rejected\""), "no rejected: {logs}");
    assert!(
        logs.contains("outcome=\"transport_error\""),
        "no transport outcome: {logs}"
    );
    assert!(logs.contains("status=200"), "status missing: {logs}");
    assert!(logs.contains("status=400"), "status missing: {logs}");

    assert!(!logs.contains(TOKEN), "logs hold the token: {logs}");
    assert!(
        !logs.contains("TEST-fictitious_token"),
        "logs hold part of the token: {logs}"
    );
    assert!(!logs.contains(CHAT_ID), "logs hold the chat id: {logs}");
    assert!(
        !logs.contains("MENSAGEM-PRIVADA"),
        "logs hold the text: {logs}"
    );
    assert!(!logs.contains("1.234,56"), "logs hold a value: {logs}");
    assert!(
        !logs.contains("chat not found"),
        "logs hold the description: {logs}"
    );
}
