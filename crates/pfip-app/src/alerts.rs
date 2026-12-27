//! Alerts of the deterministic routines (Phase 5, `fase-5-rotinas-e-avisos.md`).
//!
//! Each routine evaluates its conditions on a read snapshot and then reconciles them with the
//! stored alerts it owns inside one write transaction. Every change is recorded in the audit
//! trail with author `system:<routine>`; new, escalated and reopened alerts queue a
//! notification, which the dispatcher in `pfip-scheduler` sends or skips.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::AddAssign;

use jiff::civil::Date;
use pfip_domain::alert::{
    concentration_conditions, fgc_conditions, reserve_condition, sharp_drop_condition,
};
use pfip_domain::risk::{ReserveStatus, compute_concentration, compute_fgc};
use pfip_domain::risk_history::period_return_pct;
use pfip_domain::rules::fgc::fgc_rules_for;
use pfip_domain::{
    AlertChange, AlertCondition, AlertKind, AlertSeverity, AlertStatus, DarfDueFacts,
    DataQualityInput, DataQualityReport, LiveAlert, MaturityInput, MonthCloseFacts,
    batch_review_group_key, build_data_quality_report, darf_due_conditions, drift_conditions,
    integrity_condition, maturity_conditions, month_close_conditions, month_close_group_key,
    parse_month_key, reconcile_alerts, round_output_2, routine_failed_condition, stale_conditions,
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::audit::{AlertChangeEntry, AuditEffect};
use crate::capabilities::allocation::compute_allocation_for_evaluated;
use crate::capabilities::common::evaluate_as_of;
use crate::capabilities::performance::portfolio_twr;
use crate::capabilities::risk::{liquidity_of, load_risk_base};
use crate::capabilities::tax::{closed_darfs, is_open_darf, refresh_tax_assessments};
use crate::capability::Level;
use crate::context::Actor;
use crate::error::AppError;
use crate::executor::AppService;
use crate::ports::{
    AlertFilter, AlertRecord, ImportBatchFilter, ImportBatchStatus, NewAlert, NewAuditEntry,
    NewNotification, NotificationRecord, ReportFilter, ReportKind, StoreExt, StoreRead, StoreWrite,
};

/// The only notification channel of Phase 5.
pub const NOTIFY_CHANNEL: &str = "telegram";

pub const STALE_DATA_CHECK: &str = "stale_data_check";
pub const DRIFT_CHECK: &str = "drift_check";
pub const MATURITY_CHECK: &str = "maturity_check";
pub const MONTH_CLOSE_READY: &str = "month_close_ready";
pub const INTEGRITY_CHECK: &str = "integrity_check";
pub const RISK_CHECK: &str = "risk_check";
pub const TAX_MONTH_ASSESS: &str = "tax_month_assess";
pub const DARF_DUE_REMINDER: &str = "darf_due_reminder";

/// The routines that only evaluate alerts.
pub const ALERT_ROUTINES: [&str; 7] = [
    STALE_DATA_CHECK,
    DRIFT_CHECK,
    MATURITY_CHECK,
    MONTH_CLOSE_READY,
    RISK_CHECK,
    TAX_MONTH_ASSESS,
    DARF_DUE_REMINDER,
];

/// Default of `drift_check.config.reopen_step_pp`, decided on 2026-12-08 (spec, section 4).
pub const DEFAULT_REOPEN_STEP_PP: Decimal = Decimal::TWO;
/// Default of `maturity_check.config.horizon_days`, decided on 2026-12-08 (spec, section 4).
pub const DEFAULT_MATURITY_HORIZON_DAYS: i64 = 30;
/// Default of `darf_due_reminder.config.urgent_days`: calendar days before the due date from
/// which a DARF alert is urgent (`fase-7-impostos.md`, section 2.14).
pub const DEFAULT_DARF_URGENT_DAYS: i64 = 7;

/// Marker the integrity hook puts in its error message when the check found problems.
pub const INTEGRITY_FAILED_REF: &str = "(ref: integrity-failed)";

/// Live statuses: at most one alert in them per group key.
pub const LIVE_STATUSES: [AlertStatus; 3] =
    [AlertStatus::Open, AlertStatus::Seen, AlertStatus::Dismissed];

/// The alerts a routine owns: only these are compared with its conditions and resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertScope {
    kinds: Vec<AlertKind>,
    group_key: Option<String>,
}

impl AlertScope {
    /// Every alert of these kinds.
    pub fn kinds(kinds: &[AlertKind]) -> Self {
        Self {
            kinds: kinds.to_vec(),
            group_key: None,
        }
    }

    /// Only the alert with this key.
    pub fn key(kind: AlertKind, group_key: impl Into<String>) -> Self {
        Self {
            kinds: vec![kind],
            group_key: Some(group_key.into()),
        }
    }

    pub fn owns(&self, alert: &AlertRecord) -> bool {
        self.kinds.contains(&alert.kind)
            && self
                .group_key
                .as_deref()
                .is_none_or(|key| alert.group_key == key)
    }
}

/// Conditions found by one evaluation, with the alerts they are compared to.
#[derive(Debug, Clone, PartialEq)]
pub struct AlertEvaluation {
    pub scope: AlertScope,
    pub conditions: Vec<AlertCondition>,
    /// Worsening, in the unit of `data.magnitude`, that reopens a dismissed alert.
    pub reopen_step: Decimal,
    /// What was left out of the evaluation and why, for the run summary. Never values.
    pub notes: Vec<String>,
}

/// Counts of what one reconciliation changed. Never carries values.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertReconcileSummary {
    pub created: usize,
    pub refreshed: usize,
    pub escalated: usize,
    pub reopened: usize,
    pub resolved: usize,
    pub notifications_queued: usize,
}

impl AlertReconcileSummary {
    pub fn changed(&self) -> bool {
        self.created + self.refreshed + self.escalated + self.reopened + self.resolved > 0
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| json!({}))
    }
}

impl AddAssign for AlertReconcileSummary {
    fn add_assign(&mut self, other: Self) {
        self.created += other.created;
        self.refreshed += other.refreshed;
        self.escalated += other.escalated;
        self.reopened += other.reopened;
        self.resolved += other.resolved;
        self.notifications_queued += other.notifications_queued;
    }
}

/// Live alerts in the store that `scope` owns.
fn owned_live_alerts(
    store: &dyn StoreRead,
    scope: &AlertScope,
) -> Result<Vec<AlertRecord>, AppError> {
    Ok(store
        .list_alerts(&AlertFilter {
            statuses: LIVE_STATUSES.to_vec(),
            ..AlertFilter::default()
        })?
        .into_iter()
        .filter(|a| scope.owns(a))
        .collect())
}

/// Queues a `pending` notification for an alert or a report.
fn queue_notification(
    tx: &mut dyn StoreWrite,
    alert_id: Option<i64>,
    report_id: Option<i64>,
    severity: AlertSeverity,
    now_iso: &str,
) -> Result<NotificationRecord, AppError> {
    tx.insert_notification(&NewNotification {
        channel: NOTIFY_CHANNEL.to_string(),
        alert_id,
        report_id,
        severity,
        created_at: now_iso.to_string(),
        next_attempt_at: now_iso.to_string(),
    })
}

/// Reconciles `evaluation` with the stored alerts, inside the caller's write transaction.
///
/// Writes one audit entry, with author `system:<routine>`, when anything changed.
pub fn apply_alert_evaluation(
    tx: &mut dyn StoreWrite,
    evaluation: &AlertEvaluation,
    routine: &str,
    now_iso: &str,
) -> Result<AlertReconcileSummary, AppError> {
    let owned = owned_live_alerts(tx, &evaluation.scope)?;
    let live: Vec<LiveAlert> = owned.iter().map(AlertRecord::to_live).collect();
    let changes = reconcile_alerts(&evaluation.conditions, &live, evaluation.reopen_step);
    apply_alert_changes(tx, owned, changes, routine, now_iso)
}

/// Applies alert changes already decided by the domain, inside the caller's write
/// transaction. `known` holds the stored alerts the changes may refer to.
///
/// Writes one audit entry, with author `system:<routine>`, when anything changed, and queues
/// a notification for each created, escalated or reopened alert.
pub fn apply_alert_changes(
    tx: &mut dyn StoreWrite,
    known: Vec<AlertRecord>,
    changes: Vec<AlertChange>,
    routine: &str,
    now_iso: &str,
) -> Result<AlertReconcileSummary, AppError> {
    let mut summary = AlertReconcileSummary::default();
    if changes.is_empty() {
        return Ok(summary);
    }
    let owned = known;

    let actor = Actor::system(routine);
    let by_id: BTreeMap<i64, AlertRecord> = owned.into_iter().map(|a| (a.id, a)).collect();
    let known = |alert_id: i64| {
        by_id.get(&alert_id).cloned().ok_or_else(|| {
            AppError::internal(
                "alert-reconcile-missing",
                format!("Alerta {alert_id} ausente durante a reconciliação."),
            )
        })
    };

    let mut entries = Vec::with_capacity(changes.len());
    let mut to_notify: Vec<(i64, AlertSeverity)> = Vec::new();
    for change in changes {
        match change {
            AlertChange::Create(condition) => {
                let created = tx.insert_alert(&NewAlert {
                    condition,
                    created_by: actor.as_str().to_string(),
                    created_at: now_iso.to_string(),
                })?;
                summary.created += 1;
                to_notify.push((created.id, created.severity));
                entries.push(AlertChangeEntry {
                    action: "created".to_string(),
                    before: None,
                    after: created,
                });
            }
            AlertChange::Refresh {
                alert_id,
                condition,
            } => {
                let before = known(alert_id)?;
                let mut after = before.clone();
                after.apply_condition(&condition);
                after.updated_at = now_iso.to_string();
                tx.update_alert(&after)?;
                summary.refreshed += 1;
                entries.push(AlertChangeEntry {
                    action: "refreshed".to_string(),
                    before: Some(before),
                    after,
                });
            }
            AlertChange::Escalate {
                alert_id,
                condition,
            }
            | AlertChange::Reopen {
                alert_id,
                condition,
            } => {
                let before = known(alert_id)?;
                let escalated = condition.severity > before.severity;
                let mut after = before.clone();
                after.apply_condition(&condition);
                after.status = AlertStatus::Open;
                after.seen_at = None;
                after.dismissed_at = None;
                after.updated_at = now_iso.to_string();
                tx.update_alert(&after)?;
                let action = if escalated {
                    summary.escalated += 1;
                    "escalated"
                } else {
                    summary.reopened += 1;
                    "reopened"
                };
                to_notify.push((after.id, after.severity));
                entries.push(AlertChangeEntry {
                    action: action.to_string(),
                    before: Some(before),
                    after,
                });
            }
            AlertChange::Resolve { alert_id } => {
                let before = known(alert_id)?;
                let mut after = before.clone();
                after.status = AlertStatus::Resolved;
                after.resolved_at = Some(now_iso.to_string());
                after.updated_at = now_iso.to_string();
                tx.update_alert(&after)?;
                summary.resolved += 1;
                entries.push(AlertChangeEntry {
                    action: "resolved".to_string(),
                    before: Some(before),
                    after,
                });
            }
        }
    }

    let mut notification_ids = Vec::with_capacity(to_notify.len());
    for (alert_id, severity) in to_notify {
        let queued = queue_notification(tx, Some(alert_id), None, severity, now_iso)?;
        notification_ids.push(queued.id);
    }
    summary.notifications_queued = notification_ids.len();

    let effect = AuditEffect::AlertReconcile {
        routine: routine.to_string(),
        changes: entries,
        notification_ids,
    };
    let effect = serde_json::to_value(&effect).map_err(|err| {
        AppError::internal(
            "serialize-audit-effect",
            format!("Falha ao serializar efeito para auditoria: {err}"),
        )
    })?;
    tx.insert_audit_entry(&NewAuditEntry {
        at: now_iso.to_string(),
        actor: actor.as_str().to_string(),
        capability: routine.to_string(),
        level: Level::Reversible,
        input: json!({}),
        effect,
        reason: None,
        undoes_id: None,
        restore_point: None,
    })?;
    Ok(summary)
}

// ---------------------------------------------------------------------------
// Evaluations
// ---------------------------------------------------------------------------

pub(crate) fn routine_config(store: &dyn StoreRead, routine: &str) -> Result<Value, AppError> {
    Ok(store
        .list_routines()?
        .into_iter()
        .find(|r| r.name == routine)
        .map(|r| r.config)
        .unwrap_or_else(|| json!({})))
}

pub(crate) fn config_decimal(
    config: &Value,
    field: &str,
    default: Decimal,
) -> Result<Decimal, AppError> {
    let invalid = || {
        AppError::validation(
            field,
            format!(
                "Configuração `{field}` inválida na rotina: use um número decimal em texto, sem sinal."
            ),
            "Corrija a configuração da rotina (`routine.config`).",
        )
    };
    match config.get(field) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::String(raw)) => raw
            .trim()
            .parse::<Decimal>()
            .ok()
            .filter(|d| !d.is_sign_negative())
            .ok_or_else(invalid),
        Some(Value::Number(n)) => n.as_u64().map(Decimal::from).ok_or_else(invalid),
        Some(_) => Err(invalid()),
    }
}

pub(crate) fn config_days(config: &Value, field: &str, default: i64) -> Result<i64, AppError> {
    match config.get(field) {
        None | Some(Value::Null) => Ok(default),
        Some(value) => value
            .as_i64()
            .filter(|d| (0..=3660).contains(d))
            .ok_or_else(|| {
                AppError::validation(
                    field,
                    format!(
                        "Configuração `{field}` inválida na rotina: use um número inteiro de dias, de 0 a 3660."
                    ),
                    "Corrija a configuração da rotina (`routine.config`).",
                )
            }),
    }
}

fn quality_report(store: &dyn StoreRead, as_of: Date) -> Result<DataQualityReport, AppError> {
    let evaluated = evaluate_as_of(store, as_of)?;
    Ok(build_data_quality_report(&DataQualityInput {
        as_of,
        evaluations: &evaluated.evaluations,
        accounts: &evaluated.maps.accounts,
        assets: &evaluated.maps.assets,
        prices: &evaluated.prices,
        entries: &evaluated.entries,
    }))
}

/// `stale_data_check`: stale and missing values today, per (account, asset).
pub fn evaluate_stale_data(
    store: &dyn StoreRead,
    today: Date,
) -> Result<AlertEvaluation, AppError> {
    let report = quality_report(store, today)?;
    Ok(AlertEvaluation {
        scope: AlertScope::kinds(&[AlertKind::StaleValuation, AlertKind::MissingPrice]),
        conditions: stale_conditions(&report),
        reopen_step: Decimal::ZERO,
        notes: Vec::new(),
    })
}

/// `drift_check`: classes outside the band of the active policy. Without an active policy
/// there is nothing to evaluate and nothing is resolved (`None`).
pub fn evaluate_drift(
    store: &dyn StoreRead,
    today: Date,
) -> Result<Option<AlertEvaluation>, AppError> {
    let Some(policy) = store.get_active_policy()? else {
        return Ok(None);
    };
    let config = routine_config(store, DRIFT_CHECK)?;
    let reopen_step = config_decimal(&config, "reopen_step_pp", DEFAULT_REOPEN_STEP_PP)?;
    let evaluated = evaluate_as_of(store, today)?;
    let computation = compute_allocation_for_evaluated(&evaluated, &policy, today);
    Ok(Some(AlertEvaluation {
        scope: AlertScope::kinds(&[AlertKind::AllocationDrift]),
        conditions: drift_conditions(&computation.classes),
        reopen_step,
        notes: Vec::new(),
    }))
}

fn maturity_date(terms: &Value) -> Option<Date> {
    terms
        .get("maturity_date")
        .and_then(Value::as_str)
        .and_then(|raw| raw.trim().parse::<Date>().ok())
}

/// `maturity_check`: open positions maturing up to today + `horizon_days`, or already past.
pub fn evaluate_maturity(store: &dyn StoreRead, today: Date) -> Result<AlertEvaluation, AppError> {
    let config = routine_config(store, MATURITY_CHECK)?;
    let horizon = config_days(&config, "horizon_days", DEFAULT_MATURITY_HORIZON_DAYS)?;
    let evaluated = evaluate_as_of(store, today)?;
    let maps = &evaluated.maps;
    let items: Vec<MaturityInput> = evaluated
        .evaluations
        .iter()
        .filter(|e| e.quantity.0 > Decimal::ZERO)
        .filter_map(|e| {
            let asset = maps.assets.get(&e.asset_id)?;
            let account = maps.accounts.get(&e.account_id)?;
            Some(MaturityInput {
                account_id: e.account_id,
                account_name: account.name.clone(),
                asset_id: e.asset_id,
                asset_name: asset.name.clone(),
                quantity: e.quantity.0,
                maturity_date: maturity_date(&asset.terms)?,
                value_brl: e.value_brl,
            })
        })
        .collect();
    Ok(AlertEvaluation {
        scope: AlertScope::kinds(&[AlertKind::Maturity]),
        conditions: maturity_conditions(today, horizon, &items),
        reopen_step: Decimal::ZERO,
        notes: Vec::new(),
    })
}

fn month_key(month: Date) -> String {
    format!("{:04}-{:02}", month.year(), month.month())
}

/// `month_close_ready`: the previous month, plus every month that still has a live alert.
pub fn evaluate_month_close(
    store: &dyn StoreRead,
    today: Date,
) -> Result<AlertEvaluation, AppError> {
    let scope = AlertScope::kinds(&[AlertKind::MonthClose]);
    let this_month = today.first_of_month();
    let previous = this_month
        .yesterday()
        .map_err(|err| {
            AppError::internal(
                "month-close-date",
                format!("Falha ao calcular o mês anterior: {err}"),
            )
        })?
        .first_of_month();

    let mut months: BTreeSet<Date> = BTreeSet::from([previous]);
    for alert in owned_live_alerts(store, &scope)? {
        if let Some(month) = parse_month_key(&alert.subject_ref)
            && month < this_month
        {
            months.insert(month);
        }
    }

    let mut pending_batches = 0;
    for status in [ImportBatchStatus::Draft, ImportBatchStatus::Validated] {
        pending_batches += store
            .list_import_batches(&ImportBatchFilter {
                status: Some(status),
                ..ImportBatchFilter::default()
            })?
            .len();
    }

    let mut facts = Vec::with_capacity(months.len());
    for month in months {
        let key = month_key(month);
        let has_report = !store
            .list_reports(&ReportFilter {
                kind: Some(ReportKind::MonthlyClose),
                period: Some(key.clone()),
                limit: 1,
                offset: 0,
            })?
            .is_empty();
        if has_report {
            facts.push(MonthCloseFacts {
                month,
                has_report,
                cashflow_recorded: true,
                stale_count: 0,
                missing_count: 0,
                pending_batches: 0,
            });
            continue;
        }
        let report = quality_report(store, month.last_of_month())?;
        facts.push(MonthCloseFacts {
            month,
            has_report,
            cashflow_recorded: store.get_cashflow_month(&key)?.is_some(),
            stale_count: report.stale_valuations.len(),
            missing_count: report.missing_prices.len(),
            pending_batches,
        });
    }

    Ok(AlertEvaluation {
        scope,
        conditions: month_close_conditions(&facts),
        reopen_step: Decimal::ZERO,
        notes: Vec::new(),
    })
}

/// Consecutive finished runs of `routine` that ended in error, newest first.
pub fn consecutive_failures(store: &dyn StoreRead, routine: &str) -> Result<u32, AppError> {
    let runs = store.list_routine_runs(Some(routine), 50)?;
    let count = runs
        .iter()
        .filter(|r| r.status != "running")
        .take_while(|r| r.status == "error")
        .count();
    Ok(u32::try_from(count).unwrap_or(u32::MAX))
}

/// `risk_check`: policy limits of concentration, the FGC limit, the reserve and the sharp
/// drop (`fase-6-risco-e-projecoes.md`, section 2.7). A check that cannot be evaluated (no FGC
/// rule set, reserve in months without cash flow, TWR series too short) leaves its alerts as
/// they are and says why in `notes`.
pub fn evaluate_risk(store: &dyn StoreRead, today: Date) -> Result<AlertEvaluation, AppError> {
    let base = load_risk_base(store, today)?;
    let mut kinds = vec![AlertKind::ConcentrationLimit];
    let mut conditions = Vec::new();
    let mut notes = Vec::new();

    let concentration = compute_concentration(&base.positions, 0, Some(&base.limits));
    conditions.extend(concentration_conditions(&concentration.limit_breaches));

    match fgc_rules_for(today) {
        Some(rules) => {
            kinds.push(AlertKind::FgcLimit);
            conditions.extend(fgc_conditions(&compute_fgc(&base.positions, rules)));
        }
        None => {
            notes.push("Sem regra do FGC vigente na data: o limite do FGC não foi avaliado.".into())
        }
    }

    let reserve = liquidity_of(store, &base, 1)?.reserve;
    if reserve.status == ReserveStatus::Unavailable {
        notes.push(
            "Reserva pedida em meses de despesa, sem fluxo de caixa registrado: a reserva não foi avaliada."
                .into(),
        );
    } else {
        kinds.push(AlertKind::ReserveShortfall);
        conditions.extend(reserve_condition(&reserve));
    }

    match base.limits.sharp_drop {
        Some(rule) => {
            let twr = portfolio_twr(store, None, today)?;
            match period_return_pct(&twr.series, today, rule.days) {
                Some(return_pct) => {
                    kinds.push(AlertKind::SharpDrop);
                    conditions.extend(sharp_drop_condition(&rule, Some(return_pct)));
                }
                None => notes.push(format!(
                    "A série da rentabilidade não alcança {} dias: a queda acentuada não foi avaliada.",
                    rule.days
                )),
            }
        }
        None => kinds.push(AlertKind::SharpDrop),
    }

    Ok(AlertEvaluation {
        scope: AlertScope::kinds(&kinds),
        conditions,
        reopen_step: Decimal::ZERO,
        notes,
    })
}

/// `routine_failed:<routine>` from the latest finished runs.
pub fn evaluate_routine_result(
    store: &dyn StoreRead,
    routine: &str,
) -> Result<AlertEvaluation, AppError> {
    let consecutive = consecutive_failures(store, routine)?;
    Ok(AlertEvaluation {
        scope: AlertScope::key(
            AlertKind::RoutineFailed,
            format!("routine_failed:{routine}"),
        ),
        conditions: routine_failed_condition(routine, consecutive)
            .into_iter()
            .collect(),
        reopen_step: Decimal::ZERO,
        notes: Vec::new(),
    })
}

/// `integrity:database` from the result of `integrity_check`.
pub fn evaluate_integrity(integrity_ok: bool) -> AlertEvaluation {
    AlertEvaluation {
        scope: AlertScope::key(AlertKind::Integrity, "integrity:database"),
        conditions: integrity_condition(integrity_ok).into_iter().collect(),
        reopen_step: Decimal::ZERO,
        notes: Vec::new(),
    }
}

/// `darf_due_reminder` and `tax_month_assess`: one condition per DARF with a balance to pay.
/// The alert of a DARF that was paid, or that a new assessment no longer finds, resolves.
pub fn evaluate_darf_due(store: &dyn StoreRead, today: Date) -> Result<AlertEvaluation, AppError> {
    let config = routine_config(store, DARF_DUE_REMINDER)?;
    let urgent_days = config_days(&config, "urgent_days", DEFAULT_DARF_URGENT_DAYS)?;
    let facts: Vec<DarfDueFacts> = closed_darfs(store, today)?
        .iter()
        .filter(|darf| is_open_darf(darf))
        .map(|darf| DarfDueFacts {
            tax: darf.tax.as_str().to_string(),
            tax_label: darf.label.clone(),
            period: darf.period.first_day(),
            revenue_code: darf.revenue_code.clone(),
            due_date: darf.due_date,
            total_brl: round_output_2(darf.total_brl),
            balance_brl: round_output_2(darf.balance_brl),
        })
        .collect();
    Ok(AlertEvaluation {
        scope: AlertScope::kinds(&[AlertKind::DarfDue]),
        conditions: darf_due_conditions(&facts, today, urgent_days),
        reopen_step: Decimal::ZERO,
        notes: Vec::new(),
    })
}

/// Reconciles the DARF alerts inside a write that changed what is owed: a payment, a loss
/// balance, or the undoing of either. The change is audited as `system:darf_due_reminder`.
pub fn reconcile_darf_alerts(
    tx: &mut dyn StoreWrite,
    today: Date,
    now_iso: &str,
) -> Result<AlertReconcileSummary, AppError> {
    let evaluation = evaluate_darf_due(tx, today)?;
    apply_alert_evaluation(tx, &evaluation, DARF_DUE_REMINDER, now_iso)
}

// ---------------------------------------------------------------------------
// Runners used by the scheduler
// ---------------------------------------------------------------------------

/// `tax_month_assess`: rebuilds the derived assessments and reconciles the DARF alerts, in
/// one transaction. The summary has counts only.
async fn run_tax_month_assess(service: &AppService) -> Result<Value, AppError> {
    let today = service.clock().today_sao_paulo();
    let now_iso = service.clock().now_utc_iso();
    let (rows, conditions, summary) = service
        .store()
        .with_write(false, move |tx| {
            let rows = refresh_tax_assessments(tx)?;
            let evaluation = evaluate_darf_due(tx, today)?;
            let summary = apply_alert_evaluation(tx, &evaluation, TAX_MONTH_ASSESS, &now_iso)?;
            Ok((rows, evaluation.conditions.len(), summary))
        })
        .await?;
    let mut out = summary.to_json();
    if let Value::Object(map) = &mut out {
        map.insert("as_of".into(), json!(today.to_string()));
        map.insert("evaluated".into(), json!(true));
        map.insert("conditions".into(), json!(conditions));
        map.insert("assessment_rows".into(), json!(rows));
    }
    Ok(out)
}

async fn apply_evaluation(
    service: &AppService,
    routine: &str,
    evaluation: AlertEvaluation,
) -> Result<AlertReconcileSummary, AppError> {
    let now_iso = service.clock().now_utc_iso();
    let routine = routine.to_string();
    service
        .store()
        .with_write(false, move |tx| {
            apply_alert_evaluation(tx, &evaluation, &routine, &now_iso)
        })
        .await
}

/// Runs one of the alert routines. The summary has counts only, never values.
pub async fn run_alert_routine(service: &AppService, routine: &str) -> Result<Value, AppError> {
    if routine == TAX_MONTH_ASSESS {
        return run_tax_month_assess(service).await;
    }
    let today = service.clock().today_sao_paulo();
    let name = routine.to_string();
    let evaluation = service
        .store()
        .with_read(move |store| match name.as_str() {
            STALE_DATA_CHECK => evaluate_stale_data(store, today).map(Some),
            DRIFT_CHECK => evaluate_drift(store, today),
            MATURITY_CHECK => evaluate_maturity(store, today).map(Some),
            MONTH_CLOSE_READY => evaluate_month_close(store, today).map(Some),
            RISK_CHECK => evaluate_risk(store, today).map(Some),
            DARF_DUE_REMINDER => evaluate_darf_due(store, today).map(Some),
            other => Err(AppError::not_found(
                format!("Rotina de alertas desconhecida: '{other}'."),
                ALERT_ROUTINES.iter().map(ToString::to_string).collect(),
            )),
        })
        .await?;

    let Some(evaluation) = evaluation else {
        return Ok(json!({
            "as_of": today.to_string(),
            "evaluated": false,
            "reason": "Sem política ativa: nada a avaliar.",
        }));
    };
    let conditions = evaluation.conditions.len();
    let notes = evaluation.notes.clone();
    let summary = apply_evaluation(service, routine, evaluation).await?;
    let mut out = summary.to_json();
    if let Value::Object(map) = &mut out {
        map.insert("as_of".into(), json!(today.to_string()));
        map.insert("evaluated".into(), json!(true));
        map.insert("conditions".into(), json!(conditions));
        if !notes.is_empty() {
            map.insert("notes".into(), json!(notes));
        }
    }
    Ok(out)
}

/// Keeps `routine_failed:<routine>` in step after each finished run, and
/// `integrity:database` after `integrity_check`. `error` is the run's error message.
///
/// An `integrity_check` that found problems raises the integrity alert, not a routine failure.
pub async fn record_routine_outcome(
    service: &AppService,
    routine: &str,
    error: Option<&str>,
) -> Result<AlertReconcileSummary, AppError> {
    let integrity_failed =
        routine == INTEGRITY_CHECK && error.is_some_and(|e| e.contains(INTEGRITY_FAILED_REF));
    let mut total = AlertReconcileSummary::default();
    if routine == INTEGRITY_CHECK && (error.is_none() || integrity_failed) {
        total += apply_evaluation(service, routine, evaluate_integrity(error.is_none())).await?;
    }
    if !integrity_failed {
        let name = routine.to_string();
        let evaluation = service
            .store()
            .with_read(move |store| evaluate_routine_result(store, &name))
            .await?;
        total += apply_evaluation(service, routine, evaluation).await?;
    }
    Ok(total)
}

// ---------------------------------------------------------------------------
// Hooks of `report_create`
// ---------------------------------------------------------------------------

/// Resolves the live month-close alert of `period` (`YYYY-MM`), if any. Returns its state
/// before the change, so that `audit_undo` can restore it.
pub fn resolve_month_close_alert(
    tx: &mut dyn StoreWrite,
    period: &str,
    now_iso: &str,
) -> Result<Option<AlertRecord>, AppError> {
    if parse_month_key(period).is_none() {
        return Ok(None);
    }
    let live = tx.list_alerts(&AlertFilter {
        statuses: LIVE_STATUSES.to_vec(),
        kind: Some(AlertKind::MonthClose),
        group_key: Some(month_close_group_key(period)),
        ..AlertFilter::default()
    })?;
    let Some(before) = live.into_iter().next() else {
        return Ok(None);
    };
    let mut after = before.clone();
    after.status = AlertStatus::Resolved;
    after.resolved_at = Some(now_iso.to_string());
    after.updated_at = now_iso.to_string();
    tx.update_alert(&after)?;
    Ok(Some(before))
}

// ---------------------------------------------------------------------------
// Hooks of `import_batch_commit` and `import_batch_discard`
// ---------------------------------------------------------------------------

/// Resolves the live `batch_review` alert of `batch_id`, if any, when the batch leaves
/// review (`fase-8-conexoes-automaticas.md`, section 2.9). Returns its state before the
/// change, for the audit trail and for `audit_undo`.
pub fn resolve_batch_review_alert(
    tx: &mut dyn StoreWrite,
    batch_id: i64,
    now_iso: &str,
) -> Result<Option<AlertRecord>, AppError> {
    let live = tx.list_alerts(&AlertFilter {
        statuses: LIVE_STATUSES.to_vec(),
        kind: Some(AlertKind::BatchReview),
        group_key: Some(batch_review_group_key(batch_id)),
        ..AlertFilter::default()
    })?;
    let Some(before) = live.into_iter().next() else {
        return Ok(None);
    };
    let mut after = before.clone();
    after.status = AlertStatus::Resolved;
    after.resolved_at = Some(now_iso.to_string());
    after.updated_at = now_iso.to_string();
    tx.update_alert(&after)?;
    Ok(Some(before))
}

/// Queues the notice of a report written by an `unattended` token.
pub fn queue_report_notification(
    tx: &mut dyn StoreWrite,
    report_id: i64,
    now_iso: &str,
) -> Result<NotificationRecord, AppError> {
    queue_notification(tx, None, Some(report_id), AlertSeverity::Info, now_iso)
}
