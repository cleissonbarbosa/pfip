use std::collections::{BTreeMap, BTreeSet};

use jiff::civil::Date;
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::account::{Account, AccountStatus, TrackingMode};
use crate::asset::Asset;
use crate::ledger::{EntryType, LedgerEntry};
use crate::market::Price;
use crate::money::Currency;
use crate::valuation::{FreshnessStatus, PositionValuation};

/// Single data-quality issue reported inside a `QualityBlock`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct QualityIssue {
    pub account_id: i64,
    pub account_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub last_date: Option<Date>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub age_days: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold_days: Option<i32>,
    pub reason: String,
}

/// Data freshness and completeness block attached to every calculated read response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct QualityBlock {
    #[schemars(with = "String")]
    pub as_of: Date,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub oldest_data: Option<Date>,
    pub stale: Vec<QualityIssue>,
    pub missing: Vec<QualityIssue>,
    pub incomplete_history: Vec<QualityIssue>,
}

impl QualityBlock {
    pub fn empty(as_of: Date) -> Self {
        Self {
            as_of,
            oldest_data: None,
            stale: Vec::new(),
            missing: Vec::new(),
            incomplete_history: Vec::new(),
        }
    }

    /// Updates `oldest_data` with `candidate` if it is older than the current value.
    pub fn record_data_date(&mut self, candidate: Date) {
        self.oldest_data = Some(match self.oldest_data {
            Some(current) => current.min(candidate),
            None => candidate,
        });
    }

    /// Merges another quality block into this one, keeping the oldest data date
    /// and appending deduplicated issues.
    pub fn merge(&mut self, other: &QualityBlock) {
        if let Some(other_oldest) = other.oldest_data {
            self.record_data_date(other_oldest);
        }
        push_unique(&mut self.stale, &other.stale);
        push_unique(&mut self.missing, &other.missing);
        push_unique(&mut self.incomplete_history, &other.incomplete_history);
    }
}

fn push_unique(target: &mut Vec<QualityIssue>, source: &[QualityIssue]) {
    for issue in source {
        if !target.contains(issue) {
            target.push(issue.clone());
        }
    }
}

/// Suspect market price flagged during collection (e.g. abnormal daily variation).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SuspectPriceIssue {
    pub asset_id: i64,
    pub asset_name: String,
    #[schemars(with = "String")]
    pub date: Date,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub close: Decimal,
    pub currency: Currency,
    pub source: String,
    pub reason: String,
}

/// Manual `adjustment` ledger entry surfaced for review in `data_quality_get`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AdjustmentIssue {
    pub entry_id: i64,
    pub account_id: i64,
    pub account_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_name: Option<String>,
    #[schemars(with = "String")]
    pub date: Date,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    pub reason: String,
}

/// Consolidated data quality report returned by `data_quality_get`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DataQualityReport {
    #[schemars(with = "String")]
    pub as_of: Date,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub oldest_data: Option<Date>,
    pub missing_prices: Vec<QualityIssue>,
    pub stale_valuations: Vec<QualityIssue>,
    pub incomplete_history: Vec<QualityIssue>,
    pub suspect_prices: Vec<SuspectPriceIssue>,
    pub unexplained_adjustments: Vec<AdjustmentIssue>,
    pub total_issues: usize,
}

/// Inputs required to build a [`DataQualityReport`] deterministically.
pub struct DataQualityInput<'a> {
    pub as_of: Date,
    pub evaluations: &'a [PositionValuation],
    pub accounts: &'a BTreeMap<i64, Account>,
    pub assets: &'a BTreeMap<i64, Asset>,
    pub prices: &'a [Price],
    pub entries: &'a [LedgerEntry],
}

/// Builds a consolidated [`DataQualityReport`] summarizing missing valuations/prices,
/// stale valuations, active ledger accounts with incomplete history, suspect market prices,
/// and manual `adjustment` entries up to `as_of`.
pub fn build_data_quality_report(input: &DataQualityInput<'_>) -> DataQualityReport {
    let as_of = input.as_of;
    let mut oldest_data: Option<Date> = None;
    let mut missing_prices = Vec::new();
    let mut stale_valuations = Vec::new();
    let mut accounts_with_evals: BTreeSet<i64> = BTreeSet::new();

    for ev in input.evaluations {
        let (Some(account), Some(asset)) = (
            input.accounts.get(&ev.account_id),
            input.assets.get(&ev.asset_id),
        ) else {
            continue;
        };
        accounts_with_evals.insert(account.id);

        match (ev.freshness, ev.value_brl) {
            (FreshnessStatus::Missing, _) | (_, None) => {
                let reason = ev
                    .missing_reason
                    .clone()
                    .unwrap_or_else(|| "Posição sem preço ou valor disponível.".to_string());
                missing_prices.push(QualityIssue {
                    account_id: account.id,
                    account_name: account.name.clone(),
                    asset_id: Some(asset.id),
                    asset_name: Some(asset.name.clone()),
                    last_date: ev.data_date,
                    age_days: ev.age_days,
                    threshold_days: Some(ev.threshold_days),
                    reason,
                });
            }
            (freshness, Some(_)) => {
                if let Some(dt) = ev.data_date {
                    oldest_data = Some(match oldest_data {
                        Some(cur) => cur.min(dt),
                        None => dt,
                    });
                }
                if freshness == FreshnessStatus::Stale {
                    stale_valuations.push(QualityIssue {
                        account_id: account.id,
                        account_name: account.name.clone(),
                        asset_id: Some(asset.id),
                        asset_name: Some(asset.name.clone()),
                        last_date: ev.data_date,
                        age_days: ev.age_days,
                        threshold_days: Some(ev.threshold_days),
                        reason:
                            "Dado de avaliação ultrapassou o prazo de atualização do tipo de ativo."
                                .to_string(),
                    });
                }
            }
        }
    }

    let mut incomplete_history = Vec::new();
    for account in input.accounts.values() {
        if account.status != AccountStatus::Active {
            continue;
        }
        if !accounts_with_evals.contains(&account.id) {
            missing_prices.push(QualityIssue {
                account_id: account.id,
                account_name: account.name.clone(),
                asset_id: None,
                asset_name: None,
                last_date: None,
                age_days: None,
                threshold_days: None,
                reason: "Conta ativa sem posições avaliadas na data de referência.".to_string(),
            });
        }
        if account.tracking_mode == TrackingMode::Ledger
            && account
                .history_complete_since
                .is_none_or(|since| since > as_of)
        {
            incomplete_history.push(QualityIssue {
                account_id: account.id,
                account_name: account.name.clone(),
                asset_id: None,
                asset_name: None,
                last_date: account.history_complete_since,
                age_days: None,
                threshold_days: None,
                reason: "Conta em modo ledger sem data confirmada de histórico completo."
                    .to_string(),
            });
        }
    }

    let mut suspect_map: BTreeMap<(i64, Date), SuspectPriceIssue> = BTreeMap::new();
    for price in input.prices {
        if !price.suspect || price.date > as_of {
            continue;
        }
        let asset_name = input
            .assets
            .get(&price.asset_id)
            .map(|a| a.name.clone())
            .unwrap_or_else(|| format!("Ativo {}", price.asset_id));
        suspect_map.insert(
            (price.asset_id, price.date),
            SuspectPriceIssue {
                asset_id: price.asset_id,
                asset_name,
                date: price.date,
                close: price.close,
                currency: price.currency.clone(),
                source: price.source.clone(),
                reason: "Cotação marcada como suspeita por variação anormal; verifique desdobramento ou erro da fonte."
                    .to_string(),
            },
        );
    }
    let suspect_prices: Vec<SuspectPriceIssue> = suspect_map.into_values().collect();

    let mut unexplained_adjustments = Vec::new();
    for entry in input.entries {
        if entry.is_voided() || entry.entry_type != EntryType::Adjustment || entry.date > as_of {
            continue;
        }
        let account_name = input
            .accounts
            .get(&entry.account_id)
            .map(|a| a.name.clone())
            .unwrap_or_else(|| format!("Conta {}", entry.account_id));
        let asset_name = entry.asset_id.map(|id| {
            input
                .assets
                .get(&id)
                .map(|a| a.name.clone())
                .unwrap_or_else(|| format!("Ativo {id}"))
        });
        unexplained_adjustments.push(AdjustmentIssue {
            entry_id: entry.id,
            account_id: entry.account_id,
            account_name,
            asset_id: entry.asset_id,
            asset_name,
            date: entry.date,
            notes: entry.notes.clone(),
            reason: "Lançamento de ajuste manual registrado; revise para garantir rastreabilidade."
                .to_string(),
        });
    }
    unexplained_adjustments.sort_by_key(|a| (a.date, a.entry_id));

    let total_issues = missing_prices.len()
        + stale_valuations.len()
        + incomplete_history.len()
        + suspect_prices.len()
        + unexplained_adjustments.len();

    DataQualityReport {
        as_of,
        oldest_data,
        missing_prices,
        stale_valuations,
        incomplete_history,
        suspect_prices,
        unexplained_adjustments,
        total_issues,
    }
}
