use reqwest::Client;

use crate::clients::{build_http_client, ensure_success, normalize_base_url};
use crate::error::MarketError;
use crate::parsers::parse_brasilapi_holidays;
use crate::types::{MarketSource, QuotedHoliday};

/// Official BrasilAPI base URL for Brazilian national holidays.
pub const DEFAULT_BRASILAPI_BASE_URL: &str = "https://brasilapi.com.br";

/// HTTP client for BrasilAPI national holiday calendar (`/api/feriados/v1/{year}`).
#[derive(Debug, Clone)]
pub struct BrasilApiHolidaysClient {
    http: Client,
    base_url: String,
}

impl BrasilApiHolidaysClient {
    /// Creates a client pointing at the official BrasilAPI endpoint.
    pub fn new() -> Result<Self, MarketError> {
        Self::with_base_url(DEFAULT_BRASILAPI_BASE_URL)
    }

    /// Creates a client pointing at a custom base URL (e.g. for mock server tests).
    pub fn with_base_url(base_url: impl Into<String>) -> Result<Self, MarketError> {
        Ok(Self {
            http: build_http_client(MarketSource::BrasilApi)?,
            base_url: normalize_base_url(base_url),
        })
    }

    /// Fetches Brazilian national holidays for `year`.
    pub async fn fetch_holidays(&self, year: i16) -> Result<Vec<QuotedHoliday>, MarketError> {
        let resource = format!("feriados:{year:04}");
        let url = format!("{}/api/feriados/v1/{year:04}", self.base_url);

        let response = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| MarketError::http(MarketSource::BrasilApi, None, e.to_string()))?;

        let response = ensure_success(MarketSource::BrasilApi, &resource, response).await?;
        let body = response
            .text()
            .await
            .map_err(|e| MarketError::http(MarketSource::BrasilApi, None, e.to_string()))?;

        let holidays = parse_brasilapi_holidays(&body)?;
        tracing::debug!(
            source = "brasilapi",
            year,
            count = holidays.len(),
            "Fetched BrasilAPI holidays"
        );
        Ok(holidays)
    }
}
