//! Telegram Bot API channel, send-only (`docs/roadmap/especificacoes/fase-5-rotinas-e-avisos.md`,
//! section 2.5, verified 2026-12-08 against `https://core.telegram.org/bots/api`).
//!
//! The bot token travels in the URL path, so it is kept out of every error, log line and
//! `Debug` string. Message text is never logged.

use std::error::Error as _;
use std::fmt;
use std::time::Duration;

use async_trait::async_trait;
use pfip_app::{Notifier, NotifyError};
use reqwest::{Client, StatusCode, redirect};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Base URL of the Telegram Bot API.
pub const DEFAULT_TELEGRAM_BASE_URL: &str = "https://api.telegram.org";

/// Channel name stored in `notification.channel`.
pub const TELEGRAM_CHANNEL: &str = "telegram";

/// Maximum length of a `sendMessage` text, in characters.
pub const TELEGRAM_MAX_TEXT_CHARS: usize = 4096;

/// Per-request timeout for Bot API calls.
pub const DEFAULT_TELEGRAM_TIMEOUT: Duration = Duration::from_secs(15);

const USER_AGENT: &str = concat!("pfip/", env!("CARGO_PKG_VERSION"));
const SEND_MESSAGE: &str = "sendMessage";
const GET_ME: &str = "getMe";
const ELLIPSIS: char = '…';
/// Replaces a secret found inside text that came from outside (server description, transport
/// error chain) before it reaches a [`NotifyError`].
const HIDDEN: &str = "[oculto]";
const DEBUG_REDACTED: &str = "[REDACTED]";
/// Longest server description or transport detail kept in a [`NotifyError`].
const MAX_DETAIL_CHARS: usize = 300;

/// Cuts `text` to at most [`TELEGRAM_MAX_TEXT_CHARS`] characters (not bytes). A cut text
/// ends with "…" and has exactly the maximum length.
pub fn fit_text(text: &str) -> String {
    truncate_chars(text, TELEGRAM_MAX_TEXT_CHARS)
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.char_indices().nth(max_chars).is_none() {
        return text.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let end = text
        .char_indices()
        .nth(keep)
        .map_or(text.len(), |(at, _)| at);
    let mut out = String::with_capacity(end + ELLIPSIS.len_utf8());
    out.push_str(&text[..end]);
    out.push(ELLIPSIS);
    out
}

/// Sends plain-text messages to one fixed chat through a bot the user created.
///
/// Outbound only: it calls `sendMessage` and `getMe` and nothing else. Redirects are not
/// followed, so the chat id and the text never go to a host other than the configured one.
#[derive(Clone)]
pub struct TelegramNotifier {
    client: Result<Client, String>,
    base_url: String,
    bot_token: String,
    chat_id: String,
}

impl TelegramNotifier {
    /// Creates a notifier for `chat_id` using the bot `bot_token`, against
    /// [`DEFAULT_TELEGRAM_BASE_URL`].
    pub fn new(bot_token: String, chat_id: String) -> Self {
        let client = Client::builder()
            .timeout(DEFAULT_TELEGRAM_TIMEOUT)
            .redirect(redirect::Policy::none())
            .user_agent(USER_AGENT)
            .build()
            .map_err(|_| "não foi possível preparar o cliente HTTP do Telegram".to_string());
        Self {
            client,
            base_url: DEFAULT_TELEGRAM_BASE_URL.to_string(),
            bot_token,
            chat_id,
        }
    }

    /// Points the notifier at another Bot API server, such as a local test server.
    /// Trailing slashes are ignored.
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        let mut base_url = base_url.into();
        while base_url.ends_with('/') {
            base_url.pop();
        }
        self.base_url = base_url;
        self
    }

    async fn call(
        &self,
        operation: &'static str,
        body: Option<SendMessageBody<'_>>,
    ) -> Result<(), NotifyError> {
        let (status, result) = self.exchange(operation, body).await;
        log_outcome(operation, status, &result);
        result
    }

    async fn exchange(
        &self,
        operation: &'static str,
        body: Option<SendMessageBody<'_>>,
    ) -> (Option<u16>, Result<(), NotifyError>) {
        let client = match &self.client {
            Ok(client) => client,
            Err(message) => return (None, Err(NotifyError::Transport(message.clone()))),
        };

        let url = format!("{}/bot{}/{}", self.base_url, self.bot_token, operation);
        let mut request = client.post(url);
        if let Some(body) = &body {
            request = request.json(body);
        }

        let response = match request.send().await {
            Ok(response) => response,
            Err(err) => return (None, Err(self.transport_error(err))),
        };
        let status = response.status();
        let bytes = match response.bytes().await {
            Ok(bytes) => bytes,
            Err(err) => return (Some(status.as_u16()), Err(self.transport_error(err))),
        };
        let envelope = serde_json::from_slice::<Envelope>(&bytes).ok();
        (Some(status.as_u16()), self.classify(status, envelope))
    }

    /// Maps the HTTP status and the Bot API envelope to the port's outcome.
    fn classify(&self, status: StatusCode, envelope: Option<Envelope>) -> Result<(), NotifyError> {
        let code = status.as_u16();
        let description = envelope
            .as_ref()
            .and_then(|e| e.description.as_deref())
            .map(|d| self.external_text(d))
            .filter(|d| !d.is_empty());

        let error_code = envelope.as_ref().and_then(|e| e.error_code);
        if status == StatusCode::TOO_MANY_REQUESTS || error_code == Some(429) {
            let retry_after_secs = envelope
                .as_ref()
                .and_then(|e| e.parameters.as_ref())
                .and_then(|p| p.get("retry_after"))
                .and_then(Value::as_u64);
            return Err(NotifyError::RateLimited { retry_after_secs });
        }

        if status.is_server_error() {
            return Err(NotifyError::Transport(match description {
                Some(description) => format!("o Telegram respondeu HTTP {code}: {description}"),
                None => format!("o Telegram respondeu HTTP {code}"),
            }));
        }

        if status.is_client_error() {
            return Err(NotifyError::Rejected {
                status: Some(code),
                description: description.unwrap_or_else(rejected_without_reason),
            });
        }

        if !status.is_success() {
            return Err(NotifyError::Transport(format!(
                "o Telegram respondeu HTTP {code}, que não era esperado"
            )));
        }

        match envelope {
            None => Err(NotifyError::Transport(format!(
                "o Telegram respondeu HTTP {code} num formato inesperado"
            ))),
            Some(envelope) if envelope.ok => Ok(()),
            Some(envelope) => Err(NotifyError::Rejected {
                status: envelope
                    .error_code
                    .and_then(|c| u16::try_from(c).ok())
                    .or(Some(code)),
                description: description.unwrap_or_else(rejected_without_reason),
            }),
        }
    }

    /// Converts a reqwest failure without its URL, which holds the bot token.
    fn transport_error(&self, err: reqwest::Error) -> NotifyError {
        let err = err.without_url();
        let summary = if err.is_timeout() {
            format!(
                "o Telegram não respondeu em {} s",
                DEFAULT_TELEGRAM_TIMEOUT.as_secs()
            )
        } else if err.is_connect() {
            "não foi possível conectar ao Telegram".to_string()
        } else if err.is_body() || err.is_decode() {
            "falha ao ler a resposta do Telegram".to_string()
        } else {
            "falha na chamada ao Telegram".to_string()
        };

        let mut chain = err.to_string();
        let mut source = err.source();
        while let Some(cause) = source {
            chain.push_str(": ");
            chain.push_str(&cause.to_string());
            source = cause.source();
        }
        NotifyError::Transport(format!("{summary} ({})", self.external_text(&chain)))
    }

    /// Prepares text that came from outside the platform for a [`NotifyError`]: hides the
    /// token and the chat id should they appear, and bounds the length.
    fn external_text(&self, raw: &str) -> String {
        let mut text = raw.trim().to_string();
        let token_secret = self
            .bot_token
            .split_once(':')
            .map(|(_, secret)| secret)
            .unwrap_or_default();
        for secret in [self.bot_token.as_str(), token_secret, self.chat_id.as_str()] {
            if !secret.is_empty() {
                text = text.replace(secret, HIDDEN);
            }
        }
        truncate_chars(&text, MAX_DETAIL_CHARS)
    }
}

fn rejected_without_reason() -> String {
    "o Telegram recusou a chamada sem informar o motivo".to_string()
}

/// Logs the channel, the operation, the outcome and the HTTP status. Never the text, the
/// token, the chat id or the server description.
fn log_outcome(operation: &'static str, status: Option<u16>, result: &Result<(), NotifyError>) {
    match result {
        Ok(()) => tracing::debug!(
            channel = TELEGRAM_CHANNEL,
            operation,
            outcome = "ok",
            status,
            "notification channel call finished"
        ),
        Err(err) => {
            let outcome = match err {
                NotifyError::RateLimited { .. } => "rate_limited",
                NotifyError::Rejected { .. } => "rejected",
                NotifyError::Transport(_) => "transport_error",
            };
            tracing::warn!(
                channel = TELEGRAM_CHANNEL,
                operation,
                outcome,
                status,
                "notification channel call failed"
            );
        }
    }
}

impl fmt::Debug for TelegramNotifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TelegramNotifier")
            .field("base_url", &self.base_url)
            .field("bot_token", &DEBUG_REDACTED)
            .field("chat_id", &DEBUG_REDACTED)
            .finish_non_exhaustive()
    }
}

#[async_trait]
impl Notifier for TelegramNotifier {
    fn channel(&self) -> &'static str {
        TELEGRAM_CHANNEL
    }

    /// Sends `text` as plain text (no `parse_mode`). Text over the limit is cut with
    /// [`fit_text`], although callers are expected to fit it first.
    async fn send(&self, text: &str) -> Result<(), NotifyError> {
        let text = fit_text(text);
        let body = SendMessageBody {
            chat_id: &self.chat_id,
            text: &text,
        };
        self.call(SEND_MESSAGE, Some(body)).await
    }

    /// Calls `getMe`, which checks the token without sending a message.
    async fn check(&self) -> Result<(), NotifyError> {
        self.call(GET_ME, None).await
    }
}

/// `sendMessage` body. Deliberately has no `Debug`, so the text cannot be logged by accident.
#[derive(Serialize)]
struct SendMessageBody<'a> {
    chat_id: &'a str,
    text: &'a str,
}

/// Bot API response envelope: `{ok, result}` or `{ok: false, error_code, description,
/// parameters}`. `result` is not needed and is ignored.
#[derive(Deserialize)]
struct Envelope {
    ok: bool,
    error_code: Option<i64>,
    description: Option<String>,
    parameters: Option<Value>,
}
