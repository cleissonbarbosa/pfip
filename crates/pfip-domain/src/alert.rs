//! Alerts (`docs/ia/rotinas.md`, "Alertas"): kinds, severity, lifecycle and reconciliation,
//! the conditions evaluated by the deterministic routines, the message templates for each
//! detail level and the notification dispatch rules (`docs/integracoes/notificacoes.md`).
//!
//! Titles and bodies never carry currency values: absolute amounts live only in `data`
//! (decimal text) and reach a message only at the `full` detail level.

use std::collections::{BTreeMap, BTreeSet};

use jiff::civil::{Date, Time};
use jiff::{SignedDuration, Timestamp};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::allocation::{AllocationStatus, ClassAllocationRow};
use crate::error::DomainError;
use crate::money::canonical_decimal;
use crate::money::round_output_2;
use crate::quality::{DataQualityReport, QualityIssue};
use crate::risk::{
    FgcCoverage, LimitBreach, LimitScope, ReserveCheck, ReserveRule, ReserveStatus, SharpDropRule,
};
use crate::wallet::{AssetReconciliation, ReadingSource, WalletStatus};

/// Consecutive backup failures from which the routine failure becomes urgent
/// (decided by the user on 2026-12-08, `fase-5-rotinas-e-avisos.md`).
pub const BACKUP_URGENT_AFTER_FAILURES: u32 = 2;
/// A notification that could not be delivered for this long is given up.
pub const NOTIFY_GIVE_UP_AFTER: SignedDuration = SignedDuration::from_hours(24);
/// Longest wait between two delivery attempts.
pub const NOTIFY_MAX_BACKOFF: SignedDuration = SignedDuration::from_mins(60);

// ---------------------------------------------------------------------------
// Enumerations
// ---------------------------------------------------------------------------

/// What an alert is about.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[schemars(description = "Tipo do alerta: o que ele descreve.")]
#[serde(rename_all = "snake_case")]
pub enum AlertKind {
    AllocationDrift,
    StaleValuation,
    MissingPrice,
    Maturity,
    MonthClose,
    RoutineFailed,
    Integrity,
    ConcentrationLimit,
    FgcLimit,
    ReserveShortfall,
    SharpDrop,
    DarfDue,
    WalletMismatch,
    BatchReview,
    ConnectionAttention,
}

impl AlertKind {
    /// Every kind, in a stable order.
    pub const ALL: [Self; 15] = [
        Self::AllocationDrift,
        Self::StaleValuation,
        Self::MissingPrice,
        Self::Maturity,
        Self::MonthClose,
        Self::RoutineFailed,
        Self::Integrity,
        Self::ConcentrationLimit,
        Self::FgcLimit,
        Self::ReserveShortfall,
        Self::SharpDrop,
        Self::DarfDue,
        Self::WalletMismatch,
        Self::BatchReview,
        Self::ConnectionAttention,
    ];

    /// Returns the canonical snake_case identifier.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AllocationDrift => "allocation_drift",
            Self::StaleValuation => "stale_valuation",
            Self::MissingPrice => "missing_price",
            Self::Maturity => "maturity",
            Self::MonthClose => "month_close",
            Self::RoutineFailed => "routine_failed",
            Self::Integrity => "integrity",
            Self::ConcentrationLimit => "concentration_limit",
            Self::FgcLimit => "fgc_limit",
            Self::ReserveShortfall => "reserve_shortfall",
            Self::SharpDrop => "sharp_drop",
            Self::DarfDue => "darf_due",
            Self::WalletMismatch => "wallet_mismatch",
            Self::BatchReview => "batch_review",
            Self::ConnectionAttention => "connection_attention",
        }
    }

    pub fn parse_str(value: &str) -> Result<Self, DomainError> {
        Self::ALL
            .into_iter()
            .find(|k| k.as_str() == value.trim())
            .ok_or_else(|| {
                DomainError::validation(
                    "kind",
                    format!("Tipo de alerta inválido: '{value}'."),
                    "Use allocation_drift, stale_valuation, missing_price, maturity, month_close, routine_failed, integrity, concentration_limit, fgc_limit, reserve_shortfall, sharp_drop, darf_due, wallet_mismatch, batch_review ou connection_attention.",
                )
            })
    }
}

/// How much an alert matters. Ordered: `Info < Attention < Urgent`.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Default,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[schemars(
    description = "Severidade do alerta, em ordem crescente: `info`, `attention`, `urgent`."
)]
#[serde(rename_all = "snake_case")]
pub enum AlertSeverity {
    Info,
    #[default]
    Attention,
    Urgent,
}

impl AlertSeverity {
    pub const ALL: [Self; 3] = [Self::Info, Self::Attention, Self::Urgent];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Attention => "attention",
            Self::Urgent => "urgent",
        }
    }

    pub fn parse_str(value: &str) -> Result<Self, DomainError> {
        Self::ALL
            .into_iter()
            .find(|s| s.as_str() == value.trim())
            .ok_or_else(|| {
                DomainError::validation(
                    "severity",
                    format!("Severidade inválida: '{value}'."),
                    "Use info, attention ou urgent.",
                )
            })
    }
}

/// Lifecycle status of an alert. `Open`, `Seen` and `Dismissed` are live; `Resolved` is final.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[schemars(
    description = "Situação do alerta. `open`, `seen` e `dismissed` estão vivos; `resolved` é final."
)]
#[serde(rename_all = "snake_case")]
pub enum AlertStatus {
    Open,
    Seen,
    Dismissed,
    Resolved,
}

impl AlertStatus {
    pub const ALL: [Self; 4] = [Self::Open, Self::Seen, Self::Dismissed, Self::Resolved];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Seen => "seen",
            Self::Dismissed => "dismissed",
            Self::Resolved => "resolved",
        }
    }

    pub fn parse_str(value: &str) -> Result<Self, DomainError> {
        Self::ALL
            .into_iter()
            .find(|s| s.as_str() == value.trim())
            .ok_or_else(|| {
                DomainError::validation(
                    "status",
                    format!("Situação de alerta inválida: '{value}'."),
                    "Use open, seen, dismissed ou resolved.",
                )
            })
    }

    /// True while the alert still holds its group key.
    pub fn is_live(self) -> bool {
        self != Self::Resolved
    }
}

/// What the alert points at, so the dashboard can link to its screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "Tipo do assunto do alerta, para o dashboard levar à tela certa.")]
#[serde(rename_all = "snake_case")]
pub enum AlertSubjectKind {
    Account,
    Asset,
    Position,
    Class,
    Month,
    Routine,
    System,
    Issuer,
    Institution,
    Portfolio,
    // An import batch (phase 8, `batch_review`). A plain comment keeps the JSON schema a
    // flat enum.
    ImportBatch,
}

impl AlertSubjectKind {
    pub const ALL: [Self; 11] = [
        Self::Account,
        Self::Asset,
        Self::Position,
        Self::Class,
        Self::Month,
        Self::Routine,
        Self::System,
        Self::Issuer,
        Self::Institution,
        Self::Portfolio,
        Self::ImportBatch,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Account => "account",
            Self::Asset => "asset",
            Self::Position => "position",
            Self::Class => "class",
            Self::Month => "month",
            Self::Routine => "routine",
            Self::System => "system",
            Self::Issuer => "issuer",
            Self::Institution => "institution",
            Self::Portfolio => "portfolio",
            Self::ImportBatch => "import_batch",
        }
    }

    pub fn parse_str(value: &str) -> Result<Self, DomainError> {
        Self::ALL
            .into_iter()
            .find(|s| s.as_str() == value.trim())
            .ok_or_else(|| {
                DomainError::validation(
                    "subject_kind",
                    format!("Assunto de alerta inválido: '{value}'."),
                    "Use account, asset, position, class, month, routine, system, issuer, institution, portfolio ou import_batch.",
                )
            })
    }
}

/// How much a notification message reveals (`docs/integracoes/notificacoes.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NotifyDetail {
    Minimal,
    #[default]
    PercentOnly,
    Full,
}

impl NotifyDetail {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Minimal => "minimal",
            Self::PercentOnly => "percent_only",
            Self::Full => "full",
        }
    }

    pub fn parse_str(value: &str) -> Result<Self, DomainError> {
        match value.trim() {
            "minimal" => Ok(Self::Minimal),
            "percent_only" => Ok(Self::PercentOnly),
            "full" => Ok(Self::Full),
            other => Err(DomainError::validation(
                "detail",
                format!("Nível de detalhe inválido: '{other}'."),
                "Use minimal, percent_only ou full.",
            )),
        }
    }
}

// ---------------------------------------------------------------------------
// Conditions and reconciliation
// ---------------------------------------------------------------------------

/// A condition that is true now, as evaluated by a routine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertCondition {
    pub kind: AlertKind,
    pub severity: AlertSeverity,
    pub group_key: String,
    pub subject_kind: AlertSubjectKind,
    pub subject_ref: String,
    pub subject_label: String,
    pub title: String,
    pub body: String,
    /// Structured values (decimal text). `magnitude`, when present, measures how bad the
    /// condition is, for reopening a dismissed alert.
    pub data: Value,
}

/// A live alert (or a resolved one, which reconciliation ignores) as stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveAlert {
    pub id: i64,
    pub kind: AlertKind,
    pub severity: AlertSeverity,
    pub status: AlertStatus,
    pub group_key: String,
    pub subject_kind: AlertSubjectKind,
    pub subject_ref: String,
    pub subject_label: String,
    pub title: String,
    pub body: String,
    pub data: Value,
}

impl LiveAlert {
    /// Builds the stored form of a condition.
    pub fn from_condition(id: i64, status: AlertStatus, condition: &AlertCondition) -> Self {
        Self {
            id,
            kind: condition.kind,
            severity: condition.severity,
            status,
            group_key: condition.group_key.clone(),
            subject_kind: condition.subject_kind,
            subject_ref: condition.subject_ref.clone(),
            subject_label: condition.subject_label.clone(),
            title: condition.title.clone(),
            body: condition.body.clone(),
            data: condition.data.clone(),
        }
    }

    fn same_content(&self, c: &AlertCondition) -> bool {
        self.kind == c.kind
            && self.severity == c.severity
            && self.subject_kind == c.subject_kind
            && self.subject_ref == c.subject_ref
            && self.subject_label == c.subject_label
            && self.title == c.title
            && self.body == c.body
            && self.data == c.data
    }
}

/// One change decided by [`reconcile_alerts`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AlertChange {
    /// No live alert for the key: create one, `open`.
    Create(AlertCondition),
    /// Same or lower severity: update the content, keep the status.
    Refresh {
        alert_id: i64,
        condition: AlertCondition,
    },
    /// Higher severity: update the content and go back to `open`.
    Escalate {
        alert_id: i64,
        condition: AlertCondition,
    },
    /// Dismissed alert that worsened past the step: update and go back to `open`.
    Reopen {
        alert_id: i64,
        condition: AlertCondition,
    },
    /// The condition is gone.
    Resolve { alert_id: i64 },
}

impl AlertChange {
    /// True when the change deserves a notification (subject to the channel settings).
    pub fn notifies(&self) -> bool {
        matches!(
            self,
            Self::Create(_) | Self::Escalate { .. } | Self::Reopen { .. }
        )
    }

    /// The existing alert the change applies to (`None` for a creation).
    pub fn alert_id(&self) -> Option<i64> {
        match self {
            Self::Create(_) => None,
            Self::Refresh { alert_id, .. }
            | Self::Escalate { alert_id, .. }
            | Self::Reopen { alert_id, .. }
            | Self::Resolve { alert_id } => Some(*alert_id),
        }
    }
}

fn magnitude(data: &Value) -> Option<Decimal> {
    data.get("magnitude")
        .and_then(Value::as_str)
        .and_then(|s| Decimal::from_str_exact(s).ok())
}

/// Compares the conditions true now with the live alerts of the kinds the caller owns and
/// returns the changes (`fase-5-rotinas-e-avisos.md`, section 2.1).
///
/// The caller passes only the alerts it owns: a routine never resolves another routine's
/// alerts. `reopen_step` is the worsening, in the unit of `data.magnitude`, past the value
/// recorded at dismissal that reopens a dismissed alert. Resolved alerts in `live` are ignored.
pub fn reconcile_alerts(
    conditions: &[AlertCondition],
    live: &[LiveAlert],
    reopen_step: Decimal,
) -> Vec<AlertChange> {
    let by_key: BTreeMap<&str, &LiveAlert> = live
        .iter()
        .filter(|a| a.status.is_live())
        .map(|a| (a.group_key.as_str(), a))
        .collect();

    let mut true_keys: BTreeSet<&str> = BTreeSet::new();
    let mut changes = Vec::new();

    for condition in conditions {
        if !true_keys.insert(condition.group_key.as_str()) {
            continue;
        }
        let Some(alert) = by_key.get(condition.group_key.as_str()) else {
            changes.push(AlertChange::Create(condition.clone()));
            continue;
        };
        let alert_id = alert.id;
        if condition.severity > alert.severity {
            changes.push(AlertChange::Escalate {
                alert_id,
                condition: condition.clone(),
            });
        } else if alert.status == AlertStatus::Dismissed {
            let worsened = match (magnitude(&condition.data), magnitude(&alert.data)) {
                (Some(now), Some(then)) => now > then + reopen_step,
                _ => false,
            };
            if worsened {
                changes.push(AlertChange::Reopen {
                    alert_id,
                    condition: condition.clone(),
                });
            }
        } else if !alert.same_content(condition) {
            changes.push(AlertChange::Refresh {
                alert_id,
                condition: condition.clone(),
            });
        }
    }

    for alert in live.iter().filter(|a| a.status.is_live()) {
        if !true_keys.contains(alert.group_key.as_str()) {
            changes.push(AlertChange::Resolve { alert_id: alert.id });
        }
    }
    changes
}

// ---------------------------------------------------------------------------
// Conditions of the deterministic routines
// ---------------------------------------------------------------------------

/// `drift_check`: one condition per class outside the band of the active policy.
pub fn drift_conditions(rows: &[ClassAllocationRow]) -> Vec<AlertCondition> {
    rows.iter()
        .filter(|r| r.status != AllocationStatus::WithinBand)
        .map(|r| {
            let side = if r.status == AllocationStatus::Overweight {
                "acima"
            } else {
                "abaixo"
            };
            AlertCondition {
                kind: AlertKind::AllocationDrift,
                severity: AlertSeverity::Attention,
                group_key: format!("allocation_drift:class:{}", r.allocation_class_id),
                subject_kind: AlertSubjectKind::Class,
                subject_ref: r.allocation_class_id.to_string(),
                subject_label: r.class_name.clone(),
                title: format!("A classe {} está {side} da banda", r.class_name),
                body: drift_body(
                    r.actual_pct,
                    r.target_pct,
                    r.lower_bound_pct,
                    r.upper_bound_pct,
                    None,
                ),
                data: json!({
                    "allocation_class_id": r.allocation_class_id,
                    "class_name": r.class_name,
                    "status": r.status.as_str(),
                    "actual_pct": fixed2(r.actual_pct),
                    "target_pct": fixed2(r.target_pct),
                    "lower_bound_pct": fixed2(r.lower_bound_pct),
                    "upper_bound_pct": fixed2(r.upper_bound_pct),
                    "deviation_pct": fixed2(r.deviation_pct),
                    "value_brl": fixed2(r.value_brl),
                    "deviation_amount_brl": fixed2(r.deviation_amount_brl),
                    "magnitude": fixed2(r.deviation_pct.abs()),
                }),
            }
        })
        .collect()
}

fn drift_body(
    actual: Decimal,
    target: Decimal,
    lower: Decimal,
    upper: Decimal,
    value: Option<Decimal>,
) -> String {
    let value_note = value
        .map(|v| format!(" ({})", money_br(v)))
        .unwrap_or_default();
    format!(
        "Atual {}%{value_note}, alvo {}%, banda de {}% a {}%.",
        pct_br(actual),
        pct_br(target),
        pct_br(lower),
        pct_br(upper)
    )
}

/// `risk_check`: one condition per policy limit exceeded (`fase-6-risco-e-projecoes.md`,
/// section 2.7). A share exactly at the limit is not a breach, as [`crate::risk::compute_concentration`]
/// already decides.
pub fn concentration_conditions(breaches: &[LimitBreach]) -> Vec<AlertCondition> {
    breaches
        .iter()
        .map(|b| {
            let (subject_kind, noun) = match b.scope {
                LimitScope::Asset => (AlertSubjectKind::Asset, "Ativo"),
                LimitScope::Issuer => (AlertSubjectKind::Issuer, "Emissor"),
                LimitScope::Institution => (AlertSubjectKind::Institution, "Instituição"),
            };
            AlertCondition {
                kind: AlertKind::ConcentrationLimit,
                severity: AlertSeverity::Attention,
                group_key: format!("concentration_limit:{}:{}", b.scope.as_str(), b.key),
                subject_kind,
                subject_ref: b.key.clone(),
                subject_label: b.label.clone(),
                title: format!("Concentração acima do teto: {}", b.label),
                body: format!(
                    "{noun} com {}% da carteira investível; o teto da política é {}%.",
                    pct_br(b.share_pct),
                    pct_br(b.limit_pct)
                ),
                data: json!({
                    "scope": b.scope.as_str(),
                    "key": b.key,
                    "label": b.label,
                    "value_brl": fixed2(b.value_brl),
                    "share_pct": fixed2(b.share_pct),
                    "limit_pct": fixed2(b.limit_pct),
                    "excess_brl": fixed2(b.excess_brl),
                    "magnitude": fixed2(b.share_pct),
                }),
            }
        })
        .collect()
}

/// `risk_check`: one condition per issuer group whose covered investments pass the FGC
/// limit per institution.
pub fn fgc_conditions(fgc: &FgcCoverage) -> Vec<AlertCondition> {
    let limit = fgc.rule_set.per_institution_limit;
    fgc.groups
        .iter()
        .filter(|g| g.above_limit_brl > Decimal::ZERO)
        .map(|g| {
            let above_pct = if limit.is_zero() {
                Decimal::ZERO
            } else {
                g.above_limit_brl / limit * Decimal::ONE_HUNDRED
            };
            AlertCondition {
                kind: AlertKind::FgcLimit,
                severity: AlertSeverity::Attention,
                group_key: format!("fgc_limit:issuer:{}", g.key),
                subject_kind: AlertSubjectKind::Issuer,
                subject_ref: g.key.clone(),
                subject_label: g.label.clone(),
                title: format!("Acima do limite do FGC: {}", g.label),
                body: format!(
                    "Os investimentos cobertos deste emissor passam {}% do limite por instituição; o excedente não tem garantia do FGC.",
                    pct_br(above_pct)
                ),
                data: json!({
                    "issuer_group": g.label,
                    "rule_set": fgc.rule_set.id,
                    "covered_brl": fixed2(g.covered_brl),
                    "limit_brl": fixed2(limit),
                    "within_limit_brl": fixed2(g.within_limit_brl),
                    "above_limit_brl": fixed2(g.above_limit_brl),
                    "above_limit_pct": fixed2(above_pct),
                    "magnitude": fixed2(above_pct),
                }),
            }
        })
        .collect()
}

/// `risk_check`: the reserve condition, when the immediately available value is below the
/// reserve the policy asks for. Exactly the reserve is enough.
pub fn reserve_condition(check: &ReserveCheck) -> Option<AlertCondition> {
    if check.status != ReserveStatus::Short {
        return None;
    }
    let required = check.required?;
    let coverage_pct = if required.is_zero() {
        Decimal::ZERO
    } else {
        check.available / required * Decimal::ONE_HUNDRED
    };
    let mut data = json!({
        "required_brl": fixed2(required),
        "available_brl": fixed2(check.available),
        "shortfall_brl": fixed2(check.shortfall.unwrap_or_default()),
        "coverage_pct": fixed2(coverage_pct),
        "magnitude": fixed2(Decimal::ONE_HUNDRED - coverage_pct),
    });
    match check.rule {
        Some(ReserveRule::Amount(_)) => {
            data["rule"] = json!("amount");
        }
        Some(ReserveRule::MonthsOfExpenses(months)) => {
            data["rule"] = json!("months_of_expenses");
            data["months"] = json!(months.normalize().to_string());
            if let Some(expense) = check.monthly_expense {
                data["monthly_expense_brl"] = json!(fixed2(expense));
            }
        }
        None => {}
    }
    Some(AlertCondition {
        kind: AlertKind::ReserveShortfall,
        severity: AlertSeverity::Attention,
        group_key: "reserve_shortfall".to_string(),
        subject_kind: AlertSubjectKind::Portfolio,
        subject_ref: "portfolio".to_string(),
        subject_label: "Carteira".to_string(),
        title: "Reserva abaixo do pedido pela política".to_string(),
        body: format!(
            "O disponível imediato cobre {}% da reserva pedida pela política.",
            pct_br(coverage_pct)
        ),
        data,
    })
}

/// `risk_check`: the sharp drop condition. `return_pct` is the investable TWR over the
/// rule's `days`, in percent ([`crate::risk_history::period_return_pct`]); `None` when the
/// series does not reach that far back. A fall exactly at the limit does not alert.
pub fn sharp_drop_condition(
    rule: &SharpDropRule,
    return_pct: Option<Decimal>,
) -> Option<AlertCondition> {
    let return_pct = return_pct?;
    let drop = -return_pct;
    if drop <= rule.pct {
        return None;
    }
    Some(AlertCondition {
        kind: AlertKind::SharpDrop,
        severity: AlertSeverity::Attention,
        group_key: "sharp_drop".to_string(),
        subject_kind: AlertSubjectKind::Portfolio,
        subject_ref: "portfolio".to_string(),
        subject_label: "Carteira".to_string(),
        title: "Queda acentuada da carteira".to_string(),
        body: format!(
            "A carteira investível caiu {}% em {} dias; o aviso da política é para quedas acima de {}%.",
            pct_br(drop),
            rule.days,
            pct_br(rule.pct)
        ),
        data: json!({
            "return_pct": fixed2(return_pct),
            "drop_pct": fixed2(drop),
            "limit_pct": fixed2(rule.pct),
            "days": rule.days,
            "magnitude": fixed2(drop),
        }),
    })
}

/// `stale_data_check`: one condition per stale or missing item of the data quality report.
pub fn stale_conditions(report: &DataQualityReport) -> Vec<AlertCondition> {
    report
        .stale_valuations
        .iter()
        .map(|i| issue_condition(AlertKind::StaleValuation, i))
        .chain(
            report
                .missing_prices
                .iter()
                .map(|i| issue_condition(AlertKind::MissingPrice, i)),
        )
        .collect()
}

fn issue_condition(kind: AlertKind, issue: &QualityIssue) -> AlertCondition {
    let (group_key, subject_kind, subject_ref, label) = match (issue.asset_id, &issue.asset_name) {
        (Some(asset_id), name) => (
            format!(
                "{}:account:{}:asset:{asset_id}",
                kind.as_str(),
                issue.account_id
            ),
            AlertSubjectKind::Position,
            format!("{}:{asset_id}", issue.account_id),
            name.clone().unwrap_or_else(|| issue.account_name.clone()),
        ),
        (None, _) => (
            format!("{}:account:{}", kind.as_str(), issue.account_id),
            AlertSubjectKind::Account,
            issue.account_id.to_string(),
            issue.account_name.clone(),
        ),
    };

    let (title, main) = if kind == AlertKind::StaleValuation {
        let main = match (issue.last_date, issue.age_days, issue.threshold_days) {
            (Some(last), Some(age), Some(threshold)) => format!(
                "Último valor em {}, há {}; o prazo é de {}.",
                date_br(last),
                plural(age, "dia", "dias"),
                plural(i64::from(threshold), "dia", "dias")
            ),
            (Some(last), _, _) => format!("Último valor em {}.", date_br(last)),
            _ => issue.reason.clone(),
        };
        (format!("Valor vencido: {label}"), main)
    } else {
        (format!("Sem valor: {label}"), issue.reason.clone())
    };
    let body = if issue.asset_id.is_some() {
        format!("{main} Conta: {}.", issue.account_name)
    } else {
        main
    };

    let mut data = Map::new();
    data.insert("account_id".into(), json!(issue.account_id));
    data.insert("account_name".into(), json!(issue.account_name));
    if let Some(id) = issue.asset_id {
        data.insert("asset_id".into(), json!(id));
    }
    if let Some(name) = &issue.asset_name {
        data.insert("asset_name".into(), json!(name));
    }
    if let Some(last) = issue.last_date {
        data.insert("last_date".into(), json!(last.to_string()));
    }
    if let Some(age) = issue.age_days {
        data.insert("age_days".into(), json!(age));
    }
    if let Some(threshold) = issue.threshold_days {
        data.insert("threshold_days".into(), json!(threshold));
    }
    data.insert("reason".into(), json!(issue.reason));

    AlertCondition {
        kind,
        severity: AlertSeverity::Attention,
        group_key,
        subject_kind,
        subject_ref,
        subject_label: label,
        title,
        body,
        data: Value::Object(data),
    }
}

/// A held fixed-income title with a maturity date (`terms.maturity_date`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaturityInput {
    pub account_id: i64,
    pub account_name: String,
    pub asset_id: i64,
    pub asset_name: String,
    pub quantity: Decimal,
    pub maturity_date: Date,
    pub value_brl: Option<Decimal>,
}

/// `maturity_check`: positions with quantity whose maturity is at most `horizon_days` away,
/// including titles already matured and still held.
pub fn maturity_conditions(
    today: Date,
    horizon_days: i64,
    items: &[MaturityInput],
) -> Vec<AlertCondition> {
    items
        .iter()
        .filter(|i| i.quantity > Decimal::ZERO)
        .filter_map(|i| {
            let days_left = i64::from(today.until(i.maturity_date).ok()?.get_days());
            (days_left <= horizon_days).then(|| maturity_condition(i, days_left))
        })
        .collect()
}

fn maturity_condition(item: &MaturityInput, days_left: i64) -> AlertCondition {
    let when = date_br(item.maturity_date);
    let title = if days_left >= 0 {
        format!("{} vence em {when}", item.asset_name)
    } else {
        format!("{} venceu em {when}", item.asset_name)
    };
    let main = match days_left {
        d if d < 0 => "Venceu; registre o resgate.".to_string(),
        0 => "Vence hoje.".to_string(),
        1 => "Falta 1 dia.".to_string(),
        d => format!("Faltam {d} dias."),
    };
    let mut data = Map::new();
    data.insert("account_id".into(), json!(item.account_id));
    data.insert("account_name".into(), json!(item.account_name));
    data.insert("asset_id".into(), json!(item.asset_id));
    data.insert("asset_name".into(), json!(item.asset_name));
    data.insert(
        "maturity_date".into(),
        json!(item.maturity_date.to_string()),
    );
    data.insert("days_left".into(), json!(days_left));
    if let Some(value) = item.value_brl {
        data.insert("value_brl".into(), json!(fixed2(value)));
    }
    AlertCondition {
        kind: AlertKind::Maturity,
        severity: AlertSeverity::Attention,
        group_key: format!(
            "maturity:account:{}:asset:{}",
            item.account_id, item.asset_id
        ),
        subject_kind: AlertSubjectKind::Position,
        subject_ref: format!("{}:{}", item.account_id, item.asset_id),
        subject_label: item.asset_name.clone(),
        title,
        body: format!("{main} Conta: {}.", item.account_name),
        data: Value::Object(data),
    }
}

/// What `month_close_ready` counted for one month (all counted by code).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonthCloseFacts {
    /// First day of the month.
    pub month: Date,
    /// A `monthly_close` report already exists for the month.
    pub has_report: bool,
    pub cashflow_recorded: bool,
    /// Stale declared values on the last day of the month.
    pub stale_count: usize,
    /// Positions without a value on the last day of the month.
    pub missing_count: usize,
    /// Import batches waiting for review.
    pub pending_batches: usize,
}

/// `month_close_ready`: one condition per month without a `monthly_close` report.
pub fn month_close_conditions(facts: &[MonthCloseFacts]) -> Vec<AlertCondition> {
    facts
        .iter()
        .filter(|f| !f.has_report)
        .map(|f| {
            let key = month_key(f.month);
            let label = month_label(f.month);
            let mut todo = Vec::new();
            if !f.cashflow_recorded {
                todo.push("registrar o fluxo de caixa do mês".to_string());
            }
            if f.stale_count > 0 {
                todo.push(format!(
                    "atualizar {}",
                    plural(count(f.stale_count), "valor vencido", "valores vencidos")
                ));
            }
            if f.missing_count > 0 {
                todo.push(format!(
                    "avaliar {}",
                    plural(
                        count(f.missing_count),
                        "posição sem valor",
                        "posições sem valor"
                    )
                ));
            }
            if f.pending_batches > 0 {
                todo.push(format!(
                    "revisar {}",
                    plural(
                        count(f.pending_batches),
                        "lote de importação",
                        "lotes de importação"
                    )
                ));
            }
            let body = if todo.is_empty() {
                "O mês terminou e os dados estão prontos para o fechamento.".to_string()
            } else {
                format!("O mês terminou. Antes de fechar: {}.", todo.join("; "))
            };
            AlertCondition {
                kind: AlertKind::MonthClose,
                severity: AlertSeverity::Attention,
                group_key: month_close_group_key(&key),
                subject_kind: AlertSubjectKind::Month,
                subject_ref: key.clone(),
                subject_label: label.clone(),
                title: format!("Fechamento de {label}"),
                body,
                data: json!({
                    "month": key,
                    "cashflow_recorded": f.cashflow_recorded,
                    "stale_count": f.stale_count,
                    "missing_count": f.missing_count,
                    "pending_batches": f.pending_batches,
                }),
            }
        })
        .collect()
}

/// Group key of the month-close alert of a month (`YYYY-MM`).
pub fn month_close_group_key(period: &str) -> String {
    format!("month_close:{period}")
}

/// A DARF to pay, as the tax assessment derived it
/// (`fase-7-impostos.md`, section 2.14).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DarfDueFacts {
    /// Tax the DARF pays: `exchange` or `crypto`.
    pub tax: String,
    /// Name of the tax for the person.
    pub tax_label: String,
    /// First day of the assessment month.
    pub period: Date,
    pub revenue_code: String,
    pub due_date: Date,
    /// Tax of the period plus what earlier periods carried.
    pub total_brl: Decimal,
    /// What is left to pay.
    pub balance_brl: Decimal,
}

/// Group key of the alert of one DARF: `darf_due:<tax>:<YYYY-MM>`.
pub fn darf_due_group_key(tax: &str, period: &str) -> String {
    format!("darf_due:{tax}:{period}")
}

/// `darf_due_reminder`: one condition per DARF with a balance to pay. `attention`, and
/// `urgent` from `urgent_days` calendar days before the due date on. Title and body carry no
/// currency value: the values are in `data`.
pub fn darf_due_conditions(
    facts: &[DarfDueFacts],
    today: Date,
    urgent_days: i64,
) -> Vec<AlertCondition> {
    facts
        .iter()
        .filter(|f| f.balance_brl > Decimal::ZERO)
        .filter_map(|f| {
            let days_left = i64::from(today.until(f.due_date).ok()?.get_days());
            let overdue = days_left < 0;
            let key = month_key(f.period);
            let label = month_label(f.period);
            let when = date_br(f.due_date);
            let title = if overdue {
                format!("DARF de {label} vencido")
            } else {
                format!("DARF de {label} a pagar")
            };
            let deadline = match days_left {
                d if d < 0 => {
                    format!("Venceu em {when}: o pagamento em atraso leva multa e juros.")
                }
                0 => format!("Vence hoje, {when}."),
                _ => format!("Vence em {when}."),
            };
            Some(AlertCondition {
                kind: AlertKind::DarfDue,
                severity: if days_left <= urgent_days {
                    AlertSeverity::Urgent
                } else {
                    AlertSeverity::Attention
                },
                group_key: darf_due_group_key(&f.tax, &key),
                subject_kind: AlertSubjectKind::Month,
                subject_ref: key.clone(),
                subject_label: label,
                title,
                body: format!("{}, código {}. {deadline}", f.tax_label, f.revenue_code),
                data: json!({
                    "tax": f.tax,
                    "period": key,
                    "revenue_code": f.revenue_code,
                    "due_date": f.due_date.to_string(),
                    "days_left": days_left,
                    "overdue": overdue,
                    "total_brl": fixed2(f.total_brl),
                    "balance_brl": fixed2(f.balance_brl),
                }),
            })
        })
        .collect()
}

/// One reading of the balances of an account, as `wallet_sync` or `coinbase_sync` made it
/// (`fase-8-conexoes-automaticas.md`, section 2.6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalletMismatchFacts {
    pub account_id: i64,
    pub account_name: String,
    pub source: ReadingSource,
    /// UTC instant of the reading (RFC 3339).
    pub read_at: String,
    /// Symbol of each asset, or its name when it has none, for the title.
    pub asset_labels: BTreeMap<i64, String>,
}

/// Group key of the alert of one asset of one account:
/// `wallet_mismatch:<account_id>:<asset_id>`.
pub fn wallet_mismatch_group_key(account_id: i64, asset_id: i64) -> String {
    format!("wallet_mismatch:{account_id}:{asset_id}")
}

/// What one reading does to the `wallet_mismatch` alerts of the account.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WalletMismatchPlan {
    /// One condition per asset in `mismatch`, `not_in_ledger` or `not_on_chain`.
    pub conditions: Vec<AlertCondition>,
    /// Group keys of the assets that read `match`: their live alert is resolved.
    pub resolve: Vec<String>,
    /// Group keys of the assets in `unreadable` or `not_tracked`: their live alert stays
    /// as it is.
    pub keep: Vec<String>,
}

/// Builds the conditions of the `wallet_mismatch` alert from a reconciliation
/// (`fase-8-conexoes-automaticas.md`, section 2.6). Severity `attention`; the title and the
/// body carry no quantity, which lives only in `data`, as decimal text.
pub fn wallet_mismatch_plan(
    facts: &WalletMismatchFacts,
    reconciliations: &[AssetReconciliation],
) -> WalletMismatchPlan {
    let mut plan = WalletMismatchPlan::default();
    for item in reconciliations {
        let key = wallet_mismatch_group_key(facts.account_id, item.asset_id);
        if item.status == WalletStatus::Match {
            plan.resolve.push(key);
            continue;
        }
        if item.status.is_inconclusive() {
            plan.keep.push(key);
            continue;
        }
        let (Some(chain), Some(difference)) = (item.chain_quantity, item.difference) else {
            plan.keep.push(key);
            continue;
        };
        let symbol = facts
            .asset_labels
            .get(&item.asset_id)
            .cloned()
            .unwrap_or_else(|| format!("ativo {}", item.asset_id));
        let read_where = match facts.source {
            ReadingSource::WalletSync => "na rede",
            ReadingSource::CoinbaseSync => "na Coinbase",
            ReadingSource::PluggySync => "na instituição",
        };
        let body = match item.status {
            WalletStatus::NotInLedger => {
                format!("Há saldo {read_where} e nenhuma posição nos lançamentos.")
            }
            WalletStatus::NotOnChain => {
                format!("Há posição nos lançamentos, e o saldo lido {read_where} é zero.")
            }
            _ => format!(
                "A quantidade lida {read_where} é diferente da posição calculada pelos lançamentos."
            ),
        };
        plan.conditions.push(AlertCondition {
            kind: AlertKind::WalletMismatch,
            severity: AlertSeverity::Attention,
            group_key: key,
            subject_kind: AlertSubjectKind::Account,
            subject_ref: facts.account_id.to_string(),
            subject_label: facts.account_name.clone(),
            title: format!(
                "Saldo de {symbol} na {} diferente do registro",
                facts.account_name
            ),
            body,
            data: json!({
                "chain_quantity": canonical_decimal(chain),
                "ledger_quantity": canonical_decimal(item.ledger_quantity),
                "difference": canonical_decimal(difference),
                "status": item.status.as_str(),
                "read_at": facts.read_at,
                "source": facts.source.as_str(),
            }),
        });
    }
    plan
}

/// The changes one reading makes to the `wallet_mismatch` alerts of its account.
///
/// `live` may hold any alert: only the `wallet_mismatch` alerts of `facts.account_id` are
/// considered. An asset in `unreadable` or `not_tracked` keeps its alert as it is. Any other
/// live alert of the account without a condition now is resolved: the asset read `match`,
/// or its chain and ledger quantities are both zero, which is the same.
pub fn wallet_mismatch_changes(
    facts: &WalletMismatchFacts,
    reconciliations: &[AssetReconciliation],
    live: &[LiveAlert],
) -> Vec<AlertChange> {
    let plan = wallet_mismatch_plan(facts, reconciliations);
    let prefix = format!("wallet_mismatch:{}:", facts.account_id);
    let keep: BTreeSet<&str> = plan.keep.iter().map(String::as_str).collect();
    let owned: Vec<LiveAlert> = live
        .iter()
        .filter(|a| a.kind == AlertKind::WalletMismatch)
        .filter(|a| a.group_key.starts_with(&prefix))
        .filter(|a| !keep.contains(a.group_key.as_str()))
        .cloned()
        .collect();
    reconcile_alerts(&plan.conditions, &owned, Decimal::ZERO)
}

/// An import batch created by `coinbase_sync` or `pluggy_sync` and left for review
/// (`fase-8-conexoes-automaticas.md`, section 2.9; `fase-9-open-finance.md`, section 2.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchReviewFacts {
    pub batch_id: i64,
    /// The routine that created the batch: `coinbase_sync` or `pluggy_sync`.
    pub source: ReadingSource,
    /// Name of the account of the batch, for the body.
    pub account_name: String,
    pub entries: u32,
    /// Validation blocks.
    pub blocks: u32,
    /// Validation warnings.
    pub warnings: u32,
}

/// Group key of the alert of one batch: `batch_review:<batch_id>`.
pub fn batch_review_group_key(batch_id: i64) -> String {
    format!("batch_review:{batch_id}")
}

/// `coinbase_sync` and `pluggy_sync`: the batch waits for review. `info`, or `attention` when the validation
/// has a block. The alert is resolved when the batch is committed or discarded.
pub fn batch_review_condition(facts: &BatchReviewFacts) -> AlertCondition {
    let severity = if facts.blocks > 0 {
        AlertSeverity::Attention
    } else {
        AlertSeverity::Info
    };
    let checks = format!(
        "{} e {}",
        plural(i64::from(facts.blocks), "bloqueio", "bloqueios"),
        plural(i64::from(facts.warnings), "aviso", "avisos")
    );
    AlertCondition {
        kind: AlertKind::BatchReview,
        severity,
        group_key: batch_review_group_key(facts.batch_id),
        subject_kind: AlertSubjectKind::ImportBatch,
        subject_ref: facts.batch_id.to_string(),
        subject_label: format!("Lote {}", facts.batch_id),
        title: match facts.source {
            ReadingSource::PluggySync => "Lote do Open Finance aguardando conferência",
            _ => "Lote da Coinbase aguardando conferência",
        }
        .to_string(),
        body: format!(
            "A rotina {} criou o lote {} na {}, com {}. A validação tem {checks}. Confira o lote e confirme ou descarte.",
            facts.source.as_str(),
            facts.batch_id,
            facts.account_name,
            plural(i64::from(facts.entries), "lançamento", "lançamentos"),
        ),
        data: json!({
            "batch_id": facts.batch_id,
            "entries": facts.entries,
            "blocks": facts.blocks,
            "warnings": facts.warnings,
        }),
    }
}

// ---------------------------------------------------------------------------
// `connection_attention` (phase 9, `fase-9-open-finance.md`, section 2.8)
// ---------------------------------------------------------------------------

/// What only the person can solve, outside the platform, for a connection to keep reading.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[schemars(
    description = "Motivo do alerta de conexão: `consent_expiring`, `item_error`, `stale_item` ou `secret_expiring`."
)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionAttentionReason {
    /// The authorization at the bank is about to expire.
    ConsentExpiring,
    /// The item is in an error state the person solves in the Meu Pluggy.
    ItemError,
    /// The Meu Pluggy has not updated the item for too long.
    StaleItem,
    /// The client secret is about to expire.
    SecretExpiring,
}

impl ConnectionAttentionReason {
    pub const ALL: [Self; 4] = [
        Self::ConsentExpiring,
        Self::ItemError,
        Self::StaleItem,
        Self::SecretExpiring,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::ConsentExpiring => "consent_expiring",
            Self::ItemError => "item_error",
            Self::StaleItem => "stale_item",
            Self::SecretExpiring => "secret_expiring",
        }
    }
}

/// Item statuses that only the person solves, in the Meu Pluggy (section 2.3).
pub const ITEM_ERROR_STATUSES: [&str; 3] = ["LOGIN_ERROR", "OUTDATED", "WAITING_USER_INPUT"];

/// Days after the registration of the client secret when the alert opens, and when it
/// becomes urgent. The secret is valid for 180 days (section 2.1).
pub const SECRET_WARNING_DAYS: i64 = 165;
pub const SECRET_URGENT_DAYS: i64 = 175;

/// Days to the consent expiry from which the alert is urgent.
pub const CONSENT_URGENT_DAYS: i64 = 7;

/// The thresholds of the routine configuration (`consent_warning_days`, `stale_days`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnectionAttentionRules {
    pub consent_warning_days: i64,
    pub stale_days: i64,
}

impl Default for ConnectionAttentionRules {
    fn default() -> Self {
        Self {
            consent_warning_days: 30,
            stale_days: 3,
        }
    }
}

/// One item of the Meu Pluggy linked to an account, as the last read found it. Dates are in
/// `America/Sao_Paulo`; the caller converts the instants of the API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionItemFacts {
    pub account_id: i64,
    pub account_name: String,
    /// `status` of the item.
    pub item_status: String,
    /// `error.code` of the item, when it has one.
    pub error_code: Option<String>,
    /// Date of `consentExpiresAt`.
    pub consent_expires_on: Option<Date>,
    /// Date of `lastUpdatedAt`.
    pub last_updated_on: Option<Date>,
}

/// Group key of one reason of one account: `connection_attention:<account_id>:<reason>`.
pub fn connection_attention_group_key(
    account_id: i64,
    reason: ConnectionAttentionReason,
) -> String {
    format!("connection_attention:{account_id}:{}", reason.as_str())
}

/// Group key of the client secret alert.
pub const CONNECTION_SECRET_GROUP_KEY: &str = "connection_attention:pluggy:secret_expiring";

/// Prefix of the group keys of one account.
pub fn connection_attention_account_prefix(account_id: i64) -> String {
    format!("connection_attention:{account_id}:")
}

fn days_between(from: Date, to: Date) -> i64 {
    from.until(to)
        .map(|span| i64::from(span.get_days()))
        .unwrap_or(0)
}

fn connection_data(
    reason: ConnectionAttentionReason,
    facts: Option<&ConnectionItemFacts>,
    days: i64,
) -> Value {
    json!({
        "reason": reason.as_str(),
        "item_status": facts.map(|f| f.item_status.clone()),
        "error_code": facts.and_then(|f| f.error_code.clone()),
        "consent_expires_at": facts.and_then(|f| f.consent_expires_on).map(|d| d.to_string()),
        "last_updated_at": facts.and_then(|f| f.last_updated_on).map(|d| d.to_string()),
        "days": days,
    })
}

/// The conditions of one item on `today` (section 2.8). Title and body carry neither the
/// item id nor a value.
pub fn connection_item_conditions(
    facts: &ConnectionItemFacts,
    rules: ConnectionAttentionRules,
    today: Date,
) -> Vec<AlertCondition> {
    let mut out = Vec::new();
    let account = facts.account_name.as_str();
    let condition = |reason: ConnectionAttentionReason,
                     severity: AlertSeverity,
                     title: String,
                     body: String,
                     days: i64| AlertCondition {
        kind: AlertKind::ConnectionAttention,
        severity,
        group_key: connection_attention_group_key(facts.account_id, reason),
        subject_kind: AlertSubjectKind::Account,
        subject_ref: facts.account_id.to_string(),
        subject_label: facts.account_name.clone(),
        title,
        body,
        data: connection_data(reason, Some(facts), days),
    };

    if let Some(expires) = facts.consent_expires_on {
        let days = days_between(today, expires);
        if days <= rules.consent_warning_days {
            let severity = if days <= CONSENT_URGENT_DAYS {
                AlertSeverity::Urgent
            } else {
                AlertSeverity::Attention
            };
            let when = match days {
                d if d < 0 => format!("venceu em {expires}"),
                0 => "vence hoje".to_string(),
                d => format!("vence em {}, em {expires}", plural(d, "dia", "dias")),
            };
            out.push(condition(
                ConnectionAttentionReason::ConsentExpiring,
                severity,
                format!("Autorização da {account} no Open Finance perto de vencer"),
                format!(
                    "A autorização da {account} no Meu Pluggy {when}. Renove-a no Meu Pluggy; se o identificador do item mudar, atualize external_refs.pluggy.item_id na conta."
                ),
                days,
            ));
        }
    }

    let status = facts.item_status.trim();
    if ITEM_ERROR_STATUSES.contains(&status) {
        let code = facts
            .error_code
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map(|c| format!(" Código do erro: {c}."))
            .unwrap_or_default();
        out.push(condition(
            ConnectionAttentionReason::ItemError,
            AlertSeverity::Attention,
            format!("Conexão da {account} com erro no Meu Pluggy"),
            format!(
                "O Meu Pluggy não consegue atualizar a {account} (situação {status}).{code} Resolva a conexão no Meu Pluggy; até lá, a rotina pluggy_sync não lê a conta."
            ),
            0,
        ));
    }

    if let Some(updated) = facts.last_updated_on {
        let days = days_between(updated, today);
        if days > rules.stale_days {
            out.push(condition(
                ConnectionAttentionReason::StaleItem,
                AlertSeverity::Attention,
                format!("Dados da {account} parados no Meu Pluggy"),
                format!(
                    "O Meu Pluggy não atualiza a {account} há {}. Confira a conexão no Meu Pluggy.",
                    plural(days, "dia", "dias")
                ),
                days,
            ));
        }
    }
    out
}

/// The client secret condition: from [`SECRET_WARNING_DAYS`] after `registered_on`, urgent
/// from [`SECRET_URGENT_DAYS`] (section 2.1). `None` before that.
pub fn connection_secret_condition(registered_on: Date, today: Date) -> Option<AlertCondition> {
    let days = days_between(registered_on, today);
    if days < SECRET_WARNING_DAYS {
        return None;
    }
    let severity = if days >= SECRET_URGENT_DAYS {
        AlertSeverity::Urgent
    } else {
        AlertSeverity::Attention
    };
    let reason = ConnectionAttentionReason::SecretExpiring;
    Some(AlertCondition {
        kind: AlertKind::ConnectionAttention,
        severity,
        group_key: CONNECTION_SECRET_GROUP_KEY.to_string(),
        subject_kind: AlertSubjectKind::System,
        subject_ref: "pluggy".to_string(),
        subject_label: "Conexão com a Pluggy".to_string(),
        title: "Segredo da Pluggy perto de vencer".to_string(),
        body: format!(
            "O segredo do cliente da Pluggy foi guardado há {} e vale 180. Gere outro segredo no painel da Pluggy e rode `pfip connect pluggy`.",
            plural(days, "dia", "dias")
        ),
        data: connection_data(reason, None, days),
    })
}

/// The changes of one run to the `connection_attention` alerts (section 2.8).
///
/// `conditions` are the conditions true now. Alerts of the accounts in `keep_accounts` (whose
/// item could not be read) stay as they are; with `keep_secret`, so does the secret alert.
/// Every other live `connection_attention` alert without a condition is resolved.
pub fn connection_attention_changes(
    conditions: &[AlertCondition],
    keep_accounts: &BTreeSet<i64>,
    keep_secret: bool,
    live: &[LiveAlert],
) -> Vec<AlertChange> {
    let kept: Vec<String> = keep_accounts
        .iter()
        .map(|id| connection_attention_account_prefix(*id))
        .collect();
    let owned: Vec<LiveAlert> = live
        .iter()
        .filter(|a| a.kind == AlertKind::ConnectionAttention)
        .filter(|a| !kept.iter().any(|p| a.group_key.starts_with(p)))
        .filter(|a| !(keep_secret && a.group_key == CONNECTION_SECRET_GROUP_KEY))
        .cloned()
        .collect();
    reconcile_alerts(conditions, &owned, Decimal::ZERO)
}

/// A routine that ended in error after its retries, `consecutive_failures` times in a row.
pub fn routine_failed_condition(
    routine: &str,
    consecutive_failures: u32,
) -> Option<AlertCondition> {
    if consecutive_failures == 0 {
        return None;
    }
    let severity = if routine == "backup" && consecutive_failures >= BACKUP_URGENT_AFTER_FAILURES {
        AlertSeverity::Urgent
    } else {
        AlertSeverity::Attention
    };
    let body = if consecutive_failures == 1 {
        "Falhou na última execução, depois das tentativas. Veja o erro em Sistema.".to_string()
    } else {
        format!(
            "Falhou nas últimas {consecutive_failures} execuções seguidas. Veja o erro em Sistema."
        )
    };
    Some(AlertCondition {
        kind: AlertKind::RoutineFailed,
        severity,
        group_key: format!("routine_failed:{routine}"),
        subject_kind: AlertSubjectKind::Routine,
        subject_ref: routine.to_string(),
        subject_label: routine.to_string(),
        title: format!("A rotina {routine} falhou"),
        body,
        data: json!({ "routine": routine, "consecutive_failures": consecutive_failures }),
    })
}

/// The integrity check found problems: urgent.
pub fn integrity_condition(integrity_ok: bool) -> Option<AlertCondition> {
    (!integrity_ok).then(|| AlertCondition {
        kind: AlertKind::Integrity,
        severity: AlertSeverity::Urgent,
        group_key: "integrity:database".to_string(),
        subject_kind: AlertSubjectKind::System,
        subject_ref: "database".to_string(),
        subject_label: "banco de dados".to_string(),
        title: "Falha na verificação de integridade do banco".to_string(),
        body: "A verificação encontrou problemas. Veja o resultado em Sistema.".to_string(),
        data: json!({}),
    })
}

// ---------------------------------------------------------------------------
// Message templates
// ---------------------------------------------------------------------------

/// Something a notification tells about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotificationItem {
    Alert(LiveAlert),
    /// A report written by an `unattended` token (the end of an AI routine). Only the kind
    /// and the period are ever sent, never the content.
    Report {
        kind: String,
        period: Option<String>,
    },
}

/// Renders one message (one item) or a single summary (two or more), plain text starting
/// with "PFIP:", at most `max_chars` characters.
pub fn render_notification(
    items: &[NotificationItem],
    detail: NotifyDetail,
    max_chars: usize,
) -> String {
    let text = match items {
        [] => "PFIP: nada novo.".to_string(),
        [single] => match detail {
            NotifyDetail::Minimal => match single {
                NotificationItem::Alert(a) => format!("PFIP: 1 {}.", severity_noun(a.severity)),
                NotificationItem::Report { .. } => "PFIP: 1 relatório novo.".to_string(),
            },
            _ => format!("PFIP: {}", item_line(single, detail)),
        },
        many => return render_summary(many, detail, max_chars),
    };
    cut_chars(&text, max_chars)
}

fn render_summary(items: &[NotificationItem], detail: NotifyDetail, max_chars: usize) -> String {
    let mut alerts: Vec<&LiveAlert> = Vec::new();
    let mut reports: Vec<&NotificationItem> = Vec::new();
    for item in items {
        match item {
            NotificationItem::Alert(a) => alerts.push(a),
            report => reports.push(report),
        }
    }
    alerts.sort_by_key(|a| std::cmp::Reverse(a.severity));

    let count_of = |s: AlertSeverity| count(alerts.iter().filter(|a| a.severity == s).count());
    let mut parts = Vec::new();
    for (severity, one, many) in [
        (AlertSeverity::Urgent, "urgente", "urgentes"),
        (AlertSeverity::Attention, "de atenção", "de atenção"),
        (AlertSeverity::Info, "informativo", "informativos"),
    ] {
        let n = count_of(severity);
        if n > 0 {
            parts.push(plural(n, one, many));
        }
    }
    if !reports.is_empty() {
        parts.push(plural(count(reports.len()), "relatório", "relatórios"));
    }
    let noun = if reports.is_empty() {
        "alertas"
    } else {
        "avisos"
    };
    let header = format!("PFIP: {} {noun}: {}.", items.len(), parts.join(", "));
    if detail == NotifyDetail::Minimal {
        return cut_chars(&header, max_chars);
    }

    let lines: Vec<String> = alerts
        .iter()
        .map(|a| alert_line(a, detail))
        .chain(reports.iter().map(|r| item_line(r, detail)))
        .map(|l| format!("- {l}"))
        .collect();

    let full = std::iter::once(header.clone())
        .chain(lines.iter().cloned())
        .collect::<Vec<_>>()
        .join("\n");
    if full.chars().count() <= max_chars {
        return full;
    }

    let mut out = header;
    let mut shown = 0;
    for line in &lines {
        let rest_after = lines.len() - shown - 1;
        let tail = if rest_after > 0 {
            format!("\n- e mais {rest_after}.")
        } else {
            String::new()
        };
        let needed = out.chars().count() + 1 + line.chars().count() + tail.chars().count();
        if needed > max_chars {
            break;
        }
        out.push('\n');
        out.push_str(line);
        shown += 1;
    }
    let rest = lines.len() - shown;
    if rest > 0 {
        out.push_str(&format!("\n- e mais {rest}."));
    }
    cut_chars(&out, max_chars)
}

fn item_line(item: &NotificationItem, detail: NotifyDetail) -> String {
    match item {
        NotificationItem::Alert(a) => alert_line(a, detail),
        NotificationItem::Report { kind, period } => format!(
            "Relatório gravado pelo agente agendado: {}.",
            report_label(kind, period.as_deref())
        ),
    }
}

/// One alert at the `percent_only` or `full` level (the level `minimal` never lists alerts).
fn alert_line(alert: &LiveAlert, detail: NotifyDetail) -> String {
    let base = format!("{}. {}", alert.title, alert.body);
    if detail != NotifyDetail::Full {
        return base;
    }
    let dec_of = |key: &str| {
        alert
            .data
            .get(key)
            .and_then(Value::as_str)
            .and_then(|s| Decimal::from_str_exact(s).ok())
    };
    match alert.kind {
        AlertKind::AllocationDrift => {
            match (
                dec_of("actual_pct"),
                dec_of("target_pct"),
                dec_of("lower_bound_pct"),
                dec_of("upper_bound_pct"),
            ) {
                (Some(actual), Some(target), Some(lower), Some(upper)) => {
                    let mut text = format!(
                        "{}. {}",
                        alert.title,
                        drift_body(actual, target, lower, upper, dec_of("value_brl"))
                    );
                    if let Some(diff) = dec_of("deviation_amount_brl") {
                        text.push_str(&format!(
                            " Diferença para o alvo: {}.",
                            money_br(diff.abs())
                        ));
                    }
                    text
                }
                _ => base,
            }
        }
        AlertKind::Maturity => match dec_of("value_brl") {
            Some(value) => format!("{base} Valor: {}.", money_br(value)),
            None => base,
        },
        AlertKind::ConcentrationLimit => match dec_of("excess_brl") {
            Some(excess) => format!("{base} Acima do teto: {}.", money_br(excess)),
            None => base,
        },
        AlertKind::FgcLimit => match dec_of("above_limit_brl") {
            Some(above) => format!("{base} Sem garantia: {}.", money_br(above)),
            None => base,
        },
        AlertKind::ReserveShortfall => match dec_of("shortfall_brl") {
            Some(shortfall) => format!("{base} Falta: {}.", money_br(shortfall)),
            None => base,
        },
        AlertKind::DarfDue => match dec_of("balance_brl") {
            Some(balance) => format!("{base} Saldo a pagar: {}.", money_br(balance)),
            None => base,
        },
        _ => base,
    }
}

fn severity_noun(severity: AlertSeverity) -> &'static str {
    match severity {
        AlertSeverity::Info => "aviso informativo",
        AlertSeverity::Attention => "alerta de atenção",
        AlertSeverity::Urgent => "alerta urgente",
    }
}

fn report_label(kind: &str, period: Option<&str>) -> String {
    if kind == "monthly_close"
        && let Some(month) = period.and_then(parse_month_key)
    {
        return format!("fechamento de {}", month_label(month));
    }
    let label = match kind {
        "monthly_close" => "fechamento do mês",
        "risk_review" => "revisão de risco",
        "policy_review" => "revisão da política",
        "tax_year" => "imposto do ano",
        _ => "relatório personalizado",
    };
    match period {
        Some(p) => format!("{label} ({p})"),
        None => label.to_string(),
    }
}

// ---------------------------------------------------------------------------
// Dispatch
// ---------------------------------------------------------------------------

/// Daily window in which `attention` notifications wait. `from == to` means no window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuietHours {
    pub from: Time,
    pub to: Time,
}

impl QuietHours {
    /// True when `at` (local civil time) falls in the window, which may cross midnight.
    pub fn contains(&self, at: Time) -> bool {
        if self.from == self.to {
            false
        } else if self.from < self.to {
            at >= self.from && at < self.to
        } else {
            at >= self.from || at < self.to
        }
    }
}

/// A pending notification, as the dispatcher sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingNotice {
    pub id: i64,
    pub severity: AlertSeverity,
    pub next_attempt_at: Timestamp,
}

/// Picks the notifications to send now: those due, and only `urgent` ones during quiet
/// hours. Ordered by severity (highest first), then id. One goes as its own message; two or
/// more go as a single summary.
pub fn plan_dispatch(
    pending: &[PendingNotice],
    now: Timestamp,
    local_time: Time,
    quiet: Option<QuietHours>,
) -> Vec<i64> {
    let quiet_now = quiet.is_some_and(|q| q.contains(local_time));
    let mut ready: Vec<&PendingNotice> = pending
        .iter()
        .filter(|p| p.next_attempt_at <= now)
        .filter(|p| !quiet_now || p.severity == AlertSeverity::Urgent)
        .collect();
    ready.sort_by(|a, b| b.severity.cmp(&a.severity).then(a.id.cmp(&b.id)));
    ready.into_iter().map(|p| p.id).collect()
}

/// What to do after a failed delivery attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryDecision {
    RetryAt(Timestamp),
    GiveUp,
}

/// Exponential backoff (1, 2, 4, ... minutes, at most 60) or the channel's `retry_after`;
/// gives up once the notification is 24 hours old. `attempts` counts the failed one.
pub fn retry_after_failure(
    attempts: u32,
    created_at: Timestamp,
    now: Timestamp,
    retry_after_secs: Option<u64>,
) -> RetryDecision {
    if now.duration_since(created_at) >= NOTIFY_GIVE_UP_AFTER {
        return RetryDecision::GiveUp;
    }
    let delay = match retry_after_secs {
        Some(secs) => {
            let secs = i64::try_from(secs).unwrap_or(i64::MAX);
            SignedDuration::from_secs(secs).min(NOTIFY_MAX_BACKOFF)
        }
        None => {
            let exponent = attempts.saturating_sub(1).min(6);
            SignedDuration::from_mins(1_i64 << exponent).min(NOTIFY_MAX_BACKOFF)
        }
    };
    match now.checked_add(delay) {
        Ok(at) => RetryDecision::RetryAt(at),
        Err(_) => RetryDecision::GiveUp,
    }
}

// ---------------------------------------------------------------------------
// Brazilian Portuguese formatting of text sent to the person
// ---------------------------------------------------------------------------

fn fixed2(value: Decimal) -> String {
    format!("{:.2}", round_output_2(value))
}

/// `25.10` → `25,1`; `20.00` → `20`.
fn pct_br(value: Decimal) -> String {
    let normalized = round_output_2(value).normalize();
    if normalized.is_zero() {
        return "0".to_string();
    }
    normalized.to_string().replace('.', ",")
}

/// `10512.34` → `R$ 10.512,34`.
fn money_br(value: Decimal) -> String {
    let rounded = round_output_2(value);
    let text = format!("{:.2}", rounded.abs());
    let (int_part, frac_part) = text.split_once('.').unwrap_or((text.as_str(), "00"));
    let mut grouped = String::new();
    for (i, ch) in int_part.chars().enumerate() {
        if i > 0 && (int_part.len() - i) % 3 == 0 {
            grouped.push('.');
        }
        grouped.push(ch);
    }
    let sign = if rounded.is_sign_negative() && !rounded.is_zero() {
        "-"
    } else {
        ""
    };
    format!("{sign}R$ {grouped},{frac_part}")
}

fn date_br(date: Date) -> String {
    format!("{:02}/{:02}/{:04}", date.day(), date.month(), date.year())
}

const MONTHS_PT: [&str; 12] = [
    "janeiro",
    "fevereiro",
    "março",
    "abril",
    "maio",
    "junho",
    "julho",
    "agosto",
    "setembro",
    "outubro",
    "novembro",
    "dezembro",
];

fn month_label(month: Date) -> String {
    let name = usize::try_from(month.month() - 1)
        .ok()
        .and_then(|i| MONTHS_PT.get(i))
        .copied()
        .unwrap_or("mês");
    format!("{name} de {}", month.year())
}

fn month_key(month: Date) -> String {
    format!("{:04}-{:02}", month.year(), month.month())
}

/// Parses `YYYY-MM` into the first day of the month.
pub fn parse_month_key(value: &str) -> Option<Date> {
    let (year, month) = value.trim().split_once('-')?;
    if year.len() != 4 || month.len() != 2 {
        return None;
    }
    Date::new(year.parse().ok()?, month.parse().ok()?, 1).ok()
}

fn count(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn plural(n: i64, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

fn cut_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_and_percent_formatting() {
        assert_eq!(money_br(Decimal::new(1_051_234, 2)), "R$ 10.512,34");
        assert_eq!(money_br(Decimal::new(5100, 2)), "R$ 51,00");
        assert_eq!(money_br(Decimal::new(-123_456_789, 2)), "-R$ 1.234.567,89");
        assert_eq!(money_br(Decimal::ZERO), "R$ 0,00");
        assert_eq!(pct_br(Decimal::new(2510, 2)), "25,1");
        assert_eq!(pct_br(Decimal::new(20, 0)), "20");
        assert_eq!(pct_br(Decimal::ZERO), "0");
        assert_eq!(parse_month_key("2026-11"), Date::new(2026, 11, 1).ok());
        assert_eq!(parse_month_key("2026-13"), None);
        assert_eq!(parse_month_key("2026"), None);
    }
}
