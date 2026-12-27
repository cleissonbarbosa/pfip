//! Phase 5 capabilities: alerts and deterministic routines (`alert_list`, `alert_ack`,
//! `routine_list`, `routine_run`).

use std::any::Any;
use std::sync::Arc;

use pfip_domain::{AlertKind, AlertSeverity, AlertStatus, AlertSubjectKind};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::alerts::LIVE_STATUSES;
use crate::audit::AuditEffect;
use crate::capabilities::common::{PageInfo, paginate_vec, parse_page_params};
use crate::capability::{Capability, Level, PreparedFuture, Toolset, WriteOutcome};
use crate::context::{CallOptions, Ctx};
use crate::error::AppError;
use crate::ports::{
    AlertFilter, AlertRecord, MarketRefreshPort, RoutineRunReport, Store, StoreRead, StoreWrite,
};

/// Routines that must run before another when both are due. `pfip-scheduler` orders by the
/// same table (a test there checks it).
pub fn routine_dependencies(routine: &str) -> &'static [&'static str] {
    match routine {
        "daily_snapshot" => &["price_refresh", "crypto_price_refresh"],
        "drift_check" | "risk_check" => &["daily_snapshot"],
        _ => &[],
    }
}

// ============================================================================
// Shared views
// ============================================================================

/// Assunto de um alerta: o que ele descreve.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AlertSubjectView {
    /// Tipo do assunto (`account`, `asset`, `position`, `class`, `month`, `routine`, `system`).
    pub kind: AlertSubjectKind,
    /// Referência do assunto: identificador, `conta:ativo`, mês `AAAA-MM` ou nome da rotina.
    #[serde(rename = "ref")]
    pub reference: String,
    /// Nome legível do assunto.
    pub label: String,
}

/// Alerta gerado por uma verificação.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AlertView {
    pub id: i64,
    /// Tipo do alerta.
    pub kind: AlertKind,
    /// Severidade (`info`, `attention`, `urgent`).
    pub severity: AlertSeverity,
    /// Situação (`open`, `seen`, `dismissed`, `resolved`).
    pub status: AlertStatus,
    pub subject: AlertSubjectView,
    /// Título, sem valor em moeda.
    pub title: String,
    /// Texto, sem valor em moeda.
    pub body: String,
    /// Dados do alerta. Valores em moeda e percentuais vêm em texto decimal.
    pub data: Value,
    /// Instante UTC de criação.
    pub created_at: String,
    /// Instante UTC da última alteração.
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dismissed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_at: Option<String>,
}

impl From<AlertRecord> for AlertView {
    fn from(a: AlertRecord) -> Self {
        Self {
            id: a.id,
            kind: a.kind,
            severity: a.severity,
            status: a.status,
            subject: AlertSubjectView {
                kind: a.subject_kind,
                reference: a.subject_ref,
                label: a.subject_label,
            },
            title: a.title,
            body: a.body,
            data: a.data,
            created_at: a.created_at,
            updated_at: a.updated_at,
            seen_at: a.seen_at,
            dismissed_at: a.dismissed_at,
            resolved_at: a.resolved_at,
        }
    }
}

/// Contagem de alertas por severidade, com o total.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AlertCounts {
    pub urgent: usize,
    pub attention: usize,
    pub info: usize,
    /// Soma das três severidades.
    pub total: usize,
}

impl AlertCounts {
    /// Counts the alerts whose status is in `statuses`.
    pub fn of(alerts: &[AlertRecord], statuses: &[AlertStatus]) -> Self {
        let mut counts = Self::default();
        for alert in alerts.iter().filter(|a| statuses.contains(&a.status)) {
            match alert.severity {
                AlertSeverity::Urgent => counts.urgent += 1,
                AlertSeverity::Attention => counts.attention += 1,
                AlertSeverity::Info => counts.info += 1,
            }
            counts.total += 1;
        }
        counts
    }
}

// ============================================================================
// 1. alert_list
// ============================================================================

/// Filtros e paginação para listar alertas.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AlertListInput {
    /// Situações a listar. Padrão: `open` e `seen`.
    #[serde(default)]
    pub status: Option<Vec<AlertStatus>>,
    /// Filtra pela severidade.
    #[serde(default)]
    pub severity: Option<AlertSeverity>,
    /// Filtra pelo tipo.
    #[serde(default)]
    pub kind: Option<AlertKind>,
    /// Ordena pela atualização mais recente, sem priorizar a severidade.
    #[serde(default)]
    pub recent_first: bool,
    /// Itens por página (padrão 50, máximo 200).
    #[serde(default)]
    pub limit: Option<usize>,
    /// Cursor opaco devolvido em `page.next_cursor`.
    #[serde(default)]
    pub cursor: Option<String>,
}

/// Alertas encontrados em ordem de severidade e atualização ou só de atualização.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AlertListOutput {
    pub items: Vec<AlertView>,
    /// Contagem por severidade dos alertas das situações pedidas, sem os filtros de severidade e tipo.
    pub counts: AlertCounts,
    pub page: PageInfo,
}

pub struct AlertList;

impl Capability for AlertList {
    const NAME: &'static str = "alert_list";
    const TITLE: &'static str = "Listar alertas";
    const DESCRIPTION: &'static str = "Lista os alertas gerados pelas rotinas (desvio de alocação, valor vencido, posição sem valor, vencimento, fechamento do mês, rotina com falha, integridade), por situação, severidade e tipo. Sem filtro de situação, traz os abertos e os vistos. Títulos e textos não trazem valores em moeda; eles ficam em `data`, em texto decimal. `counts` conta por severidade os alertas das situações pedidas, sem os filtros de severidade e tipo.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Routines;
    const PHASE: u8 = 5;
    const SCENARIO: bool = false;
    const HTTP: bool = true;

    type Input = AlertListInput;
    type Output = AlertListOutput;

    fn run_read(
        _ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let (limit, offset) = parse_page_params(input.limit, input.cursor.as_deref())?;
        let statuses = match input.status {
            Some(list) if !list.is_empty() => list,
            _ => vec![AlertStatus::Open, AlertStatus::Seen],
        };
        // `counts` covers the requested statuses, before the severity and kind filters.
        let in_statuses = store.list_alerts(&AlertFilter {
            statuses: statuses.clone(),
            ..AlertFilter::default()
        })?;
        let counts = AlertCounts::of(&in_statuses, &statuses);

        let mut found: Vec<AlertRecord> = in_statuses
            .into_iter()
            .filter(|a| input.severity.is_none_or(|s| a.severity == s))
            .filter(|a| input.kind.is_none_or(|k| a.kind == k))
            .collect();
        found.sort_by(|a, b| {
            let priority = if input.recent_first {
                std::cmp::Ordering::Equal
            } else {
                b.severity.cmp(&a.severity)
            };
            priority
                .then_with(|| b.updated_at.cmp(&a.updated_at))
                .then_with(|| b.id.cmp(&a.id))
        });
        let (page_items, page) = paginate_vec(found, limit, offset);
        Ok(AlertListOutput {
            items: page_items.into_iter().map(AlertView::from).collect(),
            counts,
            page,
        })
    }
}

// ============================================================================
// 2. alert_ack
// ============================================================================

/// O que a pessoa fez com o alerta.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AlertAckAction {
    /// Viu o alerta; ele continua vivo e some da contagem do sino.
    Seen,
    /// Dispensou o alerta; ele só volta se a condição piorar.
    Dismissed,
}

/// Entrada para marcar um alerta como visto ou dispensado.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AlertAckInput {
    /// Identificador do alerta.
    pub alert_id: i64,
    /// `seen` ou `dismissed`.
    pub action: AlertAckAction,
    /// Motivo opcional, gravado na trilha de auditoria.
    #[serde(default)]
    pub reason: Option<String>,
    /// Quando verdadeiro, valida e simula sem gravar no banco.
    #[serde(default)]
    pub dry_run: bool,
    /// Chave de idempotência opcional (válida por 7 dias).
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Alerta depois da ação.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AlertAckOutput {
    pub alert: AlertView,
    /// Indica se a execução ocorreu em modo de simulação (`dry_run`).
    pub dry_run: bool,
    /// Identificador do registro na trilha de auditoria (nulo em `dry_run`).
    #[serde(default)]
    pub audit_id: Option<i64>,
}

pub struct AlertAck;

impl Capability for AlertAck {
    const NAME: &'static str = "alert_ack";
    const TITLE: &'static str = "Marcar alerta";
    const DESCRIPTION: &'static str = "Marca um alerta como visto (`seen`) ou dispensado (`dismissed`), com motivo opcional. Um alerta dispensado só volta a abrir se a condição piorar. Recusa um alerta já resolvido. Permitido também para tokens com perfil `unattended`. Suporta `dry_run`, `idempotency_key` e desfazer via `audit_undo`, que devolve a situação anterior.";
    const LEVEL: Level = Level::Reversible;
    const TOOLSET: Toolset = Toolset::Routines;
    const PHASE: u8 = 5;
    const SCENARIO: bool = false;
    const HTTP: bool = true;

    type Input = AlertAckInput;
    type Output = AlertAckOutput;

    fn call_options(input: &Self::Input) -> CallOptions {
        CallOptions {
            dry_run: input.dry_run,
            idempotency_key: input.idempotency_key.clone(),
            reason: input
                .reason
                .as_deref()
                .map(str::trim)
                .filter(|r| !r.is_empty())
                .map(ToString::to_string),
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
        let Some(before) = store.get_alert(input.alert_id)? else {
            return Err(AppError::not_found(
                format!("Alerta {} não encontrado.", input.alert_id),
                Vec::new(),
            ));
        };
        let refuse = |message: String| {
            Err(AppError::conflict(
                message,
                "Liste os alertas vivos com `alert_list` e escolha um aberto ou visto.",
            ))
        };
        let now_iso = ctx.clock.now_utc_iso();
        let mut after = before.clone();
        match (input.action, before.status) {
            (_, AlertStatus::Resolved) => {
                return refuse(format!(
                    "O alerta {} já foi resolvido: a condição não existe mais.",
                    before.id
                ));
            }
            (AlertAckAction::Seen, AlertStatus::Dismissed) => {
                return refuse(format!("O alerta {} já foi dispensado.", before.id));
            }
            (AlertAckAction::Seen, AlertStatus::Open) => {
                after.status = AlertStatus::Seen;
                after.seen_at = Some(now_iso.clone());
            }
            (AlertAckAction::Dismissed, AlertStatus::Open | AlertStatus::Seen) => {
                after.status = AlertStatus::Dismissed;
                after.dismissed_at = Some(now_iso.clone());
            }
            (AlertAckAction::Seen, AlertStatus::Seen)
            | (AlertAckAction::Dismissed, AlertStatus::Dismissed) => {}
        }
        if after != before {
            after.updated_at = now_iso;
            store.update_alert(&after)?;
        }

        let effect = AuditEffect::AlertAck {
            before,
            after: after.clone(),
        };
        Ok(WriteOutcome::new(
            AlertAckOutput {
                alert: AlertView::from(after),
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            effect,
        ))
    }
}

// ============================================================================
// 3. routine_list
// ============================================================================

/// Entrada vazia de `routine_list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RoutineListInput {}

/// Uma rotina determinística, com a última execução.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RoutineView {
    /// Nome da rotina.
    pub name: String,
    /// Agenda (`daily 20:15`, `weekdays 19:30`, `weekly sun 21:00`, `monthly 1 08:00`).
    pub schedule: String,
    pub enabled: bool,
    /// Rotinas que rodam antes desta quando as duas vencem juntas.
    pub depends_on: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_run_at: Option<String>,
    /// Situação da última execução (`running`, `ok`, `error`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    /// Resumo da última execução, só com contagens.
    pub last_summary: Value,
    /// Tentativas da última execução com erro.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempts: Option<u32>,
    /// Início da primeira de uma sequência de execuções com erro que ainda não acabou.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failing_since: Option<String>,
}

/// Rotinas determinísticas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RoutineListOutput {
    pub items: Vec<RoutineView>,
}

pub struct RoutineList;

impl Capability for RoutineList {
    const NAME: &'static str = "routine_list";
    const TITLE: &'static str = "Listar rotinas";
    const DESCRIPTION: &'static str = "Lista as rotinas determinísticas com agenda, dependências, última e próxima execução, resultado, erro, tentativas e desde quando falham, quando for o caso.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Routines;
    const PHASE: u8 = 5;
    const SCENARIO: bool = false;
    const HTTP: bool = true;

    type Input = RoutineListInput;
    type Output = RoutineListOutput;

    fn run_read(
        _ctx: &Ctx,
        store: &dyn StoreRead,
        _input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let mut items = Vec::new();
        for routine in store.list_routines()? {
            let runs = store.list_routine_runs(Some(&routine.name), 50)?;
            let last = runs.first();
            let failing: Vec<_> = runs
                .iter()
                .filter(|r| r.status != "running")
                .take_while(|r| r.status == "error")
                .collect();
            let attempts = last
                .filter(|r| r.status == "error")
                .and_then(|r| r.summary.get("attempts"))
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok());
            items.push(RoutineView {
                depends_on: routine_dependencies(&routine.name)
                    .iter()
                    .map(ToString::to_string)
                    .collect(),
                last_status: last.map(|r| r.status.clone()),
                last_error: last.and_then(|r| r.error.clone()),
                last_summary: last.map(|r| r.summary.clone()).unwrap_or_else(|| json!({})),
                attempts,
                failing_since: failing.last().map(|r| r.started_at.clone()),
                name: routine.name,
                schedule: routine.schedule,
                enabled: routine.enabled,
                last_run_at: routine.last_run_at,
                next_run_at: routine.next_run_at,
            });
        }
        Ok(RoutineListOutput { items })
    }
}

// ============================================================================
// 4. routine_run
// ============================================================================

/// Entrada para executar uma rotina agora.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RoutineRunInput {
    /// Nome da rotina (veja `routine_list`).
    pub routine: String,
}

/// Resultado da execução.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RoutineRunOutput {
    pub routine: String,
    /// `ok`, `error` ou `skipped` (outra execução da mesma rotina em andamento).
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<i64>,
    pub attempts: u32,
    /// Resumo, só com contagens.
    pub summary: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Identificador do registro na trilha de auditoria.
    #[serde(default)]
    pub audit_id: Option<i64>,
}

impl From<RoutineRunReport> for RoutineRunOutput {
    fn from(r: RoutineRunReport) -> Self {
        Self {
            routine: r.routine,
            status: r.status,
            run_id: r.run_id,
            attempts: r.attempts,
            summary: r.summary,
            error: r.error,
            audit_id: None,
        }
    }
}

pub struct RoutineRun;

impl Capability for RoutineRun {
    const NAME: &'static str = "routine_run";
    const TITLE: &'static str = "Executar rotina";
    const DESCRIPTION: &'static str = "Executa agora uma rotina determinística, pelo mesmo executor do agendador e com a mesma exclusão mútua: se ela já estiver rodando, devolve `skipped`. A chamada fica na auditoria; as escritas da rotina têm entradas próprias, com autor `system`. Desfazer a chamada não desfaz a execução. Permitido também para tokens com perfil `unattended`.";
    const LEVEL: Level = Level::Reversible;
    const TOOLSET: Toolset = Toolset::Routines;
    const PHASE: u8 = 5;
    const SCENARIO: bool = false;
    const HTTP: bool = true;

    type Input = RoutineRunInput;
    type Output = RoutineRunOutput;

    fn set_write_meta(output: &mut Self::Output, _dry_run: bool, audit_id: Option<i64>) {
        output.audit_id = audit_id;
    }

    fn prepare_write<'a>(
        ctx: &'a Ctx,
        _store: &'a Arc<dyn Store>,
        _market: &'a Arc<dyn MarketRefreshPort>,
        input: &'a Self::Input,
    ) -> PreparedFuture<'a> {
        Box::pin(async move {
            let Some(runner) = ctx.routines.clone() else {
                return Err(AppError::not_supported(
                    None::<&str>,
                    "O executor de rotinas não está ativo neste processo.",
                    "Execute a rotina com o serviço `pfip serve` em funcionamento.",
                ));
            };
            let report = runner.run(input.routine.trim()).await?;
            Ok(Box::new(report) as Box<dyn Any + Send>)
        })
    }

    fn run_write(
        _ctx: &Ctx,
        _store: &mut dyn StoreWrite,
        _input: Self::Input,
    ) -> Result<WriteOutcome<Self::Output>, AppError> {
        Err(AppError::internal(
            "routine-run-unprepared",
            "A execução da rotina não foi preparada.",
        ))
    }

    fn run_write_with_prepared(
        _ctx: &Ctx,
        _store: &mut dyn StoreWrite,
        _input: Self::Input,
        prepared: Box<dyn Any + Send>,
    ) -> Result<WriteOutcome<Self::Output>, AppError> {
        let report = prepared.downcast::<RoutineRunReport>().map_err(|_| {
            AppError::internal(
                "routine-run-prepared-type",
                "Resultado de execução de rotina inesperado.",
            )
        })?;
        let effect = AuditEffect::RoutineRun {
            routine: report.routine.clone(),
            status: report.status.clone(),
            run_id: report.run_id,
        };
        Ok(WriteOutcome::new(RoutineRunOutput::from(*report), effect))
    }
}

/// Live alert counts for `overview_get`: alerts not yet acknowledged (`open`).
pub fn open_alert_counts(store: &dyn StoreRead) -> Result<AlertCounts, AppError> {
    let live = store.list_alerts(&AlertFilter {
        statuses: LIVE_STATUSES.to_vec(),
        ..AlertFilter::default()
    })?;
    Ok(AlertCounts::of(&live, &[AlertStatus::Open]))
}
