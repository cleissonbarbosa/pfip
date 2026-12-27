use reqwest::Client;

use crate::clients::{build_http_client, ensure_success, normalize_base_url};
use crate::error::MarketError;
use crate::parsers::parse_cvm_zip;
use crate::types::{MarketSource, QuotedPrice};

/// Official CVM open-data base URL for monthly `INF_DIARIO` fund quota archives.
pub const DEFAULT_CVM_BASE_URL: &str = "https://dados.cvm.gov.br/dados/FI/DOC/INF_DIARIO/DADOS";

/// HTTP client for CVM monthly fund quota ZIP archives (`inf_diario_fi_YYYYMM.zip`).
#[derive(Debug, Clone)]
pub struct CvmClient {
    http: Client,
    base_url: String,
}

impl CvmClient {
    /// Creates a client pointing at the official CVM open-data portal.
    pub fn new() -> Result<Self, MarketError> {
        Self::with_base_url(DEFAULT_CVM_BASE_URL)
    }

    /// Creates a client pointing at a custom base URL (e.g. for mock server tests).
    pub fn with_base_url(base_url: impl Into<String>) -> Result<Self, MarketError> {
        Ok(Self {
            http: build_http_client(MarketSource::Cvm)?,
            base_url: normalize_base_url(base_url),
        })
    }

    /// Downloads `inf_diario_fi_{year:04}{month:02}.zip` and extracts daily quotas for matching CNPJs.
    pub async fn fetch_monthly_quotas(
        &self,
        year: i16,
        month: i8,
        cnpjs: Option<&[String]>,
    ) -> Result<Vec<QuotedPrice>, MarketError> {
        if !(1..=12).contains(&month) {
            return Err(MarketError::parse(
                MarketSource::Cvm,
                format!("Mês inválido para consulta CVM: {month}."),
            ));
        }

        let filename = format!("inf_diario_fi_{year:04}{month:02}.zip");
        let url = format!("{}/{filename}", self.base_url);

        let response = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| MarketError::http(MarketSource::Cvm, None, e.to_string()))?;

        let response = ensure_success(MarketSource::Cvm, &filename, response).await?;
        let bytes = response
            .bytes()
            .await
            .map_err(|e| MarketError::http(MarketSource::Cvm, None, e.to_string()))?;

        let prices = parse_cvm_zip(&bytes, cnpjs)?;
        tracing::debug!(
            source = "cvm",
            year,
            month,
            count = prices.len(),
            "Fetched CVM monthly fund quotas"
        );
        Ok(prices)
    }
}
