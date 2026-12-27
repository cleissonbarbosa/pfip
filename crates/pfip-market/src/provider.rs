use std::collections::BTreeMap;
use std::fmt;
use std::sync::Mutex;

use async_trait::async_trait;
use jiff::civil::Date;
use pfip_domain::Currency;

use crate::clients::{
    BcbClient, BrapiClient, BrasilApiHolidaysClient, CoinGeckoClient, CvmClient,
    DEFAULT_BRAPI_BASE_URL, DEFAULT_BRASILAPI_BASE_URL, DEFAULT_COINGECKO_BASE_URL,
    DEFAULT_CVM_BASE_URL, DEFAULT_PTAX_BASE_URL, DEFAULT_SGS_BASE_URL, DEFAULT_TESOURO_CSV_URL,
    DEFAULT_TWELVEDATA_BASE_URL, TesouroClient, TwelveDataClient, normalize_base_url,
};
use crate::error::MarketError;
use crate::types::{
    BudgetPolicy, BudgetStatus, MarketSource, QuotedFxRate, QuotedHoliday, QuotedIndexValue,
    QuotedPrice,
};

/// Secret name for the optional brapi Bearer token.
pub const SECRET_BRAPI_TOKEN: &str = "brapi_token";

/// Secret name for the optional CoinGecko demo API key.
pub const SECRET_COINGECKO_API_KEY: &str = "coingecko_api_key";

/// Secret name for the Twelve Data API key.
pub const SECRET_TWELVEDATA_API_KEY: &str = "twelvedata_api_key";

/// Read-only secret lookup abstraction (e.g. OS keyring or in-memory test map).
pub trait Secrets: Send + Sync {
    fn get_secret(&self, name: &str) -> Option<String>;
}

/// In-memory [`Secrets`] implementation for tests and ephemeral configurations.
///
/// Redacts all values in [`fmt::Debug`] so credentials are never printed to logs.
#[derive(Clone, Default)]
pub struct InMemorySecrets {
    entries: BTreeMap<String, String>,
}

impl InMemorySecrets {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_secret(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.entries.insert(name.into(), value.into());
        self
    }
}

impl Secrets for InMemorySecrets {
    fn get_secret(&self, name: &str) -> Option<String> {
        self.entries.get(name).cloned()
    }
}

impl fmt::Debug for InMemorySecrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let keys: Vec<&String> = self.entries.keys().collect();
        f.debug_struct("InMemorySecrets")
            .field("keys", &keys)
            .field("values", &"[REDACTED]")
            .finish()
    }
}

/// Configuration for [`MarketClient`] covering upstream URLs, monthly budgets, and API keys.
///
/// Redacts all API keys in [`fmt::Debug`].
#[derive(Clone)]
pub struct MarketProviderConfig {
    pub bcb_sgs_base_url: String,
    pub bcb_ptax_base_url: String,
    pub tesouro_base_url: String,
    pub cvm_base_url: String,
    pub brapi_base_url: String,
    pub coingecko_base_url: String,
    pub twelvedata_base_url: String,
    pub brasilapi_base_url: String,
    pub budget: BudgetPolicy,
    brapi_token: Option<String>,
    coingecko_api_key: Option<String>,
    twelvedata_api_key: Option<String>,
}

impl Default for MarketProviderConfig {
    fn default() -> Self {
        Self {
            bcb_sgs_base_url: DEFAULT_SGS_BASE_URL.to_string(),
            bcb_ptax_base_url: DEFAULT_PTAX_BASE_URL.to_string(),
            tesouro_base_url: DEFAULT_TESOURO_CSV_URL.to_string(),
            cvm_base_url: DEFAULT_CVM_BASE_URL.to_string(),
            brapi_base_url: DEFAULT_BRAPI_BASE_URL.to_string(),
            coingecko_base_url: DEFAULT_COINGECKO_BASE_URL.to_string(),
            twelvedata_base_url: DEFAULT_TWELVEDATA_BASE_URL.to_string(),
            brasilapi_base_url: DEFAULT_BRASILAPI_BASE_URL.to_string(),
            budget: BudgetPolicy::default(),
            brapi_token: None,
            coingecko_api_key: None,
            twelvedata_api_key: None,
        }
    }
}

impl MarketProviderConfig {
    /// Points all 7 clients at a single local mock HTTP server base URL (for offline integration tests).
    pub fn with_single_mock_base(base_url: impl Into<String>) -> Self {
        let base = normalize_base_url(base_url);
        Self {
            bcb_sgs_base_url: base.clone(),
            bcb_ptax_base_url: base.clone(),
            tesouro_base_url: base.clone(),
            cvm_base_url: format!("{base}/cvm"),
            brapi_base_url: base.clone(),
            coingecko_base_url: format!("{base}/api/v3"),
            twelvedata_base_url: base.clone(),
            brasilapi_base_url: base,
            ..Self::default()
        }
    }

    /// Replaces the monthly [`BudgetPolicy`].
    pub fn with_budget_policy(mut self, budget: BudgetPolicy) -> Self {
        self.budget = budget;
        self
    }

    /// Loads optional API keys (`brapi_token`, `coingecko_api_key`, `twelvedata_api_key`) from [`Secrets`].
    pub fn with_secrets(mut self, secrets: &dyn Secrets) -> Self {
        self.brapi_token = secrets.get_secret(SECRET_BRAPI_TOKEN);
        self.coingecko_api_key = secrets.get_secret(SECRET_COINGECKO_API_KEY);
        self.twelvedata_api_key = secrets.get_secret(SECRET_TWELVEDATA_API_KEY);
        self
    }

    pub fn with_brapi_token(mut self, token: impl Into<String>) -> Self {
        self.brapi_token = Some(token.into());
        self
    }

    pub fn with_coingecko_api_key(mut self, key: impl Into<String>) -> Self {
        self.coingecko_api_key = Some(key.into());
        self
    }

    pub fn with_twelvedata_api_key(mut self, key: impl Into<String>) -> Self {
        self.twelvedata_api_key = Some(key.into());
        self
    }
}

impl fmt::Debug for MarketProviderConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MarketProviderConfig")
            .field("bcb_sgs_base_url", &self.bcb_sgs_base_url)
            .field("bcb_ptax_base_url", &self.bcb_ptax_base_url)
            .field("tesouro_base_url", &self.tesouro_base_url)
            .field("cvm_base_url", &self.cvm_base_url)
            .field("brapi_base_url", &self.brapi_base_url)
            .field("coingecko_base_url", &self.coingecko_base_url)
            .field("twelvedata_base_url", &self.twelvedata_base_url)
            .field("brasilapi_base_url", &self.brasilapi_base_url)
            .field("budget", &self.budget)
            .field(
                "brapi_token",
                &self.brapi_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "coingecko_api_key",
                &self.coingecko_api_key.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "twelvedata_api_key",
                &self.twelvedata_api_key.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

/// Thread-safe per-source monthly API call counter enforcing [`BudgetPolicy`].
#[derive(Debug)]
pub struct BudgetTracker {
    policy: BudgetPolicy,
    usage: Mutex<BTreeMap<(MarketSource, String), u32>>,
}

impl BudgetTracker {
    /// Creates an empty tracker with the given [`BudgetPolicy`].
    pub fn new(policy: BudgetPolicy) -> Self {
        Self {
            policy,
            usage: Mutex::new(BTreeMap::new()),
        }
    }

    /// Returns the underlying [`BudgetPolicy`].
    pub fn policy(&self) -> &BudgetPolicy {
        &self.policy
    }

    /// Seeds persisted call count for `(source, month)` (e.g. loaded from `market_usage`).
    pub fn seed_usage(&self, source: MarketSource, month: &str, calls: u32) {
        let mut guard = self.usage.lock().expect("budget tracker mutex poisoned");
        guard.insert((source, month.to_string()), calls);
    }

    /// Returns the current call count for `(source, month)`.
    pub fn current_usage(&self, source: MarketSource, month: &str) -> u32 {
        let guard = self.usage.lock().expect("budget tracker mutex poisoned");
        guard
            .get(&(source, month.to_string()))
            .copied()
            .unwrap_or(0)
    }

    /// Evaluates the current budget status for `(source, month)` without consuming a call.
    pub fn status(&self, source: MarketSource, month: &str) -> BudgetStatus {
        let used = self.current_usage(source, month);
        self.policy.evaluate(source, used)
    }

    /// Checks whether a call is permitted for `(source, month)` and atomically increments the counter.
    ///
    /// Returns `Err(MarketError::BudgetExceeded)` without incrementing when `used >= limit`.
    pub fn check_and_consume(
        &self,
        source: MarketSource,
        month: &str,
    ) -> Result<BudgetStatus, MarketError> {
        let mut guard = self.usage.lock().expect("budget tracker mutex poisoned");
        let entry = guard.entry((source, month.to_string())).or_insert(0);

        if let Some(limit) = self.policy.limit_for(source)
            && *entry >= limit
        {
            return Err(MarketError::budget_exceeded(source, month, *entry, limit));
        }

        *entry = entry.saturating_add(1);
        let new_status = self.policy.evaluate(source, *entry);
        if let BudgetStatus::Warning { used, limit } = new_status {
            tracing::warn!(
                source = source.as_str(),
                month,
                used,
                limit,
                "Monthly market data budget reached warning threshold"
            );
        }
        Ok(new_status)
    }

    /// Returns a cloned snapshot of all `(source, month) -> calls` counters for persistence.
    pub fn snapshot(&self) -> BTreeMap<(MarketSource, String), u32> {
        let guard = self.usage.lock().expect("budget tracker mutex poisoned");
        guard.clone()
    }
}

/// Per-source failure captured during a fault-isolated batch refresh.
#[derive(Debug)]
pub struct SourceFailure {
    pub source: MarketSource,
    pub target: String,
    pub error: MarketError,
}

/// Multi-source refresh request executed with per-source error isolation.
#[derive(Debug, Clone)]
pub struct RefreshBatchRequest {
    pub sgs_series: Vec<(u32, Date, Date)>,
    pub ptax_usd_range: Option<(Date, Date)>,
    pub tesouro_titles: Option<Vec<String>>,
    pub cvm_months: Vec<(i16, i8, Vec<String>)>,
    pub brapi_symbols: Vec<String>,
    pub coingecko_ids: Vec<String>,
    pub coingecko_fallback_date: Date,
    pub twelvedata_requests: Vec<(String, Date, Date)>,
    pub holiday_years: Vec<i16>,
}

/// Aggregated result of [`MarketClient::fetch_batch`]; failing sources never block healthy ones.
#[derive(Debug, Default)]
pub struct RefreshBatchResult {
    pub prices: Vec<QuotedPrice>,
    pub fx_rates: Vec<QuotedFxRate>,
    pub index_values: Vec<QuotedIndexValue>,
    pub holidays: Vec<QuotedHoliday>,
    pub errors: Vec<SourceFailure>,
}

/// Object-safe async port abstracting all Phase 1 market data queries.
#[async_trait]
pub trait MarketDataPort: Send + Sync {
    async fn fetch_sgs_series(
        &self,
        month: &str,
        code: u32,
        from: Date,
        to: Date,
    ) -> Result<Vec<QuotedIndexValue>, MarketError>;

    async fn fetch_ptax_usd(
        &self,
        month: &str,
        from: Date,
        to: Date,
    ) -> Result<Vec<QuotedFxRate>, MarketError>;

    async fn fetch_tesouro_prices(
        &self,
        month: &str,
        filter_titles: Option<&[String]>,
    ) -> Result<Vec<QuotedPrice>, MarketError>;

    async fn fetch_cvm_monthly_quotas(
        &self,
        month: &str,
        year: i16,
        cvm_month: i8,
        cnpjs: Option<&[String]>,
    ) -> Result<Vec<QuotedPrice>, MarketError>;

    async fn fetch_brapi_quote(
        &self,
        month: &str,
        symbol: &str,
    ) -> Result<Vec<QuotedPrice>, MarketError>;

    async fn fetch_coingecko_prices(
        &self,
        month: &str,
        ids: &[String],
        fallback_date: Date,
    ) -> Result<Vec<QuotedPrice>, MarketError>;

    async fn fetch_coingecko_market_chart(
        &self,
        month: &str,
        coin_id: &str,
        currency: Currency,
        days: u32,
    ) -> Result<Vec<QuotedPrice>, MarketError>;

    async fn fetch_twelvedata_timeseries(
        &self,
        month: &str,
        symbol: &str,
        from: Date,
        to: Date,
    ) -> Result<Vec<QuotedPrice>, MarketError>;

    async fn fetch_brasilapi_holidays(
        &self,
        month: &str,
        year: i16,
    ) -> Result<Vec<QuotedHoliday>, MarketError>;
}

/// Unified market data facade combining all 7 upstream clients, secret injection, and monthly budgets.
pub struct MarketClient {
    bcb: BcbClient,
    tesouro: TesouroClient,
    cvm: CvmClient,
    brapi: BrapiClient,
    coingecko: CoinGeckoClient,
    twelvedata: TwelveDataClient,
    holidays: BrasilApiHolidaysClient,
    budget: BudgetTracker,
    brapi_token: Option<String>,
    coingecko_api_key: Option<String>,
    twelvedata_api_key: Option<String>,
}

impl fmt::Debug for MarketClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MarketClient")
            .field("budget", &self.budget)
            .field(
                "brapi_token",
                &self.brapi_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "coingecko_api_key",
                &self.coingecko_api_key.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "twelvedata_api_key",
                &self.twelvedata_api_key.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

impl MarketClient {
    /// Builds a [`MarketClient`] from the given [`MarketProviderConfig`].
    pub fn new(config: MarketProviderConfig) -> Result<Self, MarketError> {
        Ok(Self {
            bcb: BcbClient::with_base_urls(config.bcb_sgs_base_url, config.bcb_ptax_base_url)?,
            tesouro: TesouroClient::with_base_url(config.tesouro_base_url)?,
            cvm: CvmClient::with_base_url(config.cvm_base_url)?,
            brapi: BrapiClient::with_base_url(config.brapi_base_url)?,
            coingecko: CoinGeckoClient::with_base_url(config.coingecko_base_url)?,
            twelvedata: TwelveDataClient::with_base_url(config.twelvedata_base_url)?,
            holidays: BrasilApiHolidaysClient::with_base_url(config.brasilapi_base_url)?,
            budget: BudgetTracker::new(config.budget),
            brapi_token: config.brapi_token,
            coingecko_api_key: config.coingecko_api_key,
            twelvedata_api_key: config.twelvedata_api_key,
        })
    }

    /// Builds a [`MarketClient`] with API keys loaded from `secrets`.
    pub fn with_secrets(
        config: MarketProviderConfig,
        secrets: &dyn Secrets,
    ) -> Result<Self, MarketError> {
        Self::new(config.with_secrets(secrets))
    }

    /// Returns a reference to the monthly [`BudgetTracker`].
    pub fn budget(&self) -> &BudgetTracker {
        &self.budget
    }

    pub async fn fetch_sgs_series(
        &self,
        month: &str,
        code: u32,
        from: Date,
        to: Date,
    ) -> Result<Vec<QuotedIndexValue>, MarketError> {
        self.budget.check_and_consume(MarketSource::BcbSgs, month)?;
        self.bcb.fetch_sgs_series(code, from, to).await
    }

    pub async fn fetch_ptax_usd(
        &self,
        month: &str,
        from: Date,
        to: Date,
    ) -> Result<Vec<QuotedFxRate>, MarketError> {
        self.budget
            .check_and_consume(MarketSource::BcbPtax, month)?;
        self.bcb.fetch_ptax_usd(from, to).await
    }

    pub async fn fetch_tesouro_prices(
        &self,
        month: &str,
        filter_titles: Option<&[String]>,
    ) -> Result<Vec<QuotedPrice>, MarketError> {
        self.budget
            .check_and_consume(MarketSource::TesouroTransparente, month)?;
        self.tesouro.fetch_prices(filter_titles).await
    }

    pub async fn fetch_cvm_monthly_quotas(
        &self,
        month: &str,
        year: i16,
        cvm_month: i8,
        cnpjs: Option<&[String]>,
    ) -> Result<Vec<QuotedPrice>, MarketError> {
        self.budget.check_and_consume(MarketSource::Cvm, month)?;
        self.cvm.fetch_monthly_quotas(year, cvm_month, cnpjs).await
    }

    pub async fn fetch_brapi_quote(
        &self,
        month: &str,
        symbol: &str,
    ) -> Result<Vec<QuotedPrice>, MarketError> {
        self.budget.check_and_consume(MarketSource::Brapi, month)?;
        self.brapi
            .fetch_quote(symbol, self.brapi_token.as_deref())
            .await
    }

    /// Fetches daily closes of `symbol` over a brapi `range` (e.g. `"1mo"`, `"3mo"`).
    pub async fn fetch_brapi_quote_with_range(
        &self,
        month: &str,
        symbol: &str,
        range: &str,
    ) -> Result<Vec<QuotedPrice>, MarketError> {
        self.budget.check_and_consume(MarketSource::Brapi, month)?;
        self.brapi
            .fetch_quote_with_range(symbol, Some(range), self.brapi_token.as_deref())
            .await
    }

    /// Whether a brapi token is configured (needed for indices such as `^BVSP`).
    pub fn has_brapi_token(&self) -> bool {
        self.brapi_token
            .as_deref()
            .is_some_and(|t| !t.trim().is_empty())
    }

    /// Whether a Twelve Data API key is configured.
    pub fn has_twelvedata_api_key(&self) -> bool {
        self.twelvedata_api_key
            .as_deref()
            .is_some_and(|k| !k.trim().is_empty())
    }

    pub async fn fetch_coingecko_prices(
        &self,
        month: &str,
        ids: &[String],
        fallback_date: Date,
    ) -> Result<Vec<QuotedPrice>, MarketError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        self.budget
            .check_and_consume(MarketSource::CoinGecko, month)?;
        self.coingecko
            .fetch_prices(ids, self.coingecko_api_key.as_deref(), fallback_date)
            .await
    }

    pub async fn fetch_coingecko_market_chart(
        &self,
        month: &str,
        coin_id: &str,
        currency: Currency,
        days: u32,
    ) -> Result<Vec<QuotedPrice>, MarketError> {
        self.budget
            .check_and_consume(MarketSource::CoinGecko, month)?;
        self.coingecko
            .fetch_market_chart(coin_id, currency, days, self.coingecko_api_key.as_deref())
            .await
    }

    pub async fn fetch_twelvedata_timeseries(
        &self,
        month: &str,
        symbol: &str,
        from: Date,
        to: Date,
    ) -> Result<Vec<QuotedPrice>, MarketError> {
        // Validate API key presence before consuming budget.
        let key = self
            .twelvedata_api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .ok_or_else(|| {
                MarketError::missing_api_key(MarketSource::TwelveData, SECRET_TWELVEDATA_API_KEY)
            })?;
        self.budget
            .check_and_consume(MarketSource::TwelveData, month)?;
        self.twelvedata
            .fetch_time_series(symbol, from, to, Some(key))
            .await
    }

    pub async fn fetch_brasilapi_holidays(
        &self,
        month: &str,
        year: i16,
    ) -> Result<Vec<QuotedHoliday>, MarketError> {
        self.budget
            .check_and_consume(MarketSource::BrasilApi, month)?;
        self.holidays.fetch_holidays(year).await
    }

    /// Executes a multi-source batch refresh while isolating every source error cleanly.
    ///
    /// One failing source never prevents other sources from completing.
    pub async fn fetch_batch(
        &self,
        month: &str,
        request: &RefreshBatchRequest,
    ) -> RefreshBatchResult {
        let mut out = RefreshBatchResult::default();

        for &(code, from, to) in &request.sgs_series {
            match self.fetch_sgs_series(month, code, from, to).await {
                Ok(mut rows) => out.index_values.append(&mut rows),
                Err(error) => out.errors.push(SourceFailure {
                    source: MarketSource::BcbSgs,
                    target: format!("sgs:{code}"),
                    error,
                }),
            }
        }

        if let Some((from, to)) = request.ptax_usd_range {
            match self.fetch_ptax_usd(month, from, to).await {
                Ok(mut rows) => out.fx_rates.append(&mut rows),
                Err(error) => out.errors.push(SourceFailure {
                    source: MarketSource::BcbPtax,
                    target: "USD".to_string(),
                    error,
                }),
            }
        }

        if let Some(titles) = &request.tesouro_titles {
            match self.fetch_tesouro_prices(month, Some(titles)).await {
                Ok(mut rows) => out.prices.append(&mut rows),
                Err(error) => out.errors.push(SourceFailure {
                    source: MarketSource::TesouroTransparente,
                    target: "tesouro_direto".to_string(),
                    error,
                }),
            }
        }

        for (year, cvm_month, cnpjs) in &request.cvm_months {
            let filter = (!cnpjs.is_empty()).then_some(cnpjs.as_slice());
            match self
                .fetch_cvm_monthly_quotas(month, *year, *cvm_month, filter)
                .await
            {
                Ok(mut rows) => out.prices.append(&mut rows),
                Err(error) => out.errors.push(SourceFailure {
                    source: MarketSource::Cvm,
                    target: format!("{year:04}-{cvm_month:02}"),
                    error,
                }),
            }
        }

        for symbol in &request.brapi_symbols {
            match self.fetch_brapi_quote(month, symbol).await {
                Ok(mut rows) => out.prices.append(&mut rows),
                Err(error) => out.errors.push(SourceFailure {
                    source: MarketSource::Brapi,
                    target: symbol.clone(),
                    error,
                }),
            }
        }

        if !request.coingecko_ids.is_empty() {
            match self
                .fetch_coingecko_prices(
                    month,
                    &request.coingecko_ids,
                    request.coingecko_fallback_date,
                )
                .await
            {
                Ok(mut rows) => out.prices.append(&mut rows),
                Err(error) => out.errors.push(SourceFailure {
                    source: MarketSource::CoinGecko,
                    target: request.coingecko_ids.join(","),
                    error,
                }),
            }
        }

        for (symbol, from, to) in &request.twelvedata_requests {
            match self
                .fetch_twelvedata_timeseries(month, symbol, *from, *to)
                .await
            {
                Ok(mut rows) => out.prices.append(&mut rows),
                Err(error) => out.errors.push(SourceFailure {
                    source: MarketSource::TwelveData,
                    target: symbol.clone(),
                    error,
                }),
            }
        }

        for &year in &request.holiday_years {
            match self.fetch_brasilapi_holidays(month, year).await {
                Ok(mut rows) => out.holidays.append(&mut rows),
                Err(error) => out.errors.push(SourceFailure {
                    source: MarketSource::BrasilApi,
                    target: year.to_string(),
                    error,
                }),
            }
        }

        out
    }
}

#[async_trait]
impl MarketDataPort for MarketClient {
    async fn fetch_sgs_series(
        &self,
        month: &str,
        code: u32,
        from: Date,
        to: Date,
    ) -> Result<Vec<QuotedIndexValue>, MarketError> {
        MarketClient::fetch_sgs_series(self, month, code, from, to).await
    }

    async fn fetch_ptax_usd(
        &self,
        month: &str,
        from: Date,
        to: Date,
    ) -> Result<Vec<QuotedFxRate>, MarketError> {
        MarketClient::fetch_ptax_usd(self, month, from, to).await
    }

    async fn fetch_tesouro_prices(
        &self,
        month: &str,
        filter_titles: Option<&[String]>,
    ) -> Result<Vec<QuotedPrice>, MarketError> {
        MarketClient::fetch_tesouro_prices(self, month, filter_titles).await
    }

    async fn fetch_cvm_monthly_quotas(
        &self,
        month: &str,
        year: i16,
        cvm_month: i8,
        cnpjs: Option<&[String]>,
    ) -> Result<Vec<QuotedPrice>, MarketError> {
        MarketClient::fetch_cvm_monthly_quotas(self, month, year, cvm_month, cnpjs).await
    }

    async fn fetch_brapi_quote(
        &self,
        month: &str,
        symbol: &str,
    ) -> Result<Vec<QuotedPrice>, MarketError> {
        MarketClient::fetch_brapi_quote(self, month, symbol).await
    }

    async fn fetch_coingecko_prices(
        &self,
        month: &str,
        ids: &[String],
        fallback_date: Date,
    ) -> Result<Vec<QuotedPrice>, MarketError> {
        MarketClient::fetch_coingecko_prices(self, month, ids, fallback_date).await
    }

    async fn fetch_coingecko_market_chart(
        &self,
        month: &str,
        coin_id: &str,
        currency: Currency,
        days: u32,
    ) -> Result<Vec<QuotedPrice>, MarketError> {
        MarketClient::fetch_coingecko_market_chart(self, month, coin_id, currency, days).await
    }

    async fn fetch_twelvedata_timeseries(
        &self,
        month: &str,
        symbol: &str,
        from: Date,
        to: Date,
    ) -> Result<Vec<QuotedPrice>, MarketError> {
        MarketClient::fetch_twelvedata_timeseries(self, month, symbol, from, to).await
    }

    async fn fetch_brasilapi_holidays(
        &self,
        month: &str,
        year: i16,
    ) -> Result<Vec<QuotedHoliday>, MarketError> {
        MarketClient::fetch_brasilapi_holidays(self, month, year).await
    }
}
