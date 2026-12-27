use jiff::civil::Date;
use reqwest::Client;
use reqwest::header::AUTHORIZATION;

use crate::clients::{build_http_client, ensure_success, normalize_base_url};
use crate::error::MarketError;
use crate::parsers::parse_twelvedata_timeseries;
use crate::provider::SECRET_TWELVEDATA_API_KEY;
use crate::types::{MarketSource, QuotedPrice};

/// Official Twelve Data API base URL for foreign stocks, ETFs, and REITs.
pub const DEFAULT_TWELVEDATA_BASE_URL: &str = "https://api.twelvedata.com";

/// HTTP client for Twelve Data daily time-series quotes.
#[derive(Debug, Clone)]
pub struct TwelveDataClient {
    http: Client,
    base_url: String,
}

impl TwelveDataClient {
    /// Creates a client pointing at the official Twelve Data endpoint.
    pub fn new() -> Result<Self, MarketError> {
        Self::with_base_url(DEFAULT_TWELVEDATA_BASE_URL)
    }

    /// Creates a client pointing at a custom base URL (e.g. for mock server tests).
    pub fn with_base_url(base_url: impl Into<String>) -> Result<Self, MarketError> {
        Ok(Self {
            http: build_http_client(MarketSource::TwelveData)?,
            base_url: normalize_base_url(base_url),
        })
    }

    /// Fetches daily closing prices for `symbol` over `[from, to]`.
    ///
    /// Fails locally with [`MarketError::MissingApiKey`] if `api_key` is absent or empty.
    pub async fn fetch_time_series(
        &self,
        symbol: &str,
        from: Date,
        to: Date,
        api_key: Option<&str>,
    ) -> Result<Vec<QuotedPrice>, MarketError> {
        let key = api_key
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .ok_or_else(|| {
                MarketError::missing_api_key(MarketSource::TwelveData, SECRET_TWELVEDATA_API_KEY)
            })?;

        let clean_symbol = symbol.trim();
        if clean_symbol.is_empty() {
            return Err(MarketError::parse(
                MarketSource::TwelveData,
                "Código de ativo vazio para consulta na Twelve Data.",
            ));
        }
        if from > to {
            return Err(MarketError::parse(
                MarketSource::TwelveData,
                format!("Intervalo de datas invertido: {from} > {to}."),
            ));
        }

        let start_date = from.to_string();
        let end_date = to.to_string();
        let url = format!("{}/time_series", self.base_url);

        let response = self
            .http
            .get(&url)
            .header(AUTHORIZATION, format!("apikey {key}"))
            .query(&[
                ("symbol", clean_symbol),
                ("interval", "1day"),
                ("start_date", start_date.as_str()),
                ("end_date", end_date.as_str()),
            ])
            .send()
            .await
            .map_err(|e| MarketError::http(MarketSource::TwelveData, None, e.to_string()))?;

        let response = ensure_success(MarketSource::TwelveData, clean_symbol, response).await?;
        let body = response
            .text()
            .await
            .map_err(|e| MarketError::http(MarketSource::TwelveData, None, e.to_string()))?;

        let prices = parse_twelvedata_timeseries(&body)?;
        tracing::debug!(
            source = "twelvedata",
            count = prices.len(),
            "Fetched Twelve Data time series"
        );
        Ok(prices)
    }
}
