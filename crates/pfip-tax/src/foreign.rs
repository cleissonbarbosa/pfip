//! Annual assessment of investments held abroad (`fase-7-impostos.md`, section 2.8):
//! income plus gains minus losses of the year, at one rate, paid in the annual return.

use std::collections::{BTreeMap, BTreeSet};

use jiff::civil::Date;
use pfip_domain::{EntryType, Jurisdiction, TrackingMode};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::category::{TaxCategory, is_crypto_fee_in_kind};
use crate::context::{TaxContext, TaxError, entry_brl, tax_on, truncate_cents};
use crate::period::Period;
use crate::review::{self, ReviewReason, push_unique};
use crate::rules::{first_rules_date, tax_rules_for_year};

/// Tax paid abroad on one income, and how much of it offsets the Brazilian tax.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ForeignCreditItem {
    pub entry_id: i64,
    #[schemars(with = "String")]
    pub date: Date,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub gross_brl: Decimal,
    /// Imposto retido no exterior, pela PTAX de compra do dia.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub withheld_brl: Decimal,
    /// Teto do abatimento deste rendimento: a alíquota brasileira sobre o valor bruto.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub limit_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub credit_brl: Decimal,
    /// Sem a PTAX de compra do dia, a conversão usou a taxa gravada no lançamento.
    pub fx_buy_rate_missing: bool,
}

/// The assessment of the investments abroad in one year.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ForeignYearAssessment {
    pub year: i16,
    pub rule_set_id: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub sales_total_brl: Decimal,
    /// Dividendos, juros e distribuições, pelo valor bruto.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub income_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub gains_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub losses_brl: Decimal,
    /// Rendimentos mais ganhos, menos perdas.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub result_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub loss_before_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub loss_used_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub loss_after_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub tax_base_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub rate_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub tax_before_credit_brl: Decimal,
    /// Imposto retido no exterior no ano, antes dos limites.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub foreign_tax_paid_brl: Decimal,
    /// Parte do retido no exterior que abate o imposto do ano.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub foreign_tax_credit_brl: Decimal,
    /// Imposto estimado do ano, pago na declaração.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub tax_brl: Decimal,
    pub credits: Vec<ForeignCreditItem>,
    pub needs_review: bool,
    pub review_reasons: Vec<ReviewReason>,
}

/// Entry types that are income of an investment abroad.
fn is_foreign_income(entry_type: EntryType) -> bool {
    matches!(
        entry_type,
        EntryType::Dividend
            | EntryType::Interest
            | EntryType::FundDistribution
            | EntryType::LendingFee
    )
}

/// Assesses every year from the first one with rules to `through`, in order, because the
/// loss balance passes from one year to the next.
pub fn assess_foreign_years(
    ctx: &TaxContext<'_>,
    through: i16,
) -> Result<Vec<ForeignYearAssessment>, TaxError> {
    let first_year = first_rules_date().year();
    if through < first_year {
        return Err(TaxError::RulesUnavailable {
            period: format!("{through:04}"),
            first: first_rules_date(),
        });
    }

    // A balance informed for a year before the rules is the starting balance.
    let opening: BTreeMap<i16, Decimal> = ctx
        .carryforwards
        .iter()
        .filter(|c| c.category == TaxCategory::Foreign)
        .filter_map(|c| match c.period {
            Period::Year(year) => Some((year.max(first_year), c.loss)),
            Period::Month(_) => None,
        })
        .collect();

    let foreign_accounts: BTreeSet<i64> = ctx
        .accounts
        .values()
        .filter(|a| {
            a.jurisdiction == Jurisdiction::Foreign && a.tracking_mode == TrackingMode::Ledger
        })
        .map(|a| a.id)
        .collect();
    let mut accounts_with_entries: BTreeSet<i64> = BTreeSet::new();
    let mut first_adjustment: BTreeMap<i64, Date> = BTreeMap::new();
    // Network fees paid in a crypto asset (entry ids), by year.
    let mut fees_in_kind: BTreeMap<i16, BTreeSet<i64>> = BTreeMap::new();
    for entry in ctx.live_entries() {
        if foreign_accounts.contains(&entry.account_id) {
            accounts_with_entries.insert(entry.account_id);
            if let Some(kind) = entry.asset_id.and_then(|id| ctx.asset_kind(id))
                && is_crypto_fee_in_kind(entry, kind)
            {
                fees_in_kind
                    .entry(entry.date.year())
                    .or_default()
                    .insert(entry.id);
            }
        }
        if let (EntryType::Adjustment, Some(asset_id)) = (entry.entry_type, entry.asset_id) {
            let first = first_adjustment.entry(asset_id).or_insert(entry.date);
            if entry.date < *first {
                *first = entry.date;
            }
        }
    }

    let mut loss_balance = Decimal::ZERO;
    let mut years = Vec::new();
    for year in first_year..=through {
        let rules = tax_rules_for_year(year).ok_or_else(|| TaxError::RulesUnavailable {
            period: format!("{year:04}"),
            first: first_rules_date(),
        })?;
        if let Some(loss) = opening.get(&year) {
            loss_balance = *loss;
        }
        let rate_pct = rules.foreign.rate_pct;
        let mut reasons: Vec<ReviewReason> = Vec::new();

        // Income, and the tax withheld abroad on each one.
        let mut income = Decimal::ZERO;
        let mut credits = Vec::new();
        let mut rate_missing = false;
        for entry in ctx.live_entries() {
            if entry.date.year() != year
                || !foreign_accounts.contains(&entry.account_id)
                || !is_foreign_income(entry.entry_type)
            {
                continue;
            }
            let withheld = entry.tax_withheld.unwrap_or(Decimal::ZERO);
            let gross = entry.gross_amount.unwrap_or(entry.net_amount + withheld);
            let gross_brl = entry_brl(entry, gross)?;
            income += gross_brl;
            if withheld <= Decimal::ZERO {
                continue;
            }
            let buy_rate = ctx
                .fx_rates
                .iter()
                .find(|r| r.currency == entry.currency && r.date == entry.date)
                .map(|r| r.buy);
            let (withheld_brl, missing) = match buy_rate {
                Some(rate) => (withheld * rate, false),
                None => (entry_brl(entry, withheld)?, !entry.currency.is_brl()),
            };
            rate_missing |= missing;
            let limit = gross_brl * rate_pct / Decimal::ONE_HUNDRED;
            credits.push(ForeignCreditItem {
                entry_id: entry.id,
                date: entry.date,
                asset: entry.asset_id.map(|id| ctx.asset_label(id)),
                gross_brl,
                withheld_brl,
                limit_brl: limit,
                credit_brl: withheld_brl.min(limit),
                fx_buy_rate_missing: missing,
            });
        }
        credits.sort_by_key(|c| (c.date, c.entry_id));

        // Gains and losses of sales and redemptions, in reais.
        let mut sales_total = Decimal::ZERO;
        let mut gains = Decimal::ZERO;
        let mut losses = Decimal::ZERO;
        let mut adjusted: BTreeSet<String> = BTreeSet::new();
        for gain in ctx.gains {
            if gain.date.year() != year
                || gain.jurisdiction != Jurisdiction::Foreign
                || !foreign_accounts.contains(&gain.account_id)
            {
                continue;
            }
            sales_total += gain.sale_amount_brl;
            if gain.amount_brl >= Decimal::ZERO {
                gains += gain.amount_brl;
            } else {
                losses -= gain.amount_brl;
            }
            let year_end = Date::new(year, 12, 31).expect("valid year end");
            if first_adjustment
                .get(&gain.asset_id)
                .is_some_and(|first| *first <= year_end)
            {
                adjusted.insert(ctx.asset_label(gain.asset_id));
            }
        }

        let result = income + gains - losses;
        let loss_before = loss_balance;
        let (loss_used, base) = if result < Decimal::ZERO {
            loss_balance -= result;
            (Decimal::ZERO, Decimal::ZERO)
        } else {
            let used = loss_before.min(result);
            loss_balance -= used;
            (used, result - used)
        };
        let tax_before_credit = tax_on(base, rate_pct);
        let paid_abroad: Decimal = credits.iter().map(|c| c.withheld_brl).sum();
        let credit_sum: Decimal = credits.iter().map(|c| c.credit_brl).sum();
        let credit = truncate_cents(credit_sum).min(tax_before_credit);

        // Review marks.
        let year_start = Date::new(year, 1, 1).expect("valid year start");
        let incomplete: Vec<String> = accounts_with_entries
            .iter()
            .filter_map(|id| ctx.account(*id))
            .filter(|a| {
                a.history_complete_since
                    .is_none_or(|since| since > year_start)
            })
            .map(|a| a.name.clone())
            .collect();
        if !incomplete.is_empty() {
            push_unique(
                &mut reasons,
                ReviewReason::new(
                    review::INCOMPLETE_HISTORY,
                    "O histórico de lançamentos destas contas não está completo desde antes do período. O custo dos ativos e o prejuízo acumulado podem estar errados.",
                )
                .referring_to(incomplete),
            );
        }
        if year > rules.verified_through {
            push_unique(
                &mut reasons,
                ReviewReason::new(
                    review::RULES_NOT_REVERIFIED,
                    format!(
                        "As regras de imposto foram conferidas até {}. O período usa o último conjunto conhecido, e as regras do ano ainda não foram conferidas.",
                        rules.verified_through
                    ),
                )
                .referring_to(vec!["Q-77".to_string()]),
            );
        }
        if paid_abroad > Decimal::ZERO {
            push_unique(
                &mut reasons,
                ReviewReason::new(
                    review::FOREIGN_TAX_CREDIT,
                    "O abatimento do imposto pago no exterior depende de tratado ou de reciprocidade com o país de origem, que a plataforma não conhece. Confira antes de usar o imposto com o abatimento.",
                ),
            );
        }
        if rate_missing {
            push_unique(
                &mut reasons,
                ReviewReason::new(
                    review::FX_BUY_RATE_MISSING,
                    "Falta a PTAX de compra do dia de algum rendimento. O imposto pago no exterior foi convertido pela taxa gravada no lançamento.",
                ),
            );
        }
        if !adjusted.is_empty() {
            push_unique(
                &mut reasons,
                ReviewReason::new(
                    review::ADJUSTMENT_IN_PERIOD,
                    "Há lançamento de ajuste que muda o custo de ativo vendido no período. Confira o custo usado.",
                )
                .referring_to(adjusted.into_iter().collect()),
            );
        }
        if let Some(fees) = fees_in_kind.get(&year) {
            push_unique(
                &mut reasons,
                review::crypto_fee_in_kind(fees.iter().copied()),
            );
        }

        years.push(ForeignYearAssessment {
            year,
            rule_set_id: rules.id.clone(),
            sales_total_brl: sales_total,
            income_brl: income,
            gains_brl: gains,
            losses_brl: losses,
            result_brl: result,
            loss_before_brl: loss_before,
            loss_used_brl: loss_used,
            loss_after_brl: loss_balance,
            tax_base_brl: base,
            rate_pct,
            tax_before_credit_brl: tax_before_credit,
            foreign_tax_paid_brl: paid_abroad,
            foreign_tax_credit_brl: credit,
            tax_brl: tax_before_credit - credit,
            credits,
            needs_review: !reasons.is_empty(),
            review_reasons: reasons,
        });
    }
    Ok(years)
}

/// The row of `tax_assessment` of a year abroad, when the year has something to show.
pub fn foreign_assessment_row(
    year: &ForeignYearAssessment,
) -> Option<crate::monthly::AssessmentRow> {
    let relevant = !year.sales_total_brl.is_zero()
        || !year.result_brl.is_zero()
        || !year.tax_brl.is_zero()
        || !year.loss_before_brl.is_zero()
        || !year.loss_after_brl.is_zero();
    relevant.then(|| crate::monthly::AssessmentRow {
        period: format!("{:04}", year.year),
        category: TaxCategory::Foreign,
        jurisdiction: Jurisdiction::Foreign,
        rule_set: year.rule_set_id.clone(),
        sales_total: year.sales_total_brl,
        result: year.result_brl,
        exempt_gain: Decimal::ZERO,
        loss_used: year.loss_used_brl,
        loss_balance: year.loss_after_brl,
        tax_base: year.tax_base_brl,
        tax: year.tax_brl,
        needs_review: year.needs_review,
        review_reasons: year.review_reasons.clone(),
    })
}
