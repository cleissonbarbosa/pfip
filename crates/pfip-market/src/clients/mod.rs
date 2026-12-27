pub mod bcb;
pub mod brapi;
pub mod coingecko;
pub mod cvm;
pub mod holidays;
pub mod tesouro;
pub mod twelvedata;

use std::time::Duration;

use reqwest::header::{HeaderValue, RETRY_AFTER, USER_AGENT};
use reqwest::{Client, Response, StatusCode};

use crate::error::MarketError;
use crate::types::MarketSource;

pub use bcb::{BcbClient, DEFAULT_PTAX_BASE_URL, DEFAULT_SGS_BASE_URL};
pub use brapi::{BrapiClient, DEFAULT_BRAPI_BASE_URL};
pub use coingecko::{CoinGeckoClient, DEFAULT_COINGECKO_BASE_URL};
pub use cvm::{CvmClient, DEFAULT_CVM_BASE_URL};
pub use holidays::{BrasilApiHolidaysClient, DEFAULT_BRASILAPI_BASE_URL};
pub use tesouro::{DEFAULT_TESOURO_CSV_URL, TesouroClient};
pub use twelvedata::{DEFAULT_TWELVEDATA_BASE_URL, TwelveDataClient};

/// Standard User-Agent header sent on every outbound market request.
pub const MARKET_USER_AGENT: &str = concat!("pfip/", env!("CARGO_PKG_VERSION"));

/// Default per-request HTTP timeout (15 seconds).
pub const DEFAULT_HTTP_TIMEOUT: Duration = Duration::from_secs(15);

/// Builds a shared `reqwest::Client` with standard PFIP timeout and `User-Agent`.
pub(crate) fn build_http_client(source: MarketSource) -> Result<Client, MarketError> {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(USER_AGENT, HeaderValue::from_static(MARKET_USER_AGENT));

    Client::builder()
        .timeout(DEFAULT_HTTP_TIMEOUT)
        .default_headers(headers)
        .build()
        .map_err(|e| {
            MarketError::http(
                source,
                None,
                format!("Falha ao inicializar cliente HTTP: {e}"),
            )
        })
}

/// Maps non-2xx HTTP responses into typed [`MarketError`] variants without leaking credentials.
pub(crate) async fn ensure_success(
    source: MarketSource,
    resource: &str,
    response: Response,
) -> Result<Response, MarketError> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }

    match status {
        StatusCode::TOO_MANY_REQUESTS => {
            let retry_after = response
                .headers()
                .get(RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.trim().parse::<u64>().ok());
            Err(MarketError::rate_limited(source, retry_after))
        }
        StatusCode::NOT_FOUND => Err(MarketError::not_found(source, resource)),
        other => Err(MarketError::http(
            source,
            Some(other.as_u16()),
            format!("HTTP {} ao consultar '{}'", other.as_u16(), resource),
        )),
    }
}

/// Trims trailing slashes from a base URL for clean path joining.
pub(crate) fn normalize_base_url(base_url: impl Into<String>) -> String {
    let mut s = base_url.into();
    while s.ends_with('/') {
        s.pop();
    }
    s
}
