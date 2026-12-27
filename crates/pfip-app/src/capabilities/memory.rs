use jiff::civil::Date;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::alerts::{queue_report_notification, resolve_month_close_alert};
use crate::audit::AuditEffect;
use crate::capabilities::common::{
    PageInfo, paginate_fetched, parse_page_params, validate_non_empty,
};
use crate::capability::{Capability, Level, Toolset, WriteOutcome};
use crate::context::{CallOptions, Ctx, TokenProfile};
use crate::error::AppError;
use crate::ports::{
    DecisionFilter, DecisionRecord, NewDecision, NewReport, ReportFilter, ReportKind, ReportRecord,
    StoreRead, StoreWrite,
};

fn validate_json_object(field: &str, value: Option<Value>) -> Result<Value, AppError> {
    match value {
        None => Ok(Value::Object(Map::new())),
        Some(v @ Value::Object(_)) => Ok(v),
        Some(_) => Err(AppError::validation(
            field,
            format!("O campo '{field}' deve ser um objeto JSON."),
            format!("Informe um objeto JSON (ex.: `{{}}`) em '{field}' ou omita o campo."),
        )),
    }
}

// ============================================================================
// 1. decision_record
// ============================================================================

/// Entrada para registrar uma decisão no diário de decisões.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DecisionRecordInput {
    /// Data civil da decisão (`AAAA-MM-DD`); padrão: hoje em `America/Sao_Paulo`.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub date: Option<Date>,
    /// Título resumido da decisão.
    pub title: String,
    /// Descrição da decisão em texto: contexto, alternativas avaliadas, decisão tomada e motivo.
    pub body: String,
    /// Objeto JSON opcional com contexto estruturado (ex.: valores simulados, versão da política).
    #[serde(default)]
    pub context: Option<Value>,
    /// Identificador opcional do relatório relacionado a esta decisão.
    #[serde(default)]
    pub report_id: Option<i64>,
    /// Data civil futura opcional para revisão desta decisão (`AAAA-MM-DD`).
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub review_on: Option<Date>,
    /// Quando verdadeiro, valida e simula sem gravar no banco.
    #[serde(default)]
    pub dry_run: bool,
    /// Chave de idempotência opcional (válida por 7 dias).
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Resultado do registro de uma decisão no diário.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DecisionRecordOutput {
    /// Registro persistido da decisão.
    pub decision: DecisionRecord,
    /// Indica se a execução ocorreu em modo de simulação (`dry_run`).
    pub dry_run: bool,
    /// Identificador do registro na trilha de auditoria (nulo em `dry_run`).
    #[serde(default)]
    pub audit_id: Option<i64>,
}

pub struct DecisionRecordCap;

impl Capability for DecisionRecordCap {
    const NAME: &'static str = "decision_record";
    const TITLE: &'static str = "Registrar decisão no diário";
    const DESCRIPTION: &'static str = "Grava uma entrada no diário de decisões registrando contexto, recomendação/simulação, decisão tomada e motivo, com vínculo opcional a um relatório (`report_id`) e data de revisão (`review_on`). Suporta `dry_run`, `idempotency_key` e desfazer via `audit_undo`.";
    const LEVEL: Level = Level::Reversible;
    const TOOLSET: Toolset = Toolset::Allocation;
    const PHASE: u8 = 3;
    const HTTP: bool = false;

    type Input = DecisionRecordInput;
    type Output = DecisionRecordOutput;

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
        let title = validate_non_empty("title", &input.title)?;
        let body = validate_non_empty("body", &input.body)?;
        let context = validate_json_object("context", input.context)?;
        let date = input.date.unwrap_or_else(|| ctx.clock.today_sao_paulo());

        if let Some(report_id) = input.report_id
            && store.get_report(report_id)?.is_none()
        {
            return Err(AppError::not_found(
                format!("Relatório {report_id} não encontrado."),
                Vec::new(),
            ));
        }

        let created = store.insert_decision(&NewDecision {
            date,
            title,
            body,
            context,
            report_id: input.report_id,
            review_on: input.review_on,
            created_by: ctx.actor.as_str().to_string(),
            created_at: ctx.clock.now_utc_iso(),
        })?;

        let effect = AuditEffect::DecisionRecord {
            created: created.clone(),
        };

        Ok(WriteOutcome::new(
            DecisionRecordOutput {
                decision: created,
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            effect,
        ))
    }
}

// ============================================================================
// 2. decision_list
// ============================================================================

/// Filtros e paginação para consultar o diário de decisões.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DecisionListInput {
    /// Data civil inicial inclusiva (`AAAA-MM-DD`).
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub from: Option<Date>,
    /// Data civil final inclusiva (`AAAA-MM-DD`).
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub to: Option<Date>,
    /// Filtra decisões vinculadas a um relatório específico.
    #[serde(default)]
    pub report_id: Option<i64>,
    /// Quantidade máxima de itens na página (padrão 50, máximo 200).
    #[serde(default)]
    pub limit: Option<usize>,
    /// Cursor opaco retornado na página anterior.
    #[serde(default)]
    pub cursor: Option<String>,
}

/// Lista paginada de decisões registradas no diário.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DecisionListOutput {
    /// Decisões encontradas ordenadas da mais recente para a mais antiga.
    pub items: Vec<DecisionRecord>,
    /// Metadados de paginação.
    pub page: PageInfo,
}

pub struct DecisionList;

impl Capability for DecisionList {
    const NAME: &'static str = "decision_list";
    const TITLE: &'static str = "Consultar diário de decisões";
    const DESCRIPTION: &'static str = "Lista as entradas do diário de decisões com filtros opcionais por período (`from`, `to`) e relatório (`report_id`), com paginação. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Allocation;
    const PHASE: u8 = 3;
    const HTTP: bool = true;

    type Input = DecisionListInput;
    type Output = DecisionListOutput;

    fn run_read(
        _ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        if let (Some(from), Some(to)) = (input.from, input.to)
            && from > to
        {
            return Err(AppError::validation(
                "from",
                format!("A data inicial ({from}) não pode ser posterior à data final ({to})."),
                "Ajuste o intervalo `from` .. `to`.",
            ));
        }
        let (limit, offset) = parse_page_params(input.limit, input.cursor.as_deref())?;
        let fetched = store.list_decisions(&DecisionFilter {
            from: input.from,
            to: input.to,
            report_id: input.report_id,
            limit: limit + 1,
            offset,
        })?;
        let (items, page) = paginate_fetched(fetched, limit, offset);
        Ok(DecisionListOutput { items, page })
    }
}

// ============================================================================
// 3. report_create
// ============================================================================

/// Entrada para gravar um relatório persistido.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReportCreateInput {
    /// Tipo do relatório (`monthly_close`, `risk_review`, `policy_review`, `tax_year`, `custom`).
    pub kind: ReportKind,
    /// Título do relatório.
    pub title: String,
    /// Período de referência opcional (ex.: `2026-12` ou `2026`).
    #[serde(default)]
    pub period: Option<String>,
    /// Conteúdo completo do relatório em texto Markdown.
    pub body: String,
    /// Objeto JSON opcional com dados estruturados de suporte.
    #[serde(default)]
    pub data: Option<Value>,
    /// Quando verdadeiro, valida e simula sem gravar no banco.
    #[serde(default)]
    pub dry_run: bool,
    /// Chave de idempotência opcional (válida por 7 dias).
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Resultado da criação de um relatório persistido.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReportCreateOutput {
    /// Relatório gravado.
    pub report: ReportRecord,
    /// Indica se a execução ocorreu em modo de simulação (`dry_run`).
    pub dry_run: bool,
    /// Identificador do registro na trilha de auditoria (nulo em `dry_run`).
    #[serde(default)]
    pub audit_id: Option<i64>,
}

pub struct ReportCreate;

impl Capability for ReportCreate {
    const NAME: &'static str = "report_create";
    const TITLE: &'static str = "Gravar relatório";
    const DESCRIPTION: &'static str = "Persiste um relatório (fechamento mensal, revisão de política, risco, imposto anual ou personalizado) em Markdown com dados estruturados opcionais. Permitido também para tokens com perfil `unattended`; nesse caso, enfileira um aviso de relatório novo. Um relatório `monthly_close` com `period` resolve o alerta de fechamento daquele mês. Suporta `dry_run`, `idempotency_key` e desfazer via `audit_undo`.";
    const LEVEL: Level = Level::Reversible;
    const TOOLSET: Toolset = Toolset::Allocation;
    const PHASE: u8 = 3;
    const HTTP: bool = false;

    type Input = ReportCreateInput;
    type Output = ReportCreateOutput;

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
        let title = validate_non_empty("title", &input.title)?;
        let body = validate_non_empty("body", &input.body)?;
        let period = input
            .period
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let data = validate_json_object("data", input.data)?;

        let now_iso = ctx.clock.now_utc_iso();
        let created = store.insert_report(&NewReport {
            kind: input.kind,
            title,
            period,
            body,
            data,
            created_by: ctx.actor.as_str().to_string(),
            created_at: now_iso.clone(),
        })?;

        // A monthly close of a month resolves that month's alert (Phase 5).
        let resolved_alert = match (created.kind, created.period.as_deref()) {
            (ReportKind::MonthlyClose, Some(period)) => {
                resolve_month_close_alert(store, period, &now_iso)?
            }
            _ => None,
        };
        // A report written without the person (an AI routine) is announced.
        let notification_id = if ctx.profile == TokenProfile::Unattended {
            Some(queue_report_notification(store, created.id, &now_iso)?.id)
        } else {
            None
        };

        let effect = AuditEffect::ReportCreate {
            created: created.clone(),
            resolved_alert,
            notification_id,
        };

        Ok(WriteOutcome::new(
            ReportCreateOutput {
                report: created,
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            effect,
        ))
    }
}

// ============================================================================
// 4. report_list
// ============================================================================

/// Resumo de um relatório sem o corpo completo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReportSummary {
    /// Identificador único do relatório.
    pub id: i64,
    /// Classificação do relatório (`monthly_close`, `risk_review`, `policy_review`, `tax_year`, `custom`).
    pub kind: ReportKind,
    /// Título do relatório.
    pub title: String,
    /// Período de referência, quando aplicável.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period: Option<String>,
    /// Autor que criou o relatório.
    pub created_by: String,
    /// Instante UTC de criação (`AAAA-MM-DDTHH:MM:SSZ`).
    pub created_at: String,
}

/// Filtros e paginação para listar relatórios persistidos.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReportListInput {
    /// Filtra pelo tipo do relatório.
    #[serde(default)]
    pub kind: Option<ReportKind>,
    /// Filtra pelo período exato (ex.: `2026-12`).
    #[serde(default)]
    pub period: Option<String>,
    /// Quantidade máxima de itens na página (padrão 50, máximo 200).
    #[serde(default)]
    pub limit: Option<usize>,
    /// Cursor opaco retornado na página anterior.
    #[serde(default)]
    pub cursor: Option<String>,
}

/// Lista paginada de resumos de relatórios.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReportListOutput {
    /// Resumos dos relatórios ordenados do mais recente ao mais antigo.
    pub items: Vec<ReportSummary>,
    /// Metadados de paginação.
    pub page: PageInfo,
}

pub struct ReportList;

impl Capability for ReportList {
    const NAME: &'static str = "report_list";
    const TITLE: &'static str = "Listar relatórios";
    const DESCRIPTION: &'static str = "Lista os relatórios persistidos (sem o corpo completo) com filtros opcionais por tipo (`kind`) e período (`period`), com paginação. Use `report_get` para ler o conteúdo completo. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Allocation;
    const PHASE: u8 = 3;
    const HTTP: bool = true;

    type Input = ReportListInput;
    type Output = ReportListOutput;

    fn run_read(
        _ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let (limit, offset) = parse_page_params(input.limit, input.cursor.as_deref())?;
        let period = input
            .period
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let fetched = store.list_reports(&ReportFilter {
            kind: input.kind,
            period,
            limit: limit + 1,
            offset,
        })?;
        let summaries: Vec<ReportSummary> = fetched
            .into_iter()
            .map(|r| ReportSummary {
                id: r.id,
                kind: r.kind,
                title: r.title,
                period: r.period,
                created_by: r.created_by,
                created_at: r.created_at,
            })
            .collect();
        let (items, page) = paginate_fetched(summaries, limit, offset);
        Ok(ReportListOutput { items, page })
    }
}

// ============================================================================
// 5. report_get
// ============================================================================

/// Entrada para ler um relatório completo e suas decisões vinculadas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReportGetInput {
    /// Identificador único do relatório.
    pub id: i64,
}

/// Relatório completo acompanhado das decisões vinculadas a ele.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReportGetOutput {
    /// Relatório completo (incluindo corpo Markdown e dados estruturados).
    pub report: ReportRecord,
    /// Decisões do diário vinculadas a este relatório (`report_id == report.id`).
    pub decisions: Vec<DecisionRecord>,
}

pub struct ReportGet;

impl Capability for ReportGet {
    const NAME: &'static str = "report_get";
    const TITLE: &'static str = "Ler relatório";
    const DESCRIPTION: &'static str = "Retorna o conteúdo completo de um relatório persistido pelo `id`, acompanhado das entradas do diário de decisões vinculadas a ele. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Allocation;
    const PHASE: u8 = 3;
    const HTTP: bool = true;

    type Input = ReportGetInput;
    type Output = ReportGetOutput;

    fn run_read(
        _ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let Some(report) = store.get_report(input.id)? else {
            return Err(AppError::not_found(
                format!("Relatório {} não encontrado.", input.id),
                Vec::new(),
            ));
        };
        let decisions = store.list_decisions(&DecisionFilter {
            report_id: Some(report.id),
            ..DecisionFilter::default()
        })?;
        Ok(ReportGetOutput { report, decisions })
    }
}
