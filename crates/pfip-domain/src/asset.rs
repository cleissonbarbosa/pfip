use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::money::Currency;

/// Fixed system asset classification defining valuation and tax treatment (22 kinds).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    Cash,
    Treasury,
    BankBond,
    ExemptBond,
    CorporateBond,
    Fund,
    StockBr,
    Fii,
    Fiagro,
    EtfBr,
    EtfFixedIncomeBr,
    Bdr,
    StockForeign,
    EtfForeign,
    Reit,
    Crypto,
    Stablecoin,
    Pension,
    Fgts,
    TradingBalance,
    RealEstate,
    Vehicle,
}

/// Lifecycle status of an asset in the catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AssetStatus {
    #[default]
    Active,
    Inactive,
}

/// Valuation method associated with an asset kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ValuationMethod {
    MarketPrice,
    Curve,
    FundQuota,
    Declared,
}

impl AssetKind {
    /// Returns the default valuation method defined for this asset kind.
    pub fn valuation_method(self) -> ValuationMethod {
        match self {
            Self::Treasury
            | Self::StockBr
            | Self::Fii
            | Self::Fiagro
            | Self::EtfBr
            | Self::EtfFixedIncomeBr
            | Self::Bdr
            | Self::StockForeign
            | Self::EtfForeign
            | Self::Reit
            | Self::Crypto
            | Self::Stablecoin => ValuationMethod::MarketPrice,
            Self::BankBond | Self::ExemptBond | Self::CorporateBond => ValuationMethod::Curve,
            Self::Fund => ValuationMethod::FundQuota,
            Self::Cash
            | Self::Pension
            | Self::Fgts
            | Self::TradingBalance
            | Self::RealEstate
            | Self::Vehicle => ValuationMethod::Declared,
        }
    }

    /// Returns `true` if purchases of this asset kind are tracked as individual fixed-income lots.
    pub fn is_fixed_income_lot(self) -> bool {
        matches!(
            self,
            Self::BankBond | Self::ExemptBond | Self::CorporateBond
        )
    }

    /// Returns `true` if a `fee` entry may be paid in this asset itself, with a quantity:
    /// the network fee of a crypto asset (`fase-8-conexoes-automaticas.md`, section 2.5).
    pub fn accepts_fee_in_kind(self) -> bool {
        matches!(self, Self::Crypto | Self::Stablecoin)
    }

    /// Returns `true` if this asset kind is always excluded from the investable portfolio
    /// (`real_estate`, `vehicle`, `fgts`).
    pub fn is_excluded_from_investable(self) -> bool {
        matches!(self, Self::RealEstate | Self::Vehicle | Self::Fgts)
    }

    /// Returns the default staleness threshold in days for declared valuations of this asset kind.
    pub fn default_staleness_days(self) -> i32 {
        match self {
            Self::Pension | Self::Fgts => 100,
            Self::Vehicle => 190,
            Self::RealEstate => 370,
            _ => 35,
        }
    }

    /// Returns the canonical snake_case string identifier for this asset kind.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cash => "cash",
            Self::Treasury => "treasury",
            Self::BankBond => "bank_bond",
            Self::ExemptBond => "exempt_bond",
            Self::CorporateBond => "corporate_bond",
            Self::Fund => "fund",
            Self::StockBr => "stock_br",
            Self::Fii => "fii",
            Self::Fiagro => "fiagro",
            Self::EtfBr => "etf_br",
            Self::EtfFixedIncomeBr => "etf_fixed_income_br",
            Self::Bdr => "bdr",
            Self::StockForeign => "stock_foreign",
            Self::EtfForeign => "etf_foreign",
            Self::Reit => "reit",
            Self::Crypto => "crypto",
            Self::Stablecoin => "stablecoin",
            Self::Pension => "pension",
            Self::Fgts => "fgts",
            Self::TradingBalance => "trading_balance",
            Self::RealEstate => "real_estate",
            Self::Vehicle => "vehicle",
        }
    }

    /// Returns the default allocation class `(code, display_name)` for this asset kind.
    pub fn default_allocation_class(self) -> (&'static str, &'static str) {
        match self {
            Self::Cash => ("caixa", "Caixa"),
            Self::Treasury
            | Self::BankBond
            | Self::ExemptBond
            | Self::CorporateBond
            | Self::EtfFixedIncomeBr => ("renda_fixa", "Renda fixa"),
            Self::Fund => ("fundos", "Fundos"),
            Self::StockBr | Self::EtfBr => ("acoes_br", "Ações Brasil"),
            Self::Fii | Self::Fiagro => ("fiis", "FIIs"),
            Self::Bdr | Self::StockForeign | Self::EtfForeign | Self::Reit => {
                ("exterior", "Exterior")
            }
            Self::Crypto => ("cripto", "Cripto"),
            Self::Stablecoin => ("caixa_usd", "Caixa em dólar"),
            Self::Pension => ("previdencia", "Previdência"),
            Self::TradingBalance => ("trading", "Saldo de negociação"),
            Self::Fgts | Self::RealEstate | Self::Vehicle => {
                ("nao_investivel", "Fora da carteira investível")
            }
        }
    }
}

/// Unique asset in the catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Asset {
    pub id: i64,
    pub kind: AssetKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    pub name: String,
    pub currency: Currency,
    #[serde(default)]
    pub identifiers: Value,
    #[serde(default)]
    pub terms: Value,
    pub reserved: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price_source: Option<String>,
    pub status: AssetStatus,
    pub created_at: String,
    pub updated_at: String,
}

impl Asset {
    /// Returns `true` if this asset belongs to the investable portfolio
    /// (not marked `reserved` and not an excluded kind like `real_estate`, `vehicle`, or `fgts`).
    pub fn is_investable(&self) -> bool {
        !self.reserved && !self.kind.is_excluded_from_investable()
    }
}
