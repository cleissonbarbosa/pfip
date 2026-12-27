//! Assessment categories (`fase-7-impostos.md`, section 2.2): the unit that has its own
//! rate and its own loss balance. It comes from the asset kind, the jurisdiction of the
//! account and the nature of the operation.

use pfip_domain::{AssetKind, EntryType, Jurisdiction, LedgerEntry};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Assessment category of a sale, redemption or income.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum TaxCategory {
    /// Ações, ETFs e BDRs em operações comuns.
    ExchangeCommon,
    /// Day trade de ações, ETFs e BDRs.
    DayTrade,
    /// FIIs e Fiagros, em operações comuns ou de day trade.
    FiiFiagro,
    /// Criptoativos em custódia brasileira.
    Crypto,
    /// Aplicações no exterior, apuradas por ano.
    Foreign,
}

impl TaxCategory {
    /// The categories assessed month by month, in display order.
    pub const MONTHLY: [TaxCategory; 4] = [
        TaxCategory::ExchangeCommon,
        TaxCategory::DayTrade,
        TaxCategory::FiiFiagro,
        TaxCategory::Crypto,
    ];

    /// The monthly categories paid with the exchange DARF.
    pub const EXCHANGE: [TaxCategory; 3] = [
        TaxCategory::ExchangeCommon,
        TaxCategory::DayTrade,
        TaxCategory::FiiFiagro,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::ExchangeCommon => "exchange_common",
            Self::DayTrade => "day_trade",
            Self::FiiFiagro => "fii_fiagro",
            Self::Crypto => "crypto",
            Self::Foreign => "foreign",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [
            Self::ExchangeCommon,
            Self::DayTrade,
            Self::FiiFiagro,
            Self::Crypto,
            Self::Foreign,
        ]
        .into_iter()
        .find(|c| c.as_str() == text)
    }

    /// Name shown to the person.
    pub fn label(self) -> &'static str {
        match self {
            Self::ExchangeCommon => "Bolsa, operações comuns",
            Self::DayTrade => "Bolsa, day trade",
            Self::FiiFiagro => "FIIs e Fiagros",
            Self::Crypto => "Criptoativos",
            Self::Foreign => "Exterior",
        }
    }

    /// Whether a loss in the category is carried to later periods. Crypto losses are not.
    pub fn has_loss_balance(self) -> bool {
        !matches!(self, Self::Crypto)
    }

    /// Whether the category is assessed by year instead of by month.
    pub fn is_annual(self) -> bool {
        matches!(self, Self::Foreign)
    }
}

/// Line of the `exchange_common` category. Only shares have the monthly exemption.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExchangeLine {
    /// Ações.
    Stocks,
    /// ETFs e BDRs.
    EtfBdr,
}

/// Assets traded on the Brazilian exchange and assessed monthly.
pub fn is_exchange_kind(kind: AssetKind) -> bool {
    matches!(
        kind,
        AssetKind::StockBr | AssetKind::EtfBr | AssetKind::Bdr | AssetKind::Fii | AssetKind::Fiagro
    )
}

/// Crypto assets of any type.
/// A network fee paid in the crypto asset itself: a `fee` entry with a quantity on an asset
/// that accepts it (`fase-8-conexoes-automaticas.md`, section 2.5). The same test the
/// position reprocessing uses to take the quantity out.
pub fn is_crypto_fee_in_kind(entry: &LedgerEntry, kind: AssetKind) -> bool {
    entry.entry_type == EntryType::Fee
        && entry.asset_id.is_some()
        && entry.quantity.is_some_and(|q| q > Decimal::ZERO)
        && kind.accepts_fee_in_kind()
}

pub fn is_crypto_kind(kind: AssetKind) -> bool {
    matches!(kind, AssetKind::Crypto | AssetKind::Stablecoin)
}

/// Fixed-income kinds taxed at source by the regressive table.
pub fn is_regressive_fixed_income(kind: AssetKind) -> bool {
    matches!(
        kind,
        AssetKind::Treasury | AssetKind::BankBond | AssetKind::CorporateBond
    )
}

/// The category of a sale. `None` when the asset is not assessed by the module (fixed
/// income, funds, pension: the tax is withheld at source or does not exist).
pub fn classify_sale(
    kind: AssetKind,
    jurisdiction: Jurisdiction,
    day_trade: bool,
) -> Option<(TaxCategory, Option<ExchangeLine>)> {
    if jurisdiction == Jurisdiction::Foreign {
        return Some((TaxCategory::Foreign, None));
    }
    match kind {
        AssetKind::StockBr if day_trade => Some((TaxCategory::DayTrade, None)),
        AssetKind::StockBr => Some((TaxCategory::ExchangeCommon, Some(ExchangeLine::Stocks))),
        AssetKind::EtfBr | AssetKind::Bdr if day_trade => Some((TaxCategory::DayTrade, None)),
        AssetKind::EtfBr | AssetKind::Bdr => {
            Some((TaxCategory::ExchangeCommon, Some(ExchangeLine::EtfBdr)))
        }
        AssetKind::Fii | AssetKind::Fiagro => Some((TaxCategory::FiiFiagro, None)),
        AssetKind::Crypto | AssetKind::Stablecoin => Some((TaxCategory::Crypto, None)),
        _ => None,
    }
}
