//! Phase 5 application tests (`fase-5-rotinas-e-avisos.md`): the four alert routines against
//! the in-memory store, routine failures and integrity, the `report_create` hooks, and the
//! capabilities `alert_list`, `alert_ack`, `routine_list` and `routine_run`.

use std::sync::{Arc, Weak};

use async_trait::async_trait;
use jiff::civil::{Date, date};
use pfip_app::alerts::{record_routine_outcome, run_alert_routine};
use pfip_app::capabilities::{
    account::{AccountUpsert, AccountUpsertInput},
    allocation::{PolicySet, PolicySetInput, PolicyTargetInputArg},
    asset::{AssetUpsert, AssetUpsertInput},
    audit::{AuditList, AuditListInput, AuditUndo, AuditUndoInput},
    context::{OverviewGet, OverviewGetInput},
    entry::{EntryRecord, EntryRecordInput},
    institution::{InstitutionUpsert, InstitutionUpsertInput},
    market::{PriceRecord, PriceRecordInput},
    memory::{ReportCreate, ReportCreateInput},
    routines::{
        AlertAck, AlertAckAction, AlertAckInput, AlertList, AlertListInput, RoutineList,
        RoutineListInput, RoutineRun, RoutineRunInput,
    },
    valuation::{ValuationRecord, ValuationRecordInput},
};
use pfip_app::{
    Actor, AlertFilter, AlertRecord, AppError, AppErrorCode, AppService, CapabilityRegistry,
    FixedClock, InMemoryStore, Level, NotificationStatus, ReportKind, RoutineRunReport,
    RoutineRunnerPort, StoreExt, TokenProfile, Toolset,
};
use pfip_domain::{
    AccountKind, AccountStatus, AlertKind, AlertSeverity, AlertStatus, AssetKind, Currency,
    EntrySource, EntryType, InstitutionKind, Jurisdiction, NewLedgerEntry, TrackingMode,
    ValuationSource,
};
use rust_decimal::Decimal;
use serde_json::{Value, json};

fn dec(s: &str) -> Decimal {
    s.parse().expect("valid test decimal")
}

fn actor() -> Actor {
    Actor::token("claude-phase5-test")
}

fn service_on(d: Date) -> (AppService, Arc<InMemoryStore>) {
    let store = Arc::new(InMemoryStore::new());
    let service = AppService::new(store.clone(), Arc::new(FixedClock::from_date(d)));
    (service, store)
}

/// Same store, another day.
fn same_store_on(store: &Arc<InMemoryStore>, d: Date) -> AppService {
    AppService::new(store.clone(), Arc::new(FixedClock::from_date(d)))
}

async fn seed_account(service: &AppService) -> i64 {
    let inst = service
        .execute::<InstitutionUpsert>(
            actor(),
            TokenProfile::Full,
            InstitutionUpsertInput {
                id: None,
                name: "Corretora Fictícia".into(),
                kind: InstitutionKind::Broker,
                country: "BR".into(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("institution")
        .institution
        .id;
    service
        .execute::<AccountUpsert>(
            actor(),
            TokenProfile::Full,
            AccountUpsertInput {
                id: None,
                institution_id: inst,
                name: "Conta Exemplo".into(),
                kind: AccountKind::Brokerage,
                tracking_mode: TrackingMode::Ledger,
                jurisdiction: Jurisdiction::Br,
                currency: Currency::brl(),
                status: Some(AccountStatus::Active),
                history_complete_since: Some(date(2026, 1, 1)),
                external_refs: None,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("account")
        .account
        .id
}

async fn seed_asset(
    service: &AppService,
    kind: AssetKind,
    symbol: &str,
    name: &str,
    terms: Option<Value>,
) -> i64 {
    service
        .execute::<AssetUpsert>(
            actor(),
            TokenProfile::Full,
            AssetUpsertInput {
                id: None,
                kind,
                symbol: Some(symbol.into()),
                name: name.into(),
                currency: Currency::brl(),
                identifiers: None,
                terms,
                reserved: Some(false),
                price_source: None,
                status: None,
                risk: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("asset")
        .asset
        .id
}

async fn buy(service: &AppService, account: i64, asset: i64, d: Date, qty: &str, price: &str) {
    let net = (dec(qty) * dec(price)).round_dp(2);
    service
        .execute::<EntryRecord>(
            actor(),
            TokenProfile::Full,
            EntryRecordInput {
                entries: vec![NewLedgerEntry {
                    account_id: account,
                    asset_id: Some(asset),
                    entry_type: EntryType::Buy,
                    date: d,
                    settlement_date: None,
                    quantity: Some(dec(qty)),
                    unit_price: Some(dec(price)),
                    gross_amount: Some(net),
                    fees: Some(Decimal::ZERO),
                    tax_withheld: Some(Decimal::ZERO),
                    net_amount: net,
                    currency: Currency::brl(),
                    fx_rate: None,
                    external_id: None,
                    source: EntrySource::Manual,
                    notes: None,
                    counterpart_account_id: None,
                    related_entry_id: None,
                }],
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("buy");
}

async fn price(service: &AppService, asset: i64, d: Date, close: &str) {
    service
        .execute::<PriceRecord>(
            actor(),
            TokenProfile::Full,
            PriceRecordInput {
                asset_id: asset,
                date: d,
                close: dec(close),
                currency: Some(Currency::brl()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("price");
}

async fn valuation(service: &AppService, account: i64, asset: i64, d: Date, amount: &str) {
    service
        .execute::<ValuationRecord>(
            actor(),
            TokenProfile::Full,
            ValuationRecordInput {
                account_id: account,
                asset_id: asset,
                date: d,
                amount: dec(amount),
                currency: Currency::brl(),
                fx_rate: None,
                source: ValuationSource::Manual,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("valuation");
}

async fn set_policy_50_50(service: &AppService) {
    service
        .execute::<PolicySet>(
            actor(),
            TokenProfile::Full,
            PolicySetInput {
                effective_from: date(2026, 1, 1),
                targets: vec![
                    PolicyTargetInputArg {
                        allocation_class_id: None,
                        class_code: Some("acoes_br".into()),
                        target_pct: dec("50"),
                        band_pct: dec("5"),
                    },
                    PolicyTargetInputArg {
                        allocation_class_id: None,
                        class_code: Some("fiis".into()),
                        target_pct: dec("50"),
                        band_pct: dec("5"),
                    },
                ],
                rules: None,
                text: None,
                confirm: true,
                reason: Some("Política de teste".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("policy");
}

async fn alerts(service: &AppService, statuses: &[AlertStatus]) -> Vec<AlertRecord> {
    let statuses = statuses.to_vec();
    service
        .store()
        .with_read(move |r| {
            r.list_alerts(&AlertFilter {
                statuses,
                ..AlertFilter::default()
            })
        })
        .await
        .expect("list alerts")
}

async fn pending_notifications(service: &AppService) -> usize {
    service
        .store()
        .with_read(|r| r.list_notifications(Some(NotificationStatus::Pending)))
        .await
        .expect("notifications")
        .len()
}

const LIVE: [AlertStatus; 3] = [AlertStatus::Open, AlertStatus::Seen, AlertStatus::Dismissed];

// ============================================================================
// 1. Registry
// ============================================================================

#[test]
fn registry_phase5_exposes_61_capabilities_and_43_http() {
    assert_eq!(CapabilityRegistry::phase4().len(), 57);
    let reg = CapabilityRegistry::phase5();
    assert_eq!(reg.len(), 61);
    assert_eq!(CapabilityRegistry::current().len(), 84);
    assert_eq!(reg.list().iter().filter(|m| m.http).count(), 43);

    for (name, level) in [
        ("alert_list", Level::Read),
        ("alert_ack", Level::Reversible),
        ("routine_list", Level::Read),
        ("routine_run", Level::Reversible),
    ] {
        let meta = reg.get(name).unwrap_or_else(|| panic!("{name} registered"));
        assert_eq!(meta.phase, 5, "{name}");
        assert_eq!(meta.level, level, "{name}");
        assert_eq!(meta.toolset, Toolset::Routines, "{name}");
        assert!(meta.http, "{name}");
        assert!(
            TokenProfile::Unattended.allows(name, level),
            "{name} allowed to unattended"
        );
    }
    assert!(!TokenProfile::ReadOnly.allows("alert_ack", Level::Reversible));
}

// ============================================================================
// 2. drift_check: create, idempotence, dismiss, reopen, resolve
// ============================================================================

#[tokio::test]
async fn drift_check_reconciles_alerts_with_the_band_of_the_active_policy() {
    let today = date(2026, 12, 8);
    let (service, _store) = service_on(today);
    let account = seed_account(&service).await;
    let stock = seed_asset(&service, AssetKind::StockBr, "ALFA3", "Alfa ON", None).await;
    let fii = seed_asset(&service, AssetKind::Fii, "FIIX11", "Fundo Exemplo", None).await;
    buy(&service, account, stock, date(2026, 10, 1), "600", "10").await;
    buy(&service, account, fii, date(2026, 10, 1), "40", "100").await;
    price(&service, stock, today, "10").await;
    price(&service, fii, today, "100").await;

    // No active policy: nothing evaluated, nothing written.
    let summary = run_alert_routine(&service, "drift_check")
        .await
        .expect("run");
    assert_eq!(summary["evaluated"], json!(false));
    assert!(alerts(&service, &LIVE).await.is_empty());

    // 60% / 40% against 50% ± 5: both classes out of band.
    set_policy_50_50(&service).await;
    let summary = run_alert_routine(&service, "drift_check")
        .await
        .expect("run");
    assert_eq!(summary["created"], json!(2), "{summary}");
    assert_eq!(summary["notifications_queued"], json!(2));
    let live = alerts(&service, &LIVE).await;
    assert_eq!(live.len(), 2);
    assert!(live.iter().all(|a| a.kind == AlertKind::AllocationDrift
        && a.status == AlertStatus::Open
        && a.severity == AlertSeverity::Attention
        && a.created_by == "system:drift_check"));
    let above = live
        .iter()
        .find(|a| a.data["status"] == json!("overweight"))
        .expect("class above the band")
        .clone();
    assert_eq!(above.data["magnitude"], json!("10.00"));
    assert!(!above.title.contains("R$") && !above.body.contains("R$"));
    assert_eq!(pending_notifications(&service).await, 2);

    // Audit trail: one entry for the run, by the routine, not undoable.
    let audit = service
        .execute::<AuditList>(
            actor(),
            TokenProfile::Full,
            AuditListInput {
                actor: Some("system:drift_check".into()),
                capability: None,
                from: None,
                to: None,
                limit: None,
                cursor: None,
            },
        )
        .await
        .expect("audit list");
    assert_eq!(audit.items.len(), 1);
    assert_eq!(audit.items[0].capability, "drift_check");
    assert_eq!(audit.items[0].effect["kind"], json!("alert_reconcile"));
    let undo = service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: audit.items[0].id,
                confirm: true,
                reason: Some("teste".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("routine writes are not undone");
    assert_eq!(undo.code, AppErrorCode::NotSupported);

    // Same conditions: nothing changes and no new audit entry.
    let again = run_alert_routine(&service, "drift_check")
        .await
        .expect("run");
    assert_eq!(again["created"], json!(0));
    assert_eq!(again["refreshed"], json!(0));
    assert_eq!(pending_notifications(&service).await, 2);

    // Dismiss the class above the band.
    service
        .execute::<AlertAck>(
            actor(),
            TokenProfile::Full,
            AlertAckInput {
                alert_id: above.id,
                action: AlertAckAction::Dismissed,
                reason: Some("Vou aportar na outra classe".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("dismiss");

    // Worse by less than 2 p.p. (10.00 -> 11.11): stays dismissed.
    price(&service, stock, today, "10.50").await;
    let summary = run_alert_routine(&service, "drift_check")
        .await
        .expect("run");
    assert_eq!(summary["reopened"], json!(0), "{summary}");
    let current = alerts(&service, &LIVE).await;
    let dismissed = current
        .iter()
        .find(|a| a.id == above.id)
        .expect("same alert");
    assert_eq!(dismissed.status, AlertStatus::Dismissed);

    // Worse by more than 2 p.p. (6600 / 10600 = 62.26%): reopens and notifies.
    price(&service, stock, today, "11").await;
    let summary = run_alert_routine(&service, "drift_check")
        .await
        .expect("run");
    assert_eq!(summary["reopened"], json!(1), "{summary}");
    let reopened = alerts(&service, &LIVE)
        .await
        .into_iter()
        .find(|a| a.id == above.id)
        .expect("same alert, reopened");
    assert_eq!(reopened.status, AlertStatus::Open);
    assert_eq!(reopened.data["magnitude"], json!("12.26"));
    assert!(reopened.dismissed_at.is_none());

    // Back in the band (4200 / 8200 = 51.22%): both resolved.
    price(&service, stock, today, "7").await;
    let summary = run_alert_routine(&service, "drift_check")
        .await
        .expect("run");
    assert_eq!(summary["resolved"], json!(2), "{summary}");
    assert!(alerts(&service, &LIVE).await.is_empty());
    let resolved = alerts(&service, &[AlertStatus::Resolved]).await;
    assert_eq!(resolved.len(), 2);
    assert!(resolved.iter().all(|a| a.resolved_at.is_some()));
}

// ============================================================================
// 3. stale_data_check and maturity_check
// ============================================================================

#[tokio::test]
async fn stale_data_check_raises_stale_and_missing_values_per_position() {
    let today = date(2026, 12, 8);
    let (service, _store) = service_on(today);
    let account = seed_account(&service).await;
    let fgts = seed_asset(&service, AssetKind::Fgts, "FGTS-EX", "FGTS Exemplo", None).await;
    let stock = seed_asset(&service, AssetKind::StockBr, "SEMP3", "Sem Preço ON", None).await;
    valuation(&service, account, fgts, date(2026, 6, 1), "1000").await;
    buy(&service, account, stock, date(2026, 10, 1), "10", "10").await;

    let summary = run_alert_routine(&service, "stale_data_check")
        .await
        .expect("run");
    assert_eq!(summary["created"], json!(2), "{summary}");
    let live = alerts(&service, &LIVE).await;
    let stale = live
        .iter()
        .find(|a| a.kind == AlertKind::StaleValuation)
        .expect("stale valuation");
    assert_eq!(
        stale.group_key,
        format!("stale_valuation:account:{account}:asset:{fgts}")
    );
    let missing = live
        .iter()
        .find(|a| a.kind == AlertKind::MissingPrice)
        .expect("missing price");
    assert_eq!(
        missing.group_key,
        format!("missing_price:account:{account}:asset:{stock}")
    );

    // drift_check does not own these kinds: running it resolves nothing.
    set_policy_50_50(&service).await;
    run_alert_routine(&service, "drift_check")
        .await
        .expect("run");
    assert_eq!(
        alerts(&service, &LIVE)
            .await
            .iter()
            .filter(|a| a.kind != AlertKind::AllocationDrift)
            .count(),
        2
    );

    // A new declared value and a price clear both.
    valuation(&service, account, fgts, today, "1200").await;
    price(&service, stock, today, "11").await;
    let summary = run_alert_routine(&service, "stale_data_check")
        .await
        .expect("run");
    assert_eq!(summary["resolved"], json!(2), "{summary}");
}

#[tokio::test]
async fn maturity_check_uses_the_horizon_boundary_and_keeps_matured_bonds() {
    let today = date(2026, 12, 8);
    let (service, store) = service_on(today);
    let account = seed_account(&service).await;
    let in_30 = seed_asset(
        &service,
        AssetKind::BankBond,
        "CDB-30",
        "CDB Exemplo 30",
        Some(json!({ "maturity_date": "2027-01-07" })),
    )
    .await;
    let in_31 = seed_asset(
        &service,
        AssetKind::BankBond,
        "CDB-31",
        "CDB Exemplo 31",
        Some(json!({ "maturity_date": "2027-01-08" })),
    )
    .await;
    buy(&service, account, in_30, date(2026, 1, 5), "1000", "1").await;
    buy(&service, account, in_31, date(2026, 1, 5), "1000", "1").await;

    let summary = run_alert_routine(&service, "maturity_check")
        .await
        .expect("run");
    assert_eq!(summary["created"], json!(1), "{summary}");
    let live = alerts(&service, &LIVE).await;
    assert_eq!(live.len(), 1);
    assert_eq!(
        live[0].group_key,
        format!("maturity:account:{account}:asset:{in_30}")
    );
    assert_eq!(live[0].data["days_left"], json!(30));
    assert!(live[0].body.starts_with("Faltam 30 dias."));

    // After maturity, with the position still open, the alert stays and says so.
    let later = same_store_on(&store, date(2027, 1, 10));
    let summary = run_alert_routine(&later, "maturity_check")
        .await
        .expect("run");
    assert_eq!(summary["created"], json!(1), "{summary}");
    assert_eq!(summary["refreshed"], json!(1), "{summary}");
    let matured = alerts(&later, &LIVE)
        .await
        .into_iter()
        .find(|a| a.subject_ref == format!("{account}:{in_30}"))
        .expect("matured bond");
    assert!(matured.body.starts_with("Venceu; registre o resgate."));
}

// ============================================================================
// 4. month_close_ready and the report_create hooks
// ============================================================================

#[tokio::test]
async fn month_close_alert_lists_what_is_missing_and_resolves_with_the_report() {
    let today = date(2026, 12, 1);
    let (service, store) = service_on(today);
    let account = seed_account(&service).await;
    let stock = seed_asset(&service, AssetKind::StockBr, "SEMP3", "Sem Preço ON", None).await;
    buy(&service, account, stock, date(2026, 10, 1), "10", "10").await;

    let summary = run_alert_routine(&service, "month_close_ready")
        .await
        .expect("run");
    assert_eq!(summary["created"], json!(1), "{summary}");
    let alert = alerts(&service, &LIVE).await.remove(0);
    assert_eq!(alert.group_key, "month_close:2026-11");
    assert_eq!(alert.data["cashflow_recorded"], json!(false));
    assert_eq!(alert.data["missing_count"], json!(1));
    assert!(alert.body.contains("registrar o fluxo de caixa do mês"));

    // An unattended monthly close of November resolves it and is announced.
    let report = service
        .execute::<ReportCreate>(
            Actor::token("agendado"),
            TokenProfile::Unattended,
            ReportCreateInput {
                kind: ReportKind::MonthlyClose,
                title: "Fechamento de novembro de 2026".into(),
                period: Some("2026-11".into()),
                body: "Relatório de teste.".into(),
                data: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("report");
    let resolved = alerts(&service, &[AlertStatus::Resolved]).await;
    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved[0].id, alert.id);
    let queue = service
        .store()
        .with_read(|r| r.list_notifications(None))
        .await
        .expect("queue");
    let notice = queue
        .iter()
        .find(|n| n.report_id == Some(report.report.id))
        .expect("report notice queued");
    assert_eq!(notice.severity, AlertSeverity::Info);
    assert_eq!(notice.status, NotificationStatus::Pending);

    // The routine sees the report and keeps the alert resolved.
    let summary = run_alert_routine(&service, "month_close_ready")
        .await
        .expect("run");
    assert_eq!(summary["created"], json!(0), "{summary}");

    // Undoing the report brings the alert back and skips the pending notice.
    service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: report.audit_id.expect("audited"),
                confirm: true,
                reason: Some("relatório errado".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("undo report");
    let live = alerts(&service, &LIVE).await;
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].id, alert.id);
    assert_eq!(live[0].status, AlertStatus::Open);
    assert!(live[0].resolved_at.is_none());
    let queue = service
        .store()
        .with_read(|r| r.list_notifications(None))
        .await
        .expect("queue");
    assert_eq!(
        queue
            .iter()
            .find(|n| n.report_id == Some(report.report.id))
            .map(|n| n.status),
        Some(NotificationStatus::Skipped)
    );

    // A later month also re-evaluates November while its alert lives.
    let january = same_store_on(&store, date(2027, 1, 1));
    let summary = run_alert_routine(&january, "month_close_ready")
        .await
        .expect("run");
    assert_eq!(summary["conditions"], json!(2), "{summary}");
    assert_eq!(alerts(&january, &LIVE).await.len(), 2);
}

#[tokio::test]
async fn a_report_from_a_person_queues_no_notice() {
    let (service, _store) = service_on(date(2026, 12, 8));
    service
        .execute::<ReportCreate>(
            actor(),
            TokenProfile::Full,
            ReportCreateInput {
                kind: ReportKind::Custom,
                title: "Notas".into(),
                period: None,
                body: "Texto.".into(),
                data: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("report");
    assert_eq!(pending_notifications(&service).await, 0);
}

// ============================================================================
// 5. Routine failures and integrity
// ============================================================================

async fn finished_run(service: &AppService, routine: &str, status: &str, error: Option<&str>) {
    let (routine, status, error) = (
        routine.to_string(),
        status.to_string(),
        error.map(ToString::to_string),
    );
    service
        .store()
        .with_write(false, move |tx| {
            let run = tx.insert_routine_run(&routine, "2026-12-08T23:00:00Z")?;
            tx.finish_routine_run(
                run.id,
                "2026-12-08T23:00:05Z",
                &status,
                &json!({ "attempts": 4 }),
                error.as_deref(),
            )
        })
        .await
        .expect("routine run");
}

#[tokio::test]
async fn backup_failing_twice_in_a_row_is_urgent_and_success_resolves_it() {
    let (service, _store) = service_on(date(2026, 12, 8));

    finished_run(&service, "backup", "error", Some("Disco cheio.")).await;
    let s = record_routine_outcome(&service, "backup", Some("Disco cheio."))
        .await
        .expect("record");
    assert_eq!(s.created, 1);
    let first = alerts(&service, &LIVE).await.remove(0);
    assert_eq!(first.group_key, "routine_failed:backup");
    assert_eq!(first.severity, AlertSeverity::Attention);

    finished_run(&service, "backup", "error", Some("Disco cheio.")).await;
    let s = record_routine_outcome(&service, "backup", Some("Disco cheio."))
        .await
        .expect("record");
    assert_eq!(s.escalated, 1);
    let second = alerts(&service, &LIVE).await.remove(0);
    assert_eq!(second.id, first.id);
    assert_eq!(second.severity, AlertSeverity::Urgent);
    assert_eq!(pending_notifications(&service).await, 2);

    // routine_list shows the streak.
    let listed = service
        .execute::<RoutineList>(actor(), TokenProfile::Full, RoutineListInput {})
        .await
        .expect("routine list");
    // Phases 1 and 5, `risk_check` (Phase 6), the two tax routines (Phase 7) and
    // `coinbase_sync` and `wallet_sync` (Phase 8) and `pluggy_sync` (Phase 9).
    assert_eq!(listed.items.len(), 15);
    let backup = listed
        .items
        .iter()
        .find(|r| r.name == "backup")
        .expect("backup");
    assert_eq!(backup.last_status.as_deref(), Some("error"));
    assert_eq!(backup.attempts, Some(4));
    assert_eq!(
        backup.failing_since.as_deref(),
        Some("2026-12-08T23:00:00Z")
    );
    let drift = listed
        .items
        .iter()
        .find(|r| r.name == "drift_check")
        .expect("drift_check");
    assert_eq!(drift.depends_on, vec!["daily_snapshot".to_string()]);

    finished_run(&service, "backup", "ok", None).await;
    let s = record_routine_outcome(&service, "backup", None)
        .await
        .expect("record");
    assert_eq!(s.resolved, 1);
    assert!(alerts(&service, &LIVE).await.is_empty());
}

#[tokio::test]
async fn integrity_failure_raises_the_integrity_alert_not_a_routine_failure() {
    let (service, _store) = service_on(date(2026, 12, 8));
    let error = "Verificação de integridade falhou. (ref: integrity-failed)";
    finished_run(&service, "integrity_check", "error", Some(error)).await;
    record_routine_outcome(&service, "integrity_check", Some(error))
        .await
        .expect("record");
    let live = alerts(&service, &LIVE).await;
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].group_key, "integrity:database");
    assert_eq!(live[0].severity, AlertSeverity::Urgent);

    finished_run(&service, "integrity_check", "ok", None).await;
    let s = record_routine_outcome(&service, "integrity_check", None)
        .await
        .expect("record");
    assert_eq!(s.resolved, 1);
    assert!(alerts(&service, &LIVE).await.is_empty());
}

// ============================================================================
// 6. alert_list, alert_ack and overview_get
// ============================================================================

#[tokio::test]
async fn alert_list_ack_undo_and_overview_counts() {
    let (service, _store) = service_on(date(2026, 12, 8));
    finished_run(&service, "backup", "error", Some("x")).await;
    finished_run(&service, "backup", "error", Some("x")).await;
    record_routine_outcome(&service, "backup", Some("x"))
        .await
        .expect("urgent");
    finished_run(&service, "price_refresh", "error", Some("x")).await;
    record_routine_outcome(&service, "price_refresh", Some("x"))
        .await
        .expect("attention");

    let listed = service
        .execute::<AlertList>(actor(), TokenProfile::ReadOnly, AlertListInput::default())
        .await
        .expect("list");
    assert_eq!(listed.items.len(), 2);
    assert_eq!(
        listed.items[0].severity,
        AlertSeverity::Urgent,
        "urgent first"
    );
    assert_eq!((listed.counts.urgent, listed.counts.attention), (1, 1));
    // The bell takes the most recent items across all severities before pagination.
    let recent = service
        .execute::<AlertList>(
            actor(),
            TokenProfile::ReadOnly,
            AlertListInput {
                status: Some(vec![AlertStatus::Open]),
                recent_first: true,
                limit: Some(1),
                ..AlertListInput::default()
            },
        )
        .await
        .expect("recent");
    assert_eq!(recent.items.len(), 1);
    assert_eq!(recent.items[0].id, listed.items[1].id);
    assert_eq!(recent.counts, listed.counts);
    assert!(recent.page.next_cursor.is_some());
    let value = serde_json::to_value(&listed.items[0]).expect("json");
    assert_eq!(value["subject"]["ref"], json!("backup"));
    assert_eq!(value["subject"]["kind"], json!("routine"));

    let overview = service
        .execute::<OverviewGet>(actor(), TokenProfile::Full, OverviewGetInput::default())
        .await
        .expect("overview");
    assert_eq!(overview.pending.alerts.urgent, 1);
    assert_eq!(overview.pending.alerts_total, 2);

    // An unattended token marks as seen.
    let urgent_id = listed.items[0].id;
    let seen = service
        .execute::<AlertAck>(
            Actor::token("agendado"),
            TokenProfile::Unattended,
            AlertAckInput {
                alert_id: urgent_id,
                action: AlertAckAction::Seen,
                reason: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("seen");
    assert_eq!(seen.alert.status, AlertStatus::Seen);
    assert!(seen.alert.seen_at.is_some());
    let overview = service
        .execute::<OverviewGet>(actor(), TokenProfile::Full, OverviewGetInput::default())
        .await
        .expect("overview");
    assert_eq!(
        overview.pending.alerts_total, 1,
        "seen alerts leave the bell"
    );

    // `counts` follows the requested statuses, not the severity or kind filters.
    let open_only = service
        .execute::<AlertList>(
            actor(),
            TokenProfile::ReadOnly,
            AlertListInput {
                status: Some(vec![AlertStatus::Open]),
                severity: Some(AlertSeverity::Urgent),
                limit: Some(1),
                ..AlertListInput::default()
            },
        )
        .await
        .expect("open only");
    assert!(open_only.items.is_empty(), "the urgent one is seen now");
    assert_eq!(
        (open_only.counts.urgent, open_only.counts.attention),
        (0, 1),
        "the bell: open alerts only, before the severity filter"
    );
    assert_eq!(
        open_only.counts.total, 1,
        "the bell shows the platform's total"
    );
    assert_eq!(
        serde_json::to_value(open_only.counts).expect("json"),
        json!({ "urgent": 0, "attention": 1, "info": 0, "total": 1 })
    );
    let default_list = service
        .execute::<AlertList>(actor(), TokenProfile::ReadOnly, AlertListInput::default())
        .await
        .expect("default");
    assert_eq!(
        (default_list.counts.urgent, default_list.counts.attention),
        (1, 1),
        "default: open and seen"
    );

    // Seen after dismissed is refused; undo brings back `seen`.
    let dismissed = service
        .execute::<AlertAck>(
            actor(),
            TokenProfile::Full,
            AlertAckInput {
                alert_id: urgent_id,
                action: AlertAckAction::Dismissed,
                reason: Some("Já troquei o disco".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("dismissed");
    let refused = service
        .execute::<AlertAck>(
            actor(),
            TokenProfile::Full,
            AlertAckInput {
                alert_id: urgent_id,
                action: AlertAckAction::Seen,
                reason: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("seen after dismissed");
    assert_eq!(refused.code, AppErrorCode::Conflict);
    service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: dismissed.audit_id.expect("audited"),
                confirm: true,
                reason: Some("dispensei sem querer".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("undo dismiss");
    let back = service
        .execute::<AlertList>(
            actor(),
            TokenProfile::Full,
            AlertListInput {
                status: Some(vec![AlertStatus::Seen]),
                ..AlertListInput::default()
            },
        )
        .await
        .expect("list seen");
    assert_eq!(back.items.len(), 1);
    assert_eq!(back.items[0].id, urgent_id);
    assert!(back.items[0].dismissed_at.is_none());

    // A resolved alert is refused.
    finished_run(&service, "price_refresh", "ok", None).await;
    record_routine_outcome(&service, "price_refresh", None)
        .await
        .expect("resolve");
    let resolved = alerts(&service, &[AlertStatus::Resolved]).await.remove(0);
    let err = service
        .execute::<AlertAck>(
            actor(),
            TokenProfile::Full,
            AlertAckInput {
                alert_id: resolved.id,
                action: AlertAckAction::Dismissed,
                reason: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("resolved");
    assert_eq!(err.code, AppErrorCode::Conflict);
    let missing = service
        .execute::<AlertAck>(
            actor(),
            TokenProfile::Full,
            AlertAckInput {
                alert_id: 9999,
                action: AlertAckAction::Seen,
                reason: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("unknown");
    assert_eq!(missing.code, AppErrorCode::NotFound);

    // History lists every status.
    let history = service
        .execute::<AlertList>(
            actor(),
            TokenProfile::Full,
            AlertListInput {
                status: Some(vec![
                    AlertStatus::Open,
                    AlertStatus::Seen,
                    AlertStatus::Dismissed,
                    AlertStatus::Resolved,
                ]),
                kind: Some(AlertKind::RoutineFailed),
                limit: Some(1),
                ..AlertListInput::default()
            },
        )
        .await
        .expect("history");
    assert_eq!(history.items.len(), 1);
    assert!(history.page.next_cursor.is_some());
}

// ============================================================================
// 7. routine_run
// ============================================================================

struct FakeRunner;

#[async_trait]
impl RoutineRunnerPort for FakeRunner {
    async fn run(&self, routine: &str) -> Result<RoutineRunReport, AppError> {
        if routine != "drift_check" {
            return Err(AppError::not_found(
                format!("Rotina desconhecida: '{routine}'."),
                vec!["drift_check".to_string()],
            ));
        }
        Ok(RoutineRunReport {
            routine: routine.to_string(),
            status: "ok".to_string(),
            run_id: Some(7),
            attempts: 1,
            summary: json!({ "created": 0 }),
            error: None,
        })
    }
}

#[tokio::test]
async fn routine_run_goes_through_the_bound_runner_and_is_audited() {
    let (service, _store) = service_on(date(2026, 12, 8));

    let unbound = service
        .execute::<RoutineRun>(
            actor(),
            TokenProfile::Full,
            RoutineRunInput {
                routine: "drift_check".into(),
            },
        )
        .await
        .expect_err("no runner bound");
    assert_eq!(unbound.code, AppErrorCode::NotSupported);

    let runner: Arc<dyn RoutineRunnerPort> = Arc::new(FakeRunner);
    let weak: Weak<dyn RoutineRunnerPort> = Arc::downgrade(&runner);
    assert!(service.bind_routine_runner(weak.clone()));
    assert!(!service.bind_routine_runner(weak), "binds once");

    let out = service
        .execute::<RoutineRun>(
            Actor::token("agendado"),
            TokenProfile::Unattended,
            RoutineRunInput {
                routine: " drift_check ".into(),
            },
        )
        .await
        .expect("run");
    assert_eq!(out.status, "ok");
    assert_eq!(out.run_id, Some(7));
    let audit_id = out.audit_id.expect("audited");

    let unknown = service
        .execute::<RoutineRun>(
            actor(),
            TokenProfile::Full,
            RoutineRunInput {
                routine: "nada".into(),
            },
        )
        .await
        .expect_err("unknown routine");
    assert_eq!(unknown.code, AppErrorCode::NotFound);

    let undo = service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id,
                confirm: true,
                reason: Some("teste".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("a run is not undone");
    assert_eq!(undo.code, AppErrorCode::NotSupported);

    // Once the executor is gone, the call says so.
    drop(runner);
    let gone = service
        .execute::<RoutineRun>(
            actor(),
            TokenProfile::Full,
            RoutineRunInput {
                routine: "drift_check".into(),
            },
        )
        .await
        .expect_err("runner dropped");
    assert_eq!(gone.code, AppErrorCode::NotSupported);
}
