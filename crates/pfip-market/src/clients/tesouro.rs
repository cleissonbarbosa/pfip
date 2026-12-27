use reqwest::Client;

use crate::clients::{build_http_client, ensure_success, normalize_base_url};
use crate::error::MarketError;
use crate::parsers::parse_tesouro_csv;
use crate::types::{MarketSource, QuotedPrice, TesouroQuote};

/// Official Tesouro Transparente CKAN CSV download URL for Tesouro Direto daily prices and rates.
pub const DEFAULT_TESOURO_CSV_URL: &str = "https://www.tesourotransparente.gov.br/ckan/dataset/df56aa42-484a-4a59-8184-7676580c81e3/resource/796d2059-14e9-44e3-80c9-2d9e30b405c1/download/precotaxatesourodireto.csv";

/// HTTP client for Tesouro Transparente (Tesouro Direto daily mark-to-market CSV).
#[derive(Debug, Clone)]
pub struct TesouroClient {
    http: Client,
    csv_url: String,
}

impl TesouroClient {
    /// Creates a client pointing at the official Tesouro Transparente CSV endpoint.
    pub fn new() -> Result<Self, MarketError> {
        Self::with_csv_url(DEFAULT_TESOURO_CSV_URL)
    }

    /// Creates a client from a mock server base URL (resolves to `{base_url}/precotaxatesourodireto.csv`
    /// unless `base_url` already ends with `.csv`).
    pub fn with_base_url(base_url: impl Into<String>) -> Result<Self, MarketError> {
        let base = normalize_base_url(base_url);
        let csv_url = if base.ends_with(".csv") {
            base
        } else {
            format!("{base}/precotaxatesourodireto.csv")
        };
        Self::with_csv_url(csv_url)
    }

    /// Creates a client pointing at an exact CSV URL.
    pub fn with_csv_url(csv_url: impl Into<String>) -> Result<Self, MarketError> {
        Ok(Self {
            http: build_http_client(MarketSource::TesouroTransparente)?,
            csv_url: csv_url.into(),
        })
    }

    /// Downloads and parses full [`TesouroQuote`] rows, optionally filtered by title names/keys.
    pub async fn fetch_quotes(
        &self,
        filter_titles: Option<&[String]>,
    ) -> Result<Vec<TesouroQuote>, MarketError> {
        let response = self.http.get(&self.csv_url).send().await.map_err(|e| {
            MarketError::http(MarketSource::TesouroTransparente, None, e.to_string())
        })?;

        let response = ensure_success(
            MarketSource::TesouroTransparente,
            "precotaxatesourodireto.csv",
            response,
        )
        .await?;

        let body = response.text().await.map_err(|e| {
            MarketError::http(MarketSource::TesouroTransparente, None, e.to_string())
        })?;

        let quotes = parse_tesouro_csv(&body, filter_titles)?;
        tracing::debug!(
            source = "tesouro_transparente",
            count = quotes.len(),
            "Fetched Tesouro Direto CSV"
        );
        Ok(quotes)
    }

    /// Downloads and parses mark-to-market sell prices (`PU Venda Manha`) as [`QuotedPrice`] rows.
    pub async fn fetch_prices(
        &self,
        filter_titles: Option<&[String]>,
    ) -> Result<Vec<QuotedPrice>, MarketError> {
        Ok(self
            .fetch_quotes(filter_titles)
            .await?
            .into_iter()
            .map(|q| q.to_quoted_price())
            .collect())
    }
}
