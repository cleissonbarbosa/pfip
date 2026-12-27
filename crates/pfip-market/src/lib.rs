#![deny(clippy::float_arithmetic)]
#![deny(clippy::float_cmp)]

//! Market data clients, deterministic parsers, monthly budget enforcement, and
//! suspect-price detection behind the PFIP `MarketData` boundary.

pub mod adapter;
pub mod clients;
pub mod cotahist;
pub mod error;
pub mod parsers;
pub mod provider;
pub mod types;

pub use adapter::MarketRefreshAdapter;

pub use clients::{
    BcbClient, BrapiClient, BrasilApiHolidaysClient, CoinGeckoClient, CvmClient,
    DEFAULT_BRAPI_BASE_URL, DEFAULT_BRASILAPI_BASE_URL, DEFAULT_COINGECKO_BASE_URL,
    DEFAULT_CVM_BASE_URL, DEFAULT_HTTP_TIMEOUT, DEFAULT_PTAX_BASE_URL, DEFAULT_SGS_BASE_URL,
    DEFAULT_TESOURO_CSV_URL, DEFAULT_TWELVEDATA_BASE_URL, MARKET_USER_AGENT, TesouroClient,
    TwelveDataClient,
};
pub use cotahist::{
    COTAHIST_SOURCE, CotahistFile, CotahistQuote, parse_cotahist, parse_cotahist_txt,
};
pub use error::MarketError;
pub use parsers::{
    format_br_date, format_ptax_date, normalize_cnpj, parse_bcb_ptax, parse_bcb_sgs, parse_br_date,
    parse_br_decimal, parse_brapi_quote, parse_brasilapi_holidays, parse_coingecko_market_chart,
    parse_coingecko_simple_price, parse_cvm_csv, parse_cvm_zip, parse_tesouro_csv,
    parse_tesouro_prices, parse_twelvedata_timeseries,
};
pub use provider::{
    BudgetTracker, InMemorySecrets, MarketClient, MarketDataPort, MarketProviderConfig,
    RefreshBatchRequest, RefreshBatchResult, SECRET_BRAPI_TOKEN, SECRET_COINGECKO_API_KEY,
    SECRET_TWELVEDATA_API_KEY, Secrets, SourceFailure,
};
pub use types::{
    BudgetPolicy, BudgetStatus, MarketSource, QuotedFxRate, QuotedHoliday, QuotedIndexValue,
    QuotedPrice, TesouroQuote, index_code_for_sgs, is_price_suspect,
};
