//! What an assessment reads, and the errors it returns.

use std::collections::BTreeMap;

use jiff::civil::Date;
use pfip_domain::{
    Account, Asset, AssetKind, DomainError, FxRate, Jurisdiction, LedgerEntry, RealizedGain,
    TrackingMode,
};
use rust_decimal::{Decimal, RoundingStrategy};
use thiserror::Error;

use crate::category::TaxCategory;
use crate::darf::DarfTax;
use crate::period::{Month, Period};

/// Loss to offset at the start of a period, as informed by the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LossCarryforward {
    pub category: TaxCategory,
    pub period: Period,
    pub loss: Decimal,
}

/// A recorded DARF payment that is not voided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaxPayment {
    pub id: i64,
    pub period: Month,
    pub tax: DarfTax,
    pub revenue_code: String,
    /// Principal paid. Fine and interest are recorded apart and do not settle the tax.
    pub amount: Decimal,
    pub paid_on: Date,
}

/// Everything an assessment reads. `gains` come from `reprocess_ledger` over `entries`.
#[derive(Debug, Clone, Copy)]
pub struct TaxContext<'a> {
    pub entries: &'a [LedgerEntry],
    pub accounts: &'a BTreeMap<i64, Account>,
    pub assets: &'a BTreeMap<i64, Asset>,
    pub gains: &'a [RealizedGain],
    pub carryforwards: &'a [LossCarryforward],
    pub payments: &'a [TaxPayment],
    /// PTAX rates, used only for the credit of tax paid abroad.
    pub fx_rates: &'a [FxRate],
}

impl<'a> TaxContext<'a> {
    /// Entries that were not voided.
    pub fn live_entries(&self) -> impl Iterator<Item = &'a LedgerEntry> + 'a {
        self.entries.iter().filter(|e| e.voided_at.is_none())
    }

    pub fn account(&self, id: i64) -> Option<&'a Account> {
        self.accounts.get(&id)
    }

    pub fn asset(&self, id: i64) -> Option<&'a Asset> {
        self.assets.get(&id)
    }

    pub fn asset_kind(&self, id: i64) -> Option<AssetKind> {
        self.assets.get(&id).map(|a| a.kind)
    }

    /// The account, when it is tracked by ledger entries in this jurisdiction.
    pub fn ledger_account(&self, id: i64, jurisdiction: Jurisdiction) -> Option<&'a Account> {
        self.accounts
            .get(&id)
            .filter(|a| a.tracking_mode == TrackingMode::Ledger && a.jurisdiction == jurisdiction)
    }

    /// Symbol of the asset, or its name when it has none.
    pub fn asset_label(&self, id: i64) -> String {
        self.assets
            .get(&id)
            .map(|a| a.symbol.clone().unwrap_or_else(|| a.name.clone()))
            .unwrap_or_else(|| format!("#{id}"))
    }
}

/// Errors of the tax assessment.
#[derive(Debug, Error)]
pub enum TaxError {
    /// The period is before the first rule set.
    #[error("Não há regras de imposto para {period}: a apuração começa em {first}.")]
    RulesUnavailable { period: String, first: Date },
    #[error(transparent)]
    Domain(#[from] DomainError),
}

/// Drops the fractions of a cent (Lei 9.069/1995, art. 1º, § 5º).
pub fn truncate_cents(value: Decimal) -> Decimal {
    value.round_dp_with_strategy(2, RoundingStrategy::ToZero)
}

/// `base` × `rate_pct` %, with the fractions of a cent dropped.
pub(crate) fn tax_on(base: Decimal, rate_pct: Decimal) -> Decimal {
    truncate_cents(base * rate_pct / Decimal::ONE_HUNDRED)
}

/// An amount of an entry in reais, by the rate recorded on the entry.
pub(crate) fn entry_brl(entry: &LedgerEntry, amount: Decimal) -> Result<Decimal, TaxError> {
    if entry.currency.is_brl() {
        return Ok(amount);
    }
    let rate = entry.fx_rate.ok_or_else(|| {
        DomainError::validation(
            "fx_rate",
            format!(
                "O lançamento {} está em {} e não tem taxa de câmbio.",
                entry.id, entry.currency
            ),
            "Corrija o lançamento com a taxa PTAX da data.",
        )
    })?;
    Ok(amount * rate)
}

/// Gross value of a trade entry: the recorded gross amount, or quantity × price.
pub(crate) fn entry_gross(entry: &LedgerEntry) -> Decimal {
    entry.gross_amount.unwrap_or_else(|| {
        entry.quantity.unwrap_or(Decimal::ZERO) * entry.unit_price.unwrap_or(Decimal::ZERO)
    })
}
