//! Monthly assessment (`fase-7-impostos.md`, sections 2.4, 2.5 and 2.7): the Brazilian
//! exchange and the crypto assets under Brazilian custody.
//!
//! The months are assessed in sequence from the first month with rules, because the loss
//! balance of each category and the IRRF balance pass from one month to the next.

use std::collections::{BTreeMap, BTreeSet};

use jiff::civil::Date;
use pfip_domain::{AccountKind, AssetKind, EntryType, Jurisdiction};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::category::{
    ExchangeLine, TaxCategory, classify_sale, is_crypto_fee_in_kind, is_crypto_kind,
    is_exchange_kind,
};
use crate::context::{TaxContext, TaxError, entry_brl, entry_gross, tax_on, truncate_cents};
use crate::period::{Month, Period, months_between};
use crate::review::{self, ReviewReason, push_unique};
use crate::rules::{TaxRuleSet, UNVERIFIED_FII_FIAGRO_LOSS, first_rules_date, tax_rules_for_month};

/// One sale, or one part of a sale, assessed in a month.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TaxOperation {
    pub entry_id: i64,
    #[schemars(with = "String")]
    pub date: Date,
    pub account_id: i64,
    pub asset_id: i64,
    /// Símbolo do ativo, ou o nome quando ele não tem símbolo.
    pub asset: String,
    pub asset_kind: AssetKind,
    pub category: TaxCategory,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<ExchangeLine>,
    pub day_trade: bool,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub quantity: Decimal,
    /// Valor bruto da venda.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub sale_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub fees_brl: Decimal,
    /// Custo de aquisição do que foi vendido.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub cost_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub result_brl: Decimal,
}

/// One line of the `exchange_common` category.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LineAssessment {
    pub line: ExchangeLine,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub sales_total_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub result_brl: Decimal,
    /// O ganho da linha ficou isento no mês.
    pub exempt: bool,
}

/// The monthly exemption limit of a category and whether it applied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Exemption {
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub limit_brl: Decimal,
    /// Total de vendas que conta para o limite.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub sales_total_brl: Decimal,
    /// Houve ganho, e ele ficou isento.
    pub applied: bool,
}

/// Hint about the monthly crypto report to the Receita Federal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CryptoReporting {
    /// Compras, vendas e recompensas do mês em autocustódia e em corretoras estrangeiras.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub operations_total_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub limit_brl: Decimal,
    pub exceeded: bool,
    pub note: String,
}

/// The assessment of one category in one month.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CategoryAssessment {
    pub category: TaxCategory,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub sales_total_brl: Decimal,
    /// Resultado de todas as operações da categoria, com o ganho isento incluído.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub result_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub exempt_gain_brl: Decimal,
    /// Prejuízo a compensar no início do mês.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub loss_before_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub loss_used_brl: Decimal,
    /// Prejuízo a compensar no fim do mês.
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
    pub tax_brl: Decimal,
    /// Linhas da categoria `exchange_common`: ações, e ETFs com BDRs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<LineAssessment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exemption: Option<Exemption>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reporting: Option<CryptoReporting>,
    pub needs_review: bool,
    pub review_reasons: Vec<ReviewReason>,
}

/// Income tax withheld at source on exchange sales, in one month.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IrrfAssessment {
    /// Retido registrado nos lançamentos de venda. É o único que abate o imposto.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub recorded_brl: Decimal,
    /// Retido previsto pela regra, só como informação.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub expected_brl: Decimal,
    /// Saldo de meses anteriores do mesmo ano.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub balance_before_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub used_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub balance_after_brl: Decimal,
}

/// The assessment of one month.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MonthAssessment {
    #[schemars(with = "String")]
    pub month: Month,
    pub rule_set_id: String,
    /// As quatro categorias mensais, sempre presentes.
    pub categories: Vec<CategoryAssessment>,
    pub irrf: IrrfAssessment,
    /// Imposto das três categorias da bolsa, antes do IRRF.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub exchange_tax_brl: Decimal,
    /// Imposto da bolsa a pagar, depois do IRRF.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub exchange_tax_due_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub crypto_tax_due_brl: Decimal,
    pub operations: Vec<TaxOperation>,
    pub needs_review: bool,
    /// Motivos que valem para o mês inteiro. Os de cada categoria ficam nela.
    pub review_reasons: Vec<ReviewReason>,
}

impl MonthAssessment {
    /// The assessment of a monthly category. Every monthly category is always present.
    pub fn category(&self, category: TaxCategory) -> &CategoryAssessment {
        self.categories
            .iter()
            .find(|c| c.category == category)
            .expect("every monthly category is assessed")
    }

    /// Sum of the gains exempted in the month, of shares and of crypto assets.
    pub fn exempt_gain(&self, category: TaxCategory) -> Decimal {
        self.category(category).exempt_gain_brl
    }
}

/// Group of asset kinds whose history a category depends on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum KindGroup {
    Shares,
    RealEstateFunds,
    Crypto,
}

impl KindGroup {
    fn of(kind: AssetKind) -> Option<Self> {
        match kind {
            AssetKind::StockBr | AssetKind::EtfBr | AssetKind::Bdr => Some(Self::Shares),
            AssetKind::Fii | AssetKind::Fiagro => Some(Self::RealEstateFunds),
            AssetKind::Crypto | AssetKind::Stablecoin => Some(Self::Crypto),
            _ => None,
        }
    }

    fn of_category(category: TaxCategory) -> Option<Self> {
        match category {
            TaxCategory::ExchangeCommon | TaxCategory::DayTrade => Some(Self::Shares),
            TaxCategory::FiiFiagro => Some(Self::RealEstateFunds),
            TaxCategory::Crypto => Some(Self::Crypto),
            TaxCategory::Foreign => None,
        }
    }
}

/// What the months need from the ledger, collected in one pass.
#[derive(Default)]
struct Facts {
    operations: BTreeMap<Month, Vec<TaxOperation>>,
    /// Institution of each operation's account, by entry id.
    institutions: BTreeMap<i64, i64>,
    redemptions: BTreeMap<Month, BTreeMap<TaxCategory, Vec<String>>>,
    pre_rules_sales: BTreeSet<TaxCategory>,
    irrf_recorded: BTreeMap<Month, Decimal>,
    settled_later: BTreeMap<Month, BTreeMap<TaxCategory, Vec<String>>>,
    crypto_rewards: BTreeSet<Month>,
    /// Network fees paid in a crypto asset (entry ids), by month.
    crypto_fees_in_kind: BTreeMap<Month, BTreeSet<i64>>,
    crypto_reporting: BTreeMap<Month, Decimal>,
    foreign_crypto_sales: BTreeMap<Month, Decimal>,
    /// First adjustment entry of each asset.
    first_adjustment: BTreeMap<i64, Date>,
    /// Ledger accounts in Brazil with entries of each group of kinds.
    accounts_by_group: BTreeMap<KindGroup, BTreeSet<i64>>,
    first_fii_sale: Option<Month>,
    first_fiagro_sale: Option<Month>,
    carryforwards: BTreeMap<TaxCategory, (Month, Decimal)>,
}

impl Facts {
    fn collect(ctx: &TaxContext<'_>, first: Month) -> Result<Self, TaxError> {
        let mut facts = Facts::default();
        let rules_start = first.first_day();
        let entries: BTreeMap<i64, &pfip_domain::LedgerEntry> =
            ctx.live_entries().map(|e| (e.id, e)).collect();

        for gain in ctx.gains {
            let Some(kind) = ctx.asset_kind(gain.asset_id) else {
                continue;
            };
            let Some(entry) = entries.get(&gain.entry_id) else {
                continue;
            };
            let month = Month::of(gain.date);
            if gain.jurisdiction == Jurisdiction::Foreign {
                if is_crypto_kind(kind)
                    && ctx
                        .ledger_account(gain.account_id, Jurisdiction::Foreign)
                        .is_some()
                {
                    *facts.foreign_crypto_sales.entry(month).or_default() += gain.sale_amount_brl;
                }
                continue;
            }
            let Some(account) = ctx.ledger_account(gain.account_id, Jurisdiction::Br) else {
                continue;
            };
            let Some((category, line)) = classify_sale(kind, Jurisdiction::Br, gain.day_trade)
            else {
                continue;
            };
            if entry.entry_type != EntryType::Sell {
                if gain.date >= rules_start {
                    facts
                        .redemptions
                        .entry(month)
                        .or_default()
                        .entry(category)
                        .or_default()
                        .push(format!("entry:{}", gain.entry_id));
                }
                continue;
            }
            if gain.date < rules_start {
                facts.pre_rules_sales.insert(category);
                continue;
            }
            match kind {
                AssetKind::Fii => {
                    facts.first_fii_sale.get_or_insert(month);
                }
                AssetKind::Fiagro => {
                    facts.first_fiagro_sale.get_or_insert(month);
                }
                _ => {}
            }
            facts
                .institutions
                .insert(gain.entry_id, account.institution_id);
            facts
                .operations
                .entry(month)
                .or_default()
                .push(TaxOperation {
                    entry_id: gain.entry_id,
                    date: gain.date,
                    account_id: gain.account_id,
                    asset_id: gain.asset_id,
                    asset: ctx.asset_label(gain.asset_id),
                    asset_kind: kind,
                    category,
                    line,
                    day_trade: gain.day_trade,
                    quantity: gain.quantity,
                    sale_brl: gain.sale_amount_brl,
                    fees_brl: gain.fees_brl,
                    cost_brl: gain.cost_brl,
                    result_brl: gain.amount_brl,
                });
        }
        for operations in facts.operations.values_mut() {
            operations.sort_by_key(|op| (op.date, op.entry_id, !op.day_trade));
        }

        for entry in ctx.live_entries() {
            let Some(asset_id) = entry.asset_id else {
                continue;
            };
            let Some(kind) = ctx.asset_kind(asset_id) else {
                continue;
            };
            if entry.entry_type == EntryType::Adjustment {
                let first_seen = facts.first_adjustment.entry(asset_id).or_insert(entry.date);
                if entry.date < *first_seen {
                    *first_seen = entry.date;
                }
            }
            let month = Month::of(entry.date);
            let Some(account) = ctx.account(entry.account_id) else {
                continue;
            };
            let is_ledger = account.tracking_mode == pfip_domain::TrackingMode::Ledger;
            let in_brazil = account.jurisdiction == Jurisdiction::Br;

            // Monthly report of crypto operations: self custody and foreign exchanges.
            let reported_custody = account.kind == AccountKind::CryptoWallet
                || (account.kind == AccountKind::CryptoExchange && !in_brazil);
            if is_ledger
                && reported_custody
                && is_crypto_kind(kind)
                && matches!(
                    entry.entry_type,
                    EntryType::Buy | EntryType::Sell | EntryType::Reward
                )
            {
                *facts.crypto_reporting.entry(month).or_default() +=
                    entry_brl(entry, entry_gross(entry))?;
            }

            if !(is_ledger && in_brazil) {
                continue;
            }
            if let Some(group) = KindGroup::of(kind) {
                facts
                    .accounts_by_group
                    .entry(group)
                    .or_default()
                    .insert(account.id);
            }
            if entry.entry_type == EntryType::Reward && is_crypto_kind(kind) {
                facts.crypto_rewards.insert(month);
            }
            if is_crypto_fee_in_kind(entry, kind) {
                facts
                    .crypto_fees_in_kind
                    .entry(month)
                    .or_default()
                    .insert(entry.id);
            }
            if entry.entry_type == EntryType::Sell
                && is_exchange_kind(kind)
                && let Some(withheld) = entry.tax_withheld
            {
                *facts.irrf_recorded.entry(month).or_default() += withheld;
            }
            if entry.entry_type == EntryType::Sell
                && entry
                    .settlement_date
                    .is_some_and(|settled| Month::of(settled) > month)
            {
                // A sale split between day trade and common marks both categories.
                for day_trade in [false, true] {
                    let in_category = ctx
                        .gains
                        .iter()
                        .any(|g| g.entry_id == entry.id && g.day_trade == day_trade);
                    if !in_category {
                        continue;
                    }
                    if let Some((category, _)) = classify_sale(kind, Jurisdiction::Br, day_trade) {
                        let list = facts
                            .settled_later
                            .entry(month)
                            .or_default()
                            .entry(category)
                            .or_default();
                        let reference = format!("entry:{}", entry.id);
                        if !list.contains(&reference) {
                            list.push(reference);
                        }
                    }
                }
            }
        }

        for carryforward in ctx.carryforwards {
            if let Period::Month(period) = carryforward.period {
                // A balance informed for a month before the rules is the starting balance.
                let start = period.max(first);
                facts
                    .carryforwards
                    .insert(carryforward.category, (start, carryforward.loss));
            }
        }
        Ok(facts)
    }
}

/// Balances that pass from one month to the next.
#[derive(Default)]
struct Balances {
    loss: BTreeMap<TaxCategory, Decimal>,
    irrf: Decimal,
}

/// Assesses every month from the first one with rules to `through`, in order.
///
/// Returns [`TaxError::RulesUnavailable`] when `through` is before the first rule set.
pub fn assess_months(
    ctx: &TaxContext<'_>,
    through: Month,
) -> Result<Vec<MonthAssessment>, TaxError> {
    let first = Month::of(first_rules_date());
    if through < first {
        return Err(TaxError::RulesUnavailable {
            period: through.to_string(),
            first: first_rules_date(),
        });
    }
    let facts = Facts::collect(ctx, first)?;
    let mut balances = Balances::default();
    let mut months = Vec::new();
    for month in months_between(first, through) {
        let rules = tax_rules_for_month(month).ok_or_else(|| TaxError::RulesUnavailable {
            period: month.to_string(),
            first: first_rules_date(),
        })?;
        months.push(assess_month(ctx, &facts, &mut balances, month, rules));
    }
    Ok(months)
}

fn assess_month(
    ctx: &TaxContext<'_>,
    facts: &Facts,
    balances: &mut Balances,
    month: Month,
    rules: &TaxRuleSet,
) -> MonthAssessment {
    let empty = Vec::new();
    let operations = facts.operations.get(&month).unwrap_or(&empty);

    // The IRRF balance does not pass from December to January.
    if month.month == 1 {
        balances.irrf = Decimal::ZERO;
    }
    for (category, (start, loss)) in &facts.carryforwards {
        if *start == month {
            balances.loss.insert(*category, *loss);
        }
    }

    let sum = |filter: &dyn Fn(&TaxOperation) -> bool| -> (Decimal, Decimal) {
        operations
            .iter()
            .filter(|op| filter(op))
            .fold((Decimal::ZERO, Decimal::ZERO), |(sales, result), op| {
                (sales + op.sale_brl, result + op.result_brl)
            })
    };

    // --- exchange_common: shares, with the monthly exemption, plus ETFs and BDRs ---------
    let (stock_sales, stock_result) = sum(&|op| op.line == Some(ExchangeLine::Stocks));
    let (etf_sales, etf_result) = sum(&|op| op.line == Some(ExchangeLine::EtfBdr));
    let (stock_day_trade_sales, _) = sum(&|op| op.asset_kind == AssetKind::StockBr && op.day_trade);
    let limit = rules.exchange.stock_exemption_limit;
    let limit_sales = stock_sales + stock_day_trade_sales;
    let stock_exempt = limit_sales <= limit && stock_result > Decimal::ZERO;
    let stock_exempt_gain = if stock_exempt {
        stock_result
    } else {
        Decimal::ZERO
    };
    let mut common = offset_loss(
        balances,
        TaxCategory::ExchangeCommon,
        stock_sales + etf_sales,
        stock_result + etf_result,
        stock_exempt_gain,
        rules.exchange.common_rate_pct,
    );
    common.lines = vec![
        LineAssessment {
            line: ExchangeLine::Stocks,
            sales_total_brl: stock_sales,
            result_brl: stock_result,
            exempt: stock_exempt,
        },
        LineAssessment {
            line: ExchangeLine::EtfBdr,
            sales_total_brl: etf_sales,
            result_brl: etf_result,
            exempt: false,
        },
    ];
    common.exemption = Some(Exemption {
        limit_brl: limit,
        sales_total_brl: limit_sales,
        applied: stock_exempt,
    });
    if stock_sales <= limit && limit_sales > limit && stock_result > Decimal::ZERO {
        push_unique(
            &mut common.review_reasons,
            ReviewReason::new(
                review::STOCK_LIMIT_DAY_TRADE,
                "As vendas comuns de ações ficaram dentro do limite de isenção, e a soma com as vendas de day trade passou dele. A plataforma soma as duas, e nenhum exemplo da Receita confirma essa leitura.",
            ),
        );
    }

    // --- day_trade and fii_fiagro ---------------------------------------------------------
    let (day_trade_sales, day_trade_result) = sum(&|op| op.category == TaxCategory::DayTrade);
    let day_trade = offset_loss(
        balances,
        TaxCategory::DayTrade,
        day_trade_sales,
        day_trade_result,
        Decimal::ZERO,
        rules.exchange.day_trade_rate_pct,
    );
    let (fii_sales, fii_result) = sum(&|op| op.category == TaxCategory::FiiFiagro);
    let mut fii = offset_loss(
        balances,
        TaxCategory::FiiFiagro,
        fii_sales,
        fii_result,
        Decimal::ZERO,
        rules.exchange.fii_rate_pct,
    );
    let both_kinds_sold = facts.first_fii_sale.is_some_and(|m| m <= month)
        && facts.first_fiagro_sale.is_some_and(|m| m <= month);
    if fii_sales > Decimal::ZERO
        && both_kinds_sold
        && let Some(item) = rules.unverified_item(UNVERIFIED_FII_FIAGRO_LOSS)
    {
        push_unique(
            &mut fii.review_reasons,
            ReviewReason::new(review::RULE_UNVERIFIED, item.text.clone())
                .referring_to(vec![item.question.clone()]),
        );
    }

    // --- crypto ---------------------------------------------------------------------------
    let crypto = assess_crypto(facts, operations, month, rules);

    // --- IRRF -----------------------------------------------------------------------------
    let exchange_tax = common.tax_brl + day_trade.tax_brl + fii.tax_brl;
    let recorded = facts
        .irrf_recorded
        .get(&month)
        .copied()
        .unwrap_or(Decimal::ZERO);
    let expected = expected_irrf(facts, operations, rules);
    let balance_before = balances.irrf;
    let available = balance_before + recorded;
    let used = available.min(exchange_tax);
    balances.irrf = available - used;
    let irrf = IrrfAssessment {
        recorded_brl: recorded,
        expected_brl: expected,
        balance_before_brl: balance_before,
        used_brl: used,
        balance_after_brl: balances.irrf,
    };

    // --- review marks ---------------------------------------------------------------------
    let mut month_reasons = Vec::new();
    if month.year > rules.verified_through {
        push_unique(
            &mut month_reasons,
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
    if expected > Decimal::ZERO && recorded.is_zero() {
        push_unique(
            &mut month_reasons,
            ReviewReason::new(
                review::IRRF_NOT_RECORDED,
                "A regra prevê imposto retido na fonte sobre as vendas do mês, e nenhum está registrado nos lançamentos. Confira a nota de corretagem: só o retido registrado abate o imposto.",
            ),
        );
    }

    let mut categories = vec![common, day_trade, fii, crypto];
    for category in &mut categories {
        category_reasons(ctx, facts, operations, month, category);
        category.needs_review = !category.review_reasons.is_empty();
    }
    let needs_review = !month_reasons.is_empty() || categories.iter().any(|c| c.needs_review);
    let crypto_tax = categories[3].tax_brl;

    MonthAssessment {
        month,
        rule_set_id: rules.id.clone(),
        categories,
        irrf,
        exchange_tax_brl: exchange_tax,
        exchange_tax_due_brl: exchange_tax - used,
        crypto_tax_due_brl: crypto_tax,
        operations: operations.clone(),
        needs_review,
        review_reasons: month_reasons,
    }
}

/// Applies the loss balance of an exchange category to the result of the month.
fn offset_loss(
    balances: &mut Balances,
    category: TaxCategory,
    sales: Decimal,
    result: Decimal,
    exempt_gain: Decimal,
    rate_pct: Decimal,
) -> CategoryAssessment {
    let before = balances
        .loss
        .get(&category)
        .copied()
        .unwrap_or(Decimal::ZERO);
    let taxable = result - exempt_gain;
    let (used, base, after) = if taxable < Decimal::ZERO {
        (Decimal::ZERO, Decimal::ZERO, before - taxable)
    } else {
        let used = before.min(taxable);
        (used, taxable - used, before - used)
    };
    balances.loss.insert(category, after);
    CategoryAssessment {
        category,
        sales_total_brl: sales,
        result_brl: result,
        exempt_gain_brl: exempt_gain,
        loss_before_brl: before,
        loss_used_brl: used,
        loss_after_brl: after,
        tax_base_brl: base,
        rate_pct,
        tax_brl: tax_on(base, rate_pct),
        lines: Vec::new(),
        exemption: None,
        reporting: None,
        needs_review: false,
        review_reasons: Vec::new(),
    }
}

/// Crypto assets under Brazilian custody: each sale is assessed alone, with no loss
/// balance, and the gains of a month with sales within the limit are exempt.
fn assess_crypto(
    facts: &Facts,
    operations: &[TaxOperation],
    month: Month,
    rules: &TaxRuleSet,
) -> CategoryAssessment {
    let crypto_ops: Vec<&TaxOperation> = operations
        .iter()
        .filter(|op| op.category == TaxCategory::Crypto)
        .collect();
    let sales: Decimal = crypto_ops.iter().map(|op| op.sale_brl).sum();
    let result: Decimal = crypto_ops.iter().map(|op| op.result_brl).sum();
    let gains: Decimal = crypto_ops
        .iter()
        .map(|op| op.result_brl.max(Decimal::ZERO))
        .sum();
    let limit = rules.crypto.exemption_limit;
    let within_limit = sales <= limit;
    let rate_pct = rules
        .crypto_first_bracket()
        .map(|b| b.rate_pct)
        .unwrap_or(Decimal::ZERO);
    let (exempt_gain, base) = if within_limit {
        (gains, Decimal::ZERO)
    } else {
        (Decimal::ZERO, gains)
    };
    let mut reasons = Vec::new();

    // Only the first bracket is calculated: a gain above it is flagged.
    let first_bracket_limit = rules.crypto_first_bracket().and_then(|b| b.up_to);
    if let (Some(bracket_limit), true) = (first_bracket_limit, base > Decimal::ZERO) {
        let window_start = Month {
            year: month.year - 1,
            month: 1,
        };
        let sold_now: BTreeSet<i64> = crypto_ops
            .iter()
            .filter(|op| op.result_brl > Decimal::ZERO)
            .map(|op| op.asset_id)
            .collect();
        let above = sold_now.iter().any(|asset_id| {
            let accumulated: Decimal = facts
                .operations
                .range(window_start..=month)
                .flat_map(|(_, ops)| ops.iter())
                .filter(|op| op.category == TaxCategory::Crypto && op.asset_id == *asset_id)
                .map(|op| op.result_brl.max(Decimal::ZERO))
                .sum();
            accumulated > bracket_limit
        });
        if above {
            reasons.push(ReviewReason::new(
                review::HIGHER_BRACKET,
                format!(
                    "O ganho somado do mesmo criptoativo passou da primeira faixa do ganho de capital. A plataforma calcula só a alíquota de {}%.",
                    rate_pct.normalize()
                ),
            ));
        }
    }

    let foreign_sales = facts
        .foreign_crypto_sales
        .get(&month)
        .copied()
        .unwrap_or(Decimal::ZERO);
    if within_limit && exempt_gain > Decimal::ZERO && sales + foreign_sales > limit {
        reasons.push(ReviewReason::new(
            review::CRYPTO_LIMIT_FOREIGN_SALES,
            "As vendas em custódia brasileira ficaram dentro do limite de isenção, e a soma com as vendas em contas no exterior passou dele. A Receita soma as vendas no Brasil e no exterior para o limite.",
        ));
    }
    if facts.crypto_rewards.contains(&month) {
        reasons.push(ReviewReason::new(
            review::REWARD_NOT_ASSESSED,
            "Há recompensa de criptoativo no mês. Ela entra no custo pelo valor de mercado e não é apurada como rendimento.",
        ));
    }
    if let Some(fees) = facts.crypto_fees_in_kind.get(&month) {
        reasons.push(review::crypto_fee_in_kind(fees.iter().copied()));
    }

    let reported = facts
        .crypto_reporting
        .get(&month)
        .copied()
        .unwrap_or(Decimal::ZERO);
    CategoryAssessment {
        category: TaxCategory::Crypto,
        sales_total_brl: sales,
        result_brl: result,
        exempt_gain_brl: exempt_gain,
        loss_before_brl: Decimal::ZERO,
        loss_used_brl: Decimal::ZERO,
        loss_after_brl: Decimal::ZERO,
        tax_base_brl: base,
        rate_pct,
        tax_brl: tax_on(base, rate_pct),
        lines: Vec::new(),
        exemption: Some(Exemption {
            limit_brl: limit,
            sales_total_brl: sales,
            applied: within_limit && exempt_gain > Decimal::ZERO,
        }),
        reporting: Some(CryptoReporting {
            operations_total_brl: reported,
            limit_brl: rules.crypto.reporting_limit,
            exceeded: reported > rules.crypto.reporting_limit,
            note: "Soma compras, vendas e recompensas em autocustódia e em corretoras estrangeiras. Transferências não têm valor no lançamento e ficam fora da soma. A declaração mensal é feita por você, no sistema da Receita.".to_string(),
        }),
        needs_review: false,
        review_reasons: reasons,
    }
}

/// IRRF the rule expects: a fraction of the common sales, waived when small, plus a share
/// of the positive day-trade result of each day and institution.
fn expected_irrf(facts: &Facts, operations: &[TaxOperation], rules: &TaxRuleSet) -> Decimal {
    let exchange = |op: &&TaxOperation| TaxCategory::EXCHANGE.contains(&op.category);
    let common_sales: Decimal = operations
        .iter()
        .filter(exchange)
        .filter(|op| !op.day_trade)
        .map(|op| op.sale_brl)
        .sum();
    let mut common =
        truncate_cents(common_sales * rules.exchange.irrf_common_rate_pct / Decimal::ONE_HUNDRED);
    if common <= rules.exchange.irrf_common_waiver {
        common = Decimal::ZERO;
    }

    let mut by_day: BTreeMap<(Date, i64), Decimal> = BTreeMap::new();
    for op in operations.iter().filter(exchange).filter(|op| op.day_trade) {
        let institution = facts.institutions.get(&op.entry_id).copied().unwrap_or(0);
        *by_day.entry((op.date, institution)).or_default() += op.result_brl;
    }
    let day_trade: Decimal = by_day
        .values()
        .filter(|result| **result > Decimal::ZERO)
        .map(|result| tax_on(*result, rules.exchange.irrf_day_trade_rate_pct))
        .sum();
    common + day_trade
}

/// Review marks that depend on the category: history, opening loss, redemptions,
/// settlement and cost adjustments.
fn category_reasons(
    ctx: &TaxContext<'_>,
    facts: &Facts,
    operations: &[TaxOperation],
    month: Month,
    assessment: &mut CategoryAssessment,
) {
    let category = assessment.category;

    if let Some(group) = KindGroup::of_category(category) {
        let incomplete: Vec<String> = facts
            .accounts_by_group
            .get(&group)
            .into_iter()
            .flatten()
            .filter_map(|id| ctx.account(*id))
            .filter(|account| {
                account
                    .history_complete_since
                    .is_none_or(|since| since > month.first_day())
            })
            .map(|account| account.name.clone())
            .collect();
        if !incomplete.is_empty() {
            push_unique(
                &mut assessment.review_reasons,
                ReviewReason::new(
                    review::INCOMPLETE_HISTORY,
                    "O histórico de lançamentos destas contas não está completo desde antes do período. O custo dos ativos e o prejuízo acumulado podem estar errados.",
                )
                .referring_to(incomplete),
            );
        }
    }

    if category.has_loss_balance() && facts.pre_rules_sales.contains(&category) {
        let informed = facts
            .carryforwards
            .get(&category)
            .is_some_and(|(start, _)| *start <= month);
        if !informed {
            push_unique(
                &mut assessment.review_reasons,
                ReviewReason::new(
                    review::LOSS_BEFORE_RULES_UNKNOWN,
                    format!(
                        "Há vendas desta categoria antes de {}, quando a apuração começa, e nenhum saldo inicial de prejuízo foi informado. A categoria parte de zero. Informe o saldo da última declaração, mesmo que seja zero.",
                        first_rules_date()
                    ),
                ),
            );
        }
    }

    if let Some(entries) = facts
        .redemptions
        .get(&month)
        .and_then(|by_category| by_category.get(&category))
    {
        push_unique(
            &mut assessment.review_reasons,
            ReviewReason::new(
                review::REDEMPTION_NOT_ASSESSED,
                "Há resgate no mês. O imposto do resgate é retido pela fonte pagadora e não entra nesta apuração.",
            )
            .referring_to(entries.clone()),
        );
    }

    if let Some(entries) = facts
        .settled_later
        .get(&month)
        .and_then(|by_category| by_category.get(&category))
    {
        push_unique(
            &mut assessment.review_reasons,
            ReviewReason::new(
                review::SETTLEMENT_NEXT_MONTH,
                "Há venda com liquidação no mês seguinte ao do pregão. A apuração usa a data do pregão, como o programa da Receita.",
            )
            .referring_to(entries.clone()),
        );
    }

    let adjusted: Vec<String> = operations
        .iter()
        .filter(|op| op.category == category)
        .filter(|op| {
            facts
                .first_adjustment
                .get(&op.asset_id)
                .is_some_and(|first| *first <= month.last_day())
        })
        .map(|op| op.asset.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if !adjusted.is_empty() {
        push_unique(
            &mut assessment.review_reasons,
            ReviewReason::new(
                review::ADJUSTMENT_IN_PERIOD,
                "Há lançamento de ajuste que muda o custo de ativo vendido no período. Confira o custo usado.",
            )
            .referring_to(adjusted),
        );
    }
}

/// One row of the derived table `tax_assessment`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssessmentRow {
    /// `AAAA-MM`, or `AAAA` for the `foreign` category.
    pub period: String,
    pub category: TaxCategory,
    pub jurisdiction: Jurisdiction,
    pub rule_set: String,
    pub sales_total: Decimal,
    pub result: Decimal,
    pub exempt_gain: Decimal,
    pub loss_used: Decimal,
    pub loss_balance: Decimal,
    pub tax_base: Decimal,
    pub tax: Decimal,
    pub needs_review: bool,
    pub review_reasons: Vec<ReviewReason>,
}

/// The rows of `tax_assessment` for the monthly categories: one per period and category
/// that has an operation, a tax or a loss balance.
pub fn assessment_rows(months: &[MonthAssessment]) -> Vec<AssessmentRow> {
    let mut rows = Vec::new();
    for month in months {
        for category in &month.categories {
            let relevant = !category.sales_total_brl.is_zero()
                || !category.result_brl.is_zero()
                || !category.tax_brl.is_zero()
                || !category.loss_before_brl.is_zero()
                || !category.loss_after_brl.is_zero();
            if !relevant {
                continue;
            }
            let mut reasons = category.review_reasons.clone();
            review::merge(&mut reasons, &month.review_reasons);
            rows.push(AssessmentRow {
                period: month.month.to_string(),
                category: category.category,
                jurisdiction: Jurisdiction::Br,
                rule_set: month.rule_set_id.clone(),
                sales_total: category.sales_total_brl,
                result: category.result_brl,
                exempt_gain: category.exempt_gain_brl,
                loss_used: category.loss_used_brl,
                loss_balance: category.loss_after_brl,
                tax_base: category.tax_base_brl,
                tax: category.tax_brl,
                needs_review: !reasons.is_empty(),
                review_reasons: reasons,
            });
        }
    }
    rows
}
