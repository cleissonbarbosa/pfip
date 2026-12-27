//! Income and its withholding (`fase-7-impostos.md`, section 2.9): each income of the year
//! goes to the block of the annual return it belongs to, and the tax recorded as withheld
//! is checked against the rule. The platform never corrects an entry.

use std::collections::BTreeMap;

use jiff::civil::Date;
use pfip_domain::{AssetKind, EntryType, Jurisdiction, LedgerEntry};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::category::is_regressive_fixed_income;
use crate::context::{TaxContext, TaxError, entry_brl};
use crate::period::Month;
use crate::review::{self, ReviewReason, push_unique};
use crate::rules::{
    TaxRuleSet, UNVERIFIED_BDR_DIVIDENDS, UNVERIFIED_STOCK_LENDING, first_rules_date,
    tax_rules_for_month, tax_rules_for_year,
};

/// Block of the annual return an income belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IncomeBlockKind {
    /// Rendimentos isentos e não tributáveis.
    Exempt,
    /// Rendimentos sujeitos à tributação exclusiva ou definitiva.
    Exclusive,
    /// Sem regra confirmada: a conferir.
    Review,
}

/// One income of the year, classified.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IncomeItem {
    pub entry_id: i64,
    #[schemars(with = "String")]
    pub date: Date,
    pub account_id: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
    pub entry_type: EntryType,
    pub block: IncomeBlockKind,
    /// Linha do bloco (`stock_dividends`, `jcp`, `fixed_income`...).
    pub line: String,
    pub label: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub gross_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub withheld_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub net_brl: Decimal,
    pub needs_review: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// A withholding recorded on the entries that differs from what the rule expects.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WithholdingCheck {
    /// `jcp`, `dividend_threshold`, `etf_distribution` ou `fixed_income`.
    pub kind: String,
    pub entry_ids: Vec<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
    /// Data do lançamento, ou o mês quando a regra soma o mês.
    pub period: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub expected_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub recorded_brl: Decimal,
    /// Esperado menos registrado.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub difference_brl: Decimal,
    pub message: String,
}

/// An anticipated tax of a fund, collected in quotas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ComeCotasItem {
    pub entry_id: i64,
    #[schemars(with = "String")]
    pub date: Date,
    pub account_id: i64,
    pub asset_id: i64,
    pub asset: String,
    /// Cotas recolhidas.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub quantity: Decimal,
}

/// The income of a year in Brazilian accounts, classified and checked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IncomeClassification {
    pub year: i16,
    pub items: Vec<IncomeItem>,
    pub withholding_checks: Vec<WithholdingCheck>,
    pub come_cotas: Vec<ComeCotasItem>,
    pub review_reasons: Vec<ReviewReason>,
}

struct Line {
    block: IncomeBlockKind,
    line: &'static str,
    needs_review: bool,
    note: Option<&'static str>,
}

/// Name of a line, shown to the person.
pub fn line_label(line: &str) -> &'static str {
    match line {
        "stock_dividends" => "Dividendos de ações",
        "fii_distributions" => "Rendimentos de FIIs e Fiagros",
        "exempt_bonds" => "Rendimentos de títulos isentos",
        "stock_gains_exempt" => "Ganho isento em vendas de ações",
        "crypto_gains_exempt" => "Ganho isento em vendas de criptoativos",
        "jcp" => "Juros sobre capital próprio",
        "etf_distributions" => "Rendimentos distribuídos por ETFs",
        "fixed_income" => "Rendimentos de renda fixa",
        "stock_lending" => "Remuneração do aluguel de ações",
        "bdr_dividends" => "Dividendos de BDRs",
        _ => "Outros rendimentos, sem classificação",
    }
}

fn line_of(entry_type: EntryType, kind: Option<AssetKind>) -> Option<Line> {
    use IncomeBlockKind::*;
    let line = |block, line, needs_review, note| {
        Some(Line {
            block,
            line,
            needs_review,
            note,
        })
    };
    match (entry_type, kind) {
        (EntryType::Jcp, _) => line(Exclusive, "jcp", false, None),
        (EntryType::LendingFee, _) => line(Exclusive, "stock_lending", true, None),
        (EntryType::Dividend, Some(AssetKind::StockBr)) => {
            line(Exempt, "stock_dividends", false, None)
        }
        (EntryType::Dividend, Some(AssetKind::Bdr)) => line(Review, "bdr_dividends", true, None),
        (
            EntryType::Dividend | EntryType::FundDistribution,
            Some(AssetKind::Fii | AssetKind::Fiagro),
        ) => line(
            Exempt,
            "fii_distributions",
            false,
            Some(
                "A isenção depende de condições do fundo e do cotista, que a plataforma não verifica.",
            ),
        ),
        (EntryType::Dividend | EntryType::FundDistribution, Some(AssetKind::EtfBr)) => {
            line(Exclusive, "etf_distributions", false, None)
        }
        (EntryType::Interest, Some(kind)) if is_regressive_fixed_income(kind) => {
            line(Exclusive, "fixed_income", false, None)
        }
        (EntryType::Interest, Some(AssetKind::ExemptBond)) => {
            line(Exempt, "exempt_bonds", false, None)
        }
        (EntryType::Dividend | EntryType::FundDistribution | EntryType::Interest, _) => line(
            Review,
            "other",
            true,
            Some(
                "A plataforma não tem regra para este rendimento. Confira no informe da instituição.",
            ),
        ),
        _ => None,
    }
}

fn rounded(value: Decimal) -> Decimal {
    value.round_dp(2)
}

fn differs(expected: Decimal, recorded: Decimal) -> bool {
    (expected - recorded).abs() > Decimal::new(1, 2)
}

/// Classifies the income of `year` in the ledger accounts in Brazil and checks the
/// withholding. Income in accounts abroad belongs to the annual assessment abroad.
pub fn classify_income(ctx: &TaxContext<'_>, year: i16) -> Result<IncomeClassification, TaxError> {
    let year_rules = tax_rules_for_year(year).ok_or_else(|| TaxError::RulesUnavailable {
        period: format!("{year:04}"),
        first: first_rules_date(),
    })?;
    let rules_of =
        |on: Date| -> &TaxRuleSet { tax_rules_for_month(Month::of(on)).unwrap_or(year_rules) };

    let mut items = Vec::new();
    let mut checks = Vec::new();
    let mut come_cotas = Vec::new();
    // Dividends of shares by asset and month, for the rule of the monthly threshold.
    let mut dividends: BTreeMap<(i64, Month), Vec<&LedgerEntry>> = BTreeMap::new();

    for entry in ctx.live_entries() {
        if entry.date.year() != year
            || ctx
                .ledger_account(entry.account_id, Jurisdiction::Br)
                .is_none()
        {
            continue;
        }
        let kind = entry.asset_id.and_then(|id| ctx.asset_kind(id));
        if entry.entry_type == EntryType::ComeCotas {
            if let Some(asset_id) = entry.asset_id {
                come_cotas.push(ComeCotasItem {
                    entry_id: entry.id,
                    date: entry.date,
                    account_id: entry.account_id,
                    asset_id,
                    asset: ctx.asset_label(asset_id),
                    quantity: entry.quantity.unwrap_or(Decimal::ZERO),
                });
            }
            continue;
        }
        let Some(line) = line_of(entry.entry_type, kind) else {
            continue;
        };
        let withheld = entry.tax_withheld.unwrap_or(Decimal::ZERO);
        let gross = entry.gross_amount.unwrap_or(entry.net_amount + withheld);
        let gross_brl = entry_brl(entry, gross)?;
        let withheld_brl = entry_brl(entry, withheld)?;
        let asset = entry.asset_id.map(|id| ctx.asset_label(id));
        let rules = rules_of(entry.date);

        let expected = match line.line {
            "jcp" => Some(("jcp", rules.income.jcp_rate_pct)),
            "etf_distributions" => {
                Some(("etf_distribution", rules.income.etf_distribution_rate_pct))
            }
            _ => None,
        };
        if let Some((kind, rate_pct)) = expected {
            let expected_brl = rounded(gross_brl * rate_pct / Decimal::ONE_HUNDRED);
            if differs(expected_brl, withheld_brl) {
                checks.push(WithholdingCheck {
                    kind: kind.to_string(),
                    entry_ids: vec![entry.id],
                    asset: asset.clone(),
                    period: entry.date.to_string(),
                    expected_brl,
                    recorded_brl: withheld_brl,
                    difference_brl: expected_brl - withheld_brl,
                    message: format!(
                        "A regra prevê {}% retidos na fonte sobre o valor bruto. O lançamento registra outro valor.",
                        rate_pct.normalize()
                    ),
                });
            }
        }
        if line.line == "stock_dividends"
            && let Some(asset_id) = entry.asset_id
        {
            dividends
                .entry((asset_id, Month::of(entry.date)))
                .or_default()
                .push(entry);
        }

        items.push(IncomeItem {
            entry_id: entry.id,
            date: entry.date,
            account_id: entry.account_id,
            asset_id: entry.asset_id,
            asset,
            entry_type: entry.entry_type,
            block: line.block,
            line: line.line.to_string(),
            label: line_label(line.line).to_string(),
            gross_brl,
            withheld_brl,
            net_brl: gross_brl - withheld_brl,
            needs_review: line.needs_review,
            note: line.note.map(str::to_string),
        });
    }

    // Dividends above the monthly threshold from the same company.
    for ((asset_id, month), entries) in &dividends {
        let Some(rule) = tax_rules_for_month(*month)
            .and_then(|rules| rules.income.dividend_withholding.as_ref())
        else {
            continue;
        };
        let mut total = Decimal::ZERO;
        let mut recorded = Decimal::ZERO;
        for entry in entries {
            let withheld = entry.tax_withheld.unwrap_or(Decimal::ZERO);
            total += entry.gross_amount.unwrap_or(entry.net_amount + withheld);
            recorded += withheld;
        }
        if total <= rule.monthly_threshold {
            continue;
        }
        let expected_brl = rounded(total * rule.rate_pct / Decimal::ONE_HUNDRED);
        if differs(expected_brl, recorded) {
            let mut entry_ids: Vec<i64> = entries.iter().map(|e| e.id).collect();
            entry_ids.sort_unstable();
            checks.push(WithholdingCheck {
                kind: "dividend_threshold".to_string(),
                entry_ids,
                asset: Some(ctx.asset_label(*asset_id)),
                period: month.to_string(),
                expected_brl,
                recorded_brl: recorded,
                difference_brl: expected_brl - recorded,
                message: format!(
                    "Os dividendos da mesma empresa no mês passaram do valor que pede retenção de {}% sobre o total. Lucros de exercícios anteriores à regra, aprovados no prazo da lei, ficam fora da retenção, e a plataforma não sabe quais são.",
                    rule.rate_pct.normalize()
                ),
            });
        }
    }

    // Gains of fixed-income redemptions and sales, taxed at source by the term of each lot.
    let entries_by_id: BTreeMap<i64, &LedgerEntry> =
        ctx.live_entries().map(|e| (e.id, e)).collect();
    for gain in ctx.gains {
        if gain.date.year() != year
            || ctx
                .ledger_account(gain.account_id, Jurisdiction::Br)
                .is_none()
            || gain.amount_brl <= Decimal::ZERO
        {
            continue;
        }
        let Some(kind) = ctx.asset_kind(gain.asset_id) else {
            continue;
        };
        let exempt = kind == AssetKind::ExemptBond;
        if !exempt && !is_regressive_fixed_income(kind) {
            continue;
        }
        let Some(entry) = entries_by_id.get(&gain.entry_id) else {
            continue;
        };
        let withheld_brl = entry.tax_withheld.unwrap_or(Decimal::ZERO);
        let line = if exempt {
            "exempt_bonds"
        } else {
            "fixed_income"
        };
        let asset = ctx.asset_label(gain.asset_id);

        if !exempt && !gain.lots.is_empty() && !gain.quantity.is_zero() {
            let rules = rules_of(gain.date);
            let proceeds = gain.sale_amount_brl - gain.fees_brl;
            let expected: Decimal = gain
                .lots
                .iter()
                .map(|lot| {
                    let lot_gain = proceeds * lot.quantity / gain.quantity - lot.cost_brl;
                    let days =
                        i64::from(lot.date.until(gain.date).map(|s| s.get_days()).unwrap_or(0));
                    lot_gain.max(Decimal::ZERO) * rules.fixed_income_rate_pct(days)
                        / Decimal::ONE_HUNDRED
                })
                .sum();
            let expected_brl = rounded(expected);
            if differs(expected_brl, withheld_brl) {
                checks.push(WithholdingCheck {
                    kind: "fixed_income".to_string(),
                    entry_ids: vec![gain.entry_id],
                    asset: Some(asset.clone()),
                    period: gain.date.to_string(),
                    expected_brl,
                    recorded_brl: withheld_brl,
                    difference_brl: expected_brl - withheld_brl,
                    message: "O imposto esperado usa a alíquota do prazo de cada lote resgatado. O IOF de resgates com menos de 30 dias não entra na conta.".to_string(),
                });
            }
        }

        items.push(IncomeItem {
            entry_id: gain.entry_id,
            date: gain.date,
            account_id: gain.account_id,
            asset_id: Some(gain.asset_id),
            asset: Some(asset),
            entry_type: entry.entry_type,
            block: if exempt {
                IncomeBlockKind::Exempt
            } else {
                IncomeBlockKind::Exclusive
            },
            line: line.to_string(),
            label: line_label(line).to_string(),
            gross_brl: gain.amount_brl,
            withheld_brl,
            net_brl: gain.amount_brl - withheld_brl,
            needs_review: false,
            note: None,
        });
    }

    items.sort_by_key(|i| (i.date, i.entry_id));
    checks.sort_by(|a, b| (&a.period, &a.entry_ids).cmp(&(&b.period, &b.entry_ids)));
    come_cotas.sort_by_key(|c| (c.date, c.entry_id));

    let mut reasons = Vec::new();
    for (line, key) in [
        ("bdr_dividends", UNVERIFIED_BDR_DIVIDENDS),
        ("stock_lending", UNVERIFIED_STOCK_LENDING),
    ] {
        if !items.iter().any(|i| i.line == line) {
            continue;
        }
        if let Some(item) = year_rules.unverified_item(key) {
            push_unique(
                &mut reasons,
                ReviewReason::new(review::RULE_UNVERIFIED, item.text.clone())
                    .referring_to(vec![item.question.clone()]),
            );
        }
    }

    Ok(IncomeClassification {
        year,
        items,
        withholding_checks: checks,
        come_cotas,
        review_reasons: reasons,
    })
}
