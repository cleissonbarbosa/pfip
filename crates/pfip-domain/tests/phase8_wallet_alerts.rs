//! Phase 8 hand-checked cases of the `wallet_mismatch` and `batch_review` alerts
//! (`docs/roadmap/especificacoes/fase-8-conexoes-automaticas.md`, sections 2.6 and 2.9).
//!
//! All names and values are fictitious.

use std::collections::{BTreeMap, BTreeSet};

use pfip_domain::{
    AlertChange, AlertCondition, AlertKind, AlertSeverity, AlertStatus, AlertSubjectKind,
    BatchReviewFacts, ChainReadingInput, LiveAlert, ReadingSource, UnreadableInput,
    WalletMismatchFacts, batch_review_condition, batch_review_group_key, reconcile,
    wallet_mismatch_changes, wallet_mismatch_group_key, wallet_mismatch_plan,
};
use rust_decimal::Decimal;
use serde_json::json;

const ACCOUNT: i64 = 12;
const ETH: i64 = 40;
const USDC: i64 = 41;
const SOL: i64 = 43;
const OLD: i64 = 44;

fn d(s: &str) -> Decimal {
    Decimal::from_str_exact(s).expect("valid test decimal")
}

fn facts(source: ReadingSource) -> WalletMismatchFacts {
    WalletMismatchFacts {
        account_id: ACCOUNT,
        account_name: "Carteira própria".to_string(),
        source,
        read_at: "2026-12-10T23:10:03Z".to_string(),
        asset_labels: BTreeMap::from([
            (ETH, "ETH".to_string()),
            (USDC, "USDC".to_string()),
            (SOL, "SOL".to_string()),
        ]),
    }
}

fn read(asset_id: i64, network: &str, quantity: &str) -> ChainReadingInput {
    ChainReadingInput {
        asset_id,
        network: network.to_string(),
        quantity: d(quantity),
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

/// Ledger: 1.2491 ETH and 3 SOL; network: 1.25 ETH (Ethereum 1, Arbitrum 0.25), 150 USDC,
/// 0 SOL. ETH mismatch (difference 0.0009), USDC not in ledger, SOL not on chain.
fn divergent_reading() -> Vec<pfip_domain::AssetReconciliation> {
    reconcile(
        &[
            read(ETH, "ethereum", "1.000000000000000000"),
            read(ETH, "arbitrum", "0.250000000000000000"),
            read(USDC, "polygon", "150.000000"),
            read(SOL, "solana", "0"),
        ],
        &[],
        &BTreeMap::from([(ETH, d("1.2491")), (SOL, d("3"))]),
        &BTreeSet::from([ETH, USDC, SOL]),
        Decimal::ZERO,
    )
}

#[test]
fn group_keys() {
    assert_eq!(wallet_mismatch_group_key(12, 40), "wallet_mismatch:12:40");
    assert_eq!(batch_review_group_key(7), "batch_review:7");
    assert_eq!(AlertKind::WalletMismatch.as_str(), "wallet_mismatch");
    assert_eq!(AlertKind::BatchReview.as_str(), "batch_review");
    assert_eq!(
        AlertKind::parse_str("wallet_mismatch").unwrap(),
        AlertKind::WalletMismatch
    );
    assert_eq!(
        AlertKind::parse_str("batch_review").unwrap(),
        AlertKind::BatchReview
    );
    assert!(AlertKind::ALL.contains(&AlertKind::WalletMismatch));
    assert!(AlertKind::ALL.contains(&AlertKind::BatchReview));
    // Phase 9 adds `connection_attention`.
    assert_eq!(AlertKind::ALL.len(), 15);
    let err = AlertKind::parse_str("other").unwrap_err();
    let hint = err.hint.unwrap_or_default();
    for kind in AlertKind::ALL {
        assert!(hint.contains(kind.as_str()), "hint lists {}", kind.as_str());
    }
}

#[test]
fn divergent_assets_open_one_attention_alert_each() {
    let plan = wallet_mismatch_plan(&facts(ReadingSource::WalletSync), &divergent_reading());
    assert!(plan.resolve.is_empty());
    assert!(plan.keep.is_empty());
    assert_eq!(plan.conditions.len(), 3);

    let eth = &plan.conditions[0];
    assert_eq!(eth.kind, AlertKind::WalletMismatch);
    assert_eq!(eth.severity, AlertSeverity::Attention);
    assert_eq!(eth.group_key, "wallet_mismatch:12:40");
    assert_eq!(eth.subject_kind, AlertSubjectKind::Account);
    assert_eq!(eth.subject_ref, "12");
    assert_eq!(eth.subject_label, "Carteira própria");
    assert_eq!(
        eth.title,
        "Saldo de ETH na Carteira própria diferente do registro"
    );
    assert_eq!(
        eth.body,
        "A quantidade lida na rede é diferente da posição calculada pelos lançamentos."
    );
    assert_eq!(
        eth.data,
        json!({
            "chain_quantity": "1.25",
            "ledger_quantity": "1.2491",
            "difference": "0.0009",
            "status": "mismatch",
            "read_at": "2026-12-10T23:10:03Z",
            "source": "wallet_sync",
        })
    );

    let usdc = &plan.conditions[1];
    assert_eq!(usdc.group_key, "wallet_mismatch:12:41");
    assert_eq!(
        usdc.body,
        "Há saldo na rede e nenhuma posição nos lançamentos."
    );
    assert_eq!(usdc.data["status"], json!("not_in_ledger"));
    assert_eq!(usdc.data["ledger_quantity"], json!("0"));
    assert_eq!(usdc.data["difference"], json!("150"));

    let sol = &plan.conditions[2];
    assert_eq!(
        sol.body,
        "Há posição nos lançamentos, e o saldo lido na rede é zero."
    );
    assert_eq!(sol.data["status"], json!("not_on_chain"));
    assert_eq!(sol.data["chain_quantity"], json!("0"));
    assert_eq!(sol.data["difference"], json!("-3"));
}

/// Title and body never carry a quantity: the numbers live only in `data`.
#[test]
fn title_and_body_carry_no_quantity() {
    let plan = wallet_mismatch_plan(&facts(ReadingSource::WalletSync), &divergent_reading());
    for c in &plan.conditions {
        let text = format!("{} {}", c.title, c.body);
        for digit in '0'..='9' {
            assert!(!text.contains(digit), "no number in {text:?}");
        }
    }
}

#[test]
fn coinbase_source_is_named_in_data_and_body() {
    let reading = reconcile(
        &[read(ETH, "coinbase", "0.5")],
        &[],
        &BTreeMap::from([(ETH, d("0.4"))]),
        &BTreeSet::from([ETH]),
        Decimal::ZERO,
    );
    let mut f = facts(ReadingSource::CoinbaseSync);
    f.account_name = "Coinbase".to_string();
    let plan = wallet_mismatch_plan(&f, &reading);
    let c = &plan.conditions[0];
    assert_eq!(c.title, "Saldo de ETH na Coinbase diferente do registro");
    assert_eq!(
        c.body,
        "A quantidade lida na Coinbase é diferente da posição calculada pelos lançamentos."
    );
    assert_eq!(c.data["source"], json!("coinbase_sync"));
    assert_eq!(c.data["difference"], json!("0.1"));
}

#[test]
fn match_resolves_and_inconclusive_statuses_keep() {
    let reading = reconcile(
        &[read(ETH, "ethereum", "1"), read(SOL, "solana", "3")],
        &[UnreadableInput {
            asset_id: SOL,
            network: "solana".to_string(),
            reason: "timeout".to_string(),
        }],
        &BTreeMap::from([(ETH, d("1")), (SOL, d("3")), (OLD, d("2"))]),
        &BTreeSet::from([ETH, SOL]),
        Decimal::ZERO,
    );
    let plan = wallet_mismatch_plan(&facts(ReadingSource::WalletSync), &reading);
    assert!(plan.conditions.is_empty());
    assert_eq!(plan.resolve, vec!["wallet_mismatch:12:40".to_string()]);
    assert_eq!(
        plan.keep,
        vec![
            "wallet_mismatch:12:43".to_string(),
            "wallet_mismatch:12:44".to_string()
        ]
    );
}

/// The lifecycle of section 2.6: open on mismatch, kept while unreadable, resolved on match.
#[test]
fn alert_opens_stays_while_unreadable_and_closes_on_match() {
    let f = facts(ReadingSource::WalletSync);
    let tracked = BTreeSet::from([ETH]);
    let ledger = BTreeMap::from([(ETH, d("1.2491"))]);

    // Day 1: mismatch → create.
    let day1 = reconcile(
        &[read(ETH, "ethereum", "1.25")],
        &[],
        &ledger,
        &tracked,
        Decimal::ZERO,
    );
    let changes = wallet_mismatch_changes(&f, &day1, &[]);
    assert_eq!(changes.len(), 1);
    let AlertChange::Create(created) = &changes[0] else {
        panic!("expected a creation, got {changes:?}");
    };
    let live = vec![as_live(created, 7, AlertStatus::Open)];

    // Day 2: Ethereum unreadable → nothing changes.
    let day2 = reconcile(
        &[],
        &[UnreadableInput {
            asset_id: ETH,
            network: "ethereum".to_string(),
            reason: "timeout".to_string(),
        }],
        &ledger,
        &tracked,
        Decimal::ZERO,
    );
    assert!(wallet_mismatch_changes(&f, &day2, &live).is_empty());

    // Day 3: the person recorded the missing reward: 1.25 = 1.25 → resolve.
    let day3 = reconcile(
        &[read(ETH, "ethereum", "1.25")],
        &[],
        &BTreeMap::from([(ETH, d("1.25"))]),
        &tracked,
        Decimal::ZERO,
    );
    assert_eq!(
        wallet_mismatch_changes(&f, &day3, &live),
        vec![AlertChange::Resolve { alert_id: 7 }]
    );
}

/// The same divergence on the next day only refreshes `read_at` in the data.
#[test]
fn same_divergence_next_day_refreshes_the_alert() {
    let f = facts(ReadingSource::WalletSync);
    let reading = divergent_reading();
    let plan = wallet_mismatch_plan(&f, &reading);
    let live: Vec<LiveAlert> = plan
        .conditions
        .iter()
        .enumerate()
        .map(|(i, c)| as_live(c, i as i64 + 1, AlertStatus::Seen))
        .collect();
    assert!(wallet_mismatch_changes(&f, &reading, &live).is_empty());

    let mut next = f.clone();
    next.read_at = "2026-12-11T23:10:02Z".to_string();
    let changes = wallet_mismatch_changes(&next, &reading, &live);
    assert_eq!(changes.len(), 3);
    assert!(
        changes
            .iter()
            .all(|c| matches!(c, AlertChange::Refresh { .. }) && !c.notifies())
    );
}

/// Chain and ledger both zero now (the person recorded the transfer out): the asset is
/// left out of the reconciliation, which is the same as `match`, so the alert closes.
#[test]
fn both_zero_closes_the_alert() {
    let f = facts(ReadingSource::WalletSync);
    let open = wallet_mismatch_plan(&f, &divergent_reading());
    let sol = open
        .conditions
        .iter()
        .find(|c| c.group_key == "wallet_mismatch:12:43")
        .unwrap();
    let live = vec![as_live(sol, 9, AlertStatus::Open)];
    let now = reconcile(
        &[read(SOL, "solana", "0")],
        &[],
        &BTreeMap::new(),
        &BTreeSet::from([SOL]),
        Decimal::ZERO,
    );
    assert!(now.is_empty());
    assert_eq!(
        wallet_mismatch_changes(&f, &now, &live),
        vec![AlertChange::Resolve { alert_id: 9 }]
    );
}

/// Only the `wallet_mismatch` alerts of the account are touched: not those of account 1
/// (whose key prefix `wallet_mismatch:1` is a prefix of `wallet_mismatch:12`), nor other
/// kinds.
#[test]
fn only_the_alerts_of_the_account_are_touched() {
    let f = facts(ReadingSource::WalletSync);
    let other_account = AlertCondition {
        kind: AlertKind::WalletMismatch,
        severity: AlertSeverity::Attention,
        group_key: "wallet_mismatch:1:40".to_string(),
        subject_kind: AlertSubjectKind::Account,
        subject_ref: "1".to_string(),
        subject_label: "Coinbase".to_string(),
        title: "Saldo de ETH na Coinbase diferente do registro".to_string(),
        body: "x".to_string(),
        data: json!({}),
    };
    let other_kind = AlertCondition {
        kind: AlertKind::MissingPrice,
        group_key: "missing_price:account:12:asset:40".to_string(),
        ..other_account.clone()
    };
    let live = vec![
        as_live(&other_account, 1, AlertStatus::Open),
        as_live(&other_kind, 2, AlertStatus::Open),
    ];
    let matched = reconcile(
        &[read(ETH, "ethereum", "1")],
        &[],
        &BTreeMap::from([(ETH, d("1"))]),
        &BTreeSet::from([ETH]),
        Decimal::ZERO,
    );
    assert!(wallet_mismatch_changes(&f, &matched, &live).is_empty());
}

#[test]
fn import_batch_subject_kind_round_trips() {
    assert_eq!(AlertSubjectKind::ImportBatch.as_str(), "import_batch");
    assert_eq!(
        AlertSubjectKind::parse_str("import_batch").unwrap(),
        AlertSubjectKind::ImportBatch
    );
    assert_eq!(AlertSubjectKind::ALL.len(), 11);
    assert_eq!(
        serde_json::to_value(AlertSubjectKind::ImportBatch).unwrap(),
        json!("import_batch")
    );
}

#[test]
fn batch_review_without_blocks_is_info() {
    let c = batch_review_condition(&BatchReviewFacts {
        source: ReadingSource::CoinbaseSync,
        batch_id: 7,
        account_name: "Coinbase".to_string(),
        entries: 12,
        blocks: 0,
        warnings: 2,
    });
    assert_eq!(c.kind, AlertKind::BatchReview);
    assert_eq!(c.severity, AlertSeverity::Info);
    assert_eq!(c.group_key, "batch_review:7");
    assert_eq!(c.subject_kind, AlertSubjectKind::ImportBatch);
    assert_eq!(c.subject_ref, "7");
    assert_eq!(c.subject_label, "Lote 7");
    assert_eq!(c.title, "Lote da Coinbase aguardando conferência");
    assert_eq!(
        c.body,
        "A rotina coinbase_sync criou o lote 7 na Coinbase, com 12 lançamentos. A validação tem 0 bloqueios e 2 avisos. Confira o lote e confirme ou descarte."
    );
    assert_eq!(
        c.data,
        json!({ "batch_id": 7, "entries": 12, "blocks": 0, "warnings": 2 })
    );
}

#[test]
fn batch_review_with_a_block_asks_for_attention() {
    let c = batch_review_condition(&BatchReviewFacts {
        source: ReadingSource::CoinbaseSync,
        batch_id: 8,
        account_name: "Coinbase".to_string(),
        entries: 1,
        blocks: 1,
        warnings: 1,
    });
    assert_eq!(c.severity, AlertSeverity::Attention);
    assert_eq!(
        c.body,
        "A rotina coinbase_sync criou o lote 8 na Coinbase, com 1 lançamento. A validação tem 1 bloqueio e 1 aviso. Confira o lote e confirme ou descarte."
    );
}
