//! Phase 5 hand-checked cases (written before the implementation): alert reconciliation,
//! the conditions of the four deterministic routines, routine failures, message templates
//! per detail level and notification dispatch (`docs/ia/rotinas.md`,
//! `docs/integracoes/notificacoes.md`, `docs/roadmap/especificacoes/fase-5-rotinas-e-avisos.md`).
//!
//! All names and values are synthetic.

use std::collections::BTreeMap;

use jiff::Timestamp;
use jiff::civil::{Date, Time};
use proptest::prelude::*;
use rust_decimal::Decimal;
use serde_json::json;

use pfip_domain::{
    AlertChange, AlertCondition, AlertKind, AlertSeverity, AlertStatus, AlertSubjectKind, BandType,
    ClassHoldingValue, DataQualityReport, LiveAlert, MaturityInput, MonthCloseFacts,
    NotificationItem, NotifyDetail, PendingNotice, PolicyTargetInput, QualityIssue, QuietHours,
    RetryDecision, compute_allocation, drift_conditions, integrity_condition, maturity_conditions,
    month_close_conditions, plan_dispatch, reconcile_alerts, render_notification,
    retry_after_failure, routine_failed_condition, stale_conditions,
};

const LIMIT: usize = 4096;

fn dec(s: &str) -> Decimal {
    Decimal::from_str_exact(s).expect("valid decimal literal")
}

fn d(year: i16, month: i8, day: i8) -> Date {
    Date::new(year, month, day).expect("valid civil date")
}

fn ts(s: &str) -> Timestamp {
    s.parse().expect("valid timestamp")
}

fn t(h: i8, m: i8) -> Time {
    Time::new(h, m, 0, 0).expect("valid time")
}

fn target(id: i64, name: &str, target_pct: &str, band_pct: &str) -> PolicyTargetInput {
    PolicyTargetInput {
        allocation_class_id: id,
        class_code: format!("c{id}"),
        class_name: name.to_string(),
        target_pct: dec(target_pct),
        band_pct: dec(band_pct),
    }
}

fn holding(id: i64, name: &str, value: &str) -> ClassHoldingValue {
    ClassHoldingValue {
        allocation_class_id: id,
        class_code: format!("c{id}"),
        class_name: name.to_string(),
        value_brl: dec(value),
        sellable_value_brl: dec(value),
    }
}

fn drift_for(rf: &str, ext: &str) -> Vec<AlertCondition> {
    let targets = [
        target(1, "Renda fixa", "80", "5"),
        target(2, "Exterior", "20", "5"),
    ];
    let holdings = [holding(1, "Renda fixa", rf), holding(2, "Exterior", ext)];
    let computed = compute_allocation(&targets, &holdings, BandType::Absolute);
    drift_conditions(&computed.classes)
}

fn condition(group_key: &str, severity: AlertSeverity, magnitude: Option<&str>) -> AlertCondition {
    let mut data = serde_json::Map::new();
    if let Some(m) = magnitude {
        data.insert("magnitude".to_string(), json!(m));
    }
    AlertCondition {
        kind: AlertKind::AllocationDrift,
        severity,
        group_key: group_key.to_string(),
        subject_kind: AlertSubjectKind::Class,
        subject_ref: "7".to_string(),
        subject_label: "Exterior".to_string(),
        title: format!("Título {group_key}"),
        body: format!("Texto {}", magnitude.unwrap_or("-")),
        data: serde_json::Value::Object(data),
    }
}

fn live(id: i64, status: AlertStatus, cond: &AlertCondition) -> LiveAlert {
    LiveAlert::from_condition(id, status, cond)
}

fn only(changes: &[AlertChange]) -> &AlertChange {
    assert_eq!(changes.len(), 1, "expected one change, got {changes:?}");
    &changes[0]
}

// ---------------------------------------------------------------------------
// reconcile: the table in section 2.1 of the spec, row by row
// ---------------------------------------------------------------------------

#[test]
fn reconcile_creates_when_no_live_alert() {
    let c = condition(
        "allocation_drift:class:7",
        AlertSeverity::Attention,
        Some("5.10"),
    );
    let changes = reconcile_alerts(std::slice::from_ref(&c), &[], dec("2"));
    match only(&changes) {
        AlertChange::Create(created) => assert_eq!(created, &c),
        other => panic!("expected Create, got {other:?}"),
    }
    assert!(changes[0].notifies());
}

#[test]
fn reconcile_keeps_open_alert_with_same_content() {
    let c = condition(
        "allocation_drift:class:7",
        AlertSeverity::Attention,
        Some("5.10"),
    );
    let live_alerts = [live(10, AlertStatus::Open, &c)];
    assert!(reconcile_alerts(&[c], &live_alerts, dec("2")).is_empty());
}

#[test]
fn reconcile_refreshes_seen_alert_and_keeps_status() {
    let before = condition(
        "allocation_drift:class:7",
        AlertSeverity::Attention,
        Some("5.10"),
    );
    let now = condition(
        "allocation_drift:class:7",
        AlertSeverity::Attention,
        Some("6.00"),
    );
    let live_alerts = [live(10, AlertStatus::Seen, &before)];
    let changes = reconcile_alerts(std::slice::from_ref(&now), &live_alerts, dec("2"));
    match only(&changes) {
        AlertChange::Refresh {
            alert_id,
            condition,
        } => {
            assert_eq!(*alert_id, 10);
            assert_eq!(condition, &now);
        }
        other => panic!("expected Refresh, got {other:?}"),
    }
    assert!(!changes[0].notifies());
}

#[test]
fn reconcile_escalates_seen_alert_to_open() {
    let before = condition("routine_failed:backup", AlertSeverity::Attention, None);
    let now = condition("routine_failed:backup", AlertSeverity::Urgent, None);
    let live_alerts = [live(11, AlertStatus::Seen, &before)];
    let changes = reconcile_alerts(std::slice::from_ref(&now), &live_alerts, dec("2"));
    assert!(matches!(
        only(&changes),
        AlertChange::Escalate { alert_id: 11, .. }
    ));
    assert!(changes[0].notifies());
}

#[test]
fn reconcile_escalates_dismissed_alert_when_severity_rises() {
    let before = condition("routine_failed:backup", AlertSeverity::Attention, None);
    let now = condition("routine_failed:backup", AlertSeverity::Urgent, None);
    let live_alerts = [live(12, AlertStatus::Dismissed, &before)];
    let changes = reconcile_alerts(&[now], &live_alerts, dec("2"));
    assert!(matches!(
        only(&changes),
        AlertChange::Escalate { alert_id: 12, .. }
    ));
}

#[test]
fn reconcile_reopens_dismissed_drift_only_past_the_step() {
    // Dismissed at 6.00 pp; the step is 2 pp: 8.00 is not past it, 8.01 is.
    let dismissed = condition(
        "allocation_drift:class:7",
        AlertSeverity::Attention,
        Some("6.00"),
    );
    let live_alerts = [live(13, AlertStatus::Dismissed, &dismissed)];

    let at_step = condition(
        "allocation_drift:class:7",
        AlertSeverity::Attention,
        Some("8.00"),
    );
    assert!(reconcile_alerts(&[at_step], &live_alerts, dec("2")).is_empty());

    let past_step = condition(
        "allocation_drift:class:7",
        AlertSeverity::Attention,
        Some("8.01"),
    );
    let changes = reconcile_alerts(&[past_step], &live_alerts, dec("2"));
    assert!(matches!(
        only(&changes),
        AlertChange::Reopen { alert_id: 13, .. }
    ));
    assert!(changes[0].notifies());

    // Getting better while dismissed changes nothing either.
    let better = condition(
        "allocation_drift:class:7",
        AlertSeverity::Attention,
        Some("5.50"),
    );
    assert!(reconcile_alerts(&[better], &live_alerts, dec("2")).is_empty());
}

#[test]
fn reconcile_keeps_dismissed_alert_without_magnitude() {
    let before = condition(
        "maturity:account:2:asset:20",
        AlertSeverity::Attention,
        None,
    );
    let mut now = before.clone();
    now.body = "Faltam 29 dias.".to_string();
    let live_alerts = [live(14, AlertStatus::Dismissed, &before)];
    assert!(reconcile_alerts(&[now], &live_alerts, dec("2")).is_empty());
}

#[test]
fn reconcile_lowers_severity_without_notifying() {
    let before = condition("routine_failed:backup", AlertSeverity::Urgent, None);
    let now = condition("routine_failed:backup", AlertSeverity::Attention, None);
    let live_alerts = [live(15, AlertStatus::Open, &before)];
    let changes = reconcile_alerts(&[now], &live_alerts, dec("2"));
    assert!(matches!(
        only(&changes),
        AlertChange::Refresh { alert_id: 15, .. }
    ));
    assert!(!changes[0].notifies());
}

#[test]
fn reconcile_resolves_every_live_status_when_condition_is_gone() {
    let c = condition(
        "allocation_drift:class:7",
        AlertSeverity::Attention,
        Some("5.10"),
    );
    for (id, status) in [
        (20, AlertStatus::Open),
        (21, AlertStatus::Seen),
        (22, AlertStatus::Dismissed),
    ] {
        let changes = reconcile_alerts(&[], &[live(id, status, &c)], dec("2"));
        assert_eq!(only(&changes), &AlertChange::Resolve { alert_id: id });
        assert!(!changes[0].notifies());
    }
}

// ---------------------------------------------------------------------------
// drift_check
// ---------------------------------------------------------------------------

#[test]
fn drift_on_the_exact_band_limits_raises_nothing() {
    // Renda fixa 75.00% (lower limit) and Exterior 25.00% (upper limit): inside the band.
    assert!(drift_for("750", "250").is_empty());
}

#[test]
fn drift_out_of_band_by_one_centavo_share() {
    // Total 1,000.00: Renda fixa 74.90% (band 75–85), Exterior 25.10% (band 15–25).
    let conds = drift_for("749", "251");
    assert_eq!(conds.len(), 2);

    let rf = &conds[0];
    assert_eq!(rf.kind, AlertKind::AllocationDrift);
    assert_eq!(rf.severity, AlertSeverity::Attention);
    assert_eq!(rf.group_key, "allocation_drift:class:1");
    assert_eq!(rf.subject_kind, AlertSubjectKind::Class);
    assert_eq!(rf.subject_ref, "1");
    assert_eq!(rf.subject_label, "Renda fixa");
    assert_eq!(rf.title, "A classe Renda fixa está abaixo da banda");
    assert_eq!(rf.body, "Atual 74,9%, alvo 80%, banda de 75% a 85%.");

    let ext = &conds[1];
    assert_eq!(ext.group_key, "allocation_drift:class:2");
    assert_eq!(ext.title, "A classe Exterior está acima da banda");
    assert_eq!(ext.body, "Atual 25,1%, alvo 20%, banda de 15% a 25%.");
    assert_eq!(
        ext.data,
        json!({
            "allocation_class_id": 2,
            "class_name": "Exterior",
            "status": "overweight",
            "actual_pct": "25.10",
            "target_pct": "20.00",
            "lower_bound_pct": "15.00",
            "upper_bound_pct": "25.00",
            "deviation_pct": "5.10",
            "value_brl": "251.00",
            "deviation_amount_brl": "51.00",
            "magnitude": "5.10"
        })
    );
    // Underweight: the magnitude is the absolute deviation.
    assert_eq!(rf.data["deviation_pct"], json!("-5.10"));
    assert_eq!(rf.data["magnitude"], json!("5.10"));
}

#[test]
fn drift_titles_and_bodies_carry_no_currency() {
    for c in drift_for("749", "251") {
        assert!(!c.title.contains("R$") && !c.body.contains("R$"));
    }
}

// ---------------------------------------------------------------------------
// stale_data_check
// ---------------------------------------------------------------------------

fn issue(
    account: (i64, &str),
    asset: Option<(i64, &str)>,
    last: Option<Date>,
    age: Option<i64>,
    threshold: Option<i32>,
    reason: &str,
) -> QualityIssue {
    QualityIssue {
        account_id: account.0,
        account_name: account.1.to_string(),
        asset_id: asset.map(|a| a.0),
        asset_name: asset.map(|a| a.1.to_string()),
        last_date: last,
        age_days: age,
        threshold_days: threshold,
        reason: reason.to_string(),
    }
}

fn quality_report() -> DataQualityReport {
    let stale = issue(
        (3, "Previdência"),
        Some((12, "Fundo PGBL")),
        Some(d(2026, 8, 31)),
        Some(99),
        Some(95),
        "Dado de avaliação ultrapassou o prazo de atualização do tipo de ativo.",
    );
    let missing_position = issue(
        (2, "Corretora"),
        Some((9, "XPTO11")),
        None,
        None,
        Some(7),
        "Posição sem preço ou valor disponível.",
    );
    let missing_account = issue(
        (5, "Banco Novo"),
        None,
        None,
        None,
        None,
        "Conta ativa sem posições avaliadas na data de referência.",
    );
    DataQualityReport {
        as_of: d(2026, 12, 8),
        oldest_data: Some(d(2026, 8, 31)),
        missing_prices: vec![missing_position, missing_account],
        stale_valuations: vec![stale],
        incomplete_history: Vec::new(),
        suspect_prices: Vec::new(),
        unexplained_adjustments: Vec::new(),
        total_issues: 3,
    }
}

#[test]
fn stale_check_turns_quality_issues_into_conditions() {
    let conds = stale_conditions(&quality_report());
    assert_eq!(conds.len(), 3);

    let stale = conds
        .iter()
        .find(|c| c.kind == AlertKind::StaleValuation)
        .expect("stale condition");
    assert_eq!(stale.group_key, "stale_valuation:account:3:asset:12");
    assert_eq!(stale.subject_kind, AlertSubjectKind::Position);
    assert_eq!(stale.subject_ref, "3:12");
    assert_eq!(stale.subject_label, "Fundo PGBL");
    assert_eq!(stale.severity, AlertSeverity::Attention);
    assert_eq!(stale.title, "Valor vencido: Fundo PGBL");
    assert_eq!(
        stale.body,
        "Último valor em 31/08/2026, há 99 dias; o prazo é de 95 dias. Conta: Previdência."
    );
    assert_eq!(stale.data["last_date"], json!("2026-08-31"));
    assert_eq!(stale.data["age_days"], json!(99));

    let position = conds
        .iter()
        .find(|c| c.group_key == "missing_price:account:2:asset:9")
        .expect("missing position");
    assert_eq!(position.kind, AlertKind::MissingPrice);
    assert_eq!(position.title, "Sem valor: XPTO11");
    assert_eq!(
        position.body,
        "Posição sem preço ou valor disponível. Conta: Corretora."
    );

    let account = conds
        .iter()
        .find(|c| c.group_key == "missing_price:account:5")
        .expect("missing account");
    assert_eq!(account.subject_kind, AlertSubjectKind::Account);
    assert_eq!(account.subject_ref, "5");
    assert_eq!(account.title, "Sem valor: Banco Novo");
    assert_eq!(
        account.body,
        "Conta ativa sem posições avaliadas na data de referência."
    );
}

// ---------------------------------------------------------------------------
// maturity_check (today 2026-12-08, horizon 30 days)
// ---------------------------------------------------------------------------

fn maturity(
    asset_id: i64,
    name: &str,
    qty: &str,
    date: Date,
    value: Option<&str>,
) -> MaturityInput {
    MaturityInput {
        account_id: 2,
        account_name: "Corretora".to_string(),
        asset_id,
        asset_name: name.to_string(),
        quantity: dec(qty),
        maturity_date: date,
        value_brl: value.map(dec),
    }
}

#[test]
fn maturity_boundaries_day_30_and_31() {
    let items = [
        maturity(20, "CDB Banco A 2027", "1", d(2027, 1, 7), Some("10512.34")),
        maturity(22, "CDB Banco C 2027", "1", d(2027, 1, 8), None),
        maturity(21, "LCI Banco B", "1", d(2026, 6, 15), None),
        maturity(23, "LCA Banco D", "0", d(2026, 12, 20), None),
        maturity(24, "Tesouro Selic 2026", "2", d(2026, 12, 8), None),
    ];
    let conds = maturity_conditions(d(2026, 12, 8), 30, &items);
    let keys: Vec<&str> = conds.iter().map(|c| c.group_key.as_str()).collect();
    assert_eq!(
        keys,
        [
            "maturity:account:2:asset:20",
            "maturity:account:2:asset:21",
            "maturity:account:2:asset:24"
        ]
    );

    let day_30 = &conds[0];
    assert_eq!(day_30.kind, AlertKind::Maturity);
    assert_eq!(day_30.subject_kind, AlertSubjectKind::Position);
    assert_eq!(day_30.subject_ref, "2:20");
    assert_eq!(day_30.title, "CDB Banco A 2027 vence em 07/01/2027");
    assert_eq!(day_30.body, "Faltam 30 dias. Conta: Corretora.");
    assert_eq!(day_30.data["days_left"], json!(30));
    assert_eq!(day_30.data["value_brl"], json!("10512.34"));

    // 2026-06-15 to 2026-12-08: 15 + 31 + 31 + 30 + 31 + 30 + 8 = 176 days ago.
    let matured = &conds[1];
    assert_eq!(matured.title, "LCI Banco B venceu em 15/06/2026");
    assert_eq!(
        matured.body,
        "Venceu; registre o resgate. Conta: Corretora."
    );
    assert_eq!(matured.data["days_left"], json!(-176));

    let today = &conds[2];
    assert_eq!(today.title, "Tesouro Selic 2026 vence em 08/12/2026");
    assert_eq!(today.body, "Vence hoje. Conta: Corretora.");
}

#[test]
fn maturity_one_day_left_uses_singular() {
    let items = [maturity(20, "CDB", "1", d(2026, 12, 9), None)];
    let conds = maturity_conditions(d(2026, 12, 8), 30, &items);
    assert_eq!(conds[0].body, "Falta 1 dia. Conta: Corretora.");
}

// ---------------------------------------------------------------------------
// month_close_ready
// ---------------------------------------------------------------------------

#[test]
fn month_close_lists_what_is_missing() {
    let facts = [MonthCloseFacts {
        month: d(2026, 11, 1),
        has_report: false,
        cashflow_recorded: false,
        stale_count: 2,
        missing_count: 0,
        pending_batches: 1,
    }];
    let conds = month_close_conditions(&facts);
    assert_eq!(conds.len(), 1);
    let c = &conds[0];
    assert_eq!(c.kind, AlertKind::MonthClose);
    assert_eq!(c.severity, AlertSeverity::Attention);
    assert_eq!(c.group_key, "month_close:2026-11");
    assert_eq!(c.subject_kind, AlertSubjectKind::Month);
    assert_eq!(c.subject_ref, "2026-11");
    assert_eq!(c.subject_label, "novembro de 2026");
    assert_eq!(c.title, "Fechamento de novembro de 2026");
    assert_eq!(
        c.body,
        "O mês terminou. Antes de fechar: registrar o fluxo de caixa do mês; atualizar 2 valores vencidos; revisar 1 lote de importação."
    );
    assert_eq!(
        c.data,
        json!({
            "month": "2026-11",
            "cashflow_recorded": false,
            "stale_count": 2,
            "missing_count": 0,
            "pending_batches": 1
        })
    );
}

#[test]
fn month_close_ready_and_closed_months() {
    let ready = MonthCloseFacts {
        month: d(2026, 10, 1),
        has_report: false,
        cashflow_recorded: true,
        stale_count: 0,
        missing_count: 0,
        pending_batches: 0,
    };
    let singular = MonthCloseFacts {
        month: d(2026, 9, 1),
        has_report: false,
        cashflow_recorded: true,
        stale_count: 1,
        missing_count: 3,
        pending_batches: 2,
    };
    let closed = MonthCloseFacts {
        month: d(2026, 8, 1),
        has_report: true,
        ..ready.clone()
    };
    let conds = month_close_conditions(&[ready, singular, closed]);
    assert_eq!(conds.len(), 2);
    assert_eq!(
        conds[0].body,
        "O mês terminou e os dados estão prontos para o fechamento."
    );
    assert_eq!(
        conds[1].body,
        "O mês terminou. Antes de fechar: atualizar 1 valor vencido; avaliar 3 posições sem valor; revisar 2 lotes de importação."
    );
}

// ---------------------------------------------------------------------------
// Routine failures and integrity
// ---------------------------------------------------------------------------

#[test]
fn routine_failure_severity() {
    assert!(routine_failed_condition("backup", 0).is_none());

    let first = routine_failed_condition("backup", 1).expect("condition");
    assert_eq!(first.kind, AlertKind::RoutineFailed);
    assert_eq!(first.severity, AlertSeverity::Attention);
    assert_eq!(first.group_key, "routine_failed:backup");
    assert_eq!(first.subject_kind, AlertSubjectKind::Routine);
    assert_eq!(first.subject_ref, "backup");
    assert_eq!(first.title, "A rotina backup falhou");
    assert_eq!(
        first.body,
        "Falhou na última execução, depois das tentativas. Veja o erro em Sistema."
    );

    let second = routine_failed_condition("backup", 2).expect("condition");
    assert_eq!(second.severity, AlertSeverity::Urgent);
    assert_eq!(
        second.body,
        "Falhou nas últimas 2 execuções seguidas. Veja o erro em Sistema."
    );

    let prices = routine_failed_condition("price_refresh", 3).expect("condition");
    assert_eq!(prices.severity, AlertSeverity::Attention);
}

#[test]
fn integrity_failure_is_urgent() {
    assert!(integrity_condition(true).is_none());
    let c = integrity_condition(false).expect("condition");
    assert_eq!(c.kind, AlertKind::Integrity);
    assert_eq!(c.severity, AlertSeverity::Urgent);
    assert_eq!(c.group_key, "integrity:database");
    assert_eq!(c.subject_kind, AlertSubjectKind::System);
    assert_eq!(c.title, "Falha na verificação de integridade do banco");
}

// ---------------------------------------------------------------------------
// Message templates
// ---------------------------------------------------------------------------

fn as_item(c: &AlertCondition, id: i64) -> NotificationItem {
    NotificationItem::Alert(live(id, AlertStatus::Open, c))
}

fn all_kind_samples() -> Vec<AlertCondition> {
    let mut all = drift_for("749", "251");
    all.extend(stale_conditions(&quality_report()));
    all.extend(maturity_conditions(
        d(2026, 12, 8),
        30,
        &[maturity(
            20,
            "CDB Banco A 2027",
            "1",
            d(2027, 1, 7),
            Some("10512.34"),
        )],
    ));
    all.extend(month_close_conditions(&[MonthCloseFacts {
        month: d(2026, 11, 1),
        has_report: false,
        cashflow_recorded: false,
        stale_count: 2,
        missing_count: 0,
        pending_batches: 1,
    }]));
    all.extend(routine_failed_condition("backup", 2));
    all.extend(integrity_condition(false));
    all
}

#[test]
fn single_message_at_each_detail_level() {
    let ext = drift_for("749", "251").remove(1);
    let item = [as_item(&ext, 1)];
    assert_eq!(
        render_notification(&item, NotifyDetail::Minimal, LIMIT),
        "PFIP: 1 alerta de atenção."
    );
    assert_eq!(
        render_notification(&item, NotifyDetail::PercentOnly, LIMIT),
        "PFIP: A classe Exterior está acima da banda. Atual 25,1%, alvo 20%, banda de 15% a 25%."
    );
    assert_eq!(
        render_notification(&item, NotifyDetail::Full, LIMIT),
        "PFIP: A classe Exterior está acima da banda. Atual 25,1% (R$ 251,00), alvo 20%, banda de 15% a 25%. Diferença para o alvo: R$ 51,00."
    );

    let cdb = maturity_conditions(
        d(2026, 12, 8),
        30,
        &[maturity(
            20,
            "CDB Banco A 2027",
            "1",
            d(2027, 1, 7),
            Some("10512.34"),
        )],
    )
    .remove(0);
    assert_eq!(
        render_notification(&[as_item(&cdb, 2)], NotifyDetail::Full, LIMIT),
        "PFIP: CDB Banco A 2027 vence em 07/01/2027. Faltam 30 dias. Conta: Corretora. Valor: R$ 10.512,34."
    );

    let urgent = integrity_condition(false).expect("condition");
    assert_eq!(
        render_notification(&[as_item(&urgent, 3)], NotifyDetail::Minimal, LIMIT),
        "PFIP: 1 alerta urgente."
    );
}

#[test]
fn percent_only_and_minimal_never_carry_currency() {
    for (i, c) in all_kind_samples().iter().enumerate() {
        for detail in [NotifyDetail::Minimal, NotifyDetail::PercentOnly] {
            let text = render_notification(&[as_item(c, i as i64)], detail, LIMIT);
            assert!(text.starts_with("PFIP:"), "{text}");
            for money in ["R$", "US$", "251,00", "51,00", "10.512,34", "10512.34"] {
                assert!(!text.contains(money), "{detail:?} carries {money}: {text}");
            }
        }
    }
}

#[test]
fn report_from_the_scheduled_agent() {
    let item = [NotificationItem::Report {
        kind: "monthly_close".to_string(),
        period: Some("2026-11".to_string()),
    }];
    assert_eq!(
        render_notification(&item, NotifyDetail::Minimal, LIMIT),
        "PFIP: 1 relatório novo."
    );
    assert_eq!(
        render_notification(&item, NotifyDetail::PercentOnly, LIMIT),
        "PFIP: Relatório gravado pelo agente agendado: fechamento de novembro de 2026."
    );
}

#[test]
fn summary_counts_and_orders_by_severity() {
    let ext = drift_for("749", "251").remove(1);
    let integrity = integrity_condition(false).expect("condition");
    let items = [
        as_item(&ext, 1),
        as_item(&integrity, 2),
        NotificationItem::Report {
            kind: "monthly_close".to_string(),
            period: Some("2026-11".to_string()),
        },
    ];
    assert_eq!(
        render_notification(&items, NotifyDetail::Minimal, LIMIT),
        "PFIP: 3 avisos: 1 urgente, 1 de atenção, 1 relatório."
    );
    assert_eq!(
        render_notification(&items, NotifyDetail::PercentOnly, LIMIT),
        "PFIP: 3 avisos: 1 urgente, 1 de atenção, 1 relatório.\n\
         - Falha na verificação de integridade do banco. A verificação encontrou problemas. Veja o resultado em Sistema.\n\
         - A classe Exterior está acima da banda. Atual 25,1%, alvo 20%, banda de 15% a 25%.\n\
         - Relatório gravado pelo agente agendado: fechamento de novembro de 2026."
    );

    let alerts_only = [as_item(&ext, 1), as_item(&ext, 2)];
    assert!(
        render_notification(&alerts_only, NotifyDetail::Minimal, LIMIT)
            .starts_with("PFIP: 2 alertas: 2 de atenção.")
    );
}

#[test]
fn summary_is_cut_to_the_limit_with_the_rest_counted() {
    let ext = drift_for("749", "251").remove(1);
    let items: Vec<NotificationItem> = (0..50).map(|i| as_item(&ext, i)).collect();
    let text = render_notification(&items, NotifyDetail::PercentOnly, 400);
    assert!(
        text.chars().count() <= 400,
        "{} chars",
        text.chars().count()
    );
    let shown = text.lines().filter(|l| l.starts_with("- A classe")).count();
    assert!(shown >= 1);
    assert!(
        text.ends_with(&format!("- e mais {}.", 50 - shown)),
        "{text}"
    );
}

// ---------------------------------------------------------------------------
// Dispatch: quiet hours, summary and retries
// ---------------------------------------------------------------------------

fn pending() -> Vec<PendingNotice> {
    vec![
        PendingNotice {
            id: 1,
            severity: AlertSeverity::Attention,
            next_attempt_at: ts("2026-12-08T01:00:00Z"),
        },
        PendingNotice {
            id: 2,
            severity: AlertSeverity::Urgent,
            next_attempt_at: ts("2026-12-08T01:00:00Z"),
        },
        PendingNotice {
            id: 3,
            severity: AlertSeverity::Attention,
            next_attempt_at: ts("2026-12-09T01:00:00Z"),
        },
    ]
}

#[test]
fn quiet_hours_hold_attention_and_let_urgent_through() {
    let quiet = Some(QuietHours {
        from: t(22, 0),
        to: t(7, 0),
    });
    let now = ts("2026-12-08T12:00:00Z");
    assert_eq!(plan_dispatch(&pending(), now, t(23, 0), quiet), [2]);
    assert_eq!(plan_dispatch(&pending(), now, t(6, 59), quiet), [2]);
    assert_eq!(plan_dispatch(&pending(), now, t(7, 0), quiet), [2, 1]);
    assert_eq!(plan_dispatch(&pending(), now, t(21, 59), quiet), [2, 1]);
    assert_eq!(plan_dispatch(&pending(), now, t(23, 0), None), [2, 1]);

    let same = Some(QuietHours {
        from: t(22, 0),
        to: t(22, 0),
    });
    assert_eq!(plan_dispatch(&pending(), now, t(23, 0), same), [2, 1]);

    let daytime = Some(QuietHours {
        from: t(12, 0),
        to: t(14, 0),
    });
    assert_eq!(plan_dispatch(&pending(), now, t(13, 0), daytime), [2]);
    assert_eq!(plan_dispatch(&pending(), now, t(14, 0), daytime), [2, 1]);
}

#[test]
fn retries_back_off_and_give_up_after_a_day() {
    let created = ts("2026-12-08T10:00:00Z");
    let now = ts("2026-12-08T10:00:00Z");
    let at = |attempts, retry_after| retry_after_failure(attempts, created, now, retry_after);
    assert_eq!(
        at(1, None),
        RetryDecision::RetryAt(ts("2026-12-08T10:01:00Z"))
    );
    assert_eq!(
        at(2, None),
        RetryDecision::RetryAt(ts("2026-12-08T10:02:00Z"))
    );
    assert_eq!(
        at(3, None),
        RetryDecision::RetryAt(ts("2026-12-08T10:04:00Z"))
    );
    assert_eq!(
        at(7, None),
        RetryDecision::RetryAt(ts("2026-12-08T11:00:00Z"))
    );
    assert_eq!(
        at(40, None),
        RetryDecision::RetryAt(ts("2026-12-08T11:00:00Z"))
    );
    assert_eq!(
        at(1, Some(7)),
        RetryDecision::RetryAt(ts("2026-12-08T10:00:07Z"))
    );

    let almost = ts("2026-12-09T09:59:59Z");
    assert!(matches!(
        retry_after_failure(30, created, almost, None),
        RetryDecision::RetryAt(_)
    ));
    let day = ts("2026-12-09T10:00:00Z");
    assert_eq!(
        retry_after_failure(30, created, day, None),
        RetryDecision::GiveUp
    );
}

#[test]
fn detail_level_parsing() {
    assert_eq!(
        NotifyDetail::parse_str("minimal").unwrap(),
        NotifyDetail::Minimal
    );
    assert_eq!(
        NotifyDetail::parse_str("percent_only").unwrap(),
        NotifyDetail::PercentOnly
    );
    assert_eq!(NotifyDetail::parse_str("full").unwrap(), NotifyDetail::Full);
    assert!(NotifyDetail::parse_str("tudo").is_err());
    assert!(AlertSeverity::Urgent > AlertSeverity::Attention);
    assert!(AlertSeverity::Attention > AlertSeverity::Info);
    for kind in AlertKind::ALL {
        assert_eq!(AlertKind::parse_str(kind.as_str()).unwrap(), kind);
    }
}

// ---------------------------------------------------------------------------
// Properties
// ---------------------------------------------------------------------------

/// Applies changes the way the store does, giving new alerts ids from `next_id`.
fn apply(book: &mut BTreeMap<i64, LiveAlert>, changes: &[AlertChange], next_id: &mut i64) {
    for change in changes {
        match change {
            AlertChange::Create(c) => {
                book.insert(
                    *next_id,
                    LiveAlert::from_condition(*next_id, AlertStatus::Open, c),
                );
                *next_id += 1;
            }
            AlertChange::Refresh {
                alert_id,
                condition,
            } => {
                let status = book[alert_id].status;
                book.insert(
                    *alert_id,
                    LiveAlert::from_condition(*alert_id, status, condition),
                );
            }
            AlertChange::Escalate {
                alert_id,
                condition,
            }
            | AlertChange::Reopen {
                alert_id,
                condition,
            } => {
                book.insert(
                    *alert_id,
                    LiveAlert::from_condition(*alert_id, AlertStatus::Open, condition),
                );
            }
            AlertChange::Resolve { alert_id } => {
                book.get_mut(alert_id).expect("known alert").status = AlertStatus::Resolved;
            }
        }
    }
}

fn live_of(book: &BTreeMap<i64, LiveAlert>) -> Vec<LiveAlert> {
    book.values()
        .filter(|a| a.status != AlertStatus::Resolved)
        .cloned()
        .collect()
}

fn severity_strategy() -> impl Strategy<Value = AlertSeverity> {
    prop_oneof![
        Just(AlertSeverity::Info),
        Just(AlertSeverity::Attention),
        Just(AlertSeverity::Urgent)
    ]
}

/// One step: for each of four keys, maybe a condition (severity, magnitude in hundredths),
/// and maybe an acknowledgement of one live alert (index, dismiss or seen).
type Step = (Vec<Option<(AlertSeverity, u16)>>, Option<(usize, bool)>);

fn step_strategy() -> impl Strategy<Value = Step> {
    (
        prop::collection::vec(prop::option::of((severity_strategy(), 0u16..1500)), 4),
        prop::option::of((0usize..8, any::<bool>())),
    )
}

proptest! {
    #[test]
    fn reconcile_is_idempotent_and_resolved_alerts_stay_resolved(
        steps in prop::collection::vec(step_strategy(), 1..12)
    ) {
        let mut book: BTreeMap<i64, LiveAlert> = BTreeMap::new();
        let mut next_id = 1;
        let mut resolved: Vec<i64> = Vec::new();

        for (conds, ack) in steps {
            if let Some((index, dismiss)) = ack {
                let live = live_of(&book);
                if !live.is_empty() {
                    let id = live[index % live.len()].id;
                    book.get_mut(&id).expect("live").status =
                        if dismiss { AlertStatus::Dismissed } else { AlertStatus::Seen };
                }
            }

            let conditions: Vec<AlertCondition> = conds
                .iter()
                .enumerate()
                .filter_map(|(k, c)| {
                    c.map(|(severity, m)| {
                        let magnitude = Decimal::new(i64::from(m), 2).to_string();
                        condition(&format!("allocation_drift:class:{k}"), severity, Some(&magnitude))
                    })
                })
                .collect();

            let changes = reconcile_alerts(&conditions, &live_of(&book), Decimal::new(2, 0));
            for change in &changes {
                if let Some(id) = change.alert_id() {
                    prop_assert!(!resolved.contains(&id), "resolved alert {id} came back");
                }
            }
            apply(&mut book, &changes, &mut next_id);
            resolved = book
                .values()
                .filter(|a| a.status == AlertStatus::Resolved)
                .map(|a| a.id)
                .collect();

            // The same conditions again change nothing.
            let again = reconcile_alerts(&conditions, &live_of(&book), Decimal::new(2, 0));
            prop_assert!(again.is_empty(), "second pass changed {again:?}");

            // At most one live alert per group key, and one for each true condition.
            let live = live_of(&book);
            let mut keys: Vec<&str> = live.iter().map(|a| a.group_key.as_str()).collect();
            keys.sort_unstable();
            let before = keys.len();
            keys.dedup();
            prop_assert_eq!(before, keys.len());
            prop_assert_eq!(live.len(), conditions.len());
        }
    }
}
