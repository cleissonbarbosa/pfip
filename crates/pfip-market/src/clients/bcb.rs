use jiff::civil::Date;
use pfip_domain::Currency;
use reqwest::Client;

use crate::clients::{build_http_client, ensure_success, normalize_base_url};
use crate::error::MarketError;
use crate::parsers::{format_br_date, format_ptax_date, parse_bcb_ptax, parse_bcb_sgs};
use crate::types::{MarketSource, QuotedFxRate, QuotedIndexValue};

/// Official Banco Central do Brasil SGS base URL.
pub const DEFAULT_SGS_BASE_URL: &str = "https://api.bcb.gov.br";

/// Official Banco Central do Brasil PTAX OData base URL.
pub const DEFAULT_PTAX_BASE_URL: &str = "https://olinda.bcb.gov.br";

/// HTTP client for Banco Central do Brasil (SGS indices + PTAX USD exchange rates).
#[derive(Debug, Clone)]
pub struct BcbClient {
    http: Client,
    sgs_base_url: String,
    ptax_base_url: String,
}

impl BcbClient {
    /// Creates a client pointing at the official BCB SGS and PTAX endpoints.
    pub fn new() -> Result<Self, MarketError> {
        Self::with_base_urls(DEFAULT_SGS_BASE_URL, DEFAULT_PTAX_BASE_URL)
    }

    /// Creates a client with custom base URLs (e.g. for local mock server testing).
    pub fn with_base_urls(
        sgs_base_url: impl Into<String>,
        ptax_base_url: impl Into<String>,
    ) -> Result<Self, MarketError> {
        Ok(Self {
            http: build_http_client(MarketSource::BcbSgs)?,
            sgs_base_url: normalize_base_url(sgs_base_url),
            ptax_base_url: normalize_base_url(ptax_base_url),
        })
    }

    /// Fetches a BCB SGS numeric series (e.g. `11` Selic, `12` CDI, `432` Meta Selic, `433` IPCA, `189` IGP-M).
    pub async fn fetch_sgs_series(
        &self,
        code: u32,
        from: Date,
        to: Date,
    ) -> Result<Vec<QuotedIndexValue>, MarketError> {
        if from > to {
            return Err(MarketError::parse(
                MarketSource::BcbSgs,
                format!("Intervalo de datas invertido: {from} > {to}."),
            ));
        }

        let url = format!("{}/dados/serie/bcdata.sgs.{code}/dados", self.sgs_base_url);
        let from_br = format_br_date(from);
        let to_br = format_br_date(to);

        let response = self
            .http
            .get(&url)
            .query(&[
                ("formato", "json"),
                ("dataInicial", from_br.as_str()),
                ("dataFinal", to_br.as_str()),
            ])
            .send()
            .await
            .map_err(|e| MarketError::http(MarketSource::BcbSgs, None, e.to_string()))?;

        let response =
            ensure_success(MarketSource::BcbSgs, &format!("sgs:{code}"), response).await?;
        let body = response
            .text()
            .await
            .map_err(|e| MarketError::http(MarketSource::BcbSgs, None, e.to_string()))?;

        let items = parse_bcb_sgs(&body, code)?;
        tracing::debug!(
            source = "bcb_sgs",
            code,
            count = items.len(),
            "Fetched BCB SGS series"
        );
        Ok(items)
    }

    /// Fetches USD/BRL PTAX buy and sell exchange rates over `[from, to]`.
    pub async fn fetch_ptax_usd(
        &self,
        from: Date,
        to: Date,
    ) -> Result<Vec<QuotedFxRate>, MarketError> {
        if from > to {
            return Err(MarketError::parse(
                MarketSource::BcbPtax,
                format!("Intervalo de datas invertido: {from} > {to}."),
            ));
        }

        let from_ptax = format_ptax_date(from);
        let to_ptax = format_ptax_date(to);
        let url = format!(
            "{}/olinda/servico/PTAX/versao/v1/odata/CotacaoDolarPeriodo(dataInicial=@dataInicial,dataFinalCotacao=@dataFinalCotacao)",
            self.ptax_base_url
        );
        let data_inicial = format!("'{from_ptax}'");
        let data_final = format!("'{to_ptax}'");

        let response = self
            .http
            .get(&url)
            .query(&[
                ("@dataInicial", data_inicial.as_str()),
                ("@dataFinalCotacao", data_final.as_str()),
                ("$format", "json"),
            ])
            .send()
            .await
            .map_err(|e| MarketError::http(MarketSource::BcbPtax, None, e.to_string()))?;

        let response = ensure_success(MarketSource::BcbPtax, "ptax:USD", response).await?;
        let body = response
            .text()
            .await
            .map_err(|e| MarketError::http(MarketSource::BcbPtax, None, e.to_string()))?;

        let items = parse_bcb_ptax(&body, Currency::usd())?;
        tracing::debug!(
            source = "bcb_ptax",
            count = items.len(),
            "Fetched BCB PTAX USD"
        );
        Ok(items)
    }
}
