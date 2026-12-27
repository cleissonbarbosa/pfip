//! Phase 7 taxes (`fase-7-impostos.md`, section 3.2): `tax_month_get`, `tax_darf_list`,
//! `tax_payment_record`, `tax_carryforward_set`, `tax_estimate`, `tax_year_get` and
//! `tax_rules_get`, plus what the reprocessing, the DARF alerts, the overview and the
//! rebalance simulation reuse.
//!
//! Every number comes from `pfip-tax`. This module loads what the assessment reads, checks
//! the input and rounds the result for display.

use std::collections::BTreeMap;

use jiff::civil::Date;
use pfip_domain::{
    Account, AccountKind, Asset, AssetKind, Currency, EntryType, FxRate, LedgerEntry,
    ReprocessedState, TrackingMode, reprocess_ledger,
};
use pfip_tax::{
    AnnualExtras, AssessmentRow, BalanceAccountResult, CategoryAssessment, DISCLAIMER, Darf,
    DarfStatus, DeclaredValue, IrrfAssessment, LossCarryforward, Month, MonthAssessment, Period,
    ReviewReason, RoundOutput, SaleEstimate, SaleRequest, SalesEstimate, TaxCategory, TaxContext,
    TaxError, TaxOperation, TaxPayment, TaxRuleSet, TaxYearReport, annual_report,
    assess_foreign_years, assess_months, assessment_rows, balance_account_result, derive_darfs,
    estimate_sale, estimate_sales, first_rules_date, foreign_assessment_row, known_revenue_codes,
    parse_year, tax_of_revenue_code, tax_rule_sets, tax_rules_for, tax_rules_for_month,
};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::alerts::reconcile_darf_alerts;
use crate::audit::AuditEffect;
use crate::capabilities::common::{
    DomainMaps, EvaluatedPortfolio, evaluate_as_of, load_br_calendar, load_domain_maps,
};
use crate::capability::{Capability, Level, Toolset, WriteOutcome};
use crate::context::{CallOptions, Ctx};
use crate::error::AppError;
use crate::ports::{
    NewTaxCarryforward, NewTaxPayment, StoreRead, StoreWrite, TaxCarryforwardRecord,
    TaxPaymentRecord,
};

/// Most operations `tax_month_get` lists. The count is always the full one.
pub const MAX_MONTH_OPERATIONS: usize = 200;
/// What every balance-tracked trading account carries in the annual report.
const BALANCE_ACCOUNT_NOTE: &str = "Resultado declarado: a variação do saldo no ano, menos os depósitos líquidos. A plataforma não apura o imposto desta conta: ele depende dos documentos da instituição.";
/// How far ahead `tax_estimate` accepts a sale date, in days.
const MAX_ESTIMATE_DAYS_AHEAD: i32 = 366;

// ============================================================================
// What an assessment reads
// ============================================================================

/// The tax records the assessment reads besides the ledger.
pub(crate) struct TaxInputs {
    pub carryforwards: Vec<LossCarryforward>,
    pub payments: Vec<TaxPayment>,
    pub fx_rates: Vec<FxRate>,
}

fn stored_invalid(what: &str) -> AppError {
    AppError::internal(
        "tax-stored-invalid",
        format!("Registro de imposto inválido no armazenamento: {what}."),
    )
}

impl TaxInputs {
    pub fn load(store: &dyn StoreRead) -> Result<Self, AppError> {
        let carryforwards = store
            .list_tax_carryforwards(false)?
            .into_iter()
            .map(|record| {
                Ok(LossCarryforward {
                    category: record.category,
                    period: Period::parse(&record.period)
                        .ok_or_else(|| stored_invalid("período do saldo de prejuízo"))?,
                    loss: record.loss,
                })
            })
            .collect::<Result<Vec<_>, AppError>>()?;
        let payments = store
            .list_tax_payments(false)?
            .into_iter()
            .map(|record| {
                Ok(TaxPayment {
                    id: record.id,
                    period: Month::parse(&record.period)
                        .ok_or_else(|| stored_invalid("período do pagamento"))?,
                    tax: tax_of_revenue_code(&record.revenue_code)
                        .ok_or_else(|| stored_invalid("código de receita do pagamento"))?,
                    revenue_code: record.revenue_code,
                    amount: record.amount,
                    paid_on: record.paid_on,
                })
            })
            .collect::<Result<Vec<_>, AppError>>()?;
        Ok(Self {
            carryforwards,
            payments,
            fx_rates: store.list_all_fx_rates()?,
        })
    }

    fn ctx<'a>(
        &'a self,
        entries: &'a [LedgerEntry],
        accounts: &'a BTreeMap<i64, Account>,
        assets: &'a BTreeMap<i64, Asset>,
        state: &'a ReprocessedState,
    ) -> TaxContext<'a> {
        TaxContext {
            entries,
            accounts,
            assets,
            gains: &state.realized_gains,
            carryforwards: &self.carryforwards,
            payments: &self.payments,
            fx_rates: &self.fx_rates,
        }
    }
}

/// Everything an assessment reads, loaded once.
pub(crate) struct TaxBase {
    pub maps: DomainMaps,
    pub entries: Vec<LedgerEntry>,
    pub state: ReprocessedState,
    pub inputs: TaxInputs,
}

impl TaxBase {
    pub fn load(store: &dyn StoreRead) -> Result<Self, AppError> {
        let maps = load_domain_maps(store)?;
        let entries = store.list_all_active_entries()?;
        let state = reprocess_ledger(&entries, &maps.accounts, &maps.assets, None)?;
        Ok(Self {
            maps,
            entries,
            state,
            inputs: TaxInputs::load(store)?,
        })
    }

    pub fn ctx(&self) -> TaxContext<'_> {
        self.inputs.ctx(
            &self.entries,
            &self.maps.accounts,
            &self.maps.assets,
            &self.state,
        )
    }
}

fn first_month() -> Month {
    Month::of(first_rules_date())
}

fn rules_unavailable(period: impl ToString) -> AppError {
    TaxError::RulesUnavailable {
        period: period.to_string(),
        first: first_rules_date(),
    }
    .into()
}

fn parse_month_arg(field: &str, raw: &str) -> Result<Month, AppError> {
    Month::parse(raw.trim()).ok_or_else(|| {
        AppError::validation(
            field,
            format!("Mês inválido: '{raw}'."),
            "Use o formato AAAA-MM, como 2026-03.",
        )
    })
}

/// The last month that has ended on `today`, when the rules already cover it.
fn last_closed_month(today: Date) -> Result<Option<Month>, AppError> {
    let last_day = today.first_of_month().yesterday().map_err(|err| {
        AppError::internal(
            "tax-previous-month",
            format!("Falha ao calcular o mês anterior: {err}"),
        )
    })?;
    let month = Month::of(last_day);
    Ok((month >= first_month()).then_some(month))
}

// ============================================================================
// Derived table
// ============================================================================

/// The rows of the derived table `tax_assessment`: every period up to the last entry.
fn tax_assessment_rows(ctx: &TaxContext<'_>) -> Result<Vec<AssessmentRow>, AppError> {
    let Some(last) = ctx.entries.iter().map(|e| e.date).max() else {
        return Ok(Vec::new());
    };
    if last < first_rules_date() {
        return Ok(Vec::new());
    }
    let months = assess_months(ctx, Month::of(last))?;
    let mut rows = assessment_rows(&months);
    for year in assess_foreign_years(ctx, last.year())? {
        rows.extend(foreign_assessment_row(&year));
    }
    // (period, category) is unique: each category belongs to one jurisdiction.
    rows.sort_by(|a, b| (&a.period, a.category.as_str()).cmp(&(&b.period, b.category.as_str())));
    Ok(rows)
}

/// Rebuilds `tax_assessment` from a ledger already reprocessed. Called with `position`,
/// `holding` and `lot` at every reprocessing.
pub fn rebuild_tax_assessments(
    store: &mut dyn StoreWrite,
    entries: &[LedgerEntry],
    accounts: &BTreeMap<i64, Account>,
    assets: &BTreeMap<i64, Asset>,
    state: &ReprocessedState,
) -> Result<usize, AppError> {
    let inputs = TaxInputs::load(store)?;
    let rows = tax_assessment_rows(&inputs.ctx(entries, accounts, assets, state))?;
    store.replace_tax_assessments(&rows)?;
    Ok(rows.len())
}

/// Rebuilds `tax_assessment` from the stored ledger. Returns the number of rows.
pub fn refresh_tax_assessments(store: &mut dyn StoreWrite) -> Result<usize, AppError> {
    let base = TaxBase::load(store)?;
    let rows = tax_assessment_rows(&base.ctx())?;
    store.replace_tax_assessments(&rows)?;
    Ok(rows.len())
}

// ============================================================================
// DARFs
// ============================================================================

/// The assessed months through `through`, with their DARFs as of `today`.
fn months_and_darfs(
    store: &dyn StoreRead,
    base: &TaxBase,
    through: Month,
    today: Date,
) -> Result<(Vec<MonthAssessment>, Vec<Darf>), AppError> {
    let ctx = base.ctx();
    let months = assess_months(&ctx, through)?;
    let calendar = load_br_calendar(store, first_rules_date().year(), through.year + 1)?;
    let darfs = derive_darfs(&ctx, &months, &calendar, today);
    Ok((months, darfs))
}

/// The DARFs of the months that have ended, as of `today`, oldest first. The month in
/// progress has no DARF yet: its assessment is partial.
pub fn closed_darfs(store: &dyn StoreRead, today: Date) -> Result<Vec<Darf>, AppError> {
    let Some(through) = last_closed_month(today)? else {
        return Ok(Vec::new());
    };
    let base = TaxBase::load(store)?;
    Ok(months_and_darfs(store, &base, through, today)?.1)
}

/// A DARF the person still has to pay.
pub fn is_open_darf(darf: &Darf) -> bool {
    darf.status == DarfStatus::Due && darf.balance_brl > Decimal::ZERO
}

/// How many DARFs are to pay, for `overview_get.pending.darfs_due`.
pub fn darfs_due_count(store: &dyn StoreRead, today: Date) -> Result<usize, AppError> {
    Ok(closed_darfs(store, today)?
        .iter()
        .filter(|d| is_open_darf(d))
        .count())
}

// ============================================================================
// tax_month_get
// ============================================================================

/// Entrada de `tax_month_get`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TaxMonthGetInput {
    /// Mês de apuração (`AAAA-MM`), de 2024-01 até o mês corrente.
    pub month: String,
}

/// O conjunto de regras usado numa apuração.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RuleSetRef {
    pub id: String,
    #[schemars(with = "String")]
    pub valid_from: Date,
    /// Último dia de vigência. Nulo no conjunto em vigor.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub valid_to: Option<Date>,
    /// Data em que os valores foram conferidos nas fontes oficiais.
    #[schemars(with = "String")]
    pub verified_on: Date,
    /// Último ano-calendário para o qual o conjunto foi conferido.
    pub verified_through: i16,
}

impl RuleSetRef {
    fn of(rules: &TaxRuleSet) -> Self {
        Self {
            id: rules.id.clone(),
            valid_from: rules.valid_from,
            valid_to: rules.valid_to,
            verified_on: rules.verified_on,
            verified_through: rules.verified_through,
        }
    }
}

/// As operações de um mês.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TaxOperations {
    /// Total de operações do mês.
    pub count: usize,
    /// Verdadeiro quando `items` não traz todas (o limite é 200).
    pub truncated: bool,
    pub items: Vec<TaxOperation>,
}

/// Saída de `tax_month_get`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TaxMonthGetOutput {
    #[schemars(with = "String")]
    pub month: Month,
    /// Falso enquanto o mês não terminou: a apuração é parcial e ainda não há DARF.
    pub closed: bool,
    pub rule_set: RuleSetRef,
    /// Uma linha por categoria: operações comuns, day trade, FIIs e Fiagros, criptoativos.
    pub categories: Vec<CategoryAssessment>,
    pub irrf: IrrfAssessment,
    /// Imposto da bolsa no mês, antes do IRRF.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub exchange_tax_brl: Decimal,
    /// Imposto da bolsa no mês, depois do IRRF.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub exchange_tax_due_brl: Decimal,
    /// Imposto de criptoativos no mês.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub crypto_tax_due_brl: Decimal,
    /// Os DARFs do mês, com o que veio acumulado de meses anteriores.
    pub darfs: Vec<Darf>,
    pub operations: TaxOperations,
    pub needs_review: bool,
    pub review_reasons: Vec<ReviewReason>,
    pub disclaimer: String,
}

pub struct TaxMonthGet;

impl Capability for TaxMonthGet {
    const NAME: &'static str = "tax_month_get";
    const TITLE: &'static str = "Apuração de imposto do mês";
    const DESCRIPTION: &'static str = "Apura o imposto de um mês a partir dos lançamentos: por categoria (operações comuns de ações, ETFs e BDRs; day trade; FIIs e Fiagros; criptoativos em custódia brasileira), o total vendido, o resultado, o ganho isento, o prejuízo compensado, a base, a alíquota e o imposto; o IRRF registrado e o esperado; os DARFs do mês; e as operações. Tudo o que depende de regra não confirmada ou de dado ausente sai com `needs_review` e o motivo. É apuração de apoio: confira com as notas de corretagem antes de pagar. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Tax;
    const PHASE: u8 = 7;

    type Input = TaxMonthGetInput;
    type Output = TaxMonthGetOutput;

    fn run_read(
        ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let today = ctx.clock.today_sao_paulo();
        let month = parse_month_arg("month", &input.month)?;
        if month < first_month() {
            return Err(rules_unavailable(month));
        }
        let current = Month::of(today);
        if month > current {
            return Err(AppError::validation(
                "month",
                format!("O mês {month} ainda não começou."),
                format!(
                    "Peça um mês até {current}. Para simular uma venda futura, use `tax_estimate`."
                ),
            ));
        }
        let rules = tax_rules_for_month(month).ok_or_else(|| rules_unavailable(month))?;

        let base = TaxBase::load(store)?;
        let (months, darfs) = months_and_darfs(store, &base, month, today)?;
        let assessment = months
            .into_iter()
            .next_back()
            .ok_or_else(|| rules_unavailable(month))?
            .rounded();
        let closed = month < current;
        let darfs: Vec<Darf> = if closed {
            darfs
                .into_iter()
                .filter(|d| d.period == month)
                .map(RoundOutput::rounded)
                .collect()
        } else {
            Vec::new()
        };

        let count = assessment.operations.len();
        let mut items = assessment.operations;
        items.truncate(MAX_MONTH_OPERATIONS);
        Ok(TaxMonthGetOutput {
            month,
            closed,
            rule_set: RuleSetRef::of(rules),
            categories: assessment.categories,
            irrf: assessment.irrf,
            exchange_tax_brl: assessment.exchange_tax_brl,
            exchange_tax_due_brl: assessment.exchange_tax_due_brl,
            crypto_tax_due_brl: assessment.crypto_tax_due_brl,
            darfs,
            operations: TaxOperations {
                count,
                truncated: count > items.len(),
                items,
            },
            needs_review: assessment.needs_review,
            review_reasons: assessment.review_reasons,
            disclaimer: DISCLAIMER.to_string(),
        })
    }
}

// ============================================================================
// tax_darf_list
// ============================================================================

/// Entrada de `tax_darf_list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TaxDarfListInput {
    /// Ano de apuração. Sem ele, o ano corrente e tudo o que ainda está a pagar.
    #[serde(default)]
    pub year: Option<i16>,
    /// Filtra pela situação: `due` (a pagar), `paid` (pago) ou `waived` (abaixo do mínimo,
    /// acumulado para o mês seguinte).
    #[serde(default)]
    pub status: Option<DarfStatus>,
}

/// Totais de `tax_darf_list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DarfTotals {
    /// Soma do que falta pagar nos DARFs listados.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub due_brl: Decimal,
    /// Soma do que foi pago nos DARFs listados.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub paid_brl: Decimal,
}

/// Saída de `tax_darf_list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TaxDarfListOutput {
    /// Data de referência das situações e dos vencimentos.
    #[schemars(with = "String")]
    pub as_of: Date,
    pub items: Vec<Darf>,
    pub totals: DarfTotals,
    pub disclaimer: String,
}

pub struct TaxDarfList;

impl Capability for TaxDarfList {
    const NAME: &'static str = "tax_darf_list";
    const TITLE: &'static str = "DARFs apurados";
    const DESCRIPTION: &'static str = "Lista os DARFs dos meses já terminados, derivados da apuração: período, tributo, código de receita, imposto do período, valor acumulado de meses abaixo do mínimo, total, pago, saldo, vencimento e situação (`due`, `paid` ou `waived`), com os pagamentos registrados. Sem `year`, traz o ano corrente e tudo o que ainda está a pagar. A plataforma não emite DARF nem calcula multa e juros de atraso. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Tax;
    const PHASE: u8 = 7;

    type Input = TaxDarfListInput;
    type Output = TaxDarfListOutput;

    fn run_read(
        ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let today = ctx.clock.today_sao_paulo();
        if let Some(year) = input.year
            && year < first_rules_date().year()
        {
            return Err(rules_unavailable(format!("{year:04}")));
        }
        let items: Vec<Darf> = closed_darfs(store, today)?
            .into_iter()
            .filter(|d| match input.year {
                Some(year) => d.period.year == year,
                None => d.period.year == today.year() || d.status == DarfStatus::Due,
            })
            .filter(|d| input.status.is_none_or(|status| d.status == status))
            .collect();
        let totals = DarfTotals {
            due_brl: pfip_domain::round_output_2(
                items
                    .iter()
                    .filter(|d| d.status == DarfStatus::Due)
                    .map(|d| d.balance_brl)
                    .sum(),
            ),
            paid_brl: pfip_domain::round_output_2(items.iter().map(|d| d.paid_brl).sum()),
        };
        Ok(TaxDarfListOutput {
            as_of: today,
            items: items.rounded(),
            totals,
            disclaimer: DISCLAIMER.to_string(),
        })
    }
}

// ============================================================================
// tax_payment_record
// ============================================================================

/// Entrada de `tax_payment_record`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TaxPaymentRecordInput {
    /// Período de apuração pago (`AAAA-MM`).
    pub period: String,
    /// Código de receita do DARF, como `6015`.
    pub revenue_code: String,
    /// Principal pago, em reais, como texto decimal. Multa e juros vão à parte.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub amount: Decimal,
    /// Data do pagamento (`AAAA-MM-DD`).
    #[schemars(with = "String")]
    pub paid_on: Date,
    /// Multa paga junto, em reais.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub fine: Option<Decimal>,
    /// Juros pagos junto, em reais.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub interest: Option<Decimal>,
    /// Comprovante registrado em `document_register`.
    #[serde(default)]
    pub document_id: Option<i64>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Saída de `tax_payment_record`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TaxPaymentRecordOutput {
    pub payment: TaxPaymentRecord,
    /// O DARF do período depois do pagamento. Nulo quando o mês ainda não terminou.
    #[serde(default)]
    pub darf: Option<Darf>,
    pub dry_run: bool,
    #[serde(default)]
    pub audit_id: Option<i64>,
}

fn non_negative(field: &str, value: Option<Decimal>) -> Result<Option<Decimal>, AppError> {
    match value {
        Some(v) if v.is_sign_negative() && !v.is_zero() => Err(AppError::validation(
            field,
            format!("O valor de `{field}` não pode ser negativo."),
            "Informe um valor maior ou igual a zero, ou omita o campo.",
        )),
        other => Ok(other),
    }
}

fn clean_notes(notes: Option<String>) -> Option<String> {
    notes
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
}

pub struct TaxPaymentRecordCap;

impl Capability for TaxPaymentRecordCap {
    const NAME: &'static str = "tax_payment_record";
    const TITLE: &'static str = "Registrar pagamento de DARF";
    const DESCRIPTION: &'static str = "Registra um pagamento de DARF que a pessoa fez: período de apuração, código de receita, principal, data e, quando houve, multa, juros e o comprovante guardado em `document_register`. O principal abate o DARF do período; o alerta do DARF fecha quando ele fica pago. Recusa código de receita desconhecido, data futura e valor que não seja positivo. A plataforma não paga nem emite DARF: só guarda o que foi pago. Auditado e desfeito por `audit_undo`.";
    const LEVEL: Level = Level::Reversible;
    const TOOLSET: Toolset = Toolset::Tax;
    const PHASE: u8 = 7;
    const HTTP: bool = false;

    type Input = TaxPaymentRecordInput;
    type Output = TaxPaymentRecordOutput;

    fn call_options(input: &Self::Input) -> CallOptions {
        CallOptions {
            dry_run: input.dry_run,
            idempotency_key: input.idempotency_key.clone(),
            ..CallOptions::default()
        }
    }

    fn set_write_meta(output: &mut Self::Output, dry_run: bool, audit_id: Option<i64>) {
        output.dry_run = dry_run;
        output.audit_id = audit_id;
    }

    fn run_write(
        ctx: &Ctx,
        store: &mut dyn StoreWrite,
        input: Self::Input,
    ) -> Result<WriteOutcome<Self::Output>, AppError> {
        let today = ctx.clock.today_sao_paulo();
        let period = parse_month_arg("period", &input.period)?;
        if period < first_month() {
            return Err(rules_unavailable(period));
        }
        if period > Month::of(today) {
            return Err(AppError::validation(
                "period",
                format!("O período {period} ainda não começou."),
                "Informe o mês de apuração que o DARF pagou.",
            ));
        }
        let revenue_code = input.revenue_code.trim().to_string();
        let Some(tax) = tax_of_revenue_code(&revenue_code) else {
            return Err(AppError::validation(
                "revenue_code",
                format!("Código de receita desconhecido: '{revenue_code}'."),
                format!(
                    "Use um dos códigos que a plataforma apura: {}.",
                    known_revenue_codes().join(", ")
                ),
            ));
        };
        if input.amount <= Decimal::ZERO {
            return Err(AppError::validation(
                "amount",
                "O valor pago deve ser maior que zero.",
                "Informe o principal do DARF, em reais, como texto decimal.",
            ));
        }
        let fine = non_negative("fine", input.fine)?;
        let interest = non_negative("interest", input.interest)?;
        if input.paid_on > today {
            return Err(AppError::validation(
                "paid_on",
                format!("A data do pagamento ({}) está no futuro.", input.paid_on),
                "Registre o pagamento depois de feito.",
            ));
        }
        if let Some(document_id) = input.document_id
            && store.get_document(document_id)?.is_none()
        {
            return Err(AppError::not_found(
                format!("Documento {document_id} não encontrado."),
                Vec::new(),
            ));
        }

        let now = ctx.clock.now_utc_iso();
        let payment = store.insert_tax_payment(&NewTaxPayment {
            period: period.to_string(),
            revenue_code,
            amount: input.amount,
            fine,
            interest,
            paid_on: input.paid_on,
            document_id: input.document_id,
            notes: clean_notes(input.notes),
            created_by: ctx.actor.as_str().to_string(),
            created_at: now.clone(),
        })?;
        reconcile_darf_alerts(store, today, &now)?;
        let darf = closed_darfs(store, today)?
            .into_iter()
            .find(|d| d.period == period && d.tax == tax)
            .map(RoundOutput::rounded);

        Ok(WriteOutcome::new(
            TaxPaymentRecordOutput {
                payment: payment.clone(),
                darf,
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            AuditEffect::TaxPaymentRecord { payment },
        ))
    }
}

// ============================================================================
// tax_carryforward_set
// ============================================================================

/// Entrada de `tax_carryforward_set`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TaxCarryforwardSetInput {
    /// Categoria do saldo: `exchange_common`, `day_trade`, `fii_fiagro` ou `foreign`.
    pub category: TaxCategory,
    /// Primeiro período em que o saldo vale: `AAAA-MM`, ou `AAAA` na categoria `foreign`.
    pub period: String,
    /// Prejuízo a compensar no início do período, em reais, como texto decimal. Zero diz
    /// que não havia prejuízo.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub loss: Decimal,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Saída de `tax_carryforward_set`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TaxCarryforwardSetOutput {
    pub carryforward: TaxCarryforwardRecord,
    /// O saldo que este substituiu, quando havia.
    #[serde(default)]
    pub replaced: Option<TaxCarryforwardRecord>,
    pub dry_run: bool,
    #[serde(default)]
    pub audit_id: Option<i64>,
}

/// Checks the period of a loss balance and returns it in canonical text.
fn carryforward_period(category: TaxCategory, raw: &str, today: Date) -> Result<String, AppError> {
    if category.is_annual() {
        let year = parse_year(raw.trim()).ok_or_else(|| {
            AppError::validation(
                "period",
                format!("Ano inválido: '{raw}'."),
                "Na categoria `foreign`, use o ano, como 2025.",
            )
        })?;
        if year < first_rules_date().year() {
            return Err(rules_unavailable(format!("{year:04}")));
        }
        if year > today.year() {
            return Err(AppError::validation(
                "period",
                format!("O ano {year} ainda não começou."),
                "Informe o primeiro ano em que o saldo vale.",
            ));
        }
        return Ok(Period::Year(year).to_string());
    }
    let month = parse_month_arg("period", raw)?;
    if month < first_month() {
        return Err(rules_unavailable(month));
    }
    if month > Month::of(today) {
        return Err(AppError::validation(
            "period",
            format!("O período {month} ainda não começou."),
            "Informe o primeiro mês em que o saldo vale.",
        ));
    }
    Ok(month.to_string())
}

pub struct TaxCarryforwardSet;

impl Capability for TaxCarryforwardSet {
    const NAME: &'static str = "tax_carryforward_set";
    const TITLE: &'static str = "Informar saldo de prejuízo a compensar";
    const DESCRIPTION: &'static str = "Informa o prejuízo a compensar que uma categoria tinha no início de um período, para quem não tem o histórico registrado desde a primeira venda: `exchange_common`, `day_trade` e `fii_fiagro` por mês (`AAAA-MM`), `foreign` por ano (`AAAA`). A apuração parte desse saldo e ignora o que veio antes na categoria. Um saldo novo substitui o anterior; zero diz que não havia prejuízo. Criptoativos não têm saldo de prejuízo. Auditado e desfeito por `audit_undo`.";
    const LEVEL: Level = Level::Reversible;
    const TOOLSET: Toolset = Toolset::Tax;
    const PHASE: u8 = 7;
    const HTTP: bool = false;

    type Input = TaxCarryforwardSetInput;
    type Output = TaxCarryforwardSetOutput;

    fn call_options(input: &Self::Input) -> CallOptions {
        CallOptions {
            dry_run: input.dry_run,
            idempotency_key: input.idempotency_key.clone(),
            ..CallOptions::default()
        }
    }

    fn set_write_meta(output: &mut Self::Output, dry_run: bool, audit_id: Option<i64>) {
        output.dry_run = dry_run;
        output.audit_id = audit_id;
    }

    fn run_write(
        ctx: &Ctx,
        store: &mut dyn StoreWrite,
        input: Self::Input,
    ) -> Result<WriteOutcome<Self::Output>, AppError> {
        let today = ctx.clock.today_sao_paulo();
        if !input.category.has_loss_balance() {
            return Err(AppError::validation(
                "category",
                format!(
                    "A categoria `{}` não tem saldo de prejuízo a compensar.",
                    input.category.as_str()
                ),
                "Use `exchange_common`, `day_trade`, `fii_fiagro` ou `foreign`.",
            ));
        }
        let period = carryforward_period(input.category, &input.period, today)?;
        if input.loss.is_sign_negative() && !input.loss.is_zero() {
            return Err(AppError::validation(
                "loss",
                "O prejuízo a compensar não pode ser negativo.",
                "Informe o valor do prejuízo como número positivo, ou zero.",
            ));
        }

        let now = ctx.clock.now_utc_iso();
        let replaced = store
            .list_tax_carryforwards(false)?
            .into_iter()
            .find(|c| c.category == input.category);
        if let Some(previous) = &replaced {
            store.void_tax_carryforward(previous.id, &now)?;
        }
        let carryforward = store.insert_tax_carryforward(&NewTaxCarryforward {
            category: input.category,
            period,
            loss: input.loss,
            notes: clean_notes(input.notes),
            created_by: ctx.actor.as_str().to_string(),
            created_at: now.clone(),
        })?;
        refresh_tax_assessments(store)?;
        reconcile_darf_alerts(store, today, &now)?;

        Ok(WriteOutcome::new(
            TaxCarryforwardSetOutput {
                carryforward: carryforward.clone(),
                replaced: replaced.clone(),
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            AuditEffect::TaxCarryforwardSet {
                created: carryforward,
                replaced,
            },
        ))
    }
}

// ============================================================================
// tax_estimate
// ============================================================================

/// Entrada de `tax_estimate`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TaxEstimateInput {
    /// Ativo a vender.
    pub asset_id: i64,
    /// Conta de onde vender. Sem ela, a conta com a maior posição do ativo.
    #[serde(default)]
    pub account_id: Option<i64>,
    /// Quantidade a vender, como texto decimal. Informe `quantity` ou `amount`.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub quantity: Option<Decimal>,
    /// Valor a vender, em reais, como texto decimal. Informe `quantity` ou `amount`.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub amount: Option<Decimal>,
    /// Preço unitário, na moeda do ativo. Sem ele, o da última avaliação da posição.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub unit_price: Option<Decimal>,
    /// Data da venda (`AAAA-MM-DD`), de hoje a um ano à frente. Sem ela, hoje.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub date: Option<Date>,
}

/// Saída de `tax_estimate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TaxEstimateOutput {
    /// Sempre verdadeiro: o número é uma estimativa, não uma apuração.
    pub estimate: bool,
    /// Data da venda simulada.
    #[schemars(with = "String")]
    pub date: Date,
    /// Símbolo do ativo, ou o nome quando ele não tem símbolo.
    pub asset: String,
    pub asset_kind: AssetKind,
    pub account: String,
    /// Preço unitário usado, na moeda do ativo.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub unit_price: Decimal,
    /// `input` quando o preço veio na chamada, `last_valuation` quando veio da última
    /// avaliação da posição.
    pub price_source: String,
    /// Taxa de câmbio usada (PTAX de venda), quando o ativo não é em reais.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub fx_rate: Option<Decimal>,
    /// O regime, o ganho, o imposto e o efeito no limite de isenção.
    #[serde(flatten)]
    pub result: SaleEstimate,
    pub disclaimer: String,
}

/// The latest PTAX sell rate of `currency` on or before `on`.
pub(crate) fn fx_sell_rate(rates: &[FxRate], currency: &Currency, on: Date) -> Option<Decimal> {
    rates
        .iter()
        .filter(|r| &r.currency == currency && r.date <= on)
        .max_by_key(|r| r.date)
        .map(|r| r.sell)
}

/// Unit price of a position in the currency of the asset, from its latest evaluation.
fn valuation_unit_price(
    evaluated: &EvaluatedPortfolio,
    account_id: i64,
    asset_id: i64,
) -> Option<Decimal> {
    evaluated
        .evaluations
        .iter()
        .find(|e| e.account_id == account_id && e.asset_id == asset_id)
        .and_then(|e| {
            let quantity = e.quantity.value();
            let value = e.value.as_ref()?;
            (quantity > Decimal::ZERO).then(|| value.amount / quantity)
        })
}

pub struct TaxEstimate;

impl Capability for TaxEstimate {
    const NAME: &'static str = "tax_estimate";
    const TITLE: &'static str = "Estimar imposto de uma venda";
    const DESCRIPTION: &'static str = "Estima o imposto de uma venda antes de fazê-la: recebe o ativo e uma quantidade ou um valor, com conta, preço e data opcionais. Em bolsa, criptoativos e exterior, a estimativa é a diferença entre a apuração do período com a venda e sem ela, e por isso inclui a perda da isenção do mês e o uso do prejuízo a compensar. Em renda fixa, usa a alíquota do prazo de cada compra. Diz o regime (`monthly`, `annual`, `withheld`, `exempt` ou `not_estimated`), o ganho, o imposto, a alíquota efetiva e o efeito no limite de isenção. É estimativa, sempre com `estimate: true`. Simulação pura: não altera dados nem gera ordens.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Tax;
    const PHASE: u8 = 7;
    const HTTP: bool = false;

    type Input = TaxEstimateInput;
    type Output = TaxEstimateOutput;

    fn run_read(
        ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let today = ctx.clock.today_sao_paulo();
        let date = input.date.unwrap_or(today);
        let last_date = today
            .checked_add(jiff::Span::new().days(MAX_ESTIMATE_DAYS_AHEAD))
            .map_err(|err| AppError::internal("tax-estimate-date", err.to_string()))?;
        if date < today || date > last_date {
            return Err(AppError::validation(
                "date",
                format!("A data da venda ({date}) deve ficar entre {today} e {last_date}."),
                "Omita `date` para estimar a venda de hoje.",
            ));
        }

        let base = TaxBase::load(store)?;
        let asset = base.maps.assets.get(&input.asset_id).ok_or_else(|| {
            AppError::not_found(
                format!("Ativo {} não encontrado.", input.asset_id),
                Vec::new(),
            )
        })?;
        let account_id = match input.account_id {
            Some(id) => {
                if !base.maps.accounts.contains_key(&id) {
                    return Err(AppError::not_found(
                        format!("Conta {id} não encontrada."),
                        Vec::new(),
                    ));
                }
                id
            }
            None => base
                .state
                .positions
                .iter()
                .filter(|p| p.asset_id == asset.id && p.quantity.value() > Decimal::ZERO)
                .max_by(|a, b| {
                    (a.quantity.value(), b.account_id).cmp(&(b.quantity.value(), a.account_id))
                })
                .map(|p| p.account_id)
                .ok_or_else(|| {
                    AppError::insufficient_position(
                        format!("Não há posição de {} para vender.", asset.name),
                        "Confira o ativo com `position_list`.",
                    )
                })?,
        };
        let account = &base.maps.accounts[&account_id];
        let position = base
            .state
            .position(account_id, asset.id)
            .map(|p| p.quantity.value())
            .unwrap_or(Decimal::ZERO);

        let (unit_price, price_source) = match input.unit_price {
            Some(price) if price <= Decimal::ZERO => {
                return Err(AppError::validation(
                    "unit_price",
                    "O preço unitário deve ser maior que zero.",
                    "Informe o preço na moeda do ativo, ou omita o campo.",
                ));
            }
            Some(price) => (price, "input"),
            None => {
                let evaluated = evaluate_as_of(store, today)?;
                let price =
                    valuation_unit_price(&evaluated, account_id, asset.id).ok_or_else(|| {
                        AppError::stale_data(
                            format!(
                                "Não há cotação nem valor de {} para estimar o preço.",
                                asset.name
                            ),
                            "Informe `unit_price`, ou atualize as cotações com `price_refresh`.",
                        )
                    })?;
                (price, "last_valuation")
            }
        };
        let fx_rate = if asset.currency.is_brl() {
            None
        } else {
            Some(
                fx_sell_rate(&base.inputs.fx_rates, &asset.currency, date).ok_or_else(|| {
                    AppError::stale_data(
                        format!(
                            "Não há taxa PTAX de {} até {date}.",
                            asset.currency.as_str()
                        ),
                        "Atualize o câmbio com `price_refresh`.",
                    )
                })?,
            )
        };

        let quantity = match (input.quantity, input.amount) {
            (Some(quantity), None) => quantity,
            (None, Some(amount)) => {
                (amount / (unit_price * fx_rate.unwrap_or(Decimal::ONE))).round_dp(8)
            }
            _ => {
                return Err(AppError::validation(
                    "quantity",
                    "Informe a quantidade ou o valor a vender, um dos dois.",
                    "Use `quantity` (quantidade) ou `amount` (valor em reais).",
                ));
            }
        };
        if quantity.is_sign_negative() && !quantity.is_zero() {
            return Err(AppError::validation(
                "quantity",
                "A quantidade a vender não pode ser negativa.",
                "Informe um valor maior ou igual a zero.",
            ));
        }
        if quantity > position {
            return Err(AppError::insufficient_position(
                format!(
                    "A venda de {quantity} passa da posição de {position} de {} na conta {}.",
                    asset.name, account.name
                ),
                "Reduza a quantidade ou o valor, ou escolha outra conta com `account_id`.",
            ));
        }

        let tax_ctx = base.ctx();
        let result = estimate_sale(
            &tax_ctx,
            &SaleRequest {
                asset_id: asset.id,
                account_id,
                quantity,
                unit_price,
                fx_rate,
                date,
            },
        )?
        .rounded();
        Ok(TaxEstimateOutput {
            estimate: true,
            date,
            asset: tax_ctx.asset_label(asset.id),
            asset_kind: asset.kind,
            account: account.name.clone(),
            unit_price,
            price_source: price_source.to_string(),
            fx_rate,
            result,
            disclaimer: DISCLAIMER.to_string(),
        })
    }
}

/// Estimates a set of simulated sales together, for the rebalance simulation.
pub(crate) fn estimate_simulated_sales(
    base: &TaxBase,
    sales: &[SaleRequest],
) -> Result<SalesEstimate, AppError> {
    Ok(estimate_sales(&base.ctx(), sales)?.rounded())
}

// ============================================================================
// tax_year_get
// ============================================================================

/// Entrada de `tax_year_get`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TaxYearGetInput {
    /// Ano-calendário, de 2024 até o ano corrente.
    pub year: i16,
}

/// Saída de `tax_year_get`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TaxYearGetOutput {
    /// Falso enquanto o ano não terminou: os blocos são parciais.
    pub closed: bool,
    /// Os blocos do relatório anual.
    #[serde(flatten)]
    pub report: TaxYearReport,
    pub disclaimer: String,
}

/// Value in reais of each evaluated position, by account and asset.
fn values_by_position(evaluated: &EvaluatedPortfolio) -> BTreeMap<(i64, i64), Decimal> {
    evaluated
        .evaluations
        .iter()
        .filter_map(|e| Some(((e.account_id, e.asset_id), e.value_brl?)))
        .collect()
}

/// An amount of an entry in reais, by the rate recorded on it.
fn entry_amount_brl(entry: &LedgerEntry) -> Decimal {
    entry.net_amount.abs() * entry.fx_rate.unwrap_or(Decimal::ONE)
}

/// What the annual report takes from outside the ledger: cash balances, pension accounts
/// and the declared result of the balance-tracked trading accounts.
fn annual_extras(
    store: &dyn StoreRead,
    base: &TaxBase,
    year: i16,
    today: Date,
) -> Result<AnnualExtras, AppError> {
    let invalid = |err: jiff::Error| AppError::internal("tax-year-date", err.to_string());
    let year_start = Date::new(year, 1, 1).map_err(invalid)?;
    let year_end = Date::new(year, 12, 31).map_err(invalid)?;
    let previous_end = Date::new(year - 1, 12, 31).map_err(invalid)?;
    let start = evaluate_as_of(store, previous_end)?;
    let end = evaluate_as_of(store, year_end.min(today))?;
    let start_values = values_by_position(&start);
    let end_values = values_by_position(&end);

    let mut keys: Vec<(i64, i64)> = start_values
        .keys()
        .chain(end_values.keys())
        .copied()
        .collect();
    keys.sort_unstable();
    keys.dedup();

    let mut declared = Vec::new();
    for (account_id, asset_id) in &keys {
        let Some(asset) = base.maps.assets.get(asset_id) else {
            continue;
        };
        if asset.kind != AssetKind::Cash {
            continue;
        }
        declared.push(DeclaredValue {
            account_id: *account_id,
            asset_id: *asset_id,
            kind: asset.kind,
            asset: asset.name.clone(),
            value_start_brl: start_values.get(&(*account_id, *asset_id)).copied(),
            value_end_brl: end_values.get(&(*account_id, *asset_id)).copied(),
        });
    }

    let mut pension_accounts = Vec::new();
    let mut balance_accounts = Vec::new();
    for account in base.maps.accounts.values() {
        if account.tracking_mode != TrackingMode::Balance {
            continue;
        }
        match account.kind {
            AccountKind::Pension => pension_accounts.push(account.id),
            AccountKind::Trading => {
                let Some(asset_id) = account.synthetic_asset_id else {
                    continue;
                };
                let entries: Vec<&LedgerEntry> = base
                    .entries
                    .iter()
                    .filter(|e| e.account_id == account.id)
                    .collect();
                let net_deposits: Decimal = entries
                    .iter()
                    .filter(|e| e.date >= year_start && e.date <= year_end)
                    .map(|e| match e.entry_type {
                        EntryType::OpeningPosition | EntryType::Deposit => entry_amount_brl(e),
                        EntryType::Withdrawal => -entry_amount_brl(e),
                        _ => Decimal::ZERO,
                    })
                    .sum();
                // An account opened during the year starts from zero.
                let opened_before = entries.iter().any(|e| e.date <= previous_end);
                let value_start = start_values
                    .get(&(account.id, asset_id))
                    .copied()
                    .or_else(|| (!opened_before).then_some(Decimal::ZERO));
                let value_end = end_values.get(&(account.id, asset_id)).copied();
                if value_start.is_none() && value_end.is_none() && net_deposits.is_zero() {
                    continue;
                }
                balance_accounts.push(BalanceAccountResult {
                    account_id: account.id,
                    account: account.name.clone(),
                    value_start_brl: value_start,
                    value_end_brl: value_end,
                    net_deposits_brl: net_deposits,
                    declared_result_brl: value_start
                        .zip(value_end)
                        .map(|(start, end)| balance_account_result(start, end, net_deposits)),
                    needs_review: true,
                    note: BALANCE_ACCOUNT_NOTE.to_string(),
                });
            }
            _ => {}
        }
    }

    Ok(AnnualExtras {
        institutions: base
            .maps
            .institutions
            .iter()
            .map(|(id, institution)| (*id, institution.name.clone()))
            .collect(),
        declared,
        pension_accounts,
        balance_accounts,
    })
}

pub struct TaxYearGet;

impl Capability for TaxYearGet {
    const NAME: &'static str = "tax_year_get";
    const TITLE: &'static str = "Relatório anual de imposto";
    const DESCRIPTION: &'static str = "Monta os blocos que a pessoa compara com os informes de rendimentos antes da declaração anual: Bens e Direitos (grupo, código, quantidade e custo em 31 de dezembro do ano e do ano anterior), rendimentos isentos, tributação exclusiva, renda variável mês a mês, criptoativos mês a mês, exterior, prejuízos a compensar, IRRF não usado, conferência das retenções, come-cotas, contas de saldo e os componentes do imposto mínimo. O que depende de regra não confirmada ou de código não conferido sai com `needs_review` e o motivo. A plataforma não entrega declaração. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Tax;
    const PHASE: u8 = 7;

    type Input = TaxYearGetInput;
    type Output = TaxYearGetOutput;

    fn run_read(
        ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let today = ctx.clock.today_sao_paulo();
        let year = input.year;
        if year < first_rules_date().year() {
            return Err(rules_unavailable(format!("{year:04}")));
        }
        if year > today.year() {
            return Err(AppError::validation(
                "year",
                format!("O ano {year} ainda não começou."),
                format!("Peça um ano até {}.", today.year()),
            ));
        }
        let base = TaxBase::load(store)?;
        let extras = annual_extras(store, &base, year, today)?;
        let calendar = load_br_calendar(store, first_rules_date().year(), year + 1)?;
        let report = annual_report(&base.ctx(), year, &calendar, today, &extras)?.rounded();
        Ok(TaxYearGetOutput {
            closed: year < today.year(),
            report,
            disclaimer: DISCLAIMER.to_string(),
        })
    }
}

// ============================================================================
// tax_rules_get
// ============================================================================

/// Entrada de `tax_rules_get`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TaxRulesGetInput {
    /// Data de referência (`AAAA-MM-DD`). Sem ela, hoje.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub date: Option<Date>,
}

/// Saída de `tax_rules_get`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TaxRulesGetOutput {
    #[schemars(with = "String")]
    pub date: Date,
    /// O conjunto em vigor na data, com alíquotas, limites, códigos e fontes.
    pub rule_set: TaxRuleSet,
    /// Verdadeiro quando a data passa do último ano conferido: os valores podem ter mudado.
    pub rules_not_reverified: bool,
    /// Todos os conjuntos, do mais antigo ao mais novo.
    pub rule_sets: Vec<RuleSetRef>,
    pub disclaimer: String,
}

pub struct TaxRulesGet;

impl Capability for TaxRulesGet {
    const NAME: &'static str = "tax_rules_get";
    const TITLE: &'static str = "Regras de imposto em vigor";
    const DESCRIPTION: &'static str = "Devolve o conjunto de regras de imposto em vigor numa data: alíquotas, limites de isenção, códigos de receita, tabela regressiva da renda fixa, códigos de Bens e Direitos, a data em que cada conjunto foi conferido nas fontes oficiais, as fontes e os pontos sem confirmação, que saem \"a conferir\" nas apurações. Use para explicar de onde vem um número. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Tax;
    const PHASE: u8 = 7;
    const HTTP: bool = false;

    type Input = TaxRulesGetInput;
    type Output = TaxRulesGetOutput;

    fn run_read(
        ctx: &Ctx,
        _store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let date = input.date.unwrap_or_else(|| ctx.clock.today_sao_paulo());
        let rules = tax_rules_for(date).ok_or_else(|| rules_unavailable(date))?;
        Ok(TaxRulesGetOutput {
            date,
            rule_set: rules.clone(),
            rules_not_reverified: date.year() > rules.verified_through,
            rule_sets: tax_rule_sets().iter().map(RuleSetRef::of).collect(),
            disclaimer: DISCLAIMER.to_string(),
        })
    }
}
