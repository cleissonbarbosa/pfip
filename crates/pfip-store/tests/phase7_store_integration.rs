//! Phase 7 store integration tests against real FerrousDB:
//!
//! 1. Migration 0009, checked on a store at the current version: the tables `tax_payment`,
//!    `tax_carryforward` and `tax_assessment`, routines `tax_month_assess` and
//!    `darf_due_reminder`, and `darf_due` in `alert` with `idx_alert_live_group` preserved
//!    (FDB-18).
//! 2. `tax_payment` insert, list, void, unvoid, and `amount_approx` generated column.
//! 3. `tax_carryforward` insert, one-live-per-category partial unique index, void, unvoid.
//! 4. `tax_assessment` replace, list, and `tax_approx` generated column.
//! 5. Logical export/import round-trip of all 43 tables including the three Phase 7 tables.

use std::str::FromStr;

use jiff::civil::date;
use pfip_app::{NewAlert, NewTaxCarryforward, NewTaxPayment, SchemaObjectKind, StoreExt};
use pfip_domain::{AlertCondition, AlertKind, AlertSeverity, AlertSubjectKind, Jurisdiction};
use pfip_store::{CURRENT_SCHEMA_VERSION, FerrousStore};
use pfip_tax::{AssessmentRow, ReviewReason, TaxCategory};
use rust_decimal::Decimal;
use serde_json::json;
use tempfile::tempdir;

fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).expect("decimal literal")
}

fn migrated() -> FerrousStore {
    let store = FerrousStore::open_in_memory().expect("open in-memory store");
    store.migrate().expect("migrate to the current version");
    store
}

#[tokio::test]
async fn migration_0009_adds_tax_tables_routines_and_darf_due_alert_kind() {
    let store = migrated();
    assert_eq!(CURRENT_SCHEMA_VERSION, 14);
    assert_eq!(store.schema_version().expect("schema version"), 14);

    let schema = store
        .with_read(|tx| tx.schema_metadata())
        .await
        .expect("schema metadata");
    let tables: Vec<&str> = schema
        .iter()
        .filter(|o| o.kind == SchemaObjectKind::Table)
        .map(|o| o.name.as_str())
        .collect();
    assert_eq!(tables.len(), 43);
    for table in ["tax_payment", "tax_carryforward", "tax_assessment"] {
        assert!(tables.contains(&table), "missing table {table}");
    }

    let routines = store
        .with_read(|tx| tx.list_routines())
        .await
        .expect("routines");
    // Phase 9 adds `pluggy_sync`.
    assert_eq!(routines.len(), 15);
    let find = |name: &str| {
        routines
            .iter()
            .find(|r| r.name == name)
            .unwrap_or_else(|| panic!("missing routine {name}"))
            .clone()
    };
    let assess = find("tax_month_assess");
    assert_eq!(assess.schedule, "monthly 5 08:00");
    assert!(assess.enabled);
    let reminder = find("darf_due_reminder");
    assert_eq!(reminder.schedule, "daily 09:00");
    assert!(reminder.enabled);
    assert_eq!(reminder.config["urgent_days"], json!(7));

    // `darf_due` is accepted by `alert.kind`, and FDB-18 partial unique index still enforces
    // at most one live alert per `group_key`.
    let alert_1 = store
        .with_write(false, |tx| {
            tx.insert_alert(&NewAlert {
                condition: AlertCondition {
                    kind: AlertKind::DarfDue,
                    severity: AlertSeverity::Attention,
                    group_key: "darf_due:exchange:2026-07".to_string(),
                    subject_kind: AlertSubjectKind::Month,
                    subject_ref: "2026-07".to_string(),
                    subject_label: "2026-07".to_string(),
                    title: "DARF de bolsa a pagar".to_string(),
                    body: "Há DARF em aberto.".to_string(),
                    data: json!({ "period": "2026-07", "balance_brl": "377.64" }),
                },
                created_by: "system:darf_due_reminder".to_string(),
                created_at: "2026-08-05T09:00:00Z".to_string(),
            })
        })
        .await
        .expect("insert darf_due alert");
    assert_eq!(alert_1.kind, AlertKind::DarfDue);

    let dup = store
        .with_write(false, |tx| {
            tx.insert_alert(&NewAlert {
                condition: AlertCondition {
                    kind: AlertKind::DarfDue,
                    severity: AlertSeverity::Urgent,
                    group_key: "darf_due:exchange:2026-07".to_string(),
                    subject_kind: AlertSubjectKind::Month,
                    subject_ref: "2026-07".to_string(),
                    subject_label: "2026-07".to_string(),
                    title: "DARF duplicado".to_string(),
                    body: "Deve falhar pela restrição única parcial.".to_string(),
                    data: json!({}),
                },
                created_by: "system:darf_due_reminder".to_string(),
                created_at: "2026-08-25T09:00:00Z".to_string(),
            })
        })
        .await;
    assert!(
        dup.is_err(),
        "partial unique index idx_alert_live_group must still reject duplicate live alerts"
    );
}

#[tokio::test]
async fn tax_payment_insert_list_void_unvoid_and_approx_column() {
    let store = migrated();

    let payment = store
        .with_write(false, |tx| {
            tx.insert_tax_payment(&NewTaxPayment {
                period: "2026-07".to_string(),
                revenue_code: "6015".to_string(),
                amount: dec("377.64"),
                fine: Some(dec("1.25")),
                interest: Some(dec("0.50")),
                paid_on: date(2026, 8, 25),
                document_id: None,
                notes: Some("DARF de julho".to_string()),
                created_by: "user".to_string(),
                created_at: "2026-08-25T14:00:00Z".to_string(),
            })
        })
        .await
        .expect("insert tax_payment");
    assert_eq!(payment.amount, dec("377.64"));
    assert_eq!(payment.fine, Some(dec("1.25")));
    assert_eq!(payment.interest, Some(dec("0.50")));
    assert!(payment.voided_at.is_none());

    // Generated `_approx` column works in read-only SQL.
    let rows = store
        .sql_query(
            "SELECT period, revenue_code, amount_approx FROM tax_payment",
            10,
        )
        .expect("sql query tax_payment");
    assert_eq!(rows.rows.len(), 1);
    assert_eq!(rows.rows[0][0], json!("2026-07"));
    assert_eq!(rows.rows[0][1], json!("6015"));

    // Void and verify filtering, then unvoid (for `audit_undo`).
    let payment_id = payment.id;
    store
        .with_write(false, move |tx| {
            tx.void_tax_payment(payment_id, "2026-08-26T10:00:00Z", "Valor errado")
        })
        .await
        .expect("void payment");

    let active = store
        .with_read(|tx| tx.list_tax_payments(false))
        .await
        .expect("list active");
    assert!(active.is_empty());
    let all = store
        .with_read(|tx| tx.list_tax_payments(true))
        .await
        .expect("list all");
    assert_eq!(all.len(), 1);
    assert!(all[0].voided_at.is_some());
    assert_eq!(all[0].void_reason.as_deref(), Some("Valor errado"));

    store
        .with_write(false, move |tx| tx.unvoid_tax_payment(payment_id))
        .await
        .expect("unvoid payment");
    let active_after = store
        .with_read(|tx| tx.list_tax_payments(false))
        .await
        .expect("list active after unvoid");
    assert_eq!(active_after.len(), 1);
    assert!(active_after[0].voided_at.is_none());
    assert!(active_after[0].void_reason.is_none());
}

#[tokio::test]
async fn tax_carryforward_enforces_one_live_per_category_and_supports_void_unvoid() {
    let store = migrated();

    let cf1 = store
        .with_write(false, |tx| {
            tx.insert_tax_carryforward(&NewTaxCarryforward {
                category: TaxCategory::ExchangeCommon,
                period: "2024-01".to_string(),
                loss: dec("1500.00"),
                notes: Some("Saldo da DIRPF 2024".to_string()),
                created_by: "user".to_string(),
                created_at: "2026-01-10T10:00:00Z".to_string(),
            })
        })
        .await
        .expect("insert carryforward");
    assert_eq!(cf1.loss, dec("1500.00"));

    // A second live carryforward for the same category must fail the partial unique index.
    let dup = store
        .with_write(false, |tx| {
            tx.insert_tax_carryforward(&NewTaxCarryforward {
                category: TaxCategory::ExchangeCommon,
                period: "2025-01".to_string(),
                loss: dec("800.00"),
                notes: None,
                created_by: "user".to_string(),
                created_at: "2026-01-11T10:00:00Z".to_string(),
            })
        })
        .await;
    assert!(dup.is_err(), "duplicate live carryforward must fail");

    // Voiding the first lets a replacement succeed; voiding the replacement lets unvoid succeed.
    let cf1_id = cf1.id;
    let cf2 = store
        .with_write(false, move |tx| {
            tx.void_tax_carryforward(cf1_id, "2026-01-11T10:00:00Z")?;
            tx.insert_tax_carryforward(&NewTaxCarryforward {
                category: TaxCategory::ExchangeCommon,
                period: "2025-01".to_string(),
                loss: dec("800.00"),
                notes: None,
                created_by: "user".to_string(),
                created_at: "2026-01-11T10:00:00Z".to_string(),
            })
        })
        .await
        .expect("replace carryforward");
    assert_eq!(cf2.loss, dec("800.00"));

    let cf2_id = cf2.id;
    store
        .with_write(false, move |tx| {
            tx.void_tax_carryforward(cf2_id, "2026-01-12T10:00:00Z")?;
            tx.unvoid_tax_carryforward(cf1_id)
        })
        .await
        .expect("undo replacement");
    let live = store
        .with_read(|tx| tx.list_tax_carryforwards(false))
        .await
        .expect("list live");
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].id, cf1.id);
    assert!(live[0].voided_at.is_none());
}

#[tokio::test]
async fn tax_assessment_replace_and_logical_export_round_trip_all_42_tables() {
    let src = migrated();

    src.with_write(false, |tx| {
        tx.insert_tax_payment(&NewTaxPayment {
            period: "2026-07".to_string(),
            revenue_code: "6015".to_string(),
            amount: dec("377.64"),
            fine: None,
            interest: None,
            paid_on: date(2026, 8, 25),
            document_id: None,
            notes: Some("Pago".to_string()),
            created_by: "user".to_string(),
            created_at: "2026-08-25T15:00:00Z".to_string(),
        })?;
        tx.insert_tax_carryforward(&NewTaxCarryforward {
            category: TaxCategory::Foreign,
            period: "2025".to_string(),
            loss: dec("420.50"),
            notes: Some("Prejuízo exterior 2024".to_string()),
            created_by: "user".to_string(),
            created_at: "2026-01-05T10:00:00Z".to_string(),
        })?;
        tx.replace_tax_assessments(&[AssessmentRow {
            period: "2026-07".to_string(),
            category: TaxCategory::ExchangeCommon,
            jurisdiction: Jurisdiction::Br,
            rule_set: "br-2026-07".to_string(),
            sales_total: dec("21840.00"),
            result: dec("2796.00"),
            exempt_gain: Decimal::ZERO,
            loss_used: dec("455.30"),
            loss_balance: Decimal::ZERO,
            tax_base: dec("2340.70"),
            tax: dec("351.10"),
            needs_review: true,
            review_reasons: vec![ReviewReason {
                code: "irrf_not_recorded".to_string(),
                message: "Conferir nota de corretagem.".to_string(),
                refers_to: vec!["2026-07".to_string()],
            }],
        }])?;
        Ok(())
    })
    .await
    .expect("seed phase 7 tables");

    let dir = tempdir().expect("tempdir");
    let export_dir = dir.path().join("export");
    let manifest = src
        .export_logical(&export_dir, "2026-12-09T20:00:00Z")
        .expect("export logical");
    assert_eq!(manifest.tables.len(), 43);
    for table in ["tax_payment", "tax_carryforward", "tax_assessment"] {
        let row_count = manifest
            .tables
            .iter()
            .find(|t| t.table == table)
            .map(|t| t.row_count);
        assert_eq!(row_count, Some(1), "expected 1 exported row in {table}");
    }

    let dst = migrated();
    let report = dst.import_logical(&export_dir).expect("import logical");
    assert_eq!(report.tables_imported, 43);
    assert!(report.integrity_ok);

    let (payments, carryforwards, assessments) = dst
        .with_read(|tx| {
            Ok((
                tx.list_tax_payments(true)?,
                tx.list_tax_carryforwards(true)?,
                tx.list_tax_assessments()?,
            ))
        })
        .await
        .expect("read imported phase 7 tables");
    assert_eq!(payments.len(), 1);
    assert_eq!(payments[0].amount, dec("377.64"));
    assert_eq!(carryforwards.len(), 1);
    assert_eq!(carryforwards[0].loss, dec("420.50"));
    assert_eq!(assessments.len(), 1);
    assert_eq!(assessments[0].tax, dec("351.10"));
    assert!(assessments[0].needs_review);
    assert_eq!(assessments[0].review_reasons.len(), 1);
}
