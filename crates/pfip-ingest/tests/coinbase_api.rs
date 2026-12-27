//! Importer `coinbase_api` (docs/roadmap/especificacoes/fase-8-conexoes-automaticas.md,
//! section 2.10). Synthetic data only: fictitious symbols (BTCD, ETHD, USDDEMO, SOLD, ADAD)
//! and identifiers. Every expected amount is checked by hand in the comments.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use jiff::civil::date;
use pfip_app::capabilities::account::{AccountUpsert, AccountUpsertInput};
use pfip_app::capabilities::import::{
    DocumentRegister, DocumentRegisterInput, ImportBatchCommit, ImportBatchCommitInput, ImportRun,
    ImportRunInput, ImportRunOutput,
};
use pfip_app::capabilities::institution::{InstitutionUpsert, InstitutionUpsertInput};
use pfip_app::{
    Actor, AppService, DocumentKind, DocumentRecord, DocumentWithContent, FixedClock,
    ImportBatchStatus, ImportEntryStatus, ImporterPort, ImporterRunOutput, InMemoryStore, Store,
    TokenProfile,
};
use pfip_domain::{
    AccountKind, AccountStatus, Asset, AssetKind, AssetStatus, Currency, EntryType, FxRate,
    InstitutionKind, Jurisdiction, NewLedgerEntry, TrackingMode, compute_fingerprint,
};
use pfip_ingest::{
    COINBASE_API_FORMAT, CoinbaseApiImporter, CoinbaseCsvImporter, Importer, ImporterRegistry,
    IngestError, IngestImporterAdapter, IngestInput, ParsedEntry, ParsedImport,
};
use rust_decimal::Decimal;
use serde_json::{Value, json};

/// The platform account the documents are registered for.
const COINBASE_ACCOUNT: i64 = 7;

fn dec(s: &str) -> Decimal {
    Decimal::from_str_exact(s).expect("valid decimal literal")
}

fn fixture() -> IngestInput {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/import/coinbase_api_synthetic.json");
    IngestInput {
        filename: "coinbase_api_synthetic.json".to_string(),
        mime: "application/json".to_string(),
        content: std::fs::read(&path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display())),
    }
}

fn json_input(value: &Value) -> IngestInput {
    IngestInput {
        filename: "coinbase-2026-12-10.json".to_string(),
        mime: "application/json".to_string(),
        content: serde_json::to_vec(value).expect("serialize document"),
    }
}

fn document(accounts: Value, transactions: Value) -> Value {
    json!({
        "format": COINBASE_API_FORMAT,
        "read_at": "2026-12-10T23:05:00Z",
        "accounts": accounts,
        "transactions": transactions,
    })
}

/// A completed transaction item, as the connection writes it.
fn tx(
    account_id: &str,
    id: &str,
    kind: &str,
    amount: (&str, &str),
    native: (&str, &str),
    created_at: &str,
) -> Value {
    json!({
        "account_id": account_id,
        "transaction": {
            "id": id,
            "type": kind,
            "status": "completed",
            "amount": { "amount": amount.0, "currency": amount.1 },
            "native_amount": { "amount": native.0, "currency": native.1 },
            "created_at": created_at,
        }
    })
}

fn trade_leg(
    account_id: &str,
    id: &str,
    trade_id: &str,
    amount: (&str, &str),
    native: (&str, &str),
) -> Value {
    let mut leg = tx(
        account_id,
        id,
        "trade",
        amount,
        native,
        "2026-11-05T14:20:00Z",
    );
    leg["transaction"]["trade"] = json!({ "id": trade_id, "resource": "trade" });
    leg
}

fn parse_doc(value: &Value) -> ParsedImport {
    CoinbaseApiImporter
        .parse(&json_input(value), &BTreeMap::new(), Some(COINBASE_ACCOUNT))
        .expect("coinbase_api should parse")
}

fn parse_fixture() -> ParsedImport {
    CoinbaseApiImporter
        .parse(&fixture(), &BTreeMap::new(), Some(COINBASE_ACCOUNT))
        .expect("coinbase_api fixture should parse")
}

fn reasons(parsed: &ParsedImport) -> Vec<String> {
    parsed
        .unparsed_lines
        .iter()
        .map(|u| u.reason.clone())
        .collect()
}

// ---------------------------------------------------------------------------
// Mapping table of section 2.10
// ---------------------------------------------------------------------------

#[test]
fn fixture_maps_each_transaction_type_of_section_2_10() {
    let parsed = parse_fixture();
    assert_eq!(parsed.importer, "coinbase_api");

    let summary: Vec<(i64, EntryType, Option<&str>)> = parsed
        .entries
        .iter()
        .map(|e| (e.line_no, e.entry_type, e.asset_symbol.as_deref()))
        .collect();
    assert_eq!(
        summary,
        vec![
            (1, EntryType::Buy, Some("BTCD")),
            (2, EntryType::Sell, Some("BTCD")),
            (3, EntryType::Buy, Some("ETHD")),
            (4, EntryType::Reward, Some("ETHD")),
            (5, EntryType::Sell, Some("BTCD")),
            (6, EntryType::Buy, Some("ETHD")),
            (7, EntryType::Sell, Some("BTCD")),
            (9, EntryType::TransferIn, Some("USDDEMO")),
            (10, EntryType::TransferOut, Some("USDDEMO")),
            (11, EntryType::TransferIn, Some("SOLD")),
            (12, EntryType::Deposit, None),
            (13, EntryType::Withdrawal, None),
        ]
    );

    for e in &parsed.entries {
        assert_eq!(e.account_id, Some(COINBASE_ACCOUNT), "line {}", e.line_no);
        assert_eq!(e.institution_name.as_deref(), Some("Coinbase"));
        assert_eq!(e.currency, Currency::brl(), "native_amount is in BRL");
        assert_eq!(
            e.fees, None,
            "the API transaction does not separate the fee"
        );
        assert_eq!(
            e.fx_rate, None,
            "the adapter fills the PTAX, as for the CSV"
        );
        assert_eq!(e.tax_withheld, None);
    }

    let e = &parsed.entries;
    // buy: 0.1 BTCD for 30000.00 -> price 30000.00 / 0.1 = 300000.
    assert_eq!(e[0].date, date(2026, 11, 2));
    assert_eq!(e[0].quantity, Some(dec("0.1")));
    assert_eq!(e[0].gross_amount, Some(dec("30000.00")));
    assert_eq!(e[0].unit_price, Some(dec("300000")));
    assert_eq!(e[0].net_amount, dec("30000.00"));
    assert_eq!(
        e[0].external_id.as_deref(),
        Some("00000000-0000-4000-9000-000000000001")
    );
    assert_eq!(e[0].notes, None);
    assert_eq!(e[0].link_group, None);

    // earn_payout -> reward: 0.015 ETHD worth 187.50 -> price 187.50 / 0.015 = 12500; net 0
    // as the CSV reward.
    assert_eq!(e[3].date, date(2026, 11, 10));
    assert_eq!(e[3].quantity, Some(dec("0.015")));
    assert_eq!(e[3].gross_amount, Some(dec("187.50")));
    assert_eq!(e[3].unit_price, Some(dec("12500")));
    assert_eq!(e[3].net_amount, Decimal::ZERO);

    // sell: amount -0.02 BTCD, native -6500.00 -> quantity and value without sign;
    // price 6500.00 / 0.02 = 325000.
    assert_eq!(e[4].date, date(2026, 11, 12));
    assert_eq!(e[4].quantity, Some(dec("0.02")));
    assert_eq!(e[4].gross_amount, Some(dec("6500.00")));
    assert_eq!(e[4].unit_price, Some(dec("325000")));
    assert_eq!(e[4].net_amount, dec("6500.00"));

    // advanced_trade_fill +0.2 ETHD -> buy; 2600.00 / 0.2 = 13000.
    assert_eq!(e[5].quantity, Some(dec("0.2")));
    assert_eq!(e[5].unit_price, Some(dec("13000")));
    assert_eq!(e[5].net_amount, dec("2600.00"));
    // advanced_trade_fill -0.01 BTCD -> sell; 3300.00 / 0.01 = 330000.
    assert_eq!(e[6].quantity, Some(dec("0.01")));
    assert_eq!(e[6].unit_price, Some(dec("330000")));
    assert_eq!(e[6].net_amount, dec("3300.00"));

    // send +500 USDDEMO -> transfer_in; 2900.00 / 500 = 5.8; net 0 as the CSV transfer.
    assert_eq!(e[7].quantity, Some(dec("500")));
    assert_eq!(e[7].gross_amount, Some(dec("2900.00")));
    assert_eq!(e[7].unit_price, Some(dec("5.8")));
    assert_eq!(e[7].net_amount, Decimal::ZERO);
    assert!(
        e[7].notes
            .as_deref()
            .is_some_and(|n| n.contains("identifique a carteira de origem"))
    );
    // send -200 USDDEMO -> transfer_out; 1160.00 / 200 = 5.8.
    assert_eq!(e[8].quantity, Some(dec("200")));
    assert_eq!(e[8].unit_price, Some(dec("5.8")));
    assert!(
        e[8].notes
            .as_deref()
            .is_some_and(|n| n.contains("identifique a carteira de destino"))
    );
    // receive +3 SOLD -> transfer_in; 1500.00 / 3 = 500.
    assert_eq!(e[9].quantity, Some(dec("3")));
    assert_eq!(e[9].unit_price, Some(dec("500")));
    assert!(
        e[9].notes
            .as_deref()
            .is_some_and(|n| n.contains("identifique a carteira de origem"))
    );

    // fiat_deposit / fiat_withdrawal: money only, no asset.
    for (entry, day, value) in [
        (&e[10], date(2026, 11, 1), "2000.00"),
        (&e[11], date(2026, 11, 25), "500.00"),
    ] {
        assert_eq!(entry.date, day);
        assert_eq!(entry.net_amount, dec(value));
        assert_eq!(entry.asset_symbol, None);
        assert_eq!(entry.asset_kind_hint, None);
        assert_eq!(entry.quantity, None);
        assert_eq!(entry.unit_price, None);
        assert_eq!(entry.gross_amount, None);
    }

    assert_eq!(parsed.period_start, Some(date(2026, 11, 1)));
    assert_eq!(parsed.period_end, Some(date(2026, 11, 25)));

    let assets: Vec<(&str, AssetKind, &str, bool)> = parsed
        .new_assets
        .iter()
        .map(|a| {
            (
                a.symbol.as_str(),
                a.kind,
                a.currency.as_str(),
                a.kind_uncertain,
            )
        })
        .collect();
    assert_eq!(
        assets,
        vec![
            ("BTCD", AssetKind::Crypto, "BRL", false),
            ("ETHD", AssetKind::Crypto, "BRL", false),
            ("USDDEMO", AssetKind::Stablecoin, "BRL", false),
            ("SOLD", AssetKind::Crypto, "BRL", false),
        ]
    );
}

/// Section 2.16: `interest` and `incentives_rewards_payout` credit a crypto asset, as
/// `earn_payout`, and become `reward`; in a fiat account they stay unparsed.
#[test]
fn interest_and_incentives_payout_in_crypto_become_reward() {
    let parsed = parse_doc(&document(
        json!([]),
        json!([
            tx(
                "acc-btc",
                "tx-interest",
                "interest",
                ("0.0001", "BTCD"),
                ("50.00", "BRL"),
                "2026-11-20T09:00:00Z"
            ),
            tx(
                "acc-usd",
                "tx-incentive",
                "incentives_rewards_payout",
                ("2.5", "USDDEMO"),
                ("14.50", "BRL"),
                "2026-11-21T09:00:00Z"
            ),
            tx(
                "acc-sol",
                "tx-incentive-usd",
                "incentives_rewards_payout",
                ("0.002", "SOLD"),
                ("0.30", "USD"),
                "2026-11-22T09:00:00Z"
            ),
            tx(
                "acc-brl",
                "tx-interest-fiat",
                "interest",
                ("0.50", "BRL"),
                ("0.50", "BRL"),
                "2026-11-23T09:00:00Z"
            ),
        ]),
    ));

    let summary: Vec<(i64, EntryType, Option<&str>, Option<&str>)> = parsed
        .entries
        .iter()
        .map(|e| {
            (
                e.line_no,
                e.entry_type,
                e.asset_symbol.as_deref(),
                e.external_id.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            (1, EntryType::Reward, Some("BTCD"), Some("tx-interest")),
            (2, EntryType::Reward, Some("USDDEMO"), Some("tx-incentive")),
            (3, EntryType::Reward, Some("SOLD"), Some("tx-incentive-usd")),
        ]
    );
    let e = &parsed.entries;
    // interest: 0.0001 BTCD worth 50.00 -> price 50.00 / 0.0001 = 500000; net 0, as a reward.
    assert_eq!(e[0].date, date(2026, 11, 20));
    assert_eq!(e[0].quantity, Some(dec("0.0001")));
    assert_eq!(e[0].gross_amount, Some(dec("50.00")));
    assert_eq!(e[0].unit_price, Some(dec("500000")));
    assert_eq!(e[0].net_amount, Decimal::ZERO);
    assert_eq!(e[0].currency, Currency::brl());
    // incentives_rewards_payout: 2.5 USDDEMO worth 14.50 -> price 14.50 / 2.5 = 5.8.
    assert_eq!(e[1].quantity, Some(dec("2.5")));
    assert_eq!(e[1].gross_amount, Some(dec("14.50")));
    assert_eq!(e[1].unit_price, Some(dec("5.8")));
    assert_eq!(e[1].net_amount, Decimal::ZERO);
    assert_eq!(e[1].asset_kind_hint, Some(AssetKind::Stablecoin));
    // In dollars: 0.30 / 0.002 = 150, and the adapter fills the PTAX.
    assert_eq!(e[2].unit_price, Some(dec("150")));
    assert_eq!(e[2].currency, Currency::usd());
    assert_eq!(e[2].fx_rate, None);

    // Interest paid in fiat money is not a reward in an asset: unparsed, with the type.
    assert_eq!(parsed.unparsed_lines.len(), 1);
    assert_eq!(parsed.unparsed_lines[0].line_no, 4);
    assert!(
        parsed.unparsed_lines[0].reason.contains("'interest'")
            && parsed.unparsed_lines[0].reason.contains("moeda fiduciária"),
        "{}",
        parsed.unparsed_lines[0].reason
    );
    assert!(parsed.skipped_lines.is_empty());
}

#[test]
fn trade_legs_become_linked_sell_and_buy_valued_by_the_leaving_leg() {
    let parsed = parse_fixture();
    let sell = &parsed.entries[1];
    let buy = &parsed.entries[2];

    // Q-56 with native_amount in place of the CSV Subtotal: the leaving leg says 15500.00,
    // the arriving leg 15400.00; the leaving leg values both entries.
    // Sell: 15500.00 / 0.05 = 310000. Buy: 15500.00 / 1.25 = 12400.
    assert_eq!(sell.entry_type, EntryType::Sell);
    assert_eq!(sell.asset_symbol.as_deref(), Some("BTCD"));
    assert_eq!(sell.quantity, Some(dec("0.05")));
    assert_eq!(sell.gross_amount, Some(dec("15500.00")));
    assert_eq!(sell.net_amount, dec("15500.00"));
    assert_eq!(sell.unit_price, Some(dec("310000")));
    assert_eq!(
        sell.external_id.as_deref(),
        Some("00000000-0000-4000-9000-000000000002:sell")
    );
    assert!(sell.source_ref.contains("venda da troca"));

    assert_eq!(buy.entry_type, EntryType::Buy);
    assert_eq!(buy.asset_symbol.as_deref(), Some("ETHD"));
    assert_eq!(buy.quantity, Some(dec("1.25")));
    assert_eq!(buy.gross_amount, Some(dec("15500.00")));
    assert_eq!(buy.net_amount, dec("15500.00"));
    assert_eq!(buy.unit_price, Some(dec("12400")));
    assert_eq!(
        buy.external_id.as_deref(),
        Some("00000000-0000-4000-9000-000000000003:buy")
    );
    assert!(buy.source_ref.contains("compra da troca"));

    assert_eq!(sell.date, date(2026, 11, 5));
    assert_eq!(buy.date, sell.date);
    assert!(sell.link_group.is_some());
    assert_eq!(sell.link_group, buy.link_group);
}

#[test]
fn skipped_and_unparsed_transactions_carry_line_and_reason() {
    let parsed = parse_fixture();

    let skipped: Vec<(i64, &str)> = parsed
        .skipped_lines
        .iter()
        .map(|s| (s.line_no, s.reason.as_str()))
        .collect();
    assert_eq!(skipped.len(), 4, "{skipped:?}");
    // Line 8: the BRL side of the ETHD fill, in the fiat account.
    assert_eq!(skipped[0].0, 8);
    assert!(skipped[0].1.contains("moeda fiduciária"));
    // Lines 14 and 15: staking inside Coinbase, one reason for both.
    assert_eq!(skipped[1].0, 14);
    assert_eq!(skipped[2].0, 15);
    assert!(skipped[1].1.contains("staking"));
    assert_eq!(skipped[1].1, skipped[2].1);
    // Line 16: pending buy, which comes again once completed.
    assert_eq!(skipped[3].0, 16);
    assert!(skipped[3].1.contains("ainda não concluída"));
    assert!(
        parsed.skipped_lines[3]
            .raw
            .contains("00000000-0000-4000-9000-000000000016")
    );

    let unparsed: Vec<(i64, &str)> = parsed
        .unparsed_lines
        .iter()
        .map(|u| (u.line_no, u.reason.as_str()))
        .collect();
    assert_eq!(unparsed.len(), 2, "{unparsed:?}");
    assert_eq!(unparsed[0].0, 17);
    assert!(
        unparsed[0].1.contains("'tx'"),
        "the type is in the reason: {}",
        unparsed[0].1
    );
    assert_eq!(unparsed[1].0, 18);
    assert!(unparsed[1].1.contains("sem a outra perna"));
    assert!(
        parsed.unparsed_lines[1]
            .raw
            .contains("00000000-0000-4000-9000-000000000018")
    );
}

#[test]
fn declared_positions_sum_crypto_accounts_and_leave_out_fiat_and_self_custody() {
    let parsed = parse_fixture();
    let declared: Vec<(&str, Decimal, Option<AssetKind>)> = parsed
        .declared_positions
        .iter()
        .map(|d| (d.asset_symbol.as_str(), d.quantity, d.asset_kind_hint))
        .collect();
    // ETHD: wallet 1.265 + vault 0.2 = 1.465; the dex_wallet (9 ETHD) is self-custody and
    // the BRL fiat account is cash, neither declared. ADAD has a zero balance, still declared.
    assert_eq!(
        declared,
        vec![
            ("BTCD", dec("0.02"), Some(AssetKind::Crypto)),
            ("ETHD", dec("1.465"), Some(AssetKind::Crypto)),
            ("USDDEMO", dec("300"), Some(AssetKind::Stablecoin)),
            ("SOLD", dec("3"), Some(AssetKind::Crypto)),
            ("ADAD", Decimal::ZERO, Some(AssetKind::Crypto)),
        ]
    );
    for d in &parsed.declared_positions {
        assert_eq!(d.date, date(2026, 12, 10), "read_at UTC date");
        assert_eq!(d.account_id, Some(COINBASE_ACCOUNT));
        assert_eq!(d.institution_name.as_deref(), Some("Coinbase"));
    }
    // Hand check against the fixture entries: BTCD 0.1 - 0.05 - 0.02 - 0.01 = 0.02;
    // ETHD 1.25 + 0.015 + 0.2 = 1.465; USDDEMO 500 - 200 = 300; SOLD 3.
}

// ---------------------------------------------------------------------------
// Document format and recognition
// ---------------------------------------------------------------------------

#[test]
fn registry_recognizes_the_document_and_keeps_the_csv_apart() {
    let registry = ImporterRegistry::with_builtin();
    assert_eq!(registry.recognize_name(&fixture()), Some("coinbase_api"));
    let parsed = registry
        .parse(&fixture(), &BTreeMap::new(), Some(COINBASE_ACCOUNT))
        .expect("registry parses the API document");
    assert_eq!(parsed.importer, "coinbase_api");

    let csv = IngestInput {
        filename: "coinbase.csv".to_string(),
        mime: "text/csv".to_string(),
        content: std::fs::read(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/import/coinbase_synthetic.csv"),
        )
        .expect("csv fixture"),
    };
    assert!(!CoinbaseApiImporter.recognize(&csv));
    assert!(!CoinbaseCsvImporter.recognize(&fixture()));
    assert_eq!(registry.recognize_name(&csv), Some("coinbase_csv"));
}

#[test]
fn other_format_is_refused_with_the_unknown_format_message() {
    let mut v2 = document(json!([]), json!([]));
    v2["format"] = json!("pfip.coinbase_api.v2");
    let input = json_input(&v2);
    assert!(!CoinbaseApiImporter.recognize(&input));

    let err = ImporterRegistry::with_builtin()
        .parse_by_name("coinbase_api", &input, &BTreeMap::new(), None)
        .expect_err("v2 is not read");
    let IngestError::UnsupportedFormat(msg) = &err else {
        panic!("expected UnsupportedFormat, got {err:?}");
    };
    assert!(msg.contains("formato desconhecido"), "{msg}");
    assert!(msg.contains("pfip.coinbase_api.v2"), "{msg}");

    let mut without_format = document(json!([]), json!([]));
    without_format
        .as_object_mut()
        .expect("object")
        .remove("format");
    let err = CoinbaseApiImporter
        .parse(&json_input(&without_format), &BTreeMap::new(), None)
        .expect_err("a document without format is not read");
    assert!(
        matches!(&err, IngestError::UnsupportedFormat(m) if m.contains("formato desconhecido") && m.contains("ausente")),
        "{err:?}"
    );

    let not_json = IngestInput {
        filename: "coinbase.json".to_string(),
        mime: "application/json".to_string(),
        content: b"{ not json".to_vec(),
    };
    assert!(!CoinbaseApiImporter.recognize(&not_json));
    assert!(matches!(
        CoinbaseApiImporter.parse(&not_json, &BTreeMap::new(), None),
        Err(IngestError::CorruptFile(_))
    ));
}

#[test]
fn document_without_read_at_or_lists_fails_to_parse() {
    let mut without_read_at = document(json!([]), json!([]));
    without_read_at
        .as_object_mut()
        .expect("object")
        .remove("read_at");
    assert!(matches!(
        CoinbaseApiImporter.parse(&json_input(&without_read_at), &BTreeMap::new(), None),
        Err(IngestError::ParseFailed(m)) if m.contains("read_at")
    ));

    let mut bad_read_at = document(json!([]), json!([]));
    bad_read_at["read_at"] = json!("10/12/2026");
    assert!(matches!(
        CoinbaseApiImporter.parse(&json_input(&bad_read_at), &BTreeMap::new(), None),
        Err(IngestError::ParseFailed(_))
    ));

    let mut without_transactions = document(json!([]), json!([]));
    without_transactions
        .as_object_mut()
        .expect("object")
        .remove("transactions");
    assert!(matches!(
        CoinbaseApiImporter.parse(&json_input(&without_transactions), &BTreeMap::new(), None),
        Err(IngestError::ParseFailed(m)) if m.contains("transactions")
    ));
}

// ---------------------------------------------------------------------------
// Dates, currencies and accounts
// ---------------------------------------------------------------------------

#[test]
fn dates_are_the_utc_date_of_created_at_and_read_at() {
    let mut doc = document(
        json!([{
            "id": "acc-eth", "type": "wallet",
            "currency": { "code": "ETHD" },
            "balance": { "amount": "0.5", "currency": "ETHD" }
        }]),
        json!([
            // 22:30 at UTC-3 is 01:30 UTC of the next day.
            tx(
                "acc-eth",
                "tx-1",
                "buy",
                ("0.2", "ETHD"),
                ("2000.00", "BRL"),
                "2026-11-30T22:30:00-03:00"
            ),
            // 00:30 at UTC+2 is 22:30 UTC of the day before.
            tx(
                "acc-eth",
                "tx-2",
                "buy",
                ("0.3", "ETHD"),
                ("3000.00", "BRL"),
                "2026-12-01T00:30:00+02:00"
            ),
            // UTC: the date part, as in the CSV.
            tx(
                "acc-eth",
                "tx-3",
                "earn_payout",
                ("0.001", "ETHD"),
                ("10.00", "BRL"),
                "2026-12-02T23:59:59Z"
            ),
        ]),
    );
    doc["read_at"] = json!("2026-12-10T22:30:00-03:00");
    let parsed = parse_doc(&doc);

    let dates: Vec<_> = parsed.entries.iter().map(|e| e.date).collect();
    assert_eq!(
        dates,
        vec![date(2026, 12, 1), date(2026, 11, 30), date(2026, 12, 2)]
    );
    assert_eq!(parsed.declared_positions[0].date, date(2026, 12, 11));
}

#[test]
fn usd_values_keep_their_currency_and_get_the_ptax_in_the_adapter() {
    let doc = document(
        json!([]),
        json!([tx(
            "acc-eth",
            "tx-usd",
            "buy",
            ("0.5", "ETHD"),
            ("1000.00", "USD"),
            "2026-11-02T10:15:00Z"
        )]),
    );
    let parsed = parse_doc(&doc);
    let entry = &parsed.entries[0];
    assert_eq!(entry.currency, Currency::usd());
    assert_eq!(entry.fx_rate, None);
    assert_eq!(entry.unit_price, Some(dec("2000")));
    assert_eq!(parsed.new_assets[0].currency, Currency::usd());

    let fx = FxRate {
        currency: Currency::usd(),
        date: date(2026, 11, 2),
        buy: dec("5.7900"),
        sell: dec("5.8000"),
        source: "bcb_ptax".to_string(),
        collected_at: "2026-11-02T18:00:00Z".to_string(),
    };
    let out = run_adapter(&doc, &[], &[fx]);
    assert_eq!(
        out.entries[0]
            .payload
            .get("fx_rate")
            .and_then(Value::as_str),
        Some("5.8000"),
        "PTAX sell of the date, as for the CSV"
    );
}

#[test]
fn without_account_coinbase_is_reported_as_unmapped_like_the_csv() {
    let doc = document(
        json!([]),
        json!([tx(
            "acc-eth",
            "tx-1",
            "buy",
            ("0.5", "ETHD"),
            ("5000.00", "BRL"),
            "2026-12-01T14:00:00Z"
        )]),
    );
    let parsed = CoinbaseApiImporter
        .parse(&json_input(&doc), &BTreeMap::new(), None)
        .expect("parse");
    assert_eq!(parsed.entries[0].account_id, None);
    assert_eq!(parsed.unmapped_institutions, vec!["Coinbase".to_string()]);

    let mapped = CoinbaseApiImporter
        .parse(
            &json_input(&doc),
            &BTreeMap::from([("coinbase".to_string(), 9)]),
            None,
        )
        .expect("parse");
    assert_eq!(mapped.entries[0].account_id, Some(9));
    assert!(mapped.unmapped_institutions.is_empty());
}

#[test]
fn account_list_problems_become_unparsed_lines() {
    let doc = document(
        json!([
            { "id": "a1", "type": "mystery", "currency": { "code": "ETHD" },
              "balance": { "amount": "1", "currency": "ETHD" } },
            { "id": "a2", "type": "wallet", "currency": { "code": "BTCD" },
              "balance": { "amount": "-0.1", "currency": "BTCD" } },
            { "id": "a3", "type": "wallet", "balance": { "amount": "1", "currency": "SOLD" } },
            { "id": "a4", "type": "wallet", "currency": { "code": "SOLD" },
              "balance": { "amount": 1.5, "currency": "SOLD" } },
            { "id": "a5", "type": "wallet", "currency": "ADAD",
              "balance": { "amount": "2", "currency": "ADAD" } },
        ]),
        json!([]),
    );
    let parsed = parse_doc(&doc);
    let lines: Vec<i64> = parsed.unparsed_lines.iter().map(|u| u.line_no).collect();
    assert_eq!(lines, vec![1, 2, 3, 4]);
    let reasons = reasons(&parsed);
    assert!(reasons.iter().all(|r| r.contains("lista de contas")));
    assert!(reasons[0].contains("tipo de conta desconhecido: 'mystery'"));
    assert!(reasons[1].contains("saldo negativo"));
    assert!(reasons[2].contains("currency.code"));
    assert!(reasons[3].contains("não está em texto"), "{}", reasons[3]);
    // A bare currency code is read as well.
    assert_eq!(parsed.declared_positions.len(), 1);
    assert_eq!(parsed.declared_positions[0].asset_symbol, "ADAD");
    assert_eq!(parsed.declared_positions[0].quantity, dec("2"));
}

// ---------------------------------------------------------------------------
// Trades, statuses and malformed transactions
// ---------------------------------------------------------------------------

#[test]
fn trade_edge_cases_become_unparsed_or_use_the_other_leg_value() {
    let accounts = json!([
        { "id": "acc-brl", "type": "fiat", "currency": { "code": "BRL", "type": "fiat" },
          "balance": { "amount": "0", "currency": "BRL" } }
    ]);
    let doc = document(
        accounts,
        json!([
            // 1-2: crypto to fiat: no entry defined, both legs unparsed.
            trade_leg("acc-eth", "f-1", "t-fiat", ("-0.1", "ETHD"), ("-1000.00", "BRL")),
            trade_leg("acc-brl", "f-2", "t-fiat", ("1000.00", "BRL"), ("1000.00", "BRL")),
            // 3-4: the leaving leg has no native_amount: the arriving leg values the trade.
            {
                "account_id": "acc-btc",
                "transaction": {
                    "id": "n-1", "type": "trade", "status": "completed",
                    "amount": { "amount": "-0.01", "currency": "BTCD" },
                    "created_at": "2026-11-05T14:20:00Z",
                    "trade": { "id": "t-native" }
                }
            },
            trade_leg("acc-eth", "n-2", "t-native", ("0.25", "ETHD"), ("3100.00", "BRL")),
            // 5-6: two arriving legs.
            trade_leg("acc-eth", "s-1", "t-same", ("0.1", "ETHD"), ("1000.00", "BRL")),
            trade_leg("acc-btc", "s-2", "t-same", ("0.01", "BTCD"), ("1000.00", "BRL")),
            // 7-9: three legs.
            trade_leg("acc-eth", "x-1", "t-three", ("-0.1", "ETHD"), ("-1000.00", "BRL")),
            trade_leg("acc-btc", "x-2", "t-three", ("0.01", "BTCD"), ("1000.00", "BRL")),
            trade_leg("acc-sol", "x-3", "t-three", ("1", "SOLD"), ("500.00", "BRL")),
            // 10: a trade without trade.id.
            tx("acc-eth", "w-1", "trade", ("0.1", "ETHD"), ("1000.00", "BRL"), "2026-11-05T14:20:00Z"),
        ]),
    );
    let parsed = parse_doc(&doc);

    // Only t-native has entries: 3100.00 / 0.01 = 310000 and 3100.00 / 0.25 = 12400.
    let entries: Vec<(&str, EntryType, Decimal, Option<Decimal>)> = parsed
        .entries
        .iter()
        .map(|e| {
            (
                e.external_id.as_deref().unwrap_or(""),
                e.entry_type,
                e.net_amount,
                e.unit_price,
            )
        })
        .collect();
    assert_eq!(
        entries,
        vec![
            (
                "n-1:sell",
                EntryType::Sell,
                dec("3100.00"),
                Some(dec("310000"))
            ),
            (
                "n-2:buy",
                EntryType::Buy,
                dec("3100.00"),
                Some(dec("12400"))
            ),
        ]
    );

    let unparsed: Vec<(i64, &str)> = parsed
        .unparsed_lines
        .iter()
        .map(|u| (u.line_no, u.reason.as_str()))
        .collect();
    let lines: Vec<i64> = unparsed.iter().map(|(l, _)| *l).collect();
    assert_eq!(lines, vec![1, 2, 5, 6, 7, 8, 9, 10]);
    assert!(unparsed[0].1.contains("moeda fiduciária"));
    assert!(unparsed[1].1.contains("moeda fiduciária"));
    assert!(
        unparsed[2]
            .1
            .contains("uma perna que sai e outra que entra")
    );
    assert!(unparsed[4].1.contains("3 pernas"));
    assert!(unparsed[7].1.contains("trade.id"));
}

#[test]
fn statuses_other_than_completed_are_skipped() {
    let with_status = |id: &str, status: &str| {
        let mut item = tx(
            "acc-eth",
            id,
            "buy",
            ("0.1", "ETHD"),
            ("1000.00", "BRL"),
            "2026-11-05T14:20:00Z",
        );
        item["transaction"]["status"] = json!(status);
        item
    };
    let parsed = parse_doc(&document(
        json!([]),
        json!([
            with_status("p-1", "pending"),
            with_status("p-2", "waiting_for_clearing"),
            with_status("p-3", "canceled"),
            with_status("p-4", "failed"),
            with_status("p-5", "expired"),
            with_status("p-6", "completed"),
        ]),
    ));
    assert_eq!(parsed.entries.len(), 1);
    assert_eq!(parsed.entries[0].external_id.as_deref(), Some("p-6"));
    let skipped: Vec<(i64, bool)> = parsed
        .skipped_lines
        .iter()
        .map(|s| (s.line_no, s.reason.contains("ainda não concluída")))
        .collect();
    assert_eq!(
        skipped,
        vec![(1, true), (2, true), (3, false), (4, false), (5, false)]
    );
    assert!(
        parsed.skipped_lines[2]
            .reason
            .contains("cancelada, com falha ou expirada")
    );
}

#[test]
fn missing_or_malformed_fields_become_unparsed_lines() {
    let base = || {
        tx(
            "acc-eth",
            "m",
            "buy",
            ("0.1", "ETHD"),
            ("1000.00", "BRL"),
            "2026-11-05T14:20:00Z",
        )
    };
    let mut no_amount = base();
    no_amount["transaction"]
        .as_object_mut()
        .expect("object")
        .remove("amount");
    let mut number_amount = base();
    number_amount["transaction"]["amount"]["amount"] = json!(0.1);
    let mut no_native = base();
    no_native["transaction"]
        .as_object_mut()
        .expect("object")
        .remove("native_amount");
    let mut zero_amount = base();
    zero_amount["transaction"]["amount"]["amount"] = json!("0.00");
    let mut bad_date = base();
    bad_date["transaction"]["created_at"] = json!("05/11/2026");
    let mut no_status = base();
    no_status["transaction"]
        .as_object_mut()
        .expect("object")
        .remove("status");
    let fiat_payout = tx(
        "acc-brl",
        "m",
        "earn_payout",
        ("1.00", "BRL"),
        ("1.00", "BRL"),
        "2026-11-05T14:20:00Z",
    );
    let zero_deposit = tx(
        "acc-brl",
        "m",
        "fiat_deposit",
        ("0.00", "BRL"),
        ("0.00", "BRL"),
        "2026-11-05T14:20:00Z",
    );

    let parsed = parse_doc(&document(
        json!([]),
        json!([
            no_amount,
            number_amount,
            no_native,
            zero_amount,
            bad_date,
            no_status,
            fiat_payout,
            json!({ "account_id": "acc-eth" }),
            json!("not an object"),
            zero_deposit,
        ]),
    ));
    assert!(parsed.entries.is_empty(), "{:?}", parsed.entries);
    let lines: Vec<i64> = parsed.unparsed_lines.iter().map(|u| u.line_no).collect();
    assert_eq!(lines, (1..=10).collect::<Vec<i64>>());
    let reasons = reasons(&parsed);
    let expected = [
        "`amount`",
        "não está em texto",
        "`native_amount`",
        "igual a zero",
        "RFC 3339",
        "`status`",
        "moeda fiduciária",
        "`transaction`",
        "não é um objeto",
        "igual a zero",
    ];
    for (reason, fragment) in reasons.iter().zip(expected) {
        assert!(reason.contains(fragment), "'{reason}' lacks '{fragment}'");
    }
}

// ---------------------------------------------------------------------------
// The same buy from the CSV and from the API
// ---------------------------------------------------------------------------

const SAME_BUY_ID: &str = "00000000-0000-4000-9000-0000000000bb";

/// One buy of 0.5 ETHD for R$ 5000.00 at 2026-12-01 01:30 UTC, without fee.
fn same_buy_csv(with_id: bool) -> String {
    let (id_header, id_cell) = if with_id {
        ("ID,".to_string(), format!("{SAME_BUY_ID},"))
    } else {
        (String::new(), String::new())
    };
    format!(
        "Transactions\nUser,Usuario Ficticio,00000000-0000-0000-0000-000000000000\n\n\
         {id_header}Timestamp,Transaction Type,Asset,Quantity Transacted,Price Currency,Price at Transaction,Subtotal,Total (inclusive of fees and/or spread),Fees and/or Spread,Notes\n\
         {id_cell}2026-12-01T01:30:00Z,Buy,ETHD,0.50000000,BRL,R$10000.00,R$5000.00,R$5000.00,R$0.00,Bought 0.50000000 ETHD\n"
    )
}

/// The same buy as the API lists it, with `created_at` at UTC-3 (2026-11-30 22:30 local).
fn same_buy_api() -> Value {
    document(
        json!([{
            "id": "acc-eth", "type": "wallet",
            "currency": { "code": "ETHD", "type": "crypto" },
            "balance": { "amount": "0.5", "currency": "ETHD" }
        }]),
        json!([tx(
            "acc-eth",
            SAME_BUY_ID,
            "buy",
            ("0.50000000", "ETHD"),
            ("5000.00", "BRL"),
            "2026-11-30T22:30:00-03:00"
        )]),
    )
}

fn csv_input(text: &str) -> IngestInput {
    IngestInput {
        filename: "coinbase.csv".to_string(),
        mime: "text/csv".to_string(),
        content: text.as_bytes().to_vec(),
    }
}

fn ethd_asset() -> Asset {
    Asset {
        id: 42,
        kind: AssetKind::Crypto,
        symbol: Some("ETHD".to_string()),
        name: "Ether Demo".to_string(),
        currency: Currency::brl(),
        identifiers: json!({}),
        terms: json!({}),
        reserved: false,
        price_source: None,
        status: AssetStatus::Active,
        created_at: "2026-11-01T00:00:00Z".to_string(),
        updated_at: "2026-11-01T00:00:00Z".to_string(),
    }
}

fn document_with_content(filename: &str, mime: &str, content: Vec<u8>) -> DocumentWithContent {
    DocumentWithContent {
        record: DocumentRecord {
            id: 1,
            sha256: "00".repeat(32),
            filename: filename.to_string(),
            mime: mime.to_string(),
            size_bytes: content.len() as i64,
            text: None,
            kind: DocumentKind::TradeStatement,
            account_id: Some(COINBASE_ACCOUNT),
            period_start: None,
            period_end: None,
            registered_by: "test".to_string(),
            registered_at: "2026-12-10T23:10:00Z".to_string(),
        },
        content,
    }
}

fn run_adapter(doc: &Value, assets: &[Asset], fx_rates: &[FxRate]) -> ImporterRunOutput {
    let content = serde_json::to_vec(doc).expect("serialize");
    IngestImporterAdapter::new()
        .run_importer(
            None,
            &document_with_content("coinbase-2026-12-10.json", "application/json", content),
            &[],
            assets,
            &BTreeMap::new(),
            &[],
            fx_rates,
        )
        .expect("adapter runs coinbase_api")
}

fn fingerprint_of(out: &ImporterRunOutput) -> (NewLedgerEntry, String) {
    let entry: NewLedgerEntry =
        serde_json::from_value(out.entries[0].payload.clone()).expect("payload is an entry");
    let fingerprint = compute_fingerprint(&entry);
    (entry, fingerprint)
}

#[test]
fn csv_row_and_api_transaction_of_the_same_buy_produce_the_same_entry() {
    let csv = CoinbaseCsvImporter
        .parse(
            &csv_input(&same_buy_csv(true)),
            &BTreeMap::new(),
            Some(COINBASE_ACCOUNT),
        )
        .expect("csv parses");
    let api = parse_doc(&same_buy_api());
    let (c, a): (&ParsedEntry, &ParsedEntry) = (&csv.entries[0], &api.entries[0]);

    // The fields that feed the fingerprint.
    assert_eq!(a.date, date(2026, 12, 1));
    assert_eq!(c.date, a.date);
    assert_eq!(c.entry_type, a.entry_type);
    assert_eq!(c.asset_symbol, a.asset_symbol);
    assert_eq!(c.quantity, a.quantity);
    assert_eq!(c.unit_price, a.unit_price);
    assert_eq!(c.gross_amount, a.gross_amount);
    assert_eq!(c.fees, a.fees);
    assert_eq!(c.tax_withheld, a.tax_withheld);
    assert_eq!(c.net_amount, a.net_amount);
    assert_eq!(c.currency, a.currency);
    assert_eq!(c.fx_rate, a.fx_rate);
    assert_eq!(c.account_id, a.account_id);
    assert_eq!(c.external_id, a.external_id);

    // Through the adapter, against the same account and catalog: equal fingerprints.
    let assets = [ethd_asset()];
    let api_out = run_adapter(&same_buy_api(), &assets, &[]);
    let csv_out = IngestImporterAdapter::new()
        .run_importer(
            None,
            &document_with_content("coinbase.csv", "text/csv", same_buy_csv(false).into_bytes()),
            &[],
            &assets,
            &BTreeMap::new(),
            &[],
            &[],
        )
        .expect("adapter runs coinbase_csv");
    assert_eq!(csv_out.importer_name, "coinbase_csv");
    assert_eq!(api_out.importer_name, "coinbase_api");
    let (csv_entry, csv_fp) = fingerprint_of(&csv_out);
    let (api_entry, api_fp) = fingerprint_of(&api_out);
    assert_eq!(api_entry.asset_id, Some(42));
    assert_eq!(csv_entry.asset_id, api_entry.asset_id);
    assert_eq!(csv_fp, api_fp);
}

// ---------------------------------------------------------------------------
// Adapter: declared positions
// ---------------------------------------------------------------------------

/// Section 2.16: a proposed asset of a known code carries its CoinGecko id; an unknown code
/// carries none (the batch validation warns), and the code's case does not matter.
#[test]
fn adapter_fills_the_coingecko_id_of_known_codes_only() {
    let doc = document(
        json!([]),
        json!([
            tx(
                "acc-btc",
                "tx-btc",
                "buy",
                ("0.01", "btc"),
                ("3000.00", "BRL"),
                "2026-11-02T10:15:00Z"
            ),
            tx(
                "acc-usdc",
                "tx-usdc",
                "buy",
                ("100", "USDC"),
                ("580.00", "BRL"),
                "2026-11-02T10:16:00Z"
            ),
            tx(
                "acc-btcd",
                "tx-btcd",
                "buy",
                ("0.1", "BTCD"),
                ("1000.00", "BRL"),
                "2026-11-02T10:17:00Z"
            ),
        ]),
    );
    let out = run_adapter(&doc, &[], &[]);
    let proposed: Vec<(&str, AssetKind, &Value)> = out
        .new_assets
        .iter()
        .map(|a| (a.asset_ref.as_str(), a.kind, &a.identifiers))
        .collect();
    assert_eq!(
        proposed,
        vec![
            (
                "BTC",
                AssetKind::Crypto,
                &json!({ "coingecko_id": "bitcoin" })
            ),
            (
                "USDC",
                AssetKind::Stablecoin,
                &json!({ "coingecko_id": "usd-coin" })
            ),
            ("BTCD", AssetKind::Crypto, &json!({})),
        ]
    );
}

#[test]
fn adapter_leaves_out_zero_positions_of_unknown_assets_only() {
    let fixture_doc: Value = serde_json::from_slice(&fixture().content).expect("fixture is JSON");

    // ADAD is in neither the catalog nor the batch: its zero balance is left out, and no
    // asset is proposed for it.
    let out = run_adapter(&fixture_doc, &[], &[]);
    let declared: Vec<(&str, Decimal, i64)> = out
        .declared_positions
        .iter()
        .map(|d| (d.asset_ref.as_str(), d.quantity, d.account_id))
        .collect();
    assert_eq!(
        declared,
        vec![
            ("BTCD", dec("0.02"), COINBASE_ACCOUNT),
            ("ETHD", dec("1.465"), COINBASE_ACCOUNT),
            ("USDDEMO", dec("300"), COINBASE_ACCOUNT),
            ("SOLD", dec("3"), COINBASE_ACCOUNT),
        ]
    );
    let proposed: Vec<&str> = out
        .new_assets
        .iter()
        .map(|a| a.asset_ref.as_str())
        .collect();
    assert_eq!(proposed, vec!["BTCD", "ETHD", "USDDEMO", "SOLD"]);

    // In the catalog, the zero balance is declared: a position the ledger still holds
    // would show as a difference.
    let adad = Asset {
        id: 50,
        symbol: Some("ADAD".to_string()),
        name: "Cardano Demo".to_string(),
        ..ethd_asset()
    };
    let out = run_adapter(&fixture_doc, &[adad], &[]);
    let adad_declared = out
        .declared_positions
        .iter()
        .find(|d| d.asset_ref == "ADAD")
        .expect("ADAD declared");
    assert_eq!(adad_declared.quantity, Decimal::ZERO);
    assert_eq!(adad_declared.date, date(2026, 12, 10));
    assert!(out.new_assets.iter().all(|a| a.asset_ref != "ADAD"));

    // Skipped and unparsed transactions reach the batch as warnings.
    let codes: Vec<&str> = out.warnings.iter().map(|w| w.code.as_str()).collect();
    assert_eq!(codes.iter().filter(|c| **c == "unparsed_line").count(), 2);
    assert_eq!(codes.iter().filter(|c| **c == "skipped_line").count(), 3);
}

// ---------------------------------------------------------------------------
// End to end: the duplicate between the CSV and the API (spec section 5)
// ---------------------------------------------------------------------------

async fn coinbase_service() -> (AppService, i64) {
    let store = Arc::new(InMemoryStore::new());
    let dyn_store: Arc<dyn Store> = store;
    let clock = Arc::new(FixedClock::from_date(date(2026, 12, 11)));
    let service =
        AppService::new(dyn_store, clock).with_importer(Arc::new(IngestImporterAdapter::new()));

    let inst = service
        .execute::<InstitutionUpsert>(
            Actor::token("test-agent"),
            TokenProfile::Full,
            InstitutionUpsertInput {
                id: None,
                name: "Coinbase".to_string(),
                kind: InstitutionKind::CryptoExchange,
                country: "US".to_string(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("institution_upsert");
    let account = service
        .execute::<AccountUpsert>(
            Actor::token("test-agent"),
            TokenProfile::Full,
            AccountUpsertInput {
                id: None,
                institution_id: inst.institution.id,
                name: "Coinbase".to_string(),
                kind: AccountKind::CryptoExchange,
                tracking_mode: TrackingMode::Ledger,
                jurisdiction: Jurisdiction::Foreign,
                currency: Currency::brl(),
                status: Some(AccountStatus::Active),
                history_complete_since: None,
                external_refs: None,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("account_upsert");
    (service, account.account.id)
}

async fn register_and_run(
    service: &AppService,
    account_id: i64,
    path: &std::path::Path,
) -> ImportRunOutput {
    let reg = service
        .execute::<DocumentRegister>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            DocumentRegisterInput {
                path: Some(path.to_str().expect("UTF-8 path").to_string()),
                kind: Some(DocumentKind::TradeStatement),
                account_id: Some(account_id),
                ..DocumentRegisterInput::default()
            },
        )
        .await
        .expect("document_register");
    service
        .execute::<ImportRun>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            ImportRunInput {
                document_id: reg.document.id,
                importer: None,
                institution_map: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("import_run")
}

async fn api_batch_after_committed_csv(csv_with_id: bool) -> ImportRunOutput {
    let (service, account_id) = coinbase_service().await;
    let dir = tempfile::tempdir().expect("tempdir");
    let csv_path = dir.path().join("coinbase.csv");
    std::fs::write(&csv_path, same_buy_csv(csv_with_id)).expect("write csv");
    let api_path = dir.path().join("coinbase-2026-12-10.json");
    std::fs::write(
        &api_path,
        serde_json::to_vec(&same_buy_api()).expect("serialize"),
    )
    .expect("write json");

    let csv_run = register_and_run(&service, account_id, &csv_path).await;
    assert_eq!(csv_run.batch.importer.as_deref(), Some("coinbase_csv"));
    let commit = service
        .execute::<ImportBatchCommit>(
            Actor::token("claude-code"),
            TokenProfile::Full,
            ImportBatchCommitInput {
                batch_id: csv_run.batch.id,
                companion_batch_ids: Vec::new(),
                allow_mismatch: false,
                reason: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("commit the CSV batch");
    assert_eq!(commit.batch.status, ImportBatchStatus::Committed);

    let api_run = register_and_run(&service, account_id, &api_path).await;
    assert_eq!(api_run.batch.importer.as_deref(), Some("coinbase_api"));
    api_run
}

fn duplicate_reasons(run: &ImportRunOutput) -> Vec<String> {
    assert_eq!(run.entries.len(), 1);
    assert_eq!(run.entries[0].status, ImportEntryStatus::Duplicate);
    run.batch
        .validation
        .warnings
        .iter()
        .filter(|w| w.code == "probable_duplicate")
        .map(|w| w.message.clone())
        .collect()
}

#[tokio::test]
async fn api_batch_flags_the_buy_imported_from_the_csv_by_external_id() {
    let run = api_batch_after_committed_csv(true).await;
    let reasons = duplicate_reasons(&run);
    assert!(
        reasons.iter().any(|m| m.contains("mesmo external_id")),
        "{reasons:?}"
    );
}

#[tokio::test]
async fn api_batch_flags_the_buy_imported_from_the_csv_by_fingerprint() {
    let run = api_batch_after_committed_csv(false).await;
    let reasons = duplicate_reasons(&run);
    assert!(
        reasons.iter().any(|m| m.contains("fingerprint")),
        "{reasons:?}"
    );
}
