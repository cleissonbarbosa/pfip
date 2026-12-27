//! Phase 5 scheduler tests (`fase-5-rotinas-e-avisos.md`): the `monthly` schedule, the alert
//! routines through the executor, `routine_run` through the bound executor, and the
//! notification dispatcher (quiet hours, summary, retries, give-up, levels of detail).

use std::collections::VecDeque;
use std::str::FromStr;
use std::sync::{Arc, Mutex as StdMutex};

use async_trait::async_trait;
use jiff::Timestamp;
use jiff::civil::{Time, date};
use pfip_app::capabilities::routines::{RoutineRun, RoutineRunInput, routine_dependencies};
use pfip_app::{
    Actor, AlertFilter, AlertRecord, AppError, AppErrorCode, AppService, FixedClock, InMemoryStore,
    NewAlert, NewNotification, NotificationRecord, NotificationStatus, Notifier, NotifyError,
    Store, StoreExt, TokenProfile,
};
use pfip_domain::{
    AlertCondition, AlertKind, AlertSeverity, AlertStatus, AlertSubjectKind, MaturityInput,
    NotifyDetail, QuietHours, maturity_conditions,
};
use pfip_scheduler::{
    IntegrityAndBackupHooks, MIN_SEND_INTERVAL, NoopHooks, NotificationDispatcher, NotifySettings,
    RetryPolicy, RoutineExecutor, RoutineName, RoutineSchedule, RoutineStatus, ScheduleError,
    is_overdue, next_run_after,
};
use rust_decimal::Decimal;
use serde_json::{Value, json};

fn ts(iso: &str) -> Timestamp {
    Timestamp::from_str(iso).expect("valid timestamp")
}

fn service_at(now: &str) -> (Arc<AppService>, Arc<InMemoryStore>) {
    let store = Arc::new(InMemoryStore::new());
    let dyn_store: Arc<dyn Store> = store.clone();
    let service = Arc::new(AppService::new(
        dyn_store,
        Arc::new(FixedClock::new(ts(now))),
    ));
    (service, store)
}

/// A second service over the same store, at another instant.
fn same_store_at(store: &Arc<InMemoryStore>, now: &str) -> Arc<AppService> {
    let dyn_store: Arc<dyn Store> = store.clone();
    Arc::new(AppService::new(
        dyn_store,
        Arc::new(FixedClock::new(ts(now))),
    ))
}

// ============================================================================
// 1. `monthly D HH:MM`
// ============================================================================

#[test]
fn monthly_schedule_parses_and_falls_back_to_the_last_day_of_short_months() {
    let s = RoutineSchedule::parse("monthly 1 08:00").expect("parse");
    assert_eq!(
        s,
        RoutineSchedule::Monthly {
            day: 1,
            hour: 8,
            minute: 0
        }
    );
    assert_eq!(s.to_string(), "monthly 1 08:00");
    // 2026-12-08 12:00 UTC -> next is 2027-01-01 08:00 in São Paulo (11:00 UTC).
    assert_eq!(
        next_run_after(&s, ts("2026-12-08T12:00:00Z")),
        ts("2027-01-01T11:00:00Z")
    );

    let end = RoutineSchedule::parse("monthly 31 08:00").expect("parse");
    assert_eq!(
        next_run_after(&end, ts("2027-02-10T12:00:00Z")),
        ts("2027-02-28T11:00:00Z")
    );
    assert_eq!(
        next_run_after(&end, ts("2028-02-10T12:00:00Z")),
        ts("2028-02-29T11:00:00Z"),
        "leap year"
    );
    assert_eq!(
        next_run_after(&end, ts("2027-03-01T12:00:00Z")),
        ts("2027-03-31T11:00:00Z")
    );

    // Missed while the machine was off.
    assert!(is_overdue(
        &s,
        Some(ts("2026-11-01T11:00:00Z")),
        ts("2026-12-03T12:00:00Z")
    ));
    assert!(!is_overdue(
        &s,
        Some(ts("2026-12-01T11:00:05Z")),
        ts("2026-12-03T12:00:00Z")
    ));

    for bad in ["monthly 0 08:00", "monthly 32 08:00", "monthly x 08:00"] {
        assert!(
            matches!(
                RoutineSchedule::parse(bad),
                Err(ScheduleError::InvalidDayOfMonth(_))
            ),
            "{bad}"
        );
    }
    assert!(matches!(
        RoutineSchedule::parse("monthly 1 8h"),
        Err(ScheduleError::InvalidTime(_))
    ));
}

#[test]
fn routine_names_defaults_and_dependencies_agree_with_the_application() {
    let all = RoutineName::all_in_dependency_order();
    assert_eq!(all.len(), 15);
    let pos = |r: RoutineName| all.iter().position(|x| *x == r).expect("listed");
    for &routine in all {
        assert_eq!(RoutineName::parse(routine.as_str()), Some(routine));
        RoutineSchedule::parse(routine.default_schedule()).expect("default parses");
        let deps: Vec<&str> = routine.dependencies().iter().map(|r| r.as_str()).collect();
        assert_eq!(
            deps,
            routine_dependencies(routine.as_str()),
            "{}",
            routine.as_str()
        );
        for dep in routine.dependencies() {
            assert!(pos(*dep) < pos(routine), "{dep:?} before {routine:?}");
        }
    }
    assert_eq!(
        RoutineName::MonthCloseReady.default_schedule(),
        "monthly 1 08:00"
    );
}

// ============================================================================
// 2. Alert routines through the executor
// ============================================================================

struct FailingHooks {
    integrity_failed: bool,
}

#[async_trait]
impl IntegrityAndBackupHooks for FailingHooks {
    async fn check_integrity(&self) -> Result<Value, AppError> {
        if self.integrity_failed {
            Err(AppError::internal(
                "integrity-failed",
                "Verificação de integridade falhou.",
            ))
        } else {
            Ok(json!({ "integrity_ok": true }))
        }
    }

    async fn create_backup(&self, _now_utc_iso: &str) -> Result<Value, AppError> {
        Err(AppError::internal(
            "backup-failed",
            "Falha ao gravar o backup.",
        ))
    }
}

async fn live_alerts(service: &AppService) -> Vec<AlertRecord> {
    service
        .store()
        .with_read(|r| {
            r.list_alerts(&AlertFilter {
                statuses: vec![AlertStatus::Open, AlertStatus::Seen, AlertStatus::Dismissed],
                ..AlertFilter::default()
            })
        })
        .await
        .expect("alerts")
}

#[tokio::test]
async fn executor_runs_alert_routines_and_records_failures_and_integrity() {
    let (service, _store) = service_at("2026-12-01T12:00:00Z");
    let executor = RoutineExecutor::with_retry_policy(
        Arc::clone(&service),
        Arc::new(FailingHooks {
            integrity_failed: true,
        }),
        RetryPolicy::no_retry(),
    );

    let month = executor.execute(RoutineName::MonthCloseReady).await;
    assert_eq!(month.status, RoutineStatus::Ok, "{month:?}");
    assert_eq!(month.summary["created"], json!(1));
    let drift = executor.execute(RoutineName::DriftCheck).await;
    assert_eq!(drift.summary["evaluated"], json!(false), "no policy");

    // Backup failing twice in a row: urgent.
    executor.execute(RoutineName::Backup).await;
    let second = executor.execute(RoutineName::Backup).await;
    assert_eq!(second.status, RoutineStatus::Error);
    let integrity = executor.execute(RoutineName::IntegrityCheck).await;
    assert_eq!(integrity.status, RoutineStatus::Error);

    let live = live_alerts(&service).await;
    let key = |k: &str| live.iter().find(|a| a.group_key == k).cloned();
    assert!(key("month_close:2026-11").is_some(), "{live:?}");
    assert_eq!(
        key("routine_failed:backup").map(|a| a.severity),
        Some(AlertSeverity::Urgent)
    );
    assert_eq!(
        key("integrity:database").map(|a| a.severity),
        Some(AlertSeverity::Urgent)
    );
    assert!(
        key("routine_failed:integrity_check").is_none(),
        "integrity problems are not a routine failure"
    );

    // The next successful run of each clears its alert.
    let healthy = RoutineExecutor::with_retry_policy(
        Arc::clone(&service),
        Arc::new(NoopHooks),
        RetryPolicy::no_retry(),
    );
    healthy.execute(RoutineName::Backup).await;
    healthy.execute(RoutineName::IntegrityCheck).await;
    let live = live_alerts(&service).await;
    assert_eq!(live.len(), 1, "{live:?}");
    assert_eq!(live[0].group_key, "month_close:2026-11");
}

#[tokio::test]
async fn routine_run_capability_uses_the_bound_executor() {
    let (service, _store) = service_at("2026-12-08T12:00:00Z");
    let executor = Arc::new(RoutineExecutor::with_retry_policy(
        Arc::clone(&service),
        Arc::new(NoopHooks),
        RetryPolicy::no_retry(),
    ));
    assert!(executor.bind_to_service());
    assert!(!executor.bind_to_service(), "only the first binding counts");

    let out = service
        .execute::<RoutineRun>(
            Actor::token("agendado"),
            TokenProfile::Unattended,
            RoutineRunInput {
                routine: "maturity_check".into(),
            },
        )
        .await
        .expect("run");
    assert_eq!(out.routine, "maturity_check");
    assert_eq!(out.status, "ok");
    assert!(out.run_id.is_some());
    assert!(out.audit_id.is_some());

    let err = service
        .execute::<RoutineRun>(
            Actor::token("agendado"),
            TokenProfile::Unattended,
            RoutineRunInput {
                routine: "nao_existe".into(),
            },
        )
        .await
        .expect_err("unknown");
    assert_eq!(err.code, AppErrorCode::NotFound);
    assert!(err.suggestions.contains(&"drift_check".to_string()));
}

// ============================================================================
// 3. Dispatcher
// ============================================================================

#[derive(Default)]
struct FakeNotifier {
    sent: StdMutex<Vec<String>>,
    results: StdMutex<VecDeque<Result<(), NotifyError>>>,
}

impl FakeNotifier {
    fn failing_with(results: Vec<Result<(), NotifyError>>) -> Self {
        Self {
            sent: StdMutex::new(Vec::new()),
            results: StdMutex::new(results.into()),
        }
    }

    fn sent(&self) -> Vec<String> {
        self.sent.lock().expect("lock").clone()
    }
}

#[async_trait]
impl Notifier for FakeNotifier {
    fn channel(&self) -> &'static str {
        "telegram"
    }

    async fn send(&self, text: &str) -> Result<(), NotifyError> {
        self.sent.lock().expect("lock").push(text.to_string());
        self.results
            .lock()
            .expect("lock")
            .pop_front()
            .unwrap_or(Ok(()))
    }

    async fn check(&self) -> Result<(), NotifyError> {
        Ok(())
    }
}

fn condition(key: &str, severity: AlertSeverity) -> AlertCondition {
    AlertCondition {
        kind: AlertKind::RoutineFailed,
        severity,
        group_key: key.to_string(),
        subject_kind: AlertSubjectKind::Routine,
        subject_ref: key.to_string(),
        subject_label: key.to_string(),
        title: format!("A rotina {key} falhou"),
        body: "Veja o erro em Sistema.".to_string(),
        data: json!({}),
    }
}

/// Inserts an alert with a pending notification created at `at`.
async fn queue(service: &AppService, cond: AlertCondition, at: &str) -> (i64, i64) {
    let at = at.to_string();
    service
        .store()
        .with_write(false, move |tx| {
            let severity = cond.severity;
            let alert = tx.insert_alert(&NewAlert {
                condition: cond,
                created_by: "system:test".into(),
                created_at: at.clone(),
            })?;
            let n = tx.insert_notification(&NewNotification {
                channel: "telegram".into(),
                alert_id: Some(alert.id),
                report_id: None,
                severity,
                created_at: at.clone(),
                next_attempt_at: at,
            })?;
            Ok((alert.id, n.id))
        })
        .await
        .expect("queue")
}

async fn notifications(service: &AppService) -> Vec<NotificationRecord> {
    service
        .store()
        .with_read(|r| r.list_notifications(None))
        .await
        .expect("notifications")
}

fn enabled() -> NotifySettings {
    NotifySettings {
        enabled: true,
        ..NotifySettings::default()
    }
}

#[tokio::test]
async fn disabled_channel_skips_everything_so_enabling_later_sends_nothing_old() {
    let (service, _store) = service_at("2026-12-08T15:00:00Z");
    queue(
        &service,
        condition("a", AlertSeverity::Urgent),
        "2026-12-08T14:00:00Z",
    )
    .await;
    let notifier = Arc::new(FakeNotifier::default());
    let off = NotificationDispatcher::new(
        Arc::clone(&service),
        Some(notifier.clone()),
        NotifySettings::default(),
    );
    let report = off.dispatch_once().await.expect("dispatch");
    assert_eq!(report.skipped, 1);
    assert!(notifier.sent().is_empty());
    assert_eq!(
        notifications(&service).await[0].status,
        NotificationStatus::Skipped
    );

    let on = NotificationDispatcher::new(Arc::clone(&service), Some(notifier.clone()), enabled());
    let report = on.dispatch_once().await.expect("dispatch");
    assert_eq!(report.sent, 0);
    assert!(notifier.sent().is_empty());

    // Without a configured channel, rows are skipped too.
    queue(
        &service,
        condition("b", AlertSeverity::Urgent),
        "2026-12-08T14:30:00Z",
    )
    .await;
    let none = NotificationDispatcher::new(Arc::clone(&service), None, enabled());
    assert_eq!(none.dispatch_once().await.expect("dispatch").skipped, 1);
}

#[tokio::test]
async fn one_row_is_its_own_message_and_several_go_as_one_summary() {
    let (service, _store) = service_at("2026-12-08T15:00:00Z");
    let notifier = Arc::new(FakeNotifier::default());
    let dispatcher =
        NotificationDispatcher::new(Arc::clone(&service), Some(notifier.clone()), enabled());

    queue(
        &service,
        condition("a", AlertSeverity::Attention),
        "2026-12-08T14:00:00Z",
    )
    .await;
    let report = dispatcher.dispatch_once().await.expect("dispatch");
    assert_eq!(report.sent, 1);
    assert_eq!(
        notifier.sent(),
        vec!["PFIP: A rotina a falhou. Veja o erro em Sistema.".to_string()]
    );
    let sent = notifications(&service).await.remove(0);
    assert_eq!(sent.status, NotificationStatus::Sent);
    assert_eq!(sent.attempts, 1);
    assert_eq!(sent.sent_at.as_deref(), Some("2026-12-08T15:00:00Z"));

    // Days off: three rows waiting go out as one summary, highest severity first.
    for (key, severity, at) in [
        ("b", AlertSeverity::Attention, "2026-12-05T10:00:00Z"),
        ("c", AlertSeverity::Urgent, "2026-12-06T10:00:00Z"),
        ("d", AlertSeverity::Attention, "2026-12-07T10:00:00Z"),
    ] {
        queue(&service, condition(key, severity), at).await;
    }
    let started = std::time::Instant::now();
    let report = dispatcher.dispatch_once().await.expect("dispatch");
    assert!(
        started.elapsed() >= MIN_SEND_INTERVAL - std::time::Duration::from_millis(50),
        "at most one message per second"
    );
    assert_eq!(report.sent, 3);
    let texts = notifier.sent();
    assert_eq!(texts.len(), 2, "one more message, not three");
    let summary = &texts[1];
    assert!(
        summary.starts_with("PFIP: 3 alertas: 1 urgente, 2 de atenção."),
        "{summary}"
    );
    let lines: Vec<&str> = summary.lines().collect();
    assert!(
        lines[1].contains("A rotina c falhou"),
        "urgent first: {summary}"
    );

    // Nothing left.
    assert_eq!(dispatcher.dispatch_once().await.expect("dispatch").sent, 0);
}

#[tokio::test]
async fn quiet_hours_hold_attention_but_not_urgent() {
    // 02:00 UTC = 23:00 in São Paulo, inside 22:00-07:00.
    let (service, store) = service_at("2026-12-09T02:00:00Z");
    let quiet = NotifySettings {
        quiet_hours: Some(QuietHours {
            from: Time::constant(22, 0, 0, 0),
            to: Time::constant(7, 0, 0, 0),
        }),
        ..enabled()
    };
    let notifier = Arc::new(FakeNotifier::default());
    let dispatcher =
        NotificationDispatcher::new(Arc::clone(&service), Some(notifier.clone()), quiet);
    let (_, attention) = queue(
        &service,
        condition("a", AlertSeverity::Attention),
        "2026-12-09T01:00:00Z",
    )
    .await;
    queue(
        &service,
        condition("b", AlertSeverity::Urgent),
        "2026-12-09T01:00:00Z",
    )
    .await;

    let report = dispatcher.dispatch_once().await.expect("dispatch");
    assert_eq!((report.sent, report.waiting), (1, 1));
    assert!(notifier.sent()[0].contains("A rotina b falhou"));
    let waiting = notifications(&service)
        .await
        .into_iter()
        .find(|n| n.id == attention)
        .expect("attention row");
    assert_eq!(waiting.status, NotificationStatus::Pending);

    // 10:00 UTC = 07:00 local: the window is over.
    let morning = same_store_at(&store, "2026-12-09T10:00:00Z");
    let dispatcher = NotificationDispatcher::new(morning, Some(notifier.clone()), quiet);
    assert_eq!(dispatcher.dispatch_once().await.expect("dispatch").sent, 1);
}

#[tokio::test]
async fn min_severity_resolved_and_dismissed_alerts_are_skipped() {
    let (service, _store) = service_at("2026-12-08T15:00:00Z");
    let notifier = Arc::new(FakeNotifier::default());
    let only_urgent = NotifySettings {
        min_severity: AlertSeverity::Urgent,
        ..enabled()
    };
    queue(
        &service,
        condition("low", AlertSeverity::Attention),
        "2026-12-08T14:00:00Z",
    )
    .await;
    let (resolved, _) = queue(
        &service,
        condition("gone", AlertSeverity::Urgent),
        "2026-12-08T14:00:00Z",
    )
    .await;
    let (dismissed, _) = queue(
        &service,
        condition("later", AlertSeverity::Urgent),
        "2026-12-08T14:00:00Z",
    )
    .await;
    service
        .store()
        .with_write(false, move |tx| {
            let mut alert = tx.get_alert(resolved)?.expect("alert");
            alert.status = AlertStatus::Resolved;
            alert.resolved_at = Some("2026-12-08T14:30:00Z".into());
            tx.update_alert(&alert)?;
            let mut alert = tx.get_alert(dismissed)?.expect("alert");
            alert.status = AlertStatus::Dismissed;
            alert.dismissed_at = Some("2026-12-08T14:30:00Z".into());
            tx.update_alert(&alert)
        })
        .await
        .expect("resolve and dismiss");

    let dispatcher =
        NotificationDispatcher::new(Arc::clone(&service), Some(notifier.clone()), only_urgent);
    let report = dispatcher.dispatch_once().await.expect("dispatch");
    assert_eq!(report.skipped, 3);
    assert!(notifier.sent().is_empty());
    assert!(
        notifications(&service)
            .await
            .iter()
            .all(|n| n.status == NotificationStatus::Skipped && n.error.is_some())
    );
}

#[tokio::test]
async fn rate_limit_waits_retry_after_and_transport_errors_give_up_after_a_day() {
    let (service, store) = service_at("2026-12-08T15:00:00Z");
    let notifier = Arc::new(FakeNotifier::failing_with(vec![
        Err(NotifyError::RateLimited {
            retry_after_secs: Some(30),
        }),
        Err(NotifyError::Transport(
            "erro com https://api.telegram.org/botSEGREDO/sendMessage".into(),
        )),
    ]));
    queue(
        &service,
        condition("a", AlertSeverity::Urgent),
        "2026-12-08T14:59:00Z",
    )
    .await;
    let dispatcher =
        NotificationDispatcher::new(Arc::clone(&service), Some(notifier.clone()), enabled());

    let report = dispatcher.dispatch_once().await.expect("dispatch");
    assert_eq!(report.retrying, 1);
    let row = notifications(&service).await.remove(0);
    assert_eq!(row.status, NotificationStatus::Pending);
    assert_eq!(row.attempts, 1);
    assert_eq!(row.next_attempt_at, "2026-12-08T15:00:30Z");
    assert_eq!(
        row.error.as_deref(),
        Some("Limite de envio do Telegram atingido.")
    );

    // Not due yet: nothing is sent.
    assert_eq!(
        dispatcher.dispatch_once().await.expect("dispatch").waiting,
        1
    );
    assert_eq!(notifier.sent().len(), 1);

    // A day later the next failure gives up; the stored error never echoes the channel.
    let later = same_store_at(&store, "2026-12-09T15:00:00Z");
    let dispatcher = NotificationDispatcher::new(later.clone(), Some(notifier.clone()), enabled());
    let report = dispatcher.dispatch_once().await.expect("dispatch");
    assert_eq!(report.failed, 1);
    let row = notifications(&later).await.remove(0);
    assert_eq!(row.status, NotificationStatus::Failed);
    assert_eq!(row.attempts, 2);
    let error = row.error.expect("error text");
    assert_eq!(error, "Falha de comunicação com o Telegram.");
    assert!(!error.contains("SEGREDO"));
}

#[tokio::test]
async fn percent_only_never_carries_currency_and_full_does() {
    let items = [MaturityInput {
        account_id: 2,
        account_name: "Conta Exemplo".into(),
        asset_id: 9,
        asset_name: "CDB Exemplo".into(),
        quantity: Decimal::ONE_THOUSAND,
        maturity_date: date(2026, 12, 20),
        value_brl: Some(Decimal::new(123_456, 2)),
    }];
    let cond = maturity_conditions(date(2026, 12, 8), 30, &items).remove(0);

    for (detail, has_money) in [
        (NotifyDetail::Minimal, false),
        (NotifyDetail::PercentOnly, false),
        (NotifyDetail::Full, true),
    ] {
        let (service, _store) = service_at("2026-12-08T15:00:00Z");
        queue(&service, cond.clone(), "2026-12-08T14:00:00Z").await;
        let notifier = Arc::new(FakeNotifier::default());
        let dispatcher = NotificationDispatcher::new(
            Arc::clone(&service),
            Some(notifier.clone()),
            NotifySettings {
                detail,
                ..enabled()
            },
        );
        dispatcher.dispatch_once().await.expect("dispatch");
        let text = notifier.sent().remove(0);
        assert_eq!(text.contains("R$"), has_money, "{detail:?}: {text}");
        if detail == NotifyDetail::Minimal {
            assert_eq!(text, "PFIP: 1 alerta de atenção.");
        }
    }
}
