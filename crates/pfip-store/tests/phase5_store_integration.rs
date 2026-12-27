//! Phase 5 integration tests for `pfip-store` backed by FerrousDB 0.1.0.
//!
//! Covers:
//! 1. Migration 0006: schema version 6, tables `alert` and `notification` (36 in all) and the
//!    four new routines with their limits.
//! 2. Alert insert, read, filters and full update; one live alert per group key (partial
//!    unique index), freed when the alert is resolved.
//! 3. Notification queue insert, pending list and update.
//! 4. Logical export and import of both tables.

use pfip_app::{
    AlertFilter, AppErrorCode, NewAlert, NewNotification, NotificationStatus, SchemaObjectKind,
    StoreExt,
};
use pfip_domain::{AlertCondition, AlertKind, AlertSeverity, AlertStatus, AlertSubjectKind};
use pfip_store::{CURRENT_SCHEMA_VERSION, FerrousStore};
use serde_json::json;
use tempfile::tempdir;

fn condition(group_key: &str, kind: AlertKind, severity: AlertSeverity) -> AlertCondition {
    AlertCondition {
        kind,
        severity,
        group_key: group_key.to_string(),
        subject_kind: AlertSubjectKind::Class,
        subject_ref: "2".to_string(),
        subject_label: "Exterior".to_string(),
        title: "A classe Exterior está acima da banda".to_string(),
        body: "Atual 25,1%, alvo 20%, banda de 15% a 25%.".to_string(),
        data: json!({ "actual_pct": "25.10", "value_brl": "251.00", "magnitude": "5.10" }),
    }
}

fn new_alert(group_key: &str, kind: AlertKind, severity: AlertSeverity) -> NewAlert {
    NewAlert {
        condition: condition(group_key, kind, severity),
        created_by: "system:drift_check".to_string(),
        created_at: "2026-12-08T23:20:00Z".to_string(),
    }
}

fn migrated() -> FerrousStore {
    let store = FerrousStore::open_in_memory().expect("open in-memory");
    store.migrate().expect("migrate");
    store
}

#[tokio::test]
async fn migration_0006_adds_alert_tables_and_routines() {
    let store = migrated();
    const { assert!(CURRENT_SCHEMA_VERSION >= 6) };
    assert_eq!(
        store.schema_version().expect("version"),
        CURRENT_SCHEMA_VERSION
    );

    let schema = store
        .with_read(|tx| tx.schema_metadata())
        .await
        .expect("schema metadata");
    let tables: Vec<&str> = schema
        .iter()
        .filter(|o| o.kind == SchemaObjectKind::Table)
        .map(|o| o.name.as_str())
        .collect();
    assert!(
        tables.len() >= 36,
        "phase 5 has 36 tables; later phases add more"
    );
    assert!(tables.contains(&"alert") && tables.contains(&"notification"));

    let routines = store
        .with_read(|tx| tx.list_routines())
        .await
        .expect("routines");
    let find = |name: &str| {
        routines
            .iter()
            .find(|r| r.name == name)
            .unwrap_or_else(|| panic!("routine {name}"))
            .clone()
    };
    assert_eq!(find("stale_data_check").schedule, "weekly sun 21:15");
    let drift = find("drift_check");
    assert_eq!(drift.schedule, "daily 20:20");
    assert_eq!(drift.config["depends_on"], json!(["daily_snapshot"]));
    assert_eq!(drift.config["reopen_step_pp"], json!("2"));
    let maturity = find("maturity_check");
    assert_eq!(maturity.config["horizon_days"], json!(30));
    assert_eq!(find("month_close_ready").schedule, "monthly 1 08:00");
    assert!(routines.iter().all(|r| r.enabled));
    // Phase 9 adds `pluggy_sync`.
    assert_eq!(routines.len(), 15);
}

#[tokio::test]
async fn alerts_insert_filter_update_and_one_live_per_key() {
    let store = migrated();

    let (drift, maturity) = store
        .with_write(false, |tx| {
            let drift = tx.insert_alert(&new_alert(
                "allocation_drift:class:2",
                AlertKind::AllocationDrift,
                AlertSeverity::Attention,
            ))?;
            let maturity = tx.insert_alert(&new_alert(
                "maturity:account:2:asset:20",
                AlertKind::Maturity,
                AlertSeverity::Urgent,
            ))?;
            Ok((drift, maturity))
        })
        .await
        .expect("insert alerts");
    assert_eq!(drift.status, AlertStatus::Open);
    assert_eq!(drift.updated_at, "2026-12-08T23:20:00Z");

    let got = store
        .with_read(move |tx| tx.get_alert(drift.id))
        .await
        .expect("get")
        .expect("found");
    assert_eq!(got, drift);
    assert_eq!(got.data["value_brl"], json!("251.00"));

    // A second live alert with the same key is refused.
    let err = store
        .with_write(false, |tx| {
            tx.insert_alert(&new_alert(
                "allocation_drift:class:2",
                AlertKind::AllocationDrift,
                AlertSeverity::Attention,
            ))
        })
        .await
        .expect_err("duplicate live key");
    assert_eq!(err.code, AppErrorCode::Duplicate, "{err:?}");

    // Filters.
    let urgent = store
        .with_read(|tx| {
            tx.list_alerts(&AlertFilter {
                severity: Some(AlertSeverity::Urgent),
                ..AlertFilter::default()
            })
        })
        .await
        .expect("list");
    assert_eq!(urgent.len(), 1);
    assert_eq!(urgent[0].id, maturity.id);
    let by_key = store
        .with_read(|tx| {
            tx.list_alerts(&AlertFilter {
                group_key: Some("allocation_drift:class:2".to_string()),
                statuses: vec![AlertStatus::Open, AlertStatus::Seen],
                ..AlertFilter::default()
            })
        })
        .await
        .expect("list");
    assert_eq!(by_key.len(), 1);

    // Dismiss, then resolve: the key is free again.
    let mut dismissed = drift.clone();
    dismissed.status = AlertStatus::Dismissed;
    dismissed.dismissed_at = Some("2026-12-09T10:00:00Z".to_string());
    dismissed.updated_at = "2026-12-09T10:00:00Z".to_string();
    dismissed.data = json!({ "magnitude": "6.00" });
    let mut resolved = dismissed.clone();
    resolved.status = AlertStatus::Resolved;
    resolved.resolved_at = Some("2026-12-10T23:20:00Z".to_string());
    resolved.updated_at = "2026-12-10T23:20:00Z".to_string();
    let to_store = dismissed.clone();
    store
        .with_write(false, move |tx| tx.update_alert(&to_store))
        .await
        .expect("dismiss");
    let read_back = store
        .with_read(move |tx| tx.get_alert(drift.id))
        .await
        .expect("get")
        .expect("found");
    assert_eq!(read_back, dismissed);

    let to_store = resolved.clone();
    let again = store
        .with_write(false, move |tx| {
            tx.update_alert(&to_store)?;
            tx.insert_alert(&new_alert(
                "allocation_drift:class:2",
                AlertKind::AllocationDrift,
                AlertSeverity::Attention,
            ))
        })
        .await
        .expect("a new alert after resolving");
    assert_ne!(again.id, drift.id);

    let live = store
        .with_read(|tx| {
            tx.list_alerts(&AlertFilter {
                statuses: vec![AlertStatus::Open, AlertStatus::Seen, AlertStatus::Dismissed],
                ..AlertFilter::default()
            })
        })
        .await
        .expect("live");
    assert_eq!(live.len(), 2);
    let all = store
        .with_read(|tx| tx.list_alerts(&AlertFilter::default()))
        .await
        .expect("all");
    assert_eq!(all.len(), 3);
}

#[tokio::test]
async fn notification_queue_insert_list_and_update() {
    let store = migrated();
    let (alert_id, queued) = store
        .with_write(false, |tx| {
            let alert = tx.insert_alert(&new_alert(
                "integrity:database",
                AlertKind::Integrity,
                AlertSeverity::Urgent,
            ))?;
            let n1 = tx.insert_notification(&NewNotification {
                channel: "telegram".to_string(),
                alert_id: Some(alert.id),
                report_id: None,
                severity: AlertSeverity::Urgent,
                created_at: "2026-12-08T23:20:00Z".to_string(),
                next_attempt_at: "2026-12-08T23:20:00Z".to_string(),
            })?;
            let n2 = tx.insert_notification(&NewNotification {
                channel: "telegram".to_string(),
                alert_id: None,
                report_id: Some(77),
                severity: AlertSeverity::Info,
                created_at: "2026-12-08T23:21:00Z".to_string(),
                next_attempt_at: "2026-12-08T23:21:00Z".to_string(),
            })?;
            Ok((alert.id, vec![n1, n2]))
        })
        .await
        .expect("queue");
    assert_eq!(queued[0].status, NotificationStatus::Pending);
    assert_eq!(queued[0].alert_id, Some(alert_id));
    assert_eq!(queued[1].report_id, Some(77));

    let mut sent = queued[0].clone();
    sent.status = NotificationStatus::Sent;
    sent.attempts = 1;
    sent.sent_at = Some("2026-12-08T23:21:30Z".to_string());
    let mut retry = queued[1].clone();
    retry.attempts = 1;
    retry.next_attempt_at = "2026-12-08T23:22:00Z".to_string();
    retry.error = Some("falha de comunicação".to_string());
    let (a, b) = (sent.clone(), retry.clone());
    store
        .with_write(false, move |tx| {
            tx.update_notification(&a)?;
            tx.update_notification(&b)
        })
        .await
        .expect("update");

    let (pending, everything) = store
        .with_read(|tx| {
            Ok((
                tx.list_notifications(Some(NotificationStatus::Pending))?,
                tx.list_notifications(None)?,
            ))
        })
        .await
        .expect("list");
    assert_eq!(pending, vec![retry]);
    assert_eq!(everything, vec![sent, pending[0].clone()]);
}

#[tokio::test]
async fn alerts_and_notifications_survive_logical_export() {
    let dir = tempdir().expect("tempdir");
    let export_dir = dir.path().join("export");
    let src = migrated();
    let (alert, notification) = src
        .with_write(false, |tx| {
            let alert = tx.insert_alert(&new_alert(
                "month_close:2026-11",
                AlertKind::MonthClose,
                AlertSeverity::Attention,
            ))?;
            let notification = tx.insert_notification(&NewNotification {
                channel: "telegram".to_string(),
                alert_id: Some(alert.id),
                report_id: None,
                severity: AlertSeverity::Attention,
                created_at: "2026-12-08T23:20:00Z".to_string(),
                next_attempt_at: "2026-12-08T23:20:00Z".to_string(),
            })?;
            Ok((alert, notification))
        })
        .await
        .expect("seed");

    let manifest = src
        .export_logical(&export_dir, "2026-12-08T23:30:00Z")
        .expect("export");
    assert_eq!(manifest.tables.len(), 43);
    for table in ["alert", "notification"] {
        let row_count = manifest
            .tables
            .iter()
            .find(|t| t.table == table)
            .map(|t| t.row_count);
        assert_eq!(row_count, Some(1), "{table}");
    }

    let dst = migrated();
    let report = dst.import_logical(&export_dir).expect("import");
    assert_eq!(report.tables_imported, 43);
    assert!(report.integrity_ok);
    let (got_alert, got_queue) = dst
        .with_read(move |tx| Ok((tx.get_alert(alert.id)?, tx.list_notifications(None)?)))
        .await
        .expect("read back");
    assert_eq!(got_alert, Some(alert));
    assert_eq!(got_queue, vec![notification]);
}
