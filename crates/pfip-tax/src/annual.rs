//! Annual report (`fase-7-impostos.md`, section 2.13): the blocks the person compares with
//! the income statements of the institutions before filing the annual return.

use std::collections::BTreeMap;

use jiff::civil::Date;
use pfip_domain::{
    AssetKind, BusinessCalendar, EntryType, Jurisdiction, ReprocessedState, TrackingMode,
    reprocess_ledger,
};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::category::TaxCategory;
use crate::context::{TaxContext, TaxError};
use crate::darf::{DarfTax, derive_darfs};
use crate::foreign::{ForeignYearAssessment, assess_foreign_years};
use crate::income::{
    ComeCotasItem, IncomeBlockKind, IncomeClassification, WithholdingCheck, classify_income,
    line_label,
};
use crate::monthly::{MonthAssessment, assess_months};
use crate::period::Month;
use crate::review::{self, ReviewReason, push_unique};
use crate::rules::{
    AssetCodeRule, CodeStatus, TaxRuleSet, UNVERIFIED_TRADING_BALANCE, first_rules_date,
    tax_rules_for_year,
};

/// A value the app layer read from declared valuations: the balance of a cash position
/// on December 31 of the year before and of the year.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclaredValue {
    pub account_id: i64,
    pub asset_id: i64,
    pub kind: AssetKind,
    pub asset: String,
    pub value_start_brl: Option<Decimal>,
    pub value_end_brl: Option<Decimal>,
}

/// Declared result of a balance-tracked account in the year.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BalanceAccountResult {
    pub account_id: i64,
    pub account: String,
    /// Valor em 31 de dezembro do ano anterior. Nulo sem valor declarado até a data.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub value_start_brl: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub value_end_brl: Option<Decimal>,
    /// Depósitos menos retiradas do ano.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub net_deposits_brl: Decimal,
    /// Valor final, menos valor inicial, menos depósitos líquidos. Nulo sem os dois valores.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub declared_result_brl: Option<Decimal>,
    pub needs_review: bool,
    pub note: String,
}

/// What the app layer adds to the report from outside the ledger.
#[derive(Debug, Clone, Default)]
pub struct AnnualExtras {
    /// Institution names by id.
    pub institutions: BTreeMap<i64, String>,
    /// Cash balances, read from declared valuations.
    pub declared: Vec<DeclaredValue>,
    /// Balance-tracked pension accounts, listed by the premiums paid.
    pub pension_accounts: Vec<i64>,
    pub balance_accounts: Vec<BalanceAccountResult>,
}

/// Declared result of a balance-tracked account: what it gained beyond the deposits.
pub fn balance_account_result(
    value_start: Decimal,
    value_end: Decimal,
    net_deposits: Decimal,
) -> Decimal {
    value_end - value_start - net_deposits
}

/// One item of "Bens e Direitos".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AssetItem {
    pub account_id: i64,
    pub account: String,
    pub institution: String,
    pub asset_id: i64,
    /// Símbolo do ativo, ou o nome quando ele não tem símbolo.
    pub asset: String,
    pub asset_name: String,
    pub asset_kind: AssetKind,
    pub jurisdiction: Jurisdiction,
    pub group: String,
    pub code: String,
    pub code_status: CodeStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Quantidade em 31 de dezembro do ano anterior.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub quantity_start: Decimal,
    /// Custo de aquisição em 31 de dezembro do ano anterior.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub cost_start_brl: Decimal,
    /// Quantidade em 31 de dezembro do ano.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub quantity_end: Decimal,
    /// Custo de aquisição em 31 de dezembro do ano.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub cost_end_brl: Decimal,
    pub needs_review: bool,
    pub review_reasons: Vec<ReviewReason>,
}

/// One line of an income block, by asset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IncomeBlockItem {
    pub line: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
    /// Valor da linha no bloco: bruto nos isentos, líquido na tributação exclusiva.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub amount_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub gross_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub withheld_brl: Decimal,
    pub needs_review: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// A block of income of the annual return.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct IncomeBlock {
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub total_brl: Decimal,
    pub items: Vec<IncomeBlockItem>,
}

/// One exchange category in a month of the year.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct VariableIncomeCategory {
    pub category: TaxCategory,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub result_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub exempt_gain_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub loss_used_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub tax_base_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub tax_brl: Decimal,
}

/// The exchange in one month of the year.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct VariableIncomeRow {
    #[schemars(with = "String")]
    pub month: Month,
    pub categories: Vec<VariableIncomeCategory>,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub irrf_recorded_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub irrf_used_brl: Decimal,
    /// Imposto do mês depois do IRRF.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub tax_due_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub paid_brl: Decimal,
    pub needs_review: bool,
}

/// Crypto assets under Brazilian custody in one month of the year.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CryptoMonthRow {
    #[schemars(with = "String")]
    pub month: Month,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub sales_total_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub result_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub exempt_gain_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub tax_base_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub tax_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub paid_brl: Decimal,
    pub needs_review: bool,
}

/// Loss to offset on December 31, by category.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LossBalance {
    pub category: TaxCategory,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub loss_brl: Decimal,
}

/// Components of the minimum tax of high incomes. The platform lists them and does not
/// calculate the tax.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MinimumTaxComponents {
    /// Dividendos recebidos em contas no Brasil, pelo valor bruto.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub dividends_brl: Decimal,
    /// JCP recebido, pelo valor bruto.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub jcp_brl: Decimal,
    /// Resultado líquido das vendas em bolsa no ano, com o ganho isento incluído.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub exchange_net_result_brl: Decimal,
    /// Resultado do ano no exterior: rendimentos mais ganhos, menos perdas.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub foreign_result_brl: Decimal,
    /// Imposto retido sobre dividendos, registrado nos lançamentos.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub dividend_tax_withheld_brl: Decimal,
    pub note: String,
}

/// The annual report of one year.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TaxYearReport {
    pub year: i16,
    pub rule_set_id: String,
    /// Bens e Direitos.
    pub assets: Vec<AssetItem>,
    pub exempt_income: IncomeBlock,
    pub exclusive_income: IncomeBlock,
    /// Rendimentos sem regra confirmada, a conferir.
    pub review_income: IncomeBlock,
    /// Renda variável na bolsa, mês a mês.
    pub variable_income: Vec<VariableIncomeRow>,
    /// Criptoativos em custódia brasileira, mês a mês.
    pub crypto: Vec<CryptoMonthRow>,
    pub foreign: ForeignYearAssessment,
    /// Prejuízos a compensar em 31 de dezembro.
    pub loss_balances: Vec<LossBalance>,
    /// IRRF do ano que não abateu imposto.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub irrf_unused_brl: Decimal,
    pub withholding_checks: Vec<WithholdingCheck>,
    /// Imposto antecipado de fundos, recolhido em cotas.
    pub come_cotas: Vec<ComeCotasItem>,
    pub balance_accounts: Vec<BalanceAccountResult>,
    pub minimum_tax_components: MinimumTaxComponents,
    pub needs_review: bool,
    pub review_reasons: Vec<ReviewReason>,
}

/// Quantity and cost of a position at a date.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PositionAt {
    pub quantity: Decimal,
    pub cost_brl: Decimal,
}

/// Quantity and acquisition cost of every position of a reprocessed state, by account and
/// asset. Lot-tracked assets use their lots; the others use the quantity in the account
/// times the average price of the jurisdiction.
pub fn positions_at(
    ctx: &TaxContext<'_>,
    state: &ReprocessedState,
) -> BTreeMap<(i64, i64), PositionAt> {
    let mut positions = BTreeMap::new();
    for position in &state.positions {
        let quantity = position.quantity.value();
        if quantity <= Decimal::ZERO {
            continue;
        }
        let Some(account) = ctx.account(position.account_id) else {
            continue;
        };
        if account.tracking_mode != TrackingMode::Ledger {
            continue;
        }
        let Some(kind) = ctx.asset_kind(position.asset_id) else {
            continue;
        };
        let cost_brl = if kind.is_fixed_income_lot() {
            state
                .lots
                .iter()
                .filter(|lot| {
                    lot.account_id == position.account_id && lot.asset_id == position.asset_id
                })
                .map(|lot| lot.remaining_quantity.value() * lot.unit_cost_brl)
                .sum()
        } else {
            state
                .holding(position.asset_id, account.jurisdiction)
                .filter(|holding| !holding.quantity.is_zero())
                .map(|holding| quantity * holding.total_cost_brl / holding.quantity.value())
                .unwrap_or(Decimal::ZERO)
        };
        positions.insert(
            (position.account_id, position.asset_id),
            PositionAt { quantity, cost_brl },
        );
    }
    positions
}

fn code_for<'r>(
    rules: &'r TaxRuleSet,
    kind: AssetKind,
    symbol: Option<&str>,
) -> Option<&'r AssetCodeRule> {
    rules
        .asset_codes
        .iter()
        .find(|rule| rule.kind == kind && rule.symbol.is_some() && rule.symbol.as_deref() == symbol)
        .or_else(|| {
            rules
                .asset_codes
                .iter()
                .find(|rule| rule.kind == kind && rule.symbol.is_none())
        })
}

fn code_reasons(rules: &TaxRuleSet, year: i16, code: &AssetCodeRule) -> Vec<ReviewReason> {
    let mut reasons = Vec::new();
    match code.status {
        CodeStatus::Confirmed => {}
        CodeStatus::SecondarySource => reasons.push(ReviewReason::new(
            review::CODE_UNVERIFIED,
            "O nome do código foi conferido na Receita, e o número vem só de fonte secundária. Confira no programa da declaração.",
        )),
        CodeStatus::Divergent => reasons.push(ReviewReason::new(
            review::CODE_UNVERIFIED,
            "As fontes divergem sobre o código deste ativo. Confira no programa da declaração.",
        )),
    }
    // The return of a year is filed with the program of the following year.
    if year + 1 > rules.asset_codes_program_year {
        reasons.push(ReviewReason::new(
            review::RULES_NOT_REVERIFIED,
            format!(
                "Os códigos são os do programa de {}. Os do programa de {} ainda não foram conferidos.",
                rules.asset_codes_program_year,
                year + 1
            ),
        ));
    }
    reasons
}

/// Premiums paid to a balance-tracked pension account up to a date: the opening position
/// plus the deposits, minus the withdrawals.
fn premiums_paid(ctx: &TaxContext<'_>, account_id: i64, until: Date) -> Decimal {
    let mut total = Decimal::ZERO;
    for entry in ctx.live_entries() {
        if entry.account_id != account_id || entry.date > until {
            continue;
        }
        match entry.entry_type {
            EntryType::OpeningPosition | EntryType::Deposit => total += entry.net_amount.abs(),
            EntryType::Withdrawal => total -= entry.net_amount.abs(),
            _ => {}
        }
    }
    total.max(Decimal::ZERO)
}

fn asset_items(
    ctx: &TaxContext<'_>,
    rules: &TaxRuleSet,
    year: i16,
    extras: &AnnualExtras,
) -> Result<Vec<AssetItem>, TaxError> {
    let year_end = Date::new(year, 12, 31).expect("valid year end");
    let previous_end = Date::new(year - 1, 12, 31).expect("valid year end");
    let end = positions_at(
        ctx,
        &reprocess_ledger(ctx.entries, ctx.accounts, ctx.assets, Some(year_end))?,
    );
    let start = positions_at(
        ctx,
        &reprocess_ledger(ctx.entries, ctx.accounts, ctx.assets, Some(previous_end))?,
    );
    let institution_of = |account: &pfip_domain::Account| {
        extras
            .institutions
            .get(&account.institution_id)
            .cloned()
            .unwrap_or_default()
    };

    let mut items = Vec::new();
    let mut keys: Vec<(i64, i64)> = start.keys().chain(end.keys()).copied().collect();
    keys.sort_unstable();
    keys.dedup();
    for (account_id, asset_id) in keys {
        let (Some(account), Some(asset)) = (ctx.account(account_id), ctx.asset(asset_id)) else {
            continue;
        };
        let Some(code) = code_for(rules, asset.kind, asset.symbol.as_deref()) else {
            continue;
        };
        let at_start = start
            .get(&(account_id, asset_id))
            .copied()
            .unwrap_or_default();
        let at_end = end
            .get(&(account_id, asset_id))
            .copied()
            .unwrap_or_default();
        let reasons = code_reasons(rules, year, code);
        items.push(AssetItem {
            account_id,
            account: account.name.clone(),
            institution: institution_of(account),
            asset_id,
            asset: ctx.asset_label(asset_id),
            asset_name: asset.name.clone(),
            asset_kind: asset.kind,
            jurisdiction: account.jurisdiction,
            group: code.group.clone(),
            code: code.code.clone(),
            code_status: code.status,
            note: code.note.clone(),
            quantity_start: at_start.quantity,
            cost_start_brl: at_start.cost_brl,
            quantity_end: at_end.quantity,
            cost_end_brl: at_end.cost_brl,
            needs_review: !reasons.is_empty(),
            review_reasons: reasons,
        });
    }

    for declared in &extras.declared {
        let Some(account) = ctx.account(declared.account_id) else {
            continue;
        };
        let Some(code) = code_for(rules, declared.kind, None) else {
            continue;
        };
        let value_start = declared.value_start_brl.unwrap_or(Decimal::ZERO);
        let value_end = declared.value_end_brl.unwrap_or(Decimal::ZERO);
        if value_start.is_zero() && value_end.is_zero() {
            continue;
        }
        let reasons = code_reasons(rules, year, code);
        items.push(AssetItem {
            account_id: declared.account_id,
            account: account.name.clone(),
            institution: institution_of(account),
            asset_id: declared.asset_id,
            asset: declared.asset.clone(),
            asset_name: declared.asset.clone(),
            asset_kind: declared.kind,
            jurisdiction: account.jurisdiction,
            group: code.group.clone(),
            code: code.code.clone(),
            code_status: code.status,
            note: code.note.clone(),
            quantity_start: Decimal::ZERO,
            cost_start_brl: value_start,
            quantity_end: Decimal::ZERO,
            cost_end_brl: value_end,
            needs_review: !reasons.is_empty(),
            review_reasons: reasons,
        });
    }

    for account_id in &extras.pension_accounts {
        let Some(account) = ctx.account(*account_id) else {
            continue;
        };
        let Some(code) = code_for(rules, AssetKind::Pension, None) else {
            continue;
        };
        let paid_start = premiums_paid(ctx, *account_id, previous_end);
        let paid_end = premiums_paid(ctx, *account_id, year_end);
        if paid_start.is_zero() && paid_end.is_zero() {
            continue;
        }
        let reasons = code_reasons(rules, year, code);
        items.push(AssetItem {
            account_id: *account_id,
            account: account.name.clone(),
            institution: institution_of(account),
            asset_id: account.synthetic_asset_id.unwrap_or(0),
            asset: account.name.clone(),
            asset_name: account.name.clone(),
            asset_kind: AssetKind::Pension,
            jurisdiction: account.jurisdiction,
            group: code.group.clone(),
            code: code.code.clone(),
            code_status: code.status,
            note: code.note.clone(),
            quantity_start: Decimal::ZERO,
            cost_start_brl: paid_start,
            quantity_end: Decimal::ZERO,
            cost_end_brl: paid_end,
            needs_review: !reasons.is_empty(),
            review_reasons: reasons,
        });
    }

    items.sort_by(|a, b| {
        (&a.group, &a.code, &a.asset, a.account_id).cmp(&(
            &b.group,
            &b.code,
            &b.asset,
            b.account_id,
        ))
    });
    Ok(items)
}

/// Groups the income items of a block by line and asset.
fn income_block(income: &IncomeClassification, block: IncomeBlockKind) -> IncomeBlock {
    let mut grouped: BTreeMap<(String, Option<i64>), IncomeBlockItem> = BTreeMap::new();
    for item in income.items.iter().filter(|i| i.block == block) {
        let amount = if block == IncomeBlockKind::Exclusive {
            item.net_brl
        } else {
            item.gross_brl
        };
        let line = grouped
            .entry((item.line.clone(), item.asset_id))
            .or_insert_with(|| IncomeBlockItem {
                line: item.line.clone(),
                label: item.label.clone(),
                asset_id: item.asset_id,
                asset: item.asset.clone(),
                amount_brl: Decimal::ZERO,
                gross_brl: Decimal::ZERO,
                withheld_brl: Decimal::ZERO,
                needs_review: false,
                note: item.note.clone(),
            });
        line.amount_brl += amount;
        line.gross_brl += item.gross_brl;
        line.withheld_brl += item.withheld_brl;
        line.needs_review |= item.needs_review;
    }
    let items: Vec<IncomeBlockItem> = grouped.into_values().collect();
    IncomeBlock {
        total_brl: items.iter().map(|i| i.amount_brl).sum(),
        items,
    }
}

fn exempt_gain_item(line: &str, amount: Decimal) -> IncomeBlockItem {
    IncomeBlockItem {
        line: line.to_string(),
        label: line_label(line).to_string(),
        asset_id: None,
        asset: None,
        amount_brl: amount,
        gross_brl: amount,
        withheld_brl: Decimal::ZERO,
        needs_review: false,
        note: None,
    }
}

/// Builds the annual report of `year`.
///
/// Returns [`TaxError::RulesUnavailable`] for a year before the first rule set.
pub fn annual_report(
    ctx: &TaxContext<'_>,
    year: i16,
    calendar: &BusinessCalendar,
    today: Date,
    extras: &AnnualExtras,
) -> Result<TaxYearReport, TaxError> {
    let unavailable = || TaxError::RulesUnavailable {
        period: format!("{year:04}"),
        first: first_rules_date(),
    };
    if year < first_rules_date().year() {
        return Err(unavailable());
    }
    let rules = tax_rules_for_year(year).ok_or_else(unavailable)?;
    let december = Month { year, month: 12 };
    let all_months = assess_months(ctx, december)?;
    let darfs = derive_darfs(ctx, &all_months, calendar, today);
    let months: Vec<&MonthAssessment> =
        all_months.iter().filter(|m| m.month.year == year).collect();
    let foreign = assess_foreign_years(ctx, year)?
        .into_iter()
        .find(|y| y.year == year)
        .ok_or_else(unavailable)?;
    let income = classify_income(ctx, year)?;

    let paid = |month: Month, tax: DarfTax| -> Decimal {
        darfs
            .iter()
            .filter(|d| d.period == month && d.tax == tax)
            .map(|d| d.paid_brl)
            .sum()
    };

    // Exempt income: the lines of the income, plus the gains exempted month by month.
    let mut exempt_income = income_block(&income, IncomeBlockKind::Exempt);
    for (line, category) in [
        ("stock_gains_exempt", TaxCategory::ExchangeCommon),
        ("crypto_gains_exempt", TaxCategory::Crypto),
    ] {
        let amount: Decimal = months.iter().map(|m| m.exempt_gain(category)).sum();
        if amount > Decimal::ZERO {
            exempt_income.items.push(exempt_gain_item(line, amount));
            exempt_income.total_brl += amount;
        }
    }
    exempt_income
        .items
        .sort_by(|a, b| (&a.line, a.asset_id).cmp(&(&b.line, b.asset_id)));
    let exclusive_income = income_block(&income, IncomeBlockKind::Exclusive);
    let review_income = income_block(&income, IncomeBlockKind::Review);

    let variable_income: Vec<VariableIncomeRow> = months
        .iter()
        .map(|m| VariableIncomeRow {
            month: m.month,
            categories: TaxCategory::EXCHANGE
                .iter()
                .map(|category| {
                    let c = m.category(*category);
                    VariableIncomeCategory {
                        category: *category,
                        result_brl: c.result_brl,
                        exempt_gain_brl: c.exempt_gain_brl,
                        loss_used_brl: c.loss_used_brl,
                        tax_base_brl: c.tax_base_brl,
                        tax_brl: c.tax_brl,
                    }
                })
                .collect(),
            irrf_recorded_brl: m.irrf.recorded_brl,
            irrf_used_brl: m.irrf.used_brl,
            tax_due_brl: m.exchange_tax_due_brl,
            paid_brl: paid(m.month, DarfTax::Exchange),
            needs_review: !m.review_reasons.is_empty()
                || TaxCategory::EXCHANGE
                    .iter()
                    .any(|category| m.category(*category).needs_review),
        })
        .collect();
    let crypto: Vec<CryptoMonthRow> = months
        .iter()
        .map(|m| {
            let c = m.category(TaxCategory::Crypto);
            CryptoMonthRow {
                month: m.month,
                sales_total_brl: c.sales_total_brl,
                result_brl: c.result_brl,
                exempt_gain_brl: c.exempt_gain_brl,
                tax_base_brl: c.tax_base_brl,
                tax_brl: c.tax_brl,
                paid_brl: paid(m.month, DarfTax::Crypto),
                needs_review: c.needs_review,
            }
        })
        .collect();

    let last = months.last();
    let mut loss_balances: Vec<LossBalance> = TaxCategory::EXCHANGE
        .iter()
        .map(|category| LossBalance {
            category: *category,
            loss_brl: last
                .map(|m| m.category(*category).loss_after_brl)
                .unwrap_or(Decimal::ZERO),
        })
        .collect();
    loss_balances.push(LossBalance {
        category: TaxCategory::Foreign,
        loss_brl: foreign.loss_after_brl,
    });
    let irrf_unused = last
        .map(|m| m.irrf.balance_after_brl)
        .unwrap_or(Decimal::ZERO);

    let gross_of = |line: &str| -> Decimal {
        income
            .items
            .iter()
            .filter(|i| i.line == line)
            .map(|i| i.gross_brl)
            .sum()
    };
    let dividend_lines = ["stock_dividends", "bdr_dividends"];
    let minimum_tax_components = MinimumTaxComponents {
        dividends_brl: dividend_lines.iter().map(|line| gross_of(line)).sum(),
        jcp_brl: gross_of("jcp"),
        exchange_net_result_brl: months
            .iter()
            .flat_map(|m| TaxCategory::EXCHANGE.iter().map(|c| m.category(*c).result_brl))
            .sum(),
        foreign_result_brl: foreign.result_brl,
        dividend_tax_withheld_brl: income
            .items
            .iter()
            .filter(|i| dividend_lines.contains(&i.line.as_str()))
            .map(|i| i.withheld_brl)
            .sum(),
        note: "A plataforma lista os componentes e não calcula o imposto mínimo. A base legal tem outras parcelas e deduções, que dependem de toda a renda da pessoa.".to_string(),
    };

    let assets = asset_items(ctx, rules, year, extras)?;

    // Review marks of the whole report.
    let mut reasons: Vec<ReviewReason> = Vec::new();
    for month in &months {
        review::merge(&mut reasons, &month.review_reasons);
        for category in &month.categories {
            review::merge(&mut reasons, &category.review_reasons);
        }
    }
    review::merge(&mut reasons, &foreign.review_reasons);
    review::merge(&mut reasons, &income.review_reasons);
    let unverified_codes: Vec<String> = assets
        .iter()
        .filter(|item| item.code_status != CodeStatus::Confirmed)
        .map(|item| format!("{}/{}", item.group, item.code))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    if !unverified_codes.is_empty() {
        push_unique(
            &mut reasons,
            ReviewReason::new(
                review::CODE_UNVERIFIED,
                "Há códigos de Bens e Direitos que não foram confirmados em fonte da Receita. Confira no programa da declaração.",
            )
            .referring_to(unverified_codes),
        );
    }
    if !assets.is_empty() && year + 1 > rules.asset_codes_program_year {
        push_unique(
            &mut reasons,
            ReviewReason::new(
                review::RULES_NOT_REVERIFIED,
                format!(
                    "Os códigos de Bens e Direitos são os do programa de {}. Os do programa de {} ainda não foram conferidos.",
                    rules.asset_codes_program_year,
                    year + 1
                ),
            ),
        );
    }
    if !extras.balance_accounts.is_empty() {
        let text = rules
            .unverified_item(UNVERIFIED_TRADING_BALANCE)
            .map(|item| (item.text.clone(), vec![item.question.clone()]));
        if let Some((text, question)) = text
            && extras.balance_accounts.iter().any(|b| b.needs_review)
        {
            push_unique(
                &mut reasons,
                ReviewReason::new(review::RULE_UNVERIFIED, text).referring_to(question),
            );
        }
    }
    if !income.withholding_checks.is_empty() {
        push_unique(
            &mut reasons,
            ReviewReason::new(
                review::WITHHOLDING_MISMATCH,
                "Há imposto retido registrado nos lançamentos diferente do que a regra prevê. Veja a conferência das retenções.",
            ),
        );
    }

    Ok(TaxYearReport {
        year,
        rule_set_id: rules.id.clone(),
        assets,
        exempt_income,
        exclusive_income,
        review_income,
        variable_income,
        crypto,
        foreign,
        loss_balances,
        irrf_unused_brl: irrf_unused,
        withholding_checks: income.withholding_checks,
        come_cotas: income.come_cotas,
        balance_accounts: extras.balance_accounts.clone(),
        minimum_tax_components,
        needs_review: !reasons.is_empty(),
        review_reasons: reasons,
    })
}
