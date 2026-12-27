//! Shared HTTP client settings and privacy-safe error classification.

use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderValue, RETRY_AFTER, USER_AGENT};
use reqwest::{Client, Response};

/// User-Agent sent on every connection request. It carries no user data.
pub const CONNECT_USER_AGENT: &str = concat!("pfip/", env!("CARGO_PKG_VERSION"));

/// Per-request HTTP timeout (15 seconds), as in `pfip-market`.
pub const DEFAULT_HTTP_TIMEOUT: Duration = Duration::from_secs(15);

/// Builds a `reqwest::Client` with the standard timeout and User-Agent.
///
/// Redirects are disabled: a redirect could carry the address or the signed
/// request to a host that was not configured.
pub(crate) fn build_client() -> Result<Client, reqwest::Error> {
    let mut headers = HeaderMap::new();
    headers.insert(USER_AGENT, HeaderValue::from_static(CONNECT_USER_AGENT));
    Client::builder()
        .timeout(DEFAULT_HTTP_TIMEOUT)
        .default_headers(headers)
        .redirect(reqwest::redirect::Policy::none())
        .build()
}

/// Reads `Retry-After` in seconds, when present and numeric.
pub(crate) fn retry_after_secs(response: &Response) -> Option<u64> {
    response
        .headers()
        .get(RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
}

/// Classifies a transport error into a fixed label. The URL is dropped first
/// (it may carry the address or the Alchemy key), and the error text itself is
/// never formatted: only the label leaves this function.
pub(crate) fn transport_kind(error: reqwest::Error) -> &'static str {
    let error = error.without_url();
    if error.is_timeout() {
        "tempo esgotado"
    } else if error.is_connect() {
        "falha de conexão"
    } else if error.is_decode() || error.is_body() {
        "resposta interrompida"
    } else if error.is_redirect() {
        "redirecionamento recusado"
    } else {
        "falha de transporte"
    }
}

/// Strips trailing slashes for clean path joining.
pub(crate) fn normalize_base_url(base_url: impl Into<String>) -> String {
    let mut s = base_url.into();
    while s.ends_with('/') {
        s.pop();
    }
    s
}
