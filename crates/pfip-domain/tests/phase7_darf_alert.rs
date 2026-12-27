//! Phase 7 hand-checked cases (written before the implementation): the `darf_due` alert
//! (`docs/roadmap/especificacoes/fase-7-impostos.md`, section 2.14).
//!
//! All names and values are synthetic.

use jiff::civil::Date;
use rust_decimal::Decimal;
use serde_json::json;

use pfip_domain::{
    AlertChange, AlertCondition, AlertKind, AlertSeverity, AlertStatus, AlertSubjectKind,
    DarfDueFacts, LiveAlert, NotificationItem, NotifyDetail, darf_due_conditions,
    darf_due_group_key, reconcile_alerts, render_notification,
};

const LIMIT: usize = 4096;

fn dec(s: &str) -> Decimal {
    Decimal::from_str_exact(s).expect("valid decimal literal")
}

fn d(year: i16, month: i8, day: i8) -> Date {
    Date::new(year, month, day).expect("valid civil date")
}

/// The exchange DARF of March 2026: R$ 150,00 to pay, due on the last business day of April.
fn march_darf(balance: &str) -> DarfDueFacts {
    DarfDueFacts {
        tax: "exchange".to_string(),
        tax_label: "Renda variável".to_string(),
        period: d(2026, 3, 1),
        revenue_code: "6015".to_string(),
        due_date: d(2026, 4, 30),
        total_brl: dec("150.00"),
        balance_brl: dec(balance),
    }
}

fn as_live(condition: &AlertCondition, id: i64, status: AlertStatus) -> LiveAlert {
    LiveAlert {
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

#[test]
fn a_darf_to_pay_far_from_the_due_date_asks_for_attention() {
    // 2026-04-10 to 2026-04-30: 20 days, more than the 7 of `urgent_days`.
    let conditions = darf_due_conditions(&[march_darf("150.00")], d(2026, 4, 10), 7);
    assert_eq!(conditions.len(), 1);
    let c = &conditions[0];
    assert_eq!(c.kind, AlertKind::DarfDue);
    assert_eq!(c.severity, AlertSeverity::Attention);
    assert_eq!(c.group_key, "darf_due:exchange:2026-03");
    assert_eq!(c.group_key, darf_due_group_key("exchange", "2026-03"));
    assert_eq!(c.subject_kind, AlertSubjectKind::Month);
    assert_eq!(c.subject_ref, "2026-03");
    assert_eq!(c.subject_label, "março de 2026");
    assert_eq!(c.title, "DARF de março de 2026 a pagar");
    assert_eq!(c.body, "Renda variável, código 6015. Vence em 30/04/2026.");
    assert_eq!(
        c.data,
        json!({
            "tax": "exchange",
            "period": "2026-03",
            "revenue_code": "6015",
            "due_date": "2026-04-30",
            "days_left": 20,
            "overdue": false,
            "total_brl": "150.00",
            "balance_brl": "150.00",
        })
    );
}

#[test]
fn the_severity_rises_seven_days_before_the_due_date() {
    // 2026-04-22: 8 days left, still attention. 2026-04-23: 7 days left, urgent.
    let eight = darf_due_conditions(&[march_darf("150.00")], d(2026, 4, 22), 7);
    assert_eq!(eight[0].severity, AlertSeverity::Attention);
    let seven = darf_due_conditions(&[march_darf("150.00")], d(2026, 4, 23), 7);
    assert_eq!(seven[0].severity, AlertSeverity::Urgent);
    assert_eq!(seven[0].data["days_left"], json!(7));
    // On the due date itself it is still to pay, and urgent.
    let due_day = darf_due_conditions(&[march_darf("150.00")], d(2026, 4, 30), 7);
    assert_eq!(due_day[0].severity, AlertSeverity::Urgent);
    assert_eq!(
        due_day[0].body,
        "Renda variável, código 6015. Vence hoje, 30/04/2026."
    );
    assert_eq!(due_day[0].data["overdue"], json!(false));
}

#[test]
fn an_overdue_darf_is_urgent_and_says_so() {
    let conditions = darf_due_conditions(&[march_darf("150.00")], d(2026, 5, 4), 7);
    let c = &conditions[0];
    assert_eq!(c.severity, AlertSeverity::Urgent);
    assert_eq!(c.title, "DARF de março de 2026 vencido");
    assert_eq!(
        c.body,
        "Renda variável, código 6015. Venceu em 30/04/2026: o pagamento em atraso leva multa e juros."
    );
    assert_eq!(c.data["overdue"], json!(true));
    assert_eq!(c.data["days_left"], json!(-4));
}

#[test]
fn a_part_payment_keeps_the_alert_with_the_balance_left() {
    // R$ 150,00 with R$ 100,00 paid: R$ 50,00 left.
    let conditions = darf_due_conditions(&[march_darf("50.00")], d(2026, 4, 10), 7);
    assert_eq!(conditions.len(), 1);
    assert_eq!(conditions[0].data["balance_brl"], json!("50.00"));
    assert_eq!(conditions[0].data["total_brl"], json!("150.00"));
}

#[test]
fn a_paid_darf_has_no_condition() {
    assert!(darf_due_conditions(&[march_darf("0")], d(2026, 4, 10), 7).is_empty());
    assert!(darf_due_conditions(&[], d(2026, 4, 10), 7).is_empty());
}

#[test]
fn each_tax_and_period_has_its_own_alert() {
    let crypto = DarfDueFacts {
        tax: "crypto".to_string(),
        tax_label: "Criptoativos".to_string(),
        revenue_code: "1897".to_string(),
        ..march_darf("75.00")
    };
    let conditions = darf_due_conditions(&[march_darf("150.00"), crypto], d(2026, 4, 10), 7);
    let keys: Vec<&str> = conditions.iter().map(|c| c.group_key.as_str()).collect();
    assert_eq!(
        keys,
        ["darf_due:exchange:2026-03", "darf_due:crypto:2026-03"]
    );
    assert_eq!(
        conditions[1].body,
        "Criptoativos, código 1897. Vence em 30/04/2026."
    );
}

#[test]
fn title_and_body_never_carry_currency() {
    for today in [d(2026, 4, 10), d(2026, 4, 25), d(2026, 5, 20)] {
        for c in darf_due_conditions(&[march_darf("150.00")], today, 7) {
            for text in [&c.title, &c.body, &c.subject_label] {
                for money in ["R$", "150", "150,00"] {
                    assert!(!text.contains(money), "{text}");
                }
            }
        }
    }
}

#[test]
fn only_the_full_detail_level_tells_the_balance() {
    let c = darf_due_conditions(&[march_darf("150.00")], d(2026, 4, 10), 7).remove(0);
    let item = [NotificationItem::Alert(as_live(&c, 1, AlertStatus::Open))];
    assert_eq!(
        render_notification(&item, NotifyDetail::Minimal, LIMIT),
        "PFIP: 1 alerta de atenção."
    );
    assert_eq!(
        render_notification(&item, NotifyDetail::PercentOnly, LIMIT),
        "PFIP: DARF de março de 2026 a pagar. Renda variável, código 6015. Vence em 30/04/2026."
    );
    assert_eq!(
        render_notification(&item, NotifyDetail::Full, LIMIT),
        "PFIP: DARF de março de 2026 a pagar. Renda variável, código 6015. Vence em 30/04/2026. Saldo a pagar: R$ 150,00."
    );
}

#[test]
fn a_dismissed_alert_reopens_when_the_severity_rises_and_resolves_when_paid() {
    let attention = darf_due_conditions(&[march_darf("150.00")], d(2026, 4, 10), 7).remove(0);
    let dismissed = as_live(&attention, 9, AlertStatus::Dismissed);

    // Still far from the due date: a dismissed alert stays dismissed, even as days pass.
    let later = darf_due_conditions(&[march_darf("150.00")], d(2026, 4, 15), 7);
    assert!(reconcile_alerts(&later, std::slice::from_ref(&dismissed), Decimal::ZERO).is_empty());

    // Seven days before: the severity rises and the alert comes back.
    let urgent = darf_due_conditions(&[march_darf("150.00")], d(2026, 4, 23), 7);
    let changes = reconcile_alerts(&urgent, std::slice::from_ref(&dismissed), Decimal::ZERO);
    assert!(matches!(
        changes.as_slice(),
        [AlertChange::Escalate { alert_id: 9, .. }]
    ));

    // Paid: no condition, and the alert is resolved.
    let changes = reconcile_alerts(&[], &[dismissed], Decimal::ZERO);
    assert_eq!(changes, vec![AlertChange::Resolve { alert_id: 9 }]);
}

#[test]
fn the_new_kind_round_trips() {
    assert_eq!(AlertKind::DarfDue.as_str(), "darf_due");
    assert_eq!(
        AlertKind::parse_str("darf_due").unwrap(),
        AlertKind::DarfDue
    );
    assert!(AlertKind::ALL.contains(&AlertKind::DarfDue));
}
