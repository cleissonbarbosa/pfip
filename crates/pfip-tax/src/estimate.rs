//! Tax estimate of sales that did not happen (`fase-7-impostos.md`, section 2.12).
//!
//! For the assets assessed by month or by year, the estimate is the difference between
//! the assessment of the period with the sale and without it, so that losing an exemption
//! or using a loss balance enters the number. Fixed income is taxed at source, lot by lot,
//! by the rate of its term.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use jiff::civil::Date;
use pfip_domain::{
    Account, Asset, AssetKind, DomainError, EntrySource, EntryType, Jurisdiction, LedgerEntry,
    RealizedGain, TrackingMode, reprocess_ledger,
};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::category::{TaxCategory, classify_sale, is_crypto_kind, is_regressive_fixed_income};
use crate::context::{TaxContext, TaxError, truncate_cents};
use crate::foreign::{ForeignYearAssessment, assess_foreign_years};
use crate::monthly::{MonthAssessment, assess_months};
use crate::period::Month;
use crate::review::{self, ReviewReason};
use crate::rules::{first_rules_date, tax_rules_for};

/// A sale to estimate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaleRequest {
    pub asset_id: i64,
    pub account_id: i64,
    pub quantity: Decimal,
    /// Price in the currency of the account.
    pub unit_price: Decimal,
    /// PTAX sell rate of the day, for an account in a foreign currency.
    pub fx_rate: Option<Decimal>,
    pub date: Date,
}

/// How the sale would be taxed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EstimateRegime {
    /// Apuração mensal, com DARF.
    Monthly,
    /// Apuração anual, na declaração.
    Annual,
    /// Imposto retido na fonte pela instituição.
    Withheld,
    /// Isento.
    Exempt,
    /// A plataforma não estima o imposto deste ativo.
    NotEstimated,
}

/// Effect of the sale on the monthly exemption limit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MonthEffect {
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub limit_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub sales_before_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub sales_after_brl: Decimal,
    /// A venda leva o mês para cima do limite, e o ganho do mês deixa de ser isento.
    pub exemption_lost: bool,
}

/// The estimate of one sale.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SaleEstimate {
    pub asset_id: i64,
    pub account_id: i64,
    #[serde(default)]
    pub category: Option<TaxCategory>,
    pub regime: EstimateRegime,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub quantity: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub sale_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub cost_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub gain_brl: Decimal,
    /// Imposto que a venda acrescenta ao período.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub tax_brl: Decimal,
    /// Imposto sobre o ganho desta venda, em %. Zero quando não há ganho.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub effective_rate_pct: Decimal,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub month_effect: Option<MonthEffect>,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub loss_used_brl: Decimal,
    pub notes: Vec<String>,
    pub needs_review: bool,
    pub review_reasons: Vec<ReviewReason>,
}

/// One sale of a joint estimate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SalesEstimateItem {
    /// Estimativa da venda sozinha.
    pub estimate: SaleEstimate,
    /// Parte do imposto do conjunto atribuída a esta venda.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub apportioned_tax_brl: Decimal,
}

/// The estimate of several sales together.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SalesEstimate {
    /// Imposto que o conjunto das vendas acrescenta.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub total_tax_brl: Decimal,
    /// Uma por venda pedida, na mesma ordem.
    pub items: Vec<SalesEstimateItem>,
    /// Alguma venda ficou sem estimativa: o total é parcial.
    pub partial: bool,
}

/// What a request resolves to before any simulation.
struct Resolved<'a> {
    request: &'a SaleRequest,
    asset: &'a Asset,
    account: &'a Account,
    regime: EstimateRegime,
    category: Option<TaxCategory>,
}

fn not_estimated_reason(kind: AssetKind, account: &Account) -> Option<&'static str> {
    if account.tracking_mode == TrackingMode::Balance {
        return Some(
            "Conta acompanhada por saldo: a plataforma não tem as operações para estimar o imposto.",
        );
    }
    match kind {
        AssetKind::EtfFixedIncomeBr => Some(
            "ETF de renda fixa: o imposto é retido na fonte por regra própria do fundo, que a plataforma não estima.",
        ),
        AssetKind::Fund => Some(
            "Fundo de investimento: o imposto é retido pelo administrador e depende do tipo do fundo, que a plataforma não conhece.",
        ),
        AssetKind::Pension => {
            Some("Previdência: o imposto depende do plano e do regime de tributação escolhido.")
        }
        AssetKind::Fgts => Some("FGTS: o saque não é uma venda."),
        AssetKind::TradingBalance => {
            Some("Conta de negociação acompanhada por saldo: sem operações para estimar.")
        }
        AssetKind::RealEstate | AssetKind::Vehicle => Some(
            "Bens pessoais: o ganho de capital na venda de bens não é estimado pela plataforma.",
        ),
        AssetKind::Cash => Some("Saldo em conta não é vendido."),
        _ => None,
    }
}

fn resolve<'a>(ctx: &TaxContext<'a>, request: &'a SaleRequest) -> Result<Resolved<'a>, TaxError> {
    let asset = ctx.asset(request.asset_id).ok_or_else(|| {
        DomainError::validation(
            "asset_id",
            format!("O ativo {} não existe.", request.asset_id),
            "Consulte os ativos com asset_search.",
        )
    })?;
    let account = ctx.account(request.account_id).ok_or_else(|| {
        DomainError::validation(
            "account_id",
            format!("A conta {} não existe.", request.account_id),
            "Consulte as contas com account_list.",
        )
    })?;
    if request.quantity < Decimal::ZERO || request.unit_price < Decimal::ZERO {
        return Err(DomainError::validation(
            "quantity",
            "Quantidade e preço da venda simulada não podem ser negativos.",
            "Informe valores positivos.",
        )
        .into());
    }
    let (regime, category) = if not_estimated_reason(asset.kind, account).is_some() {
        (EstimateRegime::NotEstimated, None)
    } else if account.jurisdiction == Jurisdiction::Foreign {
        (EstimateRegime::Annual, Some(TaxCategory::Foreign))
    } else if is_regressive_fixed_income(asset.kind) {
        (EstimateRegime::Withheld, None)
    } else if asset.kind == AssetKind::ExemptBond {
        (EstimateRegime::Exempt, None)
    } else if let Some((category, _)) = classify_sale(asset.kind, Jurisdiction::Br, false) {
        (EstimateRegime::Monthly, Some(category))
    } else {
        (EstimateRegime::NotEstimated, None)
    };
    Ok(Resolved {
        request,
        asset,
        account,
        regime,
        category,
    })
}

/// The ledger with the simulated sales added, reprocessed.
struct Simulation {
    entries: Vec<LedgerEntry>,
    gains: Vec<RealizedGain>,
    /// Entry id of each simulated sale, in the order they were given.
    ids: Vec<i64>,
}

fn simulate(ctx: &TaxContext<'_>, sales: &[&Resolved<'_>]) -> Result<Simulation, TaxError> {
    let mut entries: Vec<LedgerEntry> = ctx.entries.to_vec();
    let first_id = entries.iter().map(|e| e.id).max().unwrap_or(0) + 1;
    let mut ids = Vec::new();
    for (position, sale) in sales.iter().enumerate() {
        let next_id = first_id + position as i64;
        let request = sale.request;
        let foreign_currency = !sale.account.currency.is_brl();
        if foreign_currency && request.fx_rate.is_none() {
            return Err(DomainError::validation(
                "fx_rate",
                format!(
                    "A conta {} é em {} e a venda simulada não tem taxa de câmbio.",
                    sale.account.name, sale.account.currency
                ),
                "Atualize as taxas de câmbio com price_refresh.",
            )
            .into());
        }
        let gross = request.quantity * request.unit_price;
        entries.push(LedgerEntry {
            id: next_id,
            account_id: request.account_id,
            date: request.date,
            settlement_date: None,
            // After every real entry of the day, in the order given.
            sequence: 1_000_000 + position as i64,
            entry_type: EntryType::Sell,
            asset_id: Some(request.asset_id),
            quantity: Some(request.quantity),
            unit_price: Some(request.unit_price),
            gross_amount: Some(gross),
            fees: None,
            tax_withheld: None,
            net_amount: gross,
            currency: sale.account.currency.clone(),
            fx_rate: if foreign_currency {
                request.fx_rate
            } else {
                None
            },
            counterpart_account_id: None,
            related_entry_id: None,
            external_id: None,
            fingerprint: format!("tax-estimate-{next_id}"),
            source: EntrySource::Manual,
            notes: None,
            created_by: "tax_estimate".to_string(),
            created_at: String::new(),
            voided_at: None,
            voided_by: None,
            void_reason: None,
        });
        ids.push(next_id);
    }
    let state = reprocess_ledger(&entries, ctx.accounts, ctx.assets, None)?;
    Ok(Simulation {
        entries,
        gains: state.realized_gains,
        ids,
    })
}

/// Monthly and annual assessments of a ledger, as far as the sales need them.
struct Assessed {
    months: BTreeMap<Month, MonthAssessment>,
    years: BTreeMap<i16, ForeignYearAssessment>,
}

fn assess(
    ctx: &TaxContext<'_>,
    months: &BTreeSet<Month>,
    years: &BTreeSet<i16>,
) -> Result<Assessed, TaxError> {
    let mut assessed = Assessed {
        months: BTreeMap::new(),
        years: BTreeMap::new(),
    };
    if let Some(last) = months.last() {
        for month in assess_months(ctx, *last)? {
            if months.contains(&month.month) {
                assessed.months.insert(month.month, month);
            }
        }
    }
    if let Some(last) = years.last() {
        for year in assess_foreign_years(ctx, *last)? {
            if years.contains(&year.year) {
                assessed.years.insert(year.year, year);
            }
        }
    }
    Ok(assessed)
}

impl Assessed {
    /// Tax of the monthly and annual assessments, before the IRRF.
    fn tax(&self) -> Decimal {
        let monthly: Decimal = self
            .months
            .values()
            .map(|m| m.exchange_tax_brl + m.crypto_tax_due_brl)
            .sum();
        let annual: Decimal = self.years.values().map(|y| y.tax_brl).sum();
        monthly + annual
    }

    fn loss_used(&self) -> Decimal {
        let monthly: Decimal = self
            .months
            .values()
            .flat_map(|m| m.categories.iter())
            .map(|c| c.loss_used_brl)
            .sum();
        let annual: Decimal = self.years.values().map(|y| y.loss_used_brl).sum();
        monthly + annual
    }
}

fn periods(sales: &[&Resolved<'_>]) -> (BTreeSet<Month>, BTreeSet<i16>) {
    let mut months = BTreeSet::new();
    let mut years = BTreeSet::new();
    for sale in sales {
        match sale.regime {
            EstimateRegime::Monthly => {
                months.insert(Month::of(sale.request.date));
            }
            EstimateRegime::Annual => {
                years.insert(sale.request.date.year());
            }
            _ => {}
        }
    }
    (months, years)
}

fn effective_rate(tax: Decimal, gain: Decimal) -> Decimal {
    if gain > Decimal::ZERO {
        (tax * Decimal::ONE_HUNDRED / gain).round_dp(2)
    } else {
        Decimal::ZERO
    }
}

/// Tax withheld at source on the simulated sale of a fixed-income asset: the gain of each
/// lot, oldest first, at the rate of its term. Returns the tax and the notes.
fn withheld_tax(
    ctx: &TaxContext<'_>,
    simulation: &Simulation,
    entry_id: i64,
    sale: &Resolved<'_>,
) -> Result<(Decimal, Vec<String>), TaxError> {
    let date = sale.request.date;
    let rules = tax_rules_for(date).ok_or_else(|| TaxError::RulesUnavailable {
        period: date.to_string(),
        first: first_rules_date(),
    })?;
    let Some(gain) = simulation.gains.iter().find(|g| g.entry_id == entry_id) else {
        return Ok((Decimal::ZERO, Vec::new()));
    };
    let mut notes = Vec::new();
    // (purchase date, quantity, gain) of each part of the sale.
    let mut parts: Vec<(Date, Decimal)> = Vec::new();
    if !gain.lots.is_empty() && !gain.quantity.is_zero() {
        let proceeds = gain.sale_amount_brl - gain.fees_brl;
        for lot in &gain.lots {
            parts.push((
                lot.date,
                proceeds * lot.quantity / gain.quantity - lot.cost_brl,
            ));
        }
    } else if !gain.quantity.is_zero() {
        // Average-cost asset: the purchases in order give the term, and the gain of each
        // unit is the one of the average price.
        let unit_gain = gain.amount_brl / gain.quantity;
        for (purchased, quantity) in purchases_consumed(ctx, simulation, entry_id, sale.asset.id) {
            parts.push((purchased, unit_gain * quantity));
        }
        notes.push(
            "O ganho usa o preço médio da plataforma, e a alíquota, o prazo de cada compra, da mais antiga para a mais nova.".to_string(),
        );
    }
    let mut tax = Decimal::ZERO;
    let mut short_term = false;
    for (purchased, part_gain) in parts {
        let days = i64::from(purchased.until(date).map(|s| s.get_days()).unwrap_or(0));
        short_term |= days < rules.fixed_income_iof_days;
        tax +=
            part_gain.max(Decimal::ZERO) * rules.fixed_income_rate_pct(days) / Decimal::ONE_HUNDRED;
    }
    if short_term {
        notes.push(format!(
            "Resgate com menos de {} dias também paga IOF, que não entra nesta estimativa.",
            rules.fixed_income_iof_days
        ));
    }
    notes.push("O imposto é retido na fonte pela instituição no resgate.".to_string());
    Ok((truncate_cents(tax), notes))
}

/// For an average-cost asset, the purchases the simulated sale consumes, oldest first:
/// `(purchase date, quantity)`.
fn purchases_consumed(
    ctx: &TaxContext<'_>,
    simulation: &Simulation,
    entry_id: i64,
    asset_id: i64,
) -> Vec<(Date, Decimal)> {
    let mut ordered: Vec<&LedgerEntry> = simulation
        .entries
        .iter()
        .filter(|e| e.voided_at.is_none() && e.asset_id == Some(asset_id))
        .filter(|e| ctx.ledger_account(e.account_id, Jurisdiction::Br).is_some())
        .collect();
    ordered.sort_by_key(|e| (e.date, e.sequence, e.related_entry_id.is_some(), e.id));

    let mut queue: VecDeque<(Date, Decimal)> = VecDeque::new();
    let consume = |queue: &mut VecDeque<(Date, Decimal)>, mut quantity: Decimal| {
        let mut taken = Vec::new();
        while quantity > Decimal::ZERO {
            let Some((purchased, available)) = queue.front_mut() else {
                break;
            };
            let part = quantity.min(*available);
            taken.push((*purchased, part));
            *available -= part;
            quantity -= part;
            if available.is_zero() {
                queue.pop_front();
            }
        }
        taken
    };
    for entry in ordered {
        let quantity = entry.quantity.unwrap_or(Decimal::ZERO);
        match entry.entry_type {
            EntryType::OpeningPosition
            | EntryType::Buy
            | EntryType::Subscription
            | EntryType::BonusShares => queue.push_back((entry.date, quantity)),
            EntryType::Sell | EntryType::Redemption => {
                let taken = consume(&mut queue, quantity);
                if entry.id == entry_id {
                    return taken;
                }
            }
            _ => {}
        }
    }
    Vec::new()
}

/// Builds the estimate of one sale from a simulation that contains it.
fn build_estimate(
    ctx: &TaxContext<'_>,
    sale: &Resolved<'_>,
    simulation: Option<(&Simulation, i64)>,
    base: &Assessed,
    with: &Assessed,
) -> Result<SaleEstimate, TaxError> {
    let request = sale.request;
    let mut estimate = SaleEstimate {
        asset_id: request.asset_id,
        account_id: request.account_id,
        category: sale.category,
        regime: sale.regime,
        quantity: request.quantity,
        sale_brl: Decimal::ZERO,
        cost_brl: Decimal::ZERO,
        gain_brl: Decimal::ZERO,
        tax_brl: Decimal::ZERO,
        effective_rate_pct: Decimal::ZERO,
        month_effect: None,
        loss_used_brl: Decimal::ZERO,
        notes: Vec::new(),
        needs_review: false,
        review_reasons: Vec::new(),
    };

    let Some((simulation, entry_id)) = simulation else {
        // Not simulated: no estimate for the asset, or nothing to sell.
        if let Some(reason) = not_estimated_reason(sale.asset.kind, sale.account) {
            let rate = if sale.account.currency.is_brl() {
                Decimal::ONE
            } else {
                request.fx_rate.unwrap_or(Decimal::ONE)
            };
            estimate.sale_brl = request.quantity * request.unit_price * rate;
            estimate.notes.push(reason.to_string());
        }
        return Ok(estimate);
    };

    let parts: Vec<&RealizedGain> = simulation
        .gains
        .iter()
        .filter(|g| g.entry_id == entry_id)
        .collect();
    estimate.sale_brl = parts.iter().map(|g| g.sale_amount_brl).sum();
    estimate.cost_brl = parts.iter().map(|g| g.cost_brl).sum();
    estimate.gain_brl = parts.iter().map(|g| g.amount_brl).sum();

    match sale.regime {
        EstimateRegime::Monthly | EstimateRegime::Annual => {
            estimate.tax_brl = (with.tax() - base.tax()).max(Decimal::ZERO);
            estimate.loss_used_brl = (with.loss_used() - base.loss_used()).max(Decimal::ZERO);
            if parts.iter().any(|g| g.day_trade) {
                estimate.notes.push(
                    "Parte da venda casa com compra do mesmo ativo no mesmo dia e é apurada como day trade.".to_string(),
                );
                if parts.iter().all(|g| g.day_trade)
                    && estimate.category == Some(TaxCategory::ExchangeCommon)
                {
                    estimate.category = Some(TaxCategory::DayTrade);
                }
            }
            if sale.regime == EstimateRegime::Monthly {
                let month = Month::of(request.date);
                let category = estimate.category.unwrap_or(TaxCategory::ExchangeCommon);
                let has_limit =
                    sale.asset.kind == AssetKind::StockBr || is_crypto_kind(sale.asset.kind);
                let limit_category = if is_crypto_kind(sale.asset.kind) {
                    TaxCategory::Crypto
                } else {
                    TaxCategory::ExchangeCommon
                };
                if let (Some(before), Some(after)) =
                    (base.months.get(&month), with.months.get(&month))
                {
                    if has_limit {
                        let before_limit = before.category(limit_category).exemption.as_ref();
                        let after_limit = after.category(limit_category).exemption.as_ref();
                        if let (Some(b), Some(a)) = (before_limit, after_limit) {
                            estimate.month_effect = Some(MonthEffect {
                                limit_brl: a.limit_brl,
                                sales_before_brl: b.sales_total_brl,
                                sales_after_brl: a.sales_total_brl,
                                exemption_lost: b.sales_total_brl <= b.limit_brl
                                    && a.sales_total_brl > a.limit_brl,
                            });
                        }
                    }
                    estimate.review_reasons = after.category(category).review_reasons.clone();
                    review::merge(&mut estimate.review_reasons, &after.review_reasons);
                }
                estimate.notes.push(
                    "O imposto é pago por DARF até o último dia útil do mês seguinte ao da venda."
                        .to_string(),
                );
            } else if let Some(year) = with.years.get(&request.date.year()) {
                estimate.review_reasons = year.review_reasons.clone();
                estimate.notes.push(
                    "O imposto do exterior é apurado no ano e pago na declaração.".to_string(),
                );
            }
        }
        EstimateRegime::Withheld => {
            let (tax, notes) = withheld_tax(ctx, simulation, entry_id, sale)?;
            estimate.tax_brl = tax;
            estimate.notes = notes;
        }
        EstimateRegime::Exempt => {
            estimate
                .notes
                .push("Título isento de imposto de renda para a pessoa física.".to_string());
        }
        EstimateRegime::NotEstimated => {}
    }
    estimate.effective_rate_pct = effective_rate(estimate.tax_brl, estimate.gain_brl);
    estimate.needs_review = !estimate.review_reasons.is_empty();
    Ok(estimate)
}

/// Estimates the tax of one sale.
pub fn estimate_sale(
    ctx: &TaxContext<'_>,
    request: &SaleRequest,
) -> Result<SaleEstimate, TaxError> {
    let sale = resolve(ctx, request)?;
    let empty = Assessed {
        months: BTreeMap::new(),
        years: BTreeMap::new(),
    };
    if sale.regime == EstimateRegime::NotEstimated || request.quantity.is_zero() {
        return build_estimate(ctx, &sale, None, &empty, &empty);
    }
    let sales = [&sale];
    let simulation = simulate(ctx, &sales)?;
    let (months, years) = periods(&sales);
    let base = assess(ctx, &months, &years)?;
    let simulated_ctx = TaxContext {
        entries: &simulation.entries,
        gains: &simulation.gains,
        ..*ctx
    };
    let with = assess(&simulated_ctx, &months, &years)?;
    build_estimate(
        ctx,
        &sale,
        Some((&simulation, simulation.ids[0])),
        &base,
        &with,
    )
}

/// Estimates several sales together. The total is the difference with all of them; each
/// sale also gets its own estimate, alone, and a share of the total.
pub fn estimate_sales(
    ctx: &TaxContext<'_>,
    requests: &[SaleRequest],
) -> Result<SalesEstimate, TaxError> {
    let resolved: Vec<Resolved<'_>> = requests
        .iter()
        .map(|request| resolve(ctx, request))
        .collect::<Result<_, _>>()?;
    let mut alone = Vec::with_capacity(requests.len());
    for request in requests {
        alone.push(estimate_sale(ctx, request)?);
    }
    let partial = resolved
        .iter()
        .any(|sale| sale.regime == EstimateRegime::NotEstimated);

    let simulated: Vec<&Resolved<'_>> = resolved
        .iter()
        .filter(|sale| {
            sale.regime != EstimateRegime::NotEstimated && !sale.request.quantity.is_zero()
        })
        .collect();
    let mut total = Decimal::ZERO;
    if !simulated.is_empty() {
        let simulation = simulate(ctx, &simulated)?;
        let (months, years) = periods(&simulated);
        let base = assess(ctx, &months, &years)?;
        let simulated_ctx = TaxContext {
            entries: &simulation.entries,
            gains: &simulation.gains,
            ..*ctx
        };
        let with = assess(&simulated_ctx, &months, &years)?;
        total = (with.tax() - base.tax()).max(Decimal::ZERO);
        for (sale, entry_id) in simulated.iter().zip(&simulation.ids) {
            if sale.regime == EstimateRegime::Withheld {
                total += withheld_tax(ctx, &simulation, *entry_id, sale)?.0;
            }
        }
    }

    // Each sale's share of the total: by its tax alone, or by sale value when no sale pays
    // tax alone and the set does.
    let estimable = |estimate: &SaleEstimate| {
        matches!(
            estimate.regime,
            EstimateRegime::Monthly | EstimateRegime::Annual | EstimateRegime::Withheld
        )
    };
    let tax_alone: Decimal = alone
        .iter()
        .filter(|e| estimable(e))
        .map(|e| e.tax_brl)
        .sum();
    let weight = |estimate: &SaleEstimate| -> Decimal {
        if !estimable(estimate) {
            Decimal::ZERO
        } else if tax_alone > Decimal::ZERO {
            estimate.tax_brl
        } else {
            estimate.sale_brl
        }
    };
    let weights: Decimal = alone.iter().map(weight).sum();
    let last_weighted = alone.iter().rposition(|e| weight(e) > Decimal::ZERO);
    let mut assigned = Decimal::ZERO;
    let mut items = Vec::with_capacity(alone.len());
    for (position, estimate) in alone.into_iter().enumerate() {
        let share = if weights.is_zero() || weight(&estimate).is_zero() {
            Decimal::ZERO
        } else if Some(position) == last_weighted {
            // The last one takes what is left, so the shares add up to the total.
            total - assigned
        } else {
            truncate_cents(total * weight(&estimate) / weights)
        };
        assigned += share;
        items.push(SalesEstimateItem {
            estimate,
            apportioned_tax_brl: share,
        });
    }
    Ok(SalesEstimate {
        total_tax_brl: total,
        items,
        partial,
    })
}
