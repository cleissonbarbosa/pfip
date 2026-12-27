use reqwest::Client;

use crate::clients::{build_http_client, ensure_success, normalize_base_url};
use crate::error::MarketError;
use crate::parsers::parse_brapi_quote;
use crate::types::{MarketSource, QuotedPrice};

/// Official brapi API base URL for B3 stocks, FIIs, ETFs, and BDRs.
pub const DEFAULT_BRAPI_BASE_URL: &str = "https://brapi.dev";

/// HTTP client for brapi (Brazilian exchange quotes).
#[derive(Debug, Clone)]
pub struct BrapiClient {
    http: Client,
    base_url: String,
}

impl BrapiClient {
    /// Creates a client pointing at the official brapi endpoint.
    pub fn new() -> Result<Self, MarketError> {
        Self::with_base_url(DEFAULT_BRAPI_BASE_URL)
    }

    /// Creates a client pointing at a custom base URL (e.g. for mock server tests).
    pub fn with_base_url(base_url: impl Into<String>) -> Result<Self, MarketError> {
        Ok(Self {
            http: build_http_client(MarketSource::Brapi)?,
            base_url: normalize_base_url(base_url),
        })
    }

    /// Fetches closing quotes for a single B3 symbol, optionally authenticating with a Bearer token.
    pub async fn fetch_quote(
        &self,
        symbol: &str,
        token: Option<&str>,
    ) -> Result<Vec<QuotedPrice>, MarketError> {
        self.fetch_quote_with_range(symbol, None, token).await
    }

    /// Fetches closing quotes for a single B3 symbol with an optional historical range (e.g. `"5d"`, `"1mo"`, `"3mo"`).
    pub async fn fetch_quote_with_range(
        &self,
        symbol: &str,
        range: Option<&str>,
        token: Option<&str>,
    ) -> Result<Vec<QuotedPrice>, MarketError> {
        let clean_symbol = symbol.trim();
        if clean_symbol.is_empty() {
            return Err(MarketError::parse(
                MarketSource::Brapi,
                "Código de ativo vazio para consulta na brapi.",
            ));
        }

        let url = format!("{}/api/quote/{clean_symbol}", self.base_url);
        let mut req = self.http.get(&url);

        if let Some(r) = range {
            req = req.query(&[("range", r), ("interval", "1d")]);
        }

        if let Some(tok) = token.map(str::trim).filter(|t| !t.is_empty()) {
            req = req.bearer_auth(tok);
        }

        let response = req
            .send()
            .await
            .map_err(|e| MarketError::http(MarketSource::Brapi, None, e.to_string()))?;

        let response = ensure_success(MarketSource::Brapi, clean_symbol, response).await?;
        let body = response
            .text()
            .await
            .map_err(|e| MarketError::http(MarketSource::Brapi, None, e.to_string()))?;

        let prices = parse_brapi_quote(&body)?;
        tracing::debug!(
            source = "brapi",
            count = prices.len(),
            "Fetched brapi quote"
        );
        Ok(prices)
    }
}
