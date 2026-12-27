#![deny(clippy::float_arithmetic)]
#![deny(clippy::float_cmp)]

//! Outbound-only notification channels behind the PFIP [`pfip_app::Notifier`] port
//! (`docs/integracoes/notificacoes.md`).
//!
//! The platform only sends messages. It never receives or interprets them, so no channel
//! here opens a listener, polls for updates or registers a webhook.

mod telegram;

pub use telegram::{
    DEFAULT_TELEGRAM_BASE_URL, DEFAULT_TELEGRAM_TIMEOUT, TELEGRAM_CHANNEL, TELEGRAM_MAX_TEXT_CHARS,
    TelegramNotifier, fit_text,
};
