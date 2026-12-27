//! Phase 9: the `connection_attention` alert at its limits (`fase-9-open-finance.md`,
//! sections 2.1 and 2.8) and the `batch_review` title of the Open Finance batch.
//!
//! Every date and name is fictitious.

use std::collections::BTreeSet;

use jiff::civil::{Date, date};
use pfip_domain::{
    AlertChange, AlertCondition, AlertKind, AlertSeverity, AlertStatus, AlertSubjectKind,
    BatchReviewFacts, CONNECTION_SECRET_GROUP_KEY, ConnectionAttentionReason,
    ConnectionAttentionRules, ConnectionItemFacts, LiveAlert, ReadingSource,
    batch_review_condition, connection_attention_changes, connection_attention_group_key,
    connection_item_conditions, connection_secret_condition,
};

const TODAY: Date = date(2026, 12, 10);

fn facts() -> ConnectionItemFacts {
    ConnectionItemFacts {
        account_id: 7,
        account_name: "Corretora Fictícia".into(),
        item_status: "UPDATED".into(),
        error_code: None,
        consent_expires_on: Some(date(2027, 6, 1)),
        last_updated_on: Some(TODAY),
    }
}

fn reasons(conditions: &[AlertCondition]) -> Vec<&str> {
    conditions
        .iter()
        .map(|c| c.data["reason"].as_str().unwrap())
        .collect()
}

fn rules() -> ConnectionAttentionRules {
    ConnectionAttentionRules::default()
}

fn plus_days(d: Date, days: i64) -> Date {
    d.checked_add(jiff::Span::new().days(days)).unwrap()
}

#[test]
fn healthy_item_has_no_condition() {
    assert!(connection_item_conditions(&facts(), rules(), TODAY).is_empty());
    assert_eq!(rules().consent_warning_days, 30);
    assert_eq!(rules().stale_days, 3);
}

/// consent_warning_days = 30: 31 days ahead is quiet, 30 opens `attention`, 8 is still
/// `attention`, 7 is `urgent`, and an expired consent stays `urgent`.
#[test]
fn consent_expiring_limits() {
    let at = |days: i64| {
        let f = ConnectionItemFacts {
            consent_expires_on: Some(plus_days(TODAY, days)),
            ..facts()
        };
        connection_item_conditions(&f, rules(), TODAY)
    };
    assert!(at(31).is_empty());

    let thirty = at(30);
    assert_eq!(reasons(&thirty), ["consent_expiring"]);
    assert_eq!(thirty[0].severity, AlertSeverity::Attention);
    assert_eq!(thirty[0].data["days"], 30);
    // 2026-12-10 + 30 days = 2027-01-09.
    assert_eq!(thirty[0].data["consent_expires_at"], "2027-01-09");
    assert_eq!(
        thirty[0].group_key,
        connection_attention_group_key(7, ConnectionAttentionReason::ConsentExpiring)
    );
    assert_eq!(
        thirty[0].group_key,
        "connection_attention:7:consent_expiring"
    );
    assert_eq!(thirty[0].subject_kind, AlertSubjectKind::Account);
    assert_eq!(thirty[0].subject_ref, "7");
    assert!(thirty[0].body.contains("vence em 30 dias"));

    assert_eq!(at(8)[0].severity, AlertSeverity::Attention);
    assert_eq!(at(7)[0].severity, AlertSeverity::Urgent);
    assert!(at(0)[0].body.contains("vence hoje"));
    let expired = at(-2);
    assert_eq!(expired[0].severity, AlertSeverity::Urgent);
    assert_eq!(expired[0].data["days"], -2);
    assert!(expired[0].body.contains("venceu em 2026-12-08"));

    // A custom warning window of 10 days: 11 days ahead is quiet, 10 opens.
    let narrow = ConnectionAttentionRules {
        consent_warning_days: 10,
        stale_days: 3,
    };
    let f = ConnectionItemFacts {
        consent_expires_on: Some(date(2026, 12, 21)),
        ..facts()
    };
    assert!(connection_item_conditions(&f, narrow, TODAY).is_empty());
    let f = ConnectionItemFacts {
        consent_expires_on: Some(date(2026, 12, 20)),
        ..facts()
    };
    assert_eq!(connection_item_conditions(&f, narrow, TODAY).len(), 1);
}

/// stale_days = 3: updated 3 days ago is fine; 4 days ago opens the alert.
#[test]
fn stale_item_limits() {
    let updated = |d: Date| {
        let f = ConnectionItemFacts {
            last_updated_on: Some(d),
            ..facts()
        };
        connection_item_conditions(&f, rules(), TODAY)
    };
    assert!(updated(date(2026, 12, 7)).is_empty());
    let stale = updated(date(2026, 12, 6));
    assert_eq!(reasons(&stale), ["stale_item"]);
    assert_eq!(stale[0].severity, AlertSeverity::Attention);
    assert_eq!(stale[0].data["days"], 4);
    assert_eq!(stale[0].data["last_updated_at"], "2026-12-06");
    assert!(stale[0].body.contains("há 4 dias"));
    // An item never updated has no date and no stale condition.
    let f = ConnectionItemFacts {
        last_updated_on: None,
        ..facts()
    };
    assert!(connection_item_conditions(&f, rules(), TODAY).is_empty());
}

#[test]
fn item_error_statuses() {
    for status in ["LOGIN_ERROR", "OUTDATED", "WAITING_USER_INPUT"] {
        let f = ConnectionItemFacts {
            item_status: status.into(),
            error_code: Some("USER_AUTHORIZATION_EXPIRED".into()),
            ..facts()
        };
        let out = connection_item_conditions(&f, rules(), TODAY);
        assert_eq!(reasons(&out), ["item_error"], "{status}");
        assert_eq!(out[0].severity, AlertSeverity::Attention);
        assert_eq!(out[0].data["item_status"], status);
        assert_eq!(out[0].data["error_code"], "USER_AUTHORIZATION_EXPIRED");
        assert!(out[0].body.contains("USER_AUTHORIZATION_EXPIRED"));
    }
    for status in ["UPDATED", "UPDATING", "CREATED"] {
        let f = ConnectionItemFacts {
            item_status: status.into(),
            ..facts()
        };
        assert!(
            connection_item_conditions(&f, rules(), TODAY).is_empty(),
            "{status}"
        );
    }
}

/// The secret is valid for 180 days: day 164 is quiet, 165 opens `attention`, 174 is still
/// `attention` and 175 is `urgent`.
#[test]
fn secret_expiring_limits() {
    let registered = date(2026, 6, 1);
    let on = |days: i64| connection_secret_condition(registered, plus_days(registered, days));
    assert!(on(164).is_none());
    let warn = on(165).unwrap();
    assert_eq!(warn.kind, AlertKind::ConnectionAttention);
    assert_eq!(warn.severity, AlertSeverity::Attention);
    assert_eq!(warn.group_key, CONNECTION_SECRET_GROUP_KEY);
    assert_eq!(warn.subject_kind, AlertSubjectKind::System);
    assert_eq!(warn.data["reason"], "secret_expiring");
    assert_eq!(warn.data["days"], 165);
    assert!(warn.body.contains("pfip connect pluggy"));
    assert_eq!(on(174).unwrap().severity, AlertSeverity::Attention);
    assert_eq!(on(175).unwrap().severity, AlertSeverity::Urgent);
    assert_eq!(on(200).unwrap().severity, AlertSeverity::Urgent);
}

#[test]
fn every_reason_together() {
    let f = ConnectionItemFacts {
        item_status: "LOGIN_ERROR".into(),
        error_code: Some("INVALID_CREDENTIALS".into()),
        consent_expires_on: Some(date(2026, 12, 12)),
        last_updated_on: Some(date(2026, 11, 1)),
        ..facts()
    };
    let out = connection_item_conditions(&f, rules(), TODAY);
    assert_eq!(
        reasons(&out),
        ["consent_expiring", "item_error", "stale_item"]
    );
    for c in &out {
        assert_eq!(c.kind, AlertKind::ConnectionAttention);
        assert!(c.data.get("item_id").is_none());
    }
}

fn live(id: i64, condition: &AlertCondition) -> LiveAlert {
    LiveAlert::from_condition(id, AlertStatus::Open, condition)
}

#[test]
fn changes_open_keep_and_resolve() {
    let error = ConnectionItemFacts {
        item_status: "LOGIN_ERROR".into(),
        ..facts()
    };
    let now = connection_item_conditions(&error, rules(), TODAY);

    // Nothing live: the condition opens.
    let created = connection_attention_changes(&now, &BTreeSet::new(), false, &[]);
    assert!(matches!(created.as_slice(), [AlertChange::Create(_)]));

    // Same condition live: no change.
    let alive = vec![live(1, &now[0])];
    assert!(connection_attention_changes(&now, &BTreeSet::new(), false, &alive).is_empty());

    // The item came back: the alert is resolved.
    let resolved = connection_attention_changes(&[], &BTreeSet::new(), false, &alive);
    assert_eq!(resolved, vec![AlertChange::Resolve { alert_id: 1 }]);

    // The item could not be read: its account's alerts stay.
    let kept = connection_attention_changes(&[], &BTreeSet::from([7]), false, &alive);
    assert!(kept.is_empty());

    // The secret alert follows `keep_secret`.
    let secret = connection_secret_condition(date(2026, 1, 1), TODAY).unwrap();
    let alive = vec![live(2, &secret)];
    assert!(connection_attention_changes(&[], &BTreeSet::new(), true, &alive).is_empty());
    assert_eq!(
        connection_attention_changes(&[], &BTreeSet::new(), false, &alive),
        vec![AlertChange::Resolve { alert_id: 2 }]
    );

    // From attention to urgent, the alert escalates.
    let attention = connection_secret_condition(date(2026, 6, 28), TODAY).unwrap();
    let urgent = connection_secret_condition(date(2026, 6, 1), TODAY).unwrap();
    assert_eq!(attention.severity, AlertSeverity::Attention);
    let changes = connection_attention_changes(
        std::slice::from_ref(&urgent),
        &BTreeSet::new(),
        false,
        &[live(3, &attention)],
    );
    assert!(matches!(
        changes.as_slice(),
        [AlertChange::Escalate { alert_id: 3, .. }]
    ));
}

#[test]
fn batch_review_title_follows_the_routine() {
    let facts = |source| BatchReviewFacts {
        batch_id: 12,
        source,
        account_name: "Corretora Fictícia".into(),
        entries: 3,
        blocks: 0,
        warnings: 1,
    };
    let pluggy = batch_review_condition(&facts(ReadingSource::PluggySync));
    assert_eq!(pluggy.title, "Lote do Open Finance aguardando conferência");
    assert!(
        pluggy
            .body
            .starts_with("A rotina pluggy_sync criou o lote 12")
    );
    let coinbase = batch_review_condition(&facts(ReadingSource::CoinbaseSync));
    assert_eq!(coinbase.title, "Lote da Coinbase aguardando conferência");
    assert!(
        coinbase
            .body
            .starts_with("A rotina coinbase_sync criou o lote 12")
    );
}

#[test]
fn reason_names() {
    let names: Vec<&str> = ConnectionAttentionReason::ALL
        .iter()
        .map(|r| r.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "consent_expiring",
            "item_error",
            "stale_item",
            "secret_expiring"
        ]
    );
    assert_eq!(
        AlertKind::parse_str("connection_attention").unwrap(),
        AlertKind::ConnectionAttention
    );
    assert_eq!(
        ReadingSource::parse_str("pluggy_sync").unwrap(),
        ReadingSource::PluggySync
    );
}
