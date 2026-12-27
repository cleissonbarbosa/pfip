//! Notification dispatch (`fase-5-rotinas-e-avisos.md`, section 2.4).
//!
//! Runs when the service starts and every minute in the scheduler loop. Rows the
//! configuration rules out become `skipped`; the ready ones go as one message (one row) or a
//! single summary (two or more). A failed delivery is retried with growing intervals and
//! given up after 24 hours. Logs carry counts only: never the text, values, token or chat.

use std::collections::BTreeSet;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;
use pfip_app::alerts::NOTIFY_CHANNEL;
use pfip_app::{
    AlertRecord, AppError, AppService, NotificationRecord, NotificationStatus, Notifier,
    NotifyError, ReportRecord, StoreExt,
};
use pfip_domain::{
    AlertSeverity, AlertStatus, NotificationItem, NotifyDetail, PendingNotice, QuietHours,
    RetryDecision, plan_dispatch, render_notification, retry_after_failure,
};

use tokio::sync::Mutex;
use tokio::time::Instant;

use crate::schedule::sao_paulo_tz;

/// Telegram's limit for `sendMessage.text` (verified 2026-12-08, spec section 2.5).
pub const MESSAGE_MAX_CHARS: usize = 4096;

/// At most one message per second to a chat (verified 2026-12-08, spec section 2.5).
pub const MIN_SEND_INTERVAL: Duration = Duration::from_secs(1);

/// What the person configured in `[notify.telegram]`. Out of reach of the AI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotifySettings {
    pub enabled: bool,
    pub detail: NotifyDetail,
    pub min_severity: AlertSeverity,
    pub quiet_hours: Option<QuietHours>,
}

impl Default for NotifySettings {
    fn default() -> Self {
        Self {
            enabled: false,
            detail: NotifyDetail::PercentOnly,
            min_severity: AlertSeverity::Attention,
            quiet_hours: None,
        }
    }
}

/// Counts of one dispatch pass.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DispatchReport {
    pub sent: usize,
    pub skipped: usize,
    pub retrying: usize,
    pub failed: usize,
    /// Pending rows not due yet or held by the quiet hours.
    pub waiting: usize,
}

/// A pending row with what it refers to.
struct PendingRow {
    notification: NotificationRecord,
    alert: Option<AlertRecord>,
    report: Option<ReportRecord>,
}

pub struct NotificationDispatcher {
    service: Arc<AppService>,
    notifier: Option<Arc<dyn Notifier>>,
    settings: NotifySettings,
    /// When the last message left, to keep [`MIN_SEND_INTERVAL`] between messages.
    last_send: Mutex<Option<Instant>>,
}

impl NotificationDispatcher {
    /// `notifier` is `None` when the channel is not configured: every pending row is skipped.
    pub fn new(
        service: Arc<AppService>,
        notifier: Option<Arc<dyn Notifier>>,
        settings: NotifySettings,
    ) -> Self {
        Self {
            service,
            notifier,
            settings,
            last_send: Mutex::new(None),
        }
    }

    pub fn settings(&self) -> NotifySettings {
        self.settings
    }

    /// Why a pending row will never be sent with the current configuration, if so.
    fn skip_reason(&self, row: &PendingRow) -> Option<&'static str> {
        if !self.settings.enabled || self.notifier.is_none() {
            return Some("Envio desabilitado na configuração.");
        }
        if row.notification.channel != NOTIFY_CHANNEL {
            return Some("Canal desconhecido.");
        }
        match (row.notification.alert_id, row.notification.report_id) {
            (Some(_), _) => match &row.alert {
                None => Some("Alerta não encontrado."),
                Some(a) if a.status == AlertStatus::Resolved => Some("Alerta já resolvido."),
                Some(a) if a.status == AlertStatus::Dismissed => Some("Alerta já dispensado."),
                Some(_) if row.notification.severity < self.settings.min_severity => {
                    Some("Abaixo da severidade mínima configurada.")
                }
                Some(_) => None,
            },
            (None, Some(_)) if row.report.is_none() => Some("Relatório não encontrado."),
            (None, Some(_)) => None,
            (None, None) => Some("Aviso sem alerta nem relatório."),
        }
    }

    /// One pass: skip, pick, send and record.
    pub async fn dispatch_once(&self) -> Result<DispatchReport, AppError> {
        let rows = self
            .service
            .store()
            .with_read(|r| {
                let mut rows = Vec::new();
                for notification in r.list_notifications(Some(NotificationStatus::Pending))? {
                    let alert = match notification.alert_id {
                        Some(id) => r.get_alert(id)?,
                        None => None,
                    };
                    let report = match notification.report_id {
                        Some(id) => r.get_report(id)?,
                        None => None,
                    };
                    rows.push(PendingRow {
                        notification,
                        alert,
                        report,
                    });
                }
                Ok(rows)
            })
            .await?;

        let mut report = DispatchReport::default();
        if rows.is_empty() {
            return Ok(report);
        }

        let mut skipped = Vec::new();
        let mut eligible = Vec::new();
        for row in rows {
            match self.skip_reason(&row) {
                Some(reason) => {
                    let mut n = row.notification;
                    n.status = NotificationStatus::Skipped;
                    n.error = Some(reason.to_string());
                    skipped.push(n);
                }
                None => eligible.push(row),
            }
        }
        report.skipped = skipped.len();

        let now = self.service.clock().now_utc();
        let local_time = sao_paulo_tz().to_datetime(now).time();
        let notices: Vec<PendingNotice> = eligible
            .iter()
            .map(|row| PendingNotice {
                id: row.notification.id,
                severity: row.notification.severity,
                next_attempt_at: parse_ts(&row.notification.next_attempt_at).unwrap_or(now),
            })
            .collect();
        let planned = plan_dispatch(&notices, now, local_time, self.settings.quiet_hours);
        report.waiting = eligible.len() - planned.len();

        let mut updates = skipped;
        if let (false, Some(notifier)) = (planned.is_empty(), self.notifier.as_ref()) {
            let chosen: Vec<&PendingRow> = planned
                .iter()
                .filter_map(|id| eligible.iter().find(|r| r.notification.id == *id))
                .collect();
            let text =
                render_notification(&items_of(&chosen), self.settings.detail, MESSAGE_MAX_CHARS);
            let result = {
                let mut last_send = self.last_send.lock().await;
                if let Some(at) = *last_send {
                    let elapsed = at.elapsed();
                    if elapsed < MIN_SEND_INTERVAL {
                        tokio::time::sleep(MIN_SEND_INTERVAL - elapsed).await;
                    }
                }
                let result = notifier.send(&text).await;
                *last_send = Some(Instant::now());
                result
            };
            let now_iso = self.service.clock().now_utc_iso();
            for row in chosen {
                let mut n = row.notification.clone();
                n.attempts += 1;
                match &result {
                    Ok(()) => {
                        n.status = NotificationStatus::Sent;
                        n.sent_at = Some(now_iso.clone());
                        n.error = None;
                        report.sent += 1;
                    }
                    Err(err) => {
                        let retry_after = match err {
                            NotifyError::RateLimited { retry_after_secs } => *retry_after_secs,
                            _ => None,
                        };
                        let created = parse_ts(&n.created_at).unwrap_or(now);
                        let attempts = u32::try_from(n.attempts).unwrap_or(u32::MAX);
                        n.error = Some(failure_text(err));
                        match retry_after_failure(attempts, created, now, retry_after) {
                            RetryDecision::RetryAt(at) => {
                                n.next_attempt_at = at.strftime("%Y-%m-%dT%H:%M:%SZ").to_string();
                                report.retrying += 1;
                            }
                            RetryDecision::GiveUp => {
                                n.status = NotificationStatus::Failed;
                                report.failed += 1;
                            }
                        }
                    }
                }
                updates.push(n);
            }
            if let Err(err) = &result {
                tracing::warn!(
                    channel = %notifier.channel(),
                    reason = %failure_kind(err),
                    "notification delivery failed"
                );
            }
        }

        if !updates.is_empty() {
            self.service
                .store()
                .with_write(false, move |tx| {
                    for n in &updates {
                        tx.update_notification(n)?;
                    }
                    Ok(())
                })
                .await?;
        }

        tracing::info!(
            sent = report.sent,
            skipped = report.skipped,
            retrying = report.retrying,
            failed = report.failed,
            waiting = report.waiting,
            "notification dispatch finished"
        );
        Ok(report)
    }
}

/// One item per alert or report, in the planned order.
fn items_of(rows: &[&PendingRow]) -> Vec<NotificationItem> {
    let mut seen_alerts = BTreeSet::new();
    let mut seen_reports = BTreeSet::new();
    let mut items = Vec::new();
    for row in rows {
        if let Some(alert) = &row.alert {
            if seen_alerts.insert(alert.id) {
                items.push(NotificationItem::Alert(alert.to_live()));
            }
        } else if let Some(report) = &row.report
            && seen_reports.insert(report.id)
        {
            items.push(NotificationItem::Report {
                kind: report.kind.as_str().to_string(),
                period: report.period.clone(),
            });
        }
    }
    items
}

fn parse_ts(raw: &str) -> Option<Timestamp> {
    Timestamp::from_str(raw).ok()
}

/// Text stored in `notification.error`: the category only, never what the channel echoed.
fn failure_text(err: &NotifyError) -> String {
    match err {
        NotifyError::RateLimited { .. } => "Limite de envio do Telegram atingido.".to_string(),
        NotifyError::Rejected {
            status: Some(code), ..
        } => format!(
            "O Telegram recusou o envio (código {code}). Confira o token e a conversa com `pfip notify test`."
        ),
        NotifyError::Rejected { status: None, .. } => {
            "O Telegram recusou o envio. Confira o token e a conversa com `pfip notify test`."
                .to_string()
        }
        NotifyError::Transport(_) => "Falha de comunicação com o Telegram.".to_string(),
    }
}

fn failure_kind(err: &NotifyError) -> &'static str {
    match err {
        NotifyError::RateLimited { .. } => "rate_limited",
        NotifyError::Rejected { .. } => "rejected",
        NotifyError::Transport(_) => "transport",
    }
}
