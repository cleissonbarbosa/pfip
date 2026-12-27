use std::collections::BTreeMap;
use std::fmt;

use jiff::civil::Date;
use pfip_domain::Currency;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

/// Upstream market data source supported in Phase 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarketSource {
    BcbSgs,
    BcbPtax,
    TesouroTransparente,
    Cvm,
    Brapi,
    CoinGecko,
    TwelveData,
    BrasilApi,
}

impl MarketSource {
    /// Canonical snake_case identifier used in storage (`price.source`, `market_usage.source`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BcbSgs => "bcb_sgs",
            Self::BcbPtax => "bcb_ptax",
            Self::TesouroTransparente => "tesouro_transparente",
            Self::Cvm => "cvm",
            Self::Brapi => "brapi",
            Self::CoinGecko => "coingecko",
            Self::TwelveData => "twelvedata",
            Self::BrasilApi => "brasilapi",
        }
    }

    /// Human-readable name in Portuguese for status messages and alerts.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::BcbSgs => "Banco Central (SGS)",
            Self::BcbPtax => "Banco Central (PTAX)",
            Self::TesouroTransparente => "Tesouro Transparente",
            Self::Cvm => "CVM (Informe Diário)",
            Self::Brapi => "brapi",
            Self::CoinGecko => "CoinGecko",
            Self::TwelveData => "Twelve Data",
            Self::BrasilApi => "BrasilAPI (Feriados)",
        }
    }

    /// Default monthly call ceiling configured safely below free-tier plan limits.
    pub fn default_monthly_limit(self) -> Option<u32> {
        match self {
            Self::Brapi => Some(900),
            Self::CoinGecko => Some(9_000),
            Self::TwelveData => Some(20_000),
            Self::BcbSgs
            | Self::BcbPtax
            | Self::TesouroTransparente
            | Self::Cvm
            | Self::BrasilApi => None,
        }
    }
}

impl fmt::Display for MarketSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Maps known BCB SGS numeric series codes to canonical PFIP index codes.
pub fn index_code_for_sgs(code: u32) -> String {
    match code {
        11 => "SELIC".to_string(),
        12 => "CDI".to_string(),
        189 => "IGPM".to_string(),
        432 => "SELIC_META".to_string(),
        433 => "IPCA".to_string(),
        other => format!("SGS_{other}"),
    }
}

/// Daily closing quote fetched from a market source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotedPrice {
    pub symbol: String,
    pub date: Date,
    #[serde(with = "rust_decimal::serde::str")]
    pub close: Decimal,
    pub currency: Currency,
    pub source: MarketSource,
    pub suspect: bool,
}

/// Daily FX rate (buy/sell) fetched from an exchange-rate source such as BCB PTAX.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotedFxRate {
    pub currency: Currency,
    pub date: Date,
    #[serde(with = "rust_decimal::serde::str")]
    pub buy: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub sell: Decimal,
    pub source: MarketSource,
}

/// Daily or monthly index reading fetched from BCB SGS or similar sources.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotedIndexValue {
    pub index_code: String,
    pub date: Date,
    #[serde(with = "rust_decimal::serde::str")]
    pub value: Decimal,
    pub source: MarketSource,
}

/// Public holiday entry fetched from a calendar provider such as BrasilAPI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotedHoliday {
    pub calendar: String,
    pub date: Date,
    pub name: String,
    pub holiday_type: String,
}

/// Full Tesouro Direto daily quote parsed from Tesouro Transparente CSV.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TesouroQuote {
    pub title_type: String,
    pub maturity_date: Date,
    pub base_date: Date,
    #[serde(with = "rust_decimal::serde::str")]
    pub rate_buy: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub rate_sell: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub pu_buy: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub pu_sell: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub pu_base: Decimal,
}

impl TesouroQuote {
    /// Canonical title identifier combining title type and maturity year (e.g. `"Tesouro Selic 2029"`).
    pub fn title_key(&self) -> String {
        format!("{} {}", self.title_type, self.maturity_date.year())
    }

    /// Converts to a [`QuotedPrice`] using `pu_sell` (mark-to-market sell price per spec).
    pub fn to_quoted_price(&self) -> QuotedPrice {
        QuotedPrice {
            symbol: self.title_key(),
            date: self.base_date,
            close: self.pu_sell,
            currency: Currency::brl(),
            source: MarketSource::TesouroTransparente,
            suspect: false,
        }
    }
}

/// Evaluation status for a source's monthly call budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetStatus {
    /// Below warning threshold (or source has no configured monthly limit).
    Ok { used: u32, limit: Option<u32> },
    /// At or above the warning threshold percentage, still below the hard monthly limit.
    Warning { used: u32, limit: u32 },
    /// Reached or exceeded the hard monthly limit (`used >= limit`).
    Exceeded { used: u32, limit: u32 },
}

/// Monthly call budget configuration per market source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetPolicy {
    pub monthly_limits: BTreeMap<MarketSource, u32>,
    /// Percentage threshold (0..=100) that triggers a budget warning (default 80%).
    pub warning_threshold_pct: u8,
}

impl Default for BudgetPolicy {
    fn default() -> Self {
        let mut monthly_limits = BTreeMap::new();
        for source in [
            MarketSource::Brapi,
            MarketSource::CoinGecko,
            MarketSource::TwelveData,
        ] {
            if let Some(limit) = source.default_monthly_limit() {
                monthly_limits.insert(source, limit);
            }
        }
        Self {
            monthly_limits,
            warning_threshold_pct: 80,
        }
    }
}

impl BudgetPolicy {
    /// Overrides the monthly limit for `source`.
    pub fn with_limit(mut self, source: MarketSource, limit: u32) -> Self {
        self.monthly_limits.insert(source, limit);
        self
    }

    /// Overrides the warning threshold percentage (clamped to `0..=100`).
    pub fn with_warning_threshold_pct(mut self, pct: u8) -> Self {
        self.warning_threshold_pct = pct.min(100);
        self
    }

    /// Returns the configured monthly limit for `source`, or `None` if unlimited.
    pub fn limit_for(&self, source: MarketSource) -> Option<u32> {
        self.monthly_limits.get(&source).copied()
    }

    /// Evaluates `used` calls against the configured limit and warning threshold using exact integer math.
    pub fn evaluate(&self, source: MarketSource, used: u32) -> BudgetStatus {
        match self.limit_for(source) {
            None => BudgetStatus::Ok { used, limit: None },
            Some(limit) => {
                if used >= limit {
                    BudgetStatus::Exceeded { used, limit }
                } else if u64::from(used) * 100
                    >= u64::from(limit) * u64::from(self.warning_threshold_pct)
                {
                    BudgetStatus::Warning { used, limit }
                } else {
                    BudgetStatus::Ok {
                        used,
                        limit: Some(limit),
                    }
                }
            }
        }
    }
}

/// Flags suspect prices: returns `true` when `new_close <= 0` or when the 1-day absolute
/// change relative to `prev_close` strictly exceeds 50% (e.g. unrecorded split or corrupt quote).
pub fn is_price_suspect(prev_close: Option<Decimal>, new_close: Decimal) -> bool {
    if new_close <= Decimal::ZERO {
        return true;
    }
    let Some(prev) = prev_close else {
        return false;
    };
    if prev <= Decimal::ZERO {
        return true;
    }
    let Some(diff) = new_close.checked_sub(prev).map(|d| d.abs()) else {
        return true;
    };
    // Strictly > 50% move: |new - prev| > prev * 0.5
    let Some(max_normal_diff) = prev.checked_mul(Decimal::new(5, 1)) else {
        return true;
    };
    diff > max_normal_diff
}
