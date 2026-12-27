use pfip_domain::{
    CashflowMonthInput, CashflowMonthMetrics, CashflowSummaryMetrics,
    compute_cashflow_month_metrics, compute_cashflow_summary, compute_monthly_ledger_flows,
    validate_cashflow_month,
};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::audit::AuditEffect;
use crate::capability::{Capability, Level, Toolset, WriteOutcome};
use crate::context::{CallOptions, Ctx};
use crate::error::AppError;
use crate::ports::{CashflowMonthRecord, StoreRead, StoreWrite, UpsertCashflowMonth};

// ============================================================================
// Shared View Types (exact Phase 3 Section 2 JSON contracts)
// ============================================================================

/// Registro mensal de fluxo de caixa enriquecido com poupança, aporte líquido e renda passiva.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CashflowMonthView {
    /// Mês de referência no formato `AAAA-MM`.
    pub month: String,
    /// Receita total líquida do mês em BRL.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub income: Decimal,
    /// Despesa total do mês em BRL.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub expenses: Decimal,
    /// Parcela extraordinária da receita do mês em BRL.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub extraordinary_income: Decimal,
    /// Parcela extraordinária da despesa do mês em BRL.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub extraordinary_expenses: Decimal,
    /// Poupança do mês (`income - expenses`) em BRL.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub savings: Decimal,
    /// Taxa de poupança (`savings / income * 100`), ou nula quando `income == 0`.
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub savings_rate_pct: Option<Decimal>,
    /// Aporte líquido do mês calculado deterministicamente a partir dos lançamentos em BRL.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub net_contribution: Decimal,
    /// Diferença entre poupança e aporte líquido (`savings - net_contribution`) em BRL.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub difference: Decimal,
    /// Renda passiva (proventos) do mês calculada a partir dos lançamentos em BRL.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub passive_income: Decimal,
    /// Observação opcional registrada pelo usuário.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    /// Instante UTC da última atualização (`AAAA-MM-DDTHH:MM:SSZ`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
}

/// Resumo das médias dos últimos 12 meses registrados de fluxo de caixa e cobertura de despesa.
pub type CashflowSummaryView = CashflowSummaryMetrics;

fn build_month_view(
    metrics: &CashflowMonthMetrics,
    updated_at: Option<String>,
) -> CashflowMonthView {
    CashflowMonthView {
        month: metrics.month.clone(),
        income: metrics.income,
        expenses: metrics.expenses,
        extraordinary_income: metrics.extraordinary_income,
        extraordinary_expenses: metrics.extraordinary_expenses,
        savings: metrics.savings,
        savings_rate_pct: metrics.savings_rate_pct,
        net_contribution: metrics.net_contribution,
        difference: metrics.difference,
        passive_income: metrics.passive_income,
        notes: metrics.notes.clone(),
        updated_at,
    }
}

fn record_to_domain_input(rec: &CashflowMonthRecord) -> CashflowMonthInput {
    CashflowMonthInput {
        month: rec.month.clone(),
        income: rec.income,
        expenses: rec.expenses,
        extraordinary_income: rec.extraordinary_income,
        extraordinary_expenses: rec.extraordinary_expenses,
        notes: rec.notes.clone(),
    }
}

fn validate_optional_year_month(
    field: &str,
    raw: Option<&str>,
) -> Result<Option<String>, AppError> {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let probe = CashflowMonthInput {
        month: s.to_string(),
        income: Decimal::ZERO,
        expenses: Decimal::ZERO,
        extraordinary_income: Decimal::ZERO,
        extraordinary_expenses: Decimal::ZERO,
        notes: None,
    };
    if validate_cashflow_month(&probe).is_err() {
        return Err(AppError::validation(
            field,
            format!("Mês inválido em `{field}`: '{s}'."),
            "Use o formato AAAA-MM com mês entre 01 e 12 (ex.: `2026-12`).",
        ));
    }
    Ok(Some(s.to_string()))
}

// ============================================================================
// 1. cashflow_record
// ============================================================================

/// Entrada para registrar ou atualizar receita e despesa mensais.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CashflowRecordInput {
    /// Mês de referência no formato `AAAA-MM` (ex.: `2026-12`).
    pub month: String,
    /// Receita total líquida do mês em BRL.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub income: Decimal,
    /// Despesa total do mês em BRL.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub expenses: Decimal,
    /// Parcela extraordinária da receita do mês em BRL (opcional; padrão `"0"`).
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub extraordinary_income: Option<Decimal>,
    /// Parcela extraordinária da despesa do mês em BRL (opcional; padrão `"0"`).
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub extraordinary_expenses: Option<Decimal>,
    /// Observação opcional sobre gastos atípicos ou receitas extraordinárias.
    #[serde(default)]
    pub notes: Option<String>,
    /// Quando verdadeiro, valida e simula sem gravar no banco.
    #[serde(default)]
    pub dry_run: bool,
    /// Chave de idempotência opcional (válida por 7 dias).
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Resultado do registro ou atualização do fluxo de caixa de um mês.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CashflowRecordOutput {
    /// Registro mensal salvo com poupança, taxa de poupança, aporte líquido e renda passiva.
    pub month: CashflowMonthView,
    /// Verdadeiro quando o mês foi criado pela primeira vez; falso quando atualizado.
    pub created: bool,
    /// Indica se a execução ocorreu em modo de simulação (`dry_run`).
    pub dry_run: bool,
    /// Identificador do registro na trilha de auditoria (nulo em `dry_run`).
    #[serde(default)]
    pub audit_id: Option<i64>,
}

pub struct CashflowRecord;

impl Capability for CashflowRecord {
    const NAME: &'static str = "cashflow_record";
    const TITLE: &'static str = "Registrar fluxo de caixa mensal";
    const DESCRIPTION: &'static str = "Registra ou atualiza a receita e a despesa totais de um mês (`AAAA-MM`), com separação opcional de valores extraordinários. Aporte líquido e renda passiva são calculados automaticamente a partir dos lançamentos. Suporta `dry_run`, `idempotency_key` e desfazer via `audit_undo`.";
    const LEVEL: Level = Level::Reversible;
    const TOOLSET: Toolset = Toolset::Allocation;
    const PHASE: u8 = 3;
    const HTTP: bool = true;

    type Input = CashflowRecordInput;
    type Output = CashflowRecordOutput;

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
        let month = input.month.trim().to_string();
        let extraordinary_income = input.extraordinary_income.unwrap_or(Decimal::ZERO);
        let extraordinary_expenses = input.extraordinary_expenses.unwrap_or(Decimal::ZERO);
        let notes = input
            .notes
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        let domain_input = CashflowMonthInput {
            month: month.clone(),
            income: input.income,
            expenses: input.expenses,
            extraordinary_income,
            extraordinary_expenses,
            notes: notes.clone(),
        };
        validate_cashflow_month(&domain_input)?;

        let before = store.get_cashflow_month(&month)?;
        let created = before.is_none();

        let saved = store.upsert_cashflow_month(&UpsertCashflowMonth {
            month,
            income: input.income,
            expenses: input.expenses,
            extraordinary_income,
            extraordinary_expenses,
            notes,
            actor: ctx.actor.as_str().to_string(),
            now_iso: ctx.clock.now_utc_iso(),
        })?;

        let active_entries = store.list_all_active_entries()?;
        let (net_contribution, passive_income) =
            compute_monthly_ledger_flows(&active_entries, &saved.month);
        let metrics = compute_cashflow_month_metrics(
            &record_to_domain_input(&saved),
            net_contribution,
            passive_income,
        );
        let view = build_month_view(&metrics, Some(saved.updated_at.clone()));

        let effect = AuditEffect::CashflowRecord {
            created,
            before,
            after: saved,
        };

        Ok(WriteOutcome::new(
            CashflowRecordOutput {
                month: view,
                created,
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            effect,
        ))
    }
}

// ============================================================================
// 2. cashflow_get
// ============================================================================

/// Filtros para consultar o histórico de fluxo de caixa e médias recorrentes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CashflowGetInput {
    /// Mês inicial inclusivo no formato `AAAA-MM`.
    #[serde(default)]
    pub from: Option<String>,
    /// Mês final inclusivo no formato `AAAA-MM`.
    #[serde(default)]
    pub to: Option<String>,
}

/// Histórico de fluxo de caixa mensal combinado com lançamentos e resumo de médias de 12 meses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CashflowGetOutput {
    /// Meses registrados no intervalo (mais recentes primeiro) com poupança, aporte líquido e renda passiva.
    pub months: Vec<CashflowMonthView>,
    /// Resumo com médias de 12 meses, cobertura de despesa e indicador de baixa confiança (< 3 meses).
    pub summary: CashflowSummaryView,
}

pub struct CashflowGet;

impl Capability for CashflowGet {
    const NAME: &'static str = "cashflow_get";
    const TITLE: &'static str = "Consultar fluxo de caixa mensal";
    const DESCRIPTION: &'static str = "Retorna os meses de fluxo de caixa registrados com poupança, taxa de poupança, aporte líquido, diferença e renda passiva derivados dos lançamentos, além das médias recorrentes de 12 meses e cobertura de despesa pela renda passiva. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Allocation;
    const PHASE: u8 = 3;
    const HTTP: bool = true;

    type Input = CashflowGetInput;
    type Output = CashflowGetOutput;

    fn run_read(
        _ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let from = validate_optional_year_month("from", input.from.as_deref())?;
        let to = validate_optional_year_month("to", input.to.as_deref())?;

        if let (Some(f), Some(t)) = (from.as_deref(), to.as_deref())
            && f > t
        {
            return Err(AppError::validation(
                "from",
                format!("O mês inicial ({f}) não pode ser posterior ao mês final ({t})."),
                "Ajuste o intervalo `from` .. `to` no formato AAAA-MM.",
            ));
        }

        let records = store.list_cashflow_months(from.as_deref(), to.as_deref())?;
        let entries = store.list_all_active_entries()?;

        let mut all_metrics = Vec::with_capacity(records.len());
        let mut views = Vec::with_capacity(records.len());

        for rec in &records {
            let (net_contribution, passive_income) =
                compute_monthly_ledger_flows(&entries, &rec.month);
            let metrics = compute_cashflow_month_metrics(
                &record_to_domain_input(rec),
                net_contribution,
                passive_income,
            );
            views.push(build_month_view(&metrics, Some(rec.updated_at.clone())));
            all_metrics.push(metrics);
        }

        let summary = compute_cashflow_summary(&all_metrics);

        Ok(CashflowGetOutput {
            months: views,
            summary,
        })
    }
}
