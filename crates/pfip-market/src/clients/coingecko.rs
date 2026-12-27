use jiff::civil::Date;
use pfip_domain::Currency;
use reqwest::Client;

use crate::clients::{build_http_client, ensure_success, normalize_base_url};
use crate::error::MarketError;
use crate::parsers::{parse_coingecko_market_chart, parse_coingecko_simple_price};
use crate::types::{MarketSource, QuotedPrice};

/// Official CoinGecko public/demo v3 API base URL.
pub const DEFAULT_COINGECKO_BASE_URL: &str = "https://api.coingecko.com/api/v3";

/// HTTP client for CoinGecko cryptoasset prices (`simple/price` and `market_chart`).
#[derive(Debug, Clone)]
pub struct CoinGeckoClient {
    http: Client,
    base_url: String,
}

impl CoinGeckoClient {
    /// Creates a client pointing at the official CoinGecko v3 API.
    pub fn new() -> Result<Self, MarketError> {
        Self::with_base_url(DEFAULT_COINGECKO_BASE_URL)
    }

    /// Creates a client pointing at a custom base URL (e.g. for mock server tests).
    pub fn with_base_url(base_url: impl Into<String>) -> Result<Self, MarketError> {
        Ok(Self {
            http: build_http_client(MarketSource::CoinGecko)?,
            base_url: normalize_base_url(base_url),
        })
    }

    /// Fetches spot prices in USD and BRL for the requested CoinGecko coin IDs.
    ///
    /// Returns an empty list without issuing an HTTP request when `ids` is empty.
    pub async fn fetch_prices(
        &self,
        ids: &[String],
        api_key: Option<&str>,
        fallback_date: Date,
    ) -> Result<Vec<QuotedPrice>, MarketError> {
        let clean_ids: Vec<&str> = ids
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect();
        if clean_ids.is_empty() {
            return Ok(Vec::new());
        }

        let ids_joined = clean_ids.join(",");
        let url = format!("{}/simple/price", self.base_url);
        let mut req = self.http.get(&url).query(&[
            ("ids", ids_joined.as_str()),
            ("vs_currencies", "usd,brl"),
            ("include_last_updated_at", "true"),
        ]);

        if let Some(key) = api_key.map(str::trim).filter(|k| !k.is_empty()) {
            req = req.header("x-cg-demo-api-key", key);
        }

        let response = req
            .send()
            .await
            .map_err(|e| MarketError::http(MarketSource::CoinGecko, None, e.to_string()))?;

        let response = ensure_success(MarketSource::CoinGecko, &ids_joined, response).await?;
        let body = response
            .text()
            .await
            .map_err(|e| MarketError::http(MarketSource::CoinGecko, None, e.to_string()))?;

        let prices = parse_coingecko_simple_price(&body, fallback_date)?;
        tracing::debug!(
            source = "coingecko",
            count = prices.len(),
            "Fetched CoinGecko spot prices"
        );
        Ok(prices)
    }

    /// Fetches daily historical prices for a single CoinGecko coin ID via `/coins/{id}/market_chart`.
    pub async fn fetch_market_chart(
        &self,
        coin_id: &str,
        currency: Currency,
        days: u32,
        api_key: Option<&str>,
    ) -> Result<Vec<QuotedPrice>, MarketError> {
        let clean_id = coin_id.trim();
        if clean_id.is_empty() {
            return Err(MarketError::parse(
                MarketSource::CoinGecko,
                "Identificador de criptoativo vazio para consulta no CoinGecko.",
            ));
        }

        let vs_currency = currency.as_str().to_ascii_lowercase();
        let days_str = days.to_string();
        let url = format!("{}/coins/{clean_id}/market_chart", self.base_url);
        let mut req = self.http.get(&url).query(&[
            ("vs_currency", vs_currency.as_str()),
            ("days", days_str.as_str()),
            ("interval", "daily"),
        ]);

        if let Some(key) = api_key.map(str::trim).filter(|k| !k.is_empty()) {
            req = req.header("x-cg-demo-api-key", key);
        }

        let response = req
            .send()
            .await
            .map_err(|e| MarketError::http(MarketSource::CoinGecko, None, e.to_string()))?;

        let response = ensure_success(MarketSource::CoinGecko, clean_id, response).await?;
        let body = response
            .text()
            .await
            .map_err(|e| MarketError::http(MarketSource::CoinGecko, None, e.to_string()))?;

        let prices = parse_coingecko_market_chart(&body, clean_id, currency)?;
        tracing::debug!(
            source = "coingecko",
            count = prices.len(),
            "Fetched CoinGecko market chart"
        );
        Ok(prices)
    }
}
