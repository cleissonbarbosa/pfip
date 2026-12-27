//! Importer `pluggy_api` (docs/roadmap/especificacoes/fase-9-open-finance.md, section 2.5).
//! Synthetic data only: "Banco Fictício S.A.", fictitious CNPJs (11.111.111/0001-11,
//! 22.222.222/0001-22, 33.333.333/0001-33), fictitious codes (FICT3, FIIF11, ETFF11, BDRF34)
//! and identifiers. Every expected amount is checked by hand in the comments.

use std::collections::BTreeMap;
use std::path::PathBuf;

use jiff::civil::{Date, date};
use pfip_app::pluggy::{PLUGGY_API_FORMAT, PLUGGY_INVESTMENT_MAP_PREFIX};
use pfip_app::{
    DocumentKind, DocumentRecord, DocumentWithContent, ImporterPort, ImporterRunOutput,
    ProposedNewAsset,
};
use pfip_domain::{
    Asset, AssetKind, AssetStatus, Currency, EntryType, NewLedgerEntry, quote_json_numbers,
};
use pfip_ingest::{
    Importer, ImporterRegistry, IngestError, IngestImporterAdapter, IngestInput, ParsedEntry,
    ParsedImport, PluggyApiImporter,
};
use rust_decimal::Decimal;
use serde_json::{Value, json};

/// The platform account the documents are registered for.
const ACCOUNT: i64 = 12;

fn dec(s: &str) -> Decimal {
    Decimal::from_str_exact(s).expect("valid decimal literal")
}

fn opt(s: Option<&str>) -> Option<Decimal> {
    s.map(dec)
}

/// Investment id of the fixture: `7c4f0b6e-0000-4000-8000-0000000000<suffix>`.
fn inv(suffix: &str) -> String {
    format!("7c4f0b6e-0000-4000-8000-0000000000{suffix}")
}

/// In-batch reference of an investment without a trading code.
fn pluggy_ref(suffix: &str) -> String {
    format!("PLUGGY:{}", inv(suffix))
}

fn fixture_text() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/import/pluggy_api_synthetic.json");
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
}

fn text_input(text: &str) -> IngestInput {
    IngestInput {
        filename: "pluggy-2026-12-10.json".to_string(),
        mime: "application/json".to_string(),
        content: text.as_bytes().to_vec(),
    }
}

fn fixture() -> IngestInput {
    text_input(&fixture_text())
}

fn fixture_doc() -> Value {
    serde_json::from_str(&fixture_text()).expect("fixture is JSON")
}

fn json_input(value: &Value) -> IngestInput {
    IngestInput {
        filename: "pluggy-2026-12-10.json".to_string(),
        mime: "application/json".to_string(),
        content: serde_json::to_vec(value).expect("serialize document"),
    }
}

fn parse_input(input: &IngestInput) -> ParsedImport {
    PluggyApiImporter
        .parse(input, &BTreeMap::new(), Some(ACCOUNT))
        .expect("pluggy_api should parse")
}

fn parse_doc(value: &Value) -> ParsedImport {
    parse_input(&json_input(value))
}

/// A document with the given investments and transactions, read on 2026-12-10.
fn document(investments: Value, transactions: Value) -> Value {
    json!({
        "format": PLUGGY_API_FORMAT,
        "read_at": "2026-12-10T23:15:00Z",
        "item": { "status": "UPDATED", "executionStatus": "SUCCESS", "lastUpdatedAt": "2026-12-10T09:12:00Z" },
        "accounts": [],
        "investments": investments,
        "transactions": transactions,
    })
}

/// One active investment, `7c…a1`, of the given type and subtype.
fn investment(kind: &str, subtype: Option<&str>) -> Value {
    let mut value = json!({
        "id": inv("a1"),
        "name": "Investimento Fictício",
        "code": "FICT3",
        "type": kind,
        "status": "ACTIVE",
        "quantity": 1,
        "amount": 100,
    });
    if let Some(subtype) = subtype {
        value["subtype"] = json!(subtype);
    }
    value
}

fn tx_item(investment_id: &str, tx: Value) -> Value {
    json!({ "investment_id": investment_id, "transaction": tx })
}

/// A transaction of the investment `7c…a1`, on 2026-12-08.
fn tx(kind: &str, fields: Value) -> Value {
    let mut tx = json!({
        "id": "7c4f0b6e-0000-4000-8000-000000000201",
        "type": kind,
        "date": "2026-12-08T00:00:00.000Z",
    });
    for (k, v) in fields.as_object().expect("fields object") {
        tx[k] = v.clone();
    }
    tx_item(&inv("a1"), tx)
}

fn reasons(parsed: &ParsedImport) -> Vec<(i64, String)> {
    parsed
        .unparsed_lines
        .iter()
        .map(|u| (u.line_no, u.reason.clone()))
        .collect()
}

// ---------------------------------------------------------------------------
// Movement table of section 2.5, on the fixture
// ---------------------------------------------------------------------------

/// (line, type, asset ref, quantity, unit price, gross, fees, tax withheld, net, date)
type Row = (
    i64,
    EntryType,
    String,
    Option<&'static str>,
    Option<&'static str>,
    Option<&'static str>,
    Option<&'static str>,
    Option<&'static str>,
    &'static str,
    Date,
);

#[test]
fn fixture_maps_each_movement_with_its_amounts() {
    let parsed = parse_input(&fixture());
    assert_eq!(parsed.importer, "pluggy_api");

    let expected: Vec<Row> = vec![
        // 10 × 1000 = 10000: quantity times price gives the amount.
        (
            1,
            EntryType::Buy,
            pluggy_ref("a1"),
            Some("10"),
            Some("1000"),
            Some("10000"),
            None,
            None,
            "10000",
            date(2026, 12, 1),
        ),
        // Income tax 11.25 + IOF 0.75 = 12.00 withheld; the IOF provision is not a
        // withholding; net 50.00 − 12.00 = 38.00, the `netAmount`.
        (
            2,
            EntryType::Interest,
            pluggy_ref("a1"),
            None,
            None,
            Some("50"),
            None,
            Some("12"),
            "38",
            date(2026, 12, 5),
        ),
        // 2 × 1000 = 2000 ≠ 2043.50: the amount prevails, price 2043.50 / 2 = 1021.75;
        // net 2043.50 − 9.79 = 2033.71, the `netAmount`.
        (
            3,
            EntryType::Redemption,
            pluggy_ref("a1"),
            Some("2"),
            Some("1021.75"),
            Some("2043.5"),
            None,
            Some("9.79"),
            "2033.71",
            date(2026, 12, 8),
        ),
        (
            4,
            EntryType::TaxWithheld,
            pluggy_ref("a1"),
            None,
            None,
            None,
            None,
            None,
            "3.1",
            date(2026, 12, 8),
        ),
        (
            5,
            EntryType::Buy,
            pluggy_ref("a2"),
            Some("5"),
            Some("1000"),
            Some("5000"),
            None,
            None,
            "5000",
            date(2026, 12, 2),
        ),
        (
            6,
            EntryType::Amortization,
            pluggy_ref("a3"),
            None,
            None,
            Some("150"),
            None,
            None,
            "150",
            date(2026, 12, 2),
        ),
        // Income tax 0: no tax withheld.
        (
            7,
            EntryType::Interest,
            pluggy_ref("a3"),
            None,
            None,
            Some("95"),
            None,
            None,
            "95",
            date(2026, 12, 2),
        ),
        // 0.5 × 15234.56 = 7617.28; fees 0 + 1.50 = 1.50; net 7617.28 + 1.50 = 7618.78.
        (
            8,
            EntryType::Buy,
            pluggy_ref("a4"),
            Some("0.5"),
            Some("15234.56"),
            Some("7617.28"),
            Some("1.5"),
            None,
            "7618.78",
            date(2026, 12, 3),
        ),
        // 100.5 × 10.123456 = 1017.407328, 1017.41 in cents: the price stays.
        (
            9,
            EntryType::Buy,
            pluggy_ref("a5"),
            Some("100.5"),
            Some("10.123456"),
            Some("1017.41"),
            None,
            None,
            "1017.41",
            date(2026, 12, 4),
        ),
        // TAX of a fund with quantity: come-cotas, no money moves.
        // 2.345678 × 10.10 = 23.691348, 23.69 in cents.
        (
            10,
            EntryType::ComeCotas,
            pluggy_ref("a5"),
            Some("2.345678"),
            Some("10.1"),
            Some("23.69"),
            None,
            None,
            "0",
            date(2026, 11, 30),
        ),
        // TAX of a fund without quantity.
        (
            11,
            EntryType::TaxWithheld,
            pluggy_ref("a5"),
            None,
            None,
            None,
            None,
            None,
            "1.23",
            date(2026, 12, 4),
        ),
        // 10 × 10.2 = 102; net 102 − 0.30 = 101.70.
        (
            13,
            EntryType::Redemption,
            pluggy_ref("a5"),
            Some("10"),
            Some("10.2"),
            Some("102"),
            None,
            Some("0.3"),
            "101.7",
            date(2026, 12, 9),
        ),
        (
            14,
            EntryType::Amortization,
            pluggy_ref("a5"),
            None,
            None,
            Some("7"),
            None,
            None,
            "7",
            date(2026, 12, 9),
        ),
        // Fees 2.50 + 0.68 + 0.12 + 0.13 = 3.43; net 2550 + 3.43 = 2553.43. The date is the
        // civil date written in `date` (02:30 UTC is still 2026-11-30 in São Paulo).
        (
            15,
            EntryType::Buy,
            "FICT3".to_string(),
            Some("100"),
            Some("25.5"),
            Some("2550"),
            Some("3.43"),
            None,
            "2553.43",
            date(2026, 12, 1),
        ),
        // Without `netAmount`: 1080 − 2.50 − 0.05 = 1077.45.
        (
            16,
            EntryType::Sell,
            "FICT3".to_string(),
            Some("40"),
            Some("27"),
            Some("1080"),
            Some("2.5"),
            Some("0.05"),
            "1077.45",
            date(2026, 12, 9),
        ),
        (
            18,
            EntryType::TaxWithheld,
            "FICT3".to_string(),
            None,
            None,
            None,
            None,
            None,
            "0.12",
            date(2026, 12, 5),
        ),
        (
            19,
            EntryType::Amortization,
            "FIIF11".to_string(),
            None,
            None,
            Some("4.4"),
            None,
            None,
            "4.4",
            date(2026, 12, 6),
        ),
        (
            20,
            EntryType::TransferIn,
            "ETFF11".to_string(),
            Some("15"),
            Some("100"),
            Some("1500"),
            None,
            None,
            "0",
            date(2026, 12, 7),
        ),
        (
            21,
            EntryType::TransferOut,
            "BDRF34".to_string(),
            Some("2"),
            Some("50"),
            Some("100"),
            None,
            None,
            "0",
            date(2026, 12, 7),
        ),
    ];

    let got: Vec<_> = parsed
        .entries
        .iter()
        .map(|e| {
            (
                e.line_no,
                e.entry_type,
                e.asset_symbol.clone().unwrap_or_default(),
                e.quantity,
                e.unit_price,
                e.gross_amount,
                e.fees,
                e.tax_withheld,
                e.net_amount,
                e.date,
            )
        })
        .collect();
    let want: Vec<_> = expected
        .into_iter()
        .map(|(line, ty, asset, q, p, g, f, t, n, d)| {
            (
                line,
                ty,
                asset,
                opt(q),
                opt(p),
                opt(g),
                opt(f),
                opt(t),
                dec(n),
                d,
            )
        })
        .collect();
    assert_eq!(got, want);

    // Every entry: the document's account, the transaction id, and the investment in
    // `source_ref`, which the commit reads to remember the investment's asset.
    for e in &parsed.entries {
        assert_eq!(e.account_id, Some(ACCOUNT));
        assert_eq!(e.institution_name, None);
        assert_eq!(e.currency, Currency::brl());
        assert_eq!(e.asset_id, None);
        let ext = e.external_id.as_deref().expect("external_id");
        assert_eq!(
            ext,
            format!("7c4f0b6e-0000-4000-8000-{:012}", 100 + e.line_no)
        );
        assert!(
            e.source_ref.starts_with(PLUGGY_INVESTMENT_MAP_PREFIX),
            "{}",
            e.source_ref
        );
    }
    assert_eq!(
        parsed.entries[0].source_ref,
        format!("pluggy_investment:{}", inv("a1"))
    );
    assert_eq!(
        parsed.entries[0].asset_name_hint.as_deref(),
        Some("CDB Banco Fictício 110% CDI")
    );
    assert_eq!(parsed.entries[0].asset_kind_hint, Some(AssetKind::BankBond));

    // Transfers carry the note to identify the other account.
    let transfer_in = parsed.entries.iter().find(|e| e.line_no == 20).unwrap();
    let transfer_out = parsed.entries.iter().find(|e| e.line_no == 21).unwrap();
    assert!(
        transfer_in
            .notes
            .as_deref()
            .is_some_and(|n| n.contains("conta de origem"))
    );
    assert!(
        transfer_out
            .notes
            .as_deref()
            .is_some_and(|n| n.contains("conta de destino"))
    );
    assert_eq!(transfer_in.counterpart_account_name, None);

    // Period: from the come-cotas of 2026-11-30 to the sales of 2026-12-09.
    assert_eq!(parsed.period_start, Some(date(2026, 11, 30)));
    assert_eq!(parsed.period_end, Some(date(2026, 12, 9)));
    assert!(parsed.unmapped_institutions.is_empty());
}

#[test]
fn fixture_unparsed_and_skipped_lines_carry_line_and_reason() {
    let parsed = parse_input(&fixture());
    let reasons = reasons(&parsed);
    let lines: Vec<i64> = reasons.iter().map(|(l, _)| *l).collect();
    assert_eq!(lines, vec![12, 17, 22, 25, 26, 27, 28]);

    let reason_of = |line: i64| {
        reasons
            .iter()
            .find(|(l, _)| *l == line)
            .map(|(_, r)| r.as_str())
            .unwrap()
    };
    assert!(reason_of(12).contains("fundo"), "{}", reason_of(12));
    assert!(
        reason_of(17).contains("pode ser dividendo, JCP ou rendimento"),
        "{}",
        reason_of(17)
    );
    assert!(reason_of(22).contains("'SPLIT'"), "{}", reason_of(22));
    assert!(
        reason_of(25).contains("COE/STRUCTURED_NOTE"),
        "{}",
        reason_of(25)
    );
    assert!(
        reason_of(26).contains("FIXED_INCOME/LF"),
        "{}",
        reason_of(26)
    );
    assert!(reason_of(27).contains("EQUITY/OPTION"), "{}", reason_of(27));
    assert!(
        reason_of(28).contains("não está na lista de investimentos"),
        "{}",
        reason_of(28)
    );

    // The raw line keeps the description, for the AI to resolve the income.
    let dividend = parsed
        .unparsed_lines
        .iter()
        .find(|u| u.line_no == 17)
        .unwrap();
    assert!(dividend.raw.contains("Dividendos"), "{}", dividend.raw);

    let skipped: Vec<(i64, &str)> = parsed
        .skipped_lines
        .iter()
        .map(|s| (s.line_no, s.reason.as_str()))
        .collect();
    assert_eq!(skipped.len(), 2);
    assert_eq!(skipped[0].0, 23);
    assert_eq!(skipped[1].0, 24);
    for (_, reason) in &skipped {
        assert!(
            reason.contains("a previdência é acompanhada pelo valor"),
            "{reason}"
        );
    }
}

/// (line, asset ref, kind, quantity, date, account)
type Declared = (i64, String, Option<AssetKind>, Decimal, Date, Option<i64>);

#[test]
fn fixture_declares_the_active_interpretable_positions_on_the_reading_date() {
    let parsed = parse_input(&fixture());
    let got: Vec<Declared> = parsed
        .declared_positions
        .iter()
        .map(|d| {
            (
                d.line_no,
                d.asset_symbol.clone(),
                d.asset_kind_hint,
                d.quantity,
                d.date,
                d.account_id,
            )
        })
        .collect();
    // `lastUpdatedAt` 2026-12-10T09:12Z is 06:12 of 2026-12-10 in São Paulo. The pension,
    // the COE, the LF, the option, the forward ("OTHER" and "DERIVATIVES") and the
    // withdrawn CDB declare nothing. The fund: 100.5 − 2.345678 − 10 = 88.154322.
    let day = date(2026, 12, 10);
    let a = Some(ACCOUNT);
    assert_eq!(
        got,
        vec![
            (
                1,
                pluggy_ref("a1"),
                Some(AssetKind::BankBond),
                dec("8"),
                day,
                a
            ),
            (
                2,
                pluggy_ref("a2"),
                Some(AssetKind::ExemptBond),
                dec("5"),
                day,
                a
            ),
            (
                3,
                pluggy_ref("a3"),
                Some(AssetKind::CorporateBond),
                dec("3"),
                day,
                a
            ),
            (
                4,
                pluggy_ref("a4"),
                Some(AssetKind::Treasury),
                dec("0.5"),
                day,
                a
            ),
            (
                5,
                pluggy_ref("a5"),
                Some(AssetKind::Fund),
                dec("88.154322"),
                day,
                a
            ),
            (
                6,
                "FICT3".to_string(),
                Some(AssetKind::StockBr),
                dec("60"),
                day,
                a
            ),
            (
                7,
                "FIIF11".to_string(),
                Some(AssetKind::Fii),
                dec("20"),
                day,
                a
            ),
            (
                8,
                "ETFF11".to_string(),
                Some(AssetKind::EtfBr),
                dec("15"),
                day,
                a
            ),
            (
                9,
                "BDRF34".to_string(),
                Some(AssetKind::Bdr),
                dec("6"),
                day,
                a
            ),
        ]
    );
    assert!(
        parsed
            .declared_positions
            .iter()
            .all(|d| d.asset_id.is_none())
    );
}

#[test]
fn fixture_new_assets_carry_identifiers_terms_and_the_uncertain_kind() {
    let parsed = parse_input(&fixture());
    let got: Vec<(String, AssetKind, bool, bool)> = parsed
        .new_assets
        .iter()
        .map(|a| (a.symbol.clone(), a.kind, a.kind_uncertain, a.ref_only))
        .collect();
    // Only the fund has its kind from `type` alone; only the listed kinds keep the code as
    // the trading symbol.
    assert_eq!(
        got,
        vec![
            (pluggy_ref("a1"), AssetKind::BankBond, true, true),
            (pluggy_ref("a2"), AssetKind::ExemptBond, true, true),
            (pluggy_ref("a3"), AssetKind::CorporateBond, true, true),
            (pluggy_ref("a4"), AssetKind::Treasury, true, true),
            (pluggy_ref("a5"), AssetKind::Fund, false, true),
            ("FICT3".to_string(), AssetKind::StockBr, true, false),
            ("FIIF11".to_string(), AssetKind::Fii, true, false),
            ("ETFF11".to_string(), AssetKind::EtfBr, true, false),
            ("BDRF34".to_string(), AssetKind::Bdr, true, false),
        ]
    );

    let cdb = &parsed.new_assets[0];
    assert_eq!(cdb.name, "CDB Banco Fictício 110% CDI");
    assert_eq!(cdb.currency, Currency::brl());
    assert_eq!(cdb.identifiers, json!({ "isin": "BRFICTCDB001" }));
    // 110% of the CDI: rate 110 / 100 = 1.1.
    assert_eq!(
        cdb.terms,
        json!({
            "issuer": "Banco Fictício S.A.",
            "issuer_cnpj": "11111111000111",
            "maturity_date": "2028-01-15",
            "indexer": "CDI",
            "rate": "1.1",
        })
    );
    // IPCA + 6.5% a year: 6.5 / 100 = 0.065.
    assert_eq!(
        parsed.new_assets[2].terms,
        json!({
            "issuer": "Energia Fictícia S.A.",
            "issuer_cnpj": "33333333000133",
            "maturity_date": "2030-05-15",
            "indexer": "IPCA_PLUS",
            "rate": "0.065",
        })
    );
    assert_eq!(
        parsed.new_assets[3].terms,
        json!({ "maturity_date": "2029-03-01" })
    );
    assert_eq!(
        parsed.new_assets[4].identifiers,
        json!({ "cnpj": "22222222000122" })
    );
    assert_eq!(parsed.new_assets[4].terms, json!({}));
    assert_eq!(
        parsed.new_assets[5].identifiers,
        json!({ "isin": "BRFICTACNOR1" })
    );
}

// ---------------------------------------------------------------------------
// Class table of section 2.5
// ---------------------------------------------------------------------------

#[test]
fn each_row_of_the_class_table_and_unknown_subtypes() {
    let interpreted: &[(&str, Option<&str>, AssetKind)] = &[
        ("FIXED_INCOME", Some("CDB"), AssetKind::BankBond),
        ("FIXED_INCOME", Some("LC"), AssetKind::BankBond),
        ("FIXED_INCOME", Some("LCI"), AssetKind::ExemptBond),
        ("FIXED_INCOME", Some("LCA"), AssetKind::ExemptBond),
        ("FIXED_INCOME", Some("CRI"), AssetKind::ExemptBond),
        ("FIXED_INCOME", Some("CRA"), AssetKind::ExemptBond),
        ("FIXED_INCOME", Some("LIG"), AssetKind::ExemptBond),
        ("FIXED_INCOME", Some("LCD"), AssetKind::ExemptBond),
        ("FIXED_INCOME", Some("DEBENTURES"), AssetKind::CorporateBond),
        (
            "FIXED_INCOME",
            Some("CORPORATE_DEBT"),
            AssetKind::CorporateBond,
        ),
        ("FIXED_INCOME", Some("TREASURY"), AssetKind::Treasury),
        ("MUTUAL_FUND", Some("INVESTMENT_FUND"), AssetKind::Fund),
        ("MUTUAL_FUND", Some("FIXED_INCOME_FUND"), AssetKind::Fund),
        ("MUTUAL_FUND", Some("ETF_FUND"), AssetKind::Fund),
        ("MUTUAL_FUND", None, AssetKind::Fund),
        ("EQUITY", Some("STOCK"), AssetKind::StockBr),
        ("EQUITY", Some("BDR"), AssetKind::Bdr),
        ("EQUITY", Some("REAL_ESTATE_FUND"), AssetKind::Fii),
        ("ETF", Some("ETF"), AssetKind::EtfBr),
    ];
    let buy = || tx("BUY", json!({ "quantity": 1, "value": 100, "amount": 100 }));
    for (kind, subtype, expected) in interpreted {
        let parsed = parse_doc(&document(
            json!([investment(kind, *subtype)]),
            json!([buy()]),
        ));
        assert_eq!(parsed.entries.len(), 1, "{kind}/{subtype:?}: {parsed:?}");
        assert_eq!(
            parsed.entries[0].asset_kind_hint,
            Some(*expected),
            "{kind}/{subtype:?}"
        );
        assert_eq!(parsed.new_assets[0].kind, *expected);
        assert_eq!(
            parsed.new_assets[0].kind_uncertain,
            *kind != "MUTUAL_FUND",
            "{kind}/{subtype:?}"
        );
        assert_eq!(parsed.declared_positions.len(), 1, "{kind}/{subtype:?}");
    }

    for subtype in ["PGBL", "VGBL", "RETIREMENT"] {
        let parsed = parse_doc(&document(
            json!([investment("SECURITY", Some(subtype))]),
            json!([buy()]),
        ));
        assert!(parsed.entries.is_empty());
        assert!(parsed.unparsed_lines.is_empty());
        assert_eq!(parsed.skipped_lines.len(), 1, "{subtype}");
        // The pension has no declared position, only a value (section 2.7).
        assert!(parsed.declared_positions.is_empty());
        assert!(parsed.new_assets.is_empty());
    }

    let not_interpreted: &[(&str, Option<&str>, &str)] = &[
        ("COE", Some("STRUCTURED_NOTE"), "COE/STRUCTURED_NOTE"),
        ("COE", None, "COE"),
        ("OTHER", None, "OTHER"),
        ("EQUITY", Some("DERIVATIVES"), "EQUITY/DERIVATIVES"),
        ("EQUITY", Some("OPTION"), "EQUITY/OPTION"),
        ("FIXED_INCOME", Some("LF"), "FIXED_INCOME/LF"),
        (
            "FIXED_INCOME",
            Some("NOVO_TITULO"),
            "FIXED_INCOME/NOVO_TITULO",
        ),
        ("ETF", Some("ETF_NOVO"), "ETF/ETF_NOVO"),
        ("CRYPTO", None, "CRYPTO"),
    ];
    for (kind, subtype, in_reason) in not_interpreted {
        let parsed = parse_doc(&document(
            json!([investment(kind, *subtype)]),
            json!([buy()]),
        ));
        assert!(parsed.entries.is_empty(), "{kind}/{subtype:?}");
        let reasons = reasons(&parsed);
        assert_eq!(reasons.len(), 1, "{kind}/{subtype:?}");
        assert_eq!(reasons[0].0, 1);
        assert!(reasons[0].1.contains(in_reason), "{}", reasons[0].1);
        assert!(
            parsed.declared_positions.is_empty(),
            "{kind}/{subtype:?}: no position for a class not interpreted"
        );
        assert!(parsed.new_assets.is_empty());
    }

    // An investment without `type` is not interpreted either.
    let mut no_type = investment("EQUITY", Some("STOCK"));
    no_type.as_object_mut().unwrap().remove("type");
    let parsed = parse_doc(&document(json!([no_type]), json!([buy()])));
    assert_eq!(parsed.unparsed_lines.len(), 1);
    assert!(parsed.unparsed_lines[0].reason.contains("`type`"));
}

// ---------------------------------------------------------------------------
// Every cell of the movement table
// ---------------------------------------------------------------------------

#[derive(Debug, PartialEq, Eq)]
enum Cell {
    Entry(EntryType),
    Unparsed,
    Skipped,
}

fn cell(kind: &str, subtype: &str, item: Value) -> Cell {
    let parsed = parse_doc(&document(
        json!([investment(kind, Some(subtype))]),
        json!([item]),
    ));
    match (
        parsed.entries.as_slice(),
        parsed.unparsed_lines.len(),
        parsed.skipped_lines.len(),
    ) {
        ([entry], 0, 0) => Cell::Entry(entry.entry_type),
        ([], 1, 0) => Cell::Unparsed,
        ([], 0, 1) => Cell::Skipped,
        _ => panic!("unexpected outcome for {kind}/{subtype}: {parsed:?}"),
    }
}

#[test]
fn each_cell_of_the_movement_table() {
    use Cell::{Entry, Skipped, Unparsed};
    use EntryType::*;

    // Columns: fixed income, fund, stock (FII, ETF and BDR follow the stock), pension.
    let classes = [
        ("FIXED_INCOME", "CDB"),
        ("MUTUAL_FUND", "STOCK_FUND"),
        ("EQUITY", "STOCK"),
        ("SECURITY", "PGBL"),
    ];
    let full = json!({ "quantity": 1, "value": 100, "amount": 100 });
    let rows: Vec<(&str, Value, [Cell; 4])> = vec![
        (
            "BUY",
            tx("BUY", full.clone()),
            [Entry(Buy), Entry(Buy), Entry(Buy), Skipped],
        ),
        (
            "SELL",
            tx("SELL", full.clone()),
            [Entry(Redemption), Entry(Redemption), Entry(Sell), Skipped],
        ),
        (
            "INTEREST",
            tx("INTEREST", full.clone()),
            [Entry(Interest), Unparsed, Unparsed, Skipped],
        ),
        (
            "AMORTIZATION",
            tx("AMORTIZATION", full.clone()),
            [
                Entry(Amortization),
                Entry(Amortization),
                Entry(Amortization),
                Skipped,
            ],
        ),
        (
            "TAX with quantity",
            tx("TAX", json!({ "quantity": 0.5, "amount": 1.5 })),
            [
                Entry(TaxWithheld),
                Entry(ComeCotas),
                Entry(TaxWithheld),
                Skipped,
            ],
        ),
        (
            "TAX without quantity",
            tx("TAX", json!({ "amount": 1.5 })),
            [
                Entry(TaxWithheld),
                Entry(TaxWithheld),
                Entry(TaxWithheld),
                Skipped,
            ],
        ),
        (
            "TRANSFER CREDIT",
            tx(
                "TRANSFER",
                json!({ "movementType": "CREDIT", "quantity": 1, "value": 100, "amount": 100 }),
            ),
            [
                Entry(TransferIn),
                Entry(TransferIn),
                Entry(TransferIn),
                Skipped,
            ],
        ),
        (
            "TRANSFER DEBIT",
            tx(
                "TRANSFER",
                json!({ "movementType": "DEBIT", "quantity": 1, "value": 100, "amount": 100 }),
            ),
            [
                Entry(TransferOut),
                Entry(TransferOut),
                Entry(TransferOut),
                Skipped,
            ],
        ),
        (
            "TRANSFER without direction",
            tx("TRANSFER", full.clone()),
            [Unparsed, Unparsed, Unparsed, Skipped],
        ),
        (
            "other type",
            tx("BONUS", full.clone()),
            [Unparsed, Unparsed, Unparsed, Unparsed],
        ),
    ];
    for (label, item, expected) in rows {
        for ((kind, subtype), want) in classes.iter().zip(expected) {
            assert_eq!(
                cell(kind, subtype, item.clone()),
                want,
                "{label} × {kind}/{subtype}"
            );
        }
    }

    // The FII, the ETF and the BDR follow the stock column.
    for (kind, subtype) in [
        ("EQUITY", "REAL_ESTATE_FUND"),
        ("ETF", "ETF"),
        ("EQUITY", "BDR"),
    ] {
        assert_eq!(cell(kind, subtype, tx("SELL", full.clone())), Entry(Sell));
        assert_eq!(cell(kind, subtype, tx("INTEREST", full.clone())), Unparsed);
        assert_eq!(
            cell(
                kind,
                subtype,
                tx("TAX", json!({ "quantity": 1, "amount": 1 }))
            ),
            Entry(TaxWithheld)
        );
    }
}

#[test]
fn transfers_keep_the_quantity_and_need_it() {
    // 3 × 100 = 300 at value; the value is informative and no money moves.
    let parsed = parse_doc(&document(
        json!([investment("FIXED_INCOME", Some("CDB"))]),
        json!([tx(
            "TRANSFER",
            json!({ "movementType": "DEBIT", "quantity": 3, "value": 100, "amount": 300 })
        )]),
    ));
    let e = &parsed.entries[0];
    assert_eq!(e.entry_type, EntryType::TransferOut);
    assert_eq!(e.quantity, Some(dec("3")));
    assert_eq!(e.gross_amount, Some(dec("300")));
    assert_eq!(e.net_amount, Decimal::ZERO);
    assert_eq!(e.counterpart_account_name, None);

    // A transfer without quantity is not interpreted.
    let parsed = parse_doc(&document(
        json!([investment("EQUITY", Some("STOCK"))]),
        json!([tx(
            "TRANSFER",
            json!({ "movementType": "CREDIT", "amount": 300 })
        )]),
    ));
    assert!(parsed.entries.is_empty());
    assert!(parsed.unparsed_lines[0].reason.contains("`quantity`"));
}

// ---------------------------------------------------------------------------
// Amounts: expenses, taxes and the amount that prevails
// ---------------------------------------------------------------------------

#[test]
fn expenses_split_into_fees_and_tax_withheld() {
    // Costs: 1 + 2 + 3 + 4 + 5 + 6 + 7 + 8 + 9 + 10 = 55. Tax: income tax 20 + IOF 0.5 =
    // 20.5. The IOF provision (99) is neither. Gross 1000; sale net 1000 − 55 − 20.5 = 924.5.
    let expenses = json!({
        "serviceTax": 1, "brokerageFee": 2, "tradingAssetsNoticeFee": 3, "maintenanceFee": 4,
        "settlementFee": 5, "clearingFee": 6, "stockExchangeFee": 7, "custodyFee": 8,
        "operatingFee": 9, "other": 10, "incomeTax": 20, "iof": 0.5, "iofProvision": 99,
    });
    let parsed = parse_doc(&document(
        json!([investment("EQUITY", Some("STOCK"))]),
        json!([tx(
            "SELL",
            json!({ "quantity": 10, "value": 100, "amount": 1000, "expenses": expenses })
        )]),
    ));
    let e = &parsed.entries[0];
    assert_eq!(e.fees, Some(dec("55")));
    assert_eq!(e.tax_withheld, Some(dec("20.5")));
    assert_eq!(e.net_amount, dec("924.5"));

    // A buy: net 1000 + 55 + 20.5 = 1075.5.
    let parsed = parse_doc(&document(
        json!([investment("EQUITY", Some("STOCK"))]),
        json!([tx(
            "BUY",
            json!({ "quantity": 10, "value": 100, "amount": 1000, "expenses": expenses })
        )]),
    ));
    assert_eq!(parsed.entries[0].net_amount, dec("1075.5"));

    // Interest: net 1000 − 55 − 20.5 = 924.5.
    let parsed = parse_doc(&document(
        json!([investment("FIXED_INCOME", Some("CDB"))]),
        json!([tx(
            "INTEREST",
            json!({ "amount": 1000, "expenses": expenses })
        )]),
    ));
    assert_eq!(parsed.entries[0].net_amount, dec("924.5"));
    assert_eq!(parsed.entries[0].fees, Some(dec("55")));

    // An expense the importer does not know, with a value, is not silently dropped.
    let parsed = parse_doc(&document(
        json!([investment("EQUITY", Some("STOCK"))]),
        json!([tx(
            "SELL",
            json!({ "quantity": 10, "value": 100, "amount": 1000, "expenses": { "newFee": 1.25 } })
        )]),
    ));
    assert!(parsed.entries.is_empty());
    assert!(
        parsed.unparsed_lines[0]
            .reason
            .contains("`expenses.newFee`")
    );
    // Zero, it changes nothing.
    let parsed = parse_doc(&document(
        json!([investment("EQUITY", Some("STOCK"))]),
        json!([tx(
            "SELL",
            json!({ "quantity": 10, "value": 100, "amount": 1000, "expenses": { "newFee": 0 } })
        )]),
    ));
    assert_eq!(parsed.entries[0].fees, None);
    assert_eq!(parsed.entries[0].net_amount, dec("1000"));
}

#[test]
fn the_amount_prevails_over_quantity_times_price() {
    let one = |fields: Value| {
        let parsed = parse_doc(&document(
            json!([investment("FIXED_INCOME", Some("TREASURY"))]),
            json!([tx("BUY", fields)]),
        ));
        assert_eq!(parsed.entries.len(), 1, "{parsed:?}");
        let e = parsed.entries[0].clone();
        (e.unit_price, e.gross_amount, e.net_amount)
    };
    // 0.33 × 14000.12 = 4620.0396, 4620.04 in cents, and the amount is 4620.05: the
    // amount prevails, price 4620.05 / 0.33 = 14000.151515151515…, 10 places half-even.
    assert_eq!(
        one(json!({ "quantity": 0.33, "value": 14000.12, "amount": 4620.05 })),
        (
            Some(dec("14000.1515151515")),
            Some(dec("4620.05")),
            dec("4620.05")
        )
    );
    // 0.33 × 14000.12 = 4620.0396, 4620.04 in cents, as the amount: the price stays.
    assert_eq!(
        one(json!({ "quantity": 0.33, "value": 14000.12, "amount": 4620.04 })),
        (Some(dec("14000.12")), Some(dec("4620.04")), dec("4620.04"))
    );
    // Without the amount: 0.33 × 14000.12 = 4620.0396 → 4620.04.
    assert_eq!(
        one(json!({ "quantity": 0.33, "value": 14000.12 })),
        (Some(dec("14000.12")), Some(dec("4620.04")), dec("4620.04"))
    );
    // Without the price: 4620.05 / 0.33.
    assert_eq!(
        one(json!({ "quantity": 0.33, "amount": 4620.05 })),
        (
            Some(dec("14000.1515151515")),
            Some(dec("4620.05")),
            dec("4620.05")
        )
    );
}

#[test]
fn net_amount_comes_from_net_amount_when_present_and_signs_are_dropped() {
    // The API's sign is not documented: the direction comes from the type.
    let parsed = parse_doc(&document(
        json!([investment("EQUITY", Some("STOCK"))]),
        json!([tx(
            "SELL",
            json!({ "quantity": -10, "value": 100, "amount": -1000, "netAmount": -997.5,
                    "expenses": { "brokerageFee": -2.5 } })
        )]),
    ));
    let e = &parsed.entries[0];
    assert_eq!(e.quantity, Some(dec("10")));
    assert_eq!(e.gross_amount, Some(dec("1000")));
    assert_eq!(e.fees, Some(dec("2.5")));
    assert_eq!(e.net_amount, dec("997.5"));

    // A zero `netAmount` says nothing: the net is computed, 1000 − 2.5 = 997.5.
    let parsed = parse_doc(&document(
        json!([investment("EQUITY", Some("STOCK"))]),
        json!([tx(
            "SELL",
            json!({ "quantity": 10, "value": 100, "amount": 1000, "netAmount": 0,
                    "expenses": { "brokerageFee": 2.5 } })
        )]),
    ));
    assert_eq!(parsed.entries[0].net_amount, dec("997.5"));
}

// ---------------------------------------------------------------------------
// Numbers, dates and fields
// ---------------------------------------------------------------------------

#[test]
fn json_numbers_and_strings_give_the_same_import() {
    let text = fixture_text();
    let quoted = quote_json_numbers(&text).expect("fixture numbers are JSON numbers");
    assert_ne!(text, quoted);
    assert!(quoted.contains(r#""amount": "2043.50""#));
    assert_eq!(
        parse_input(&text_input(&text)),
        parse_input(&text_input(&quoted))
    );
}

/// A document written by hand, with one stock and one buy, whose numbers are given as text.
fn raw_document(position_quantity: &str, buy_quantity: &str, brokerage_fee: &str) -> String {
    format!(
        r#"{{
  "format": "{PLUGGY_API_FORMAT}",
  "read_at": "2026-12-10T23:15:00Z",
  "item": {{ "lastUpdatedAt": "2026-12-10T09:12:00Z" }},
  "investments": [
    {{ "id": "{id}", "name": "Companhia Fictícia ON", "code": "FICT3", "type": "EQUITY", "subtype": "STOCK", "status": "ACTIVE", "quantity": {position_quantity} }}
  ],
  "transactions": [
    {{ "investment_id": "{id}", "transaction": {{ "id": "7c4f0b6e-0000-4000-8000-000000000201", "type": "BUY", "date": "2026-12-08T00:00:00.000Z", "quantity": {buy_quantity}, "value": 100, "amount": 100, "expenses": {{ "brokerageFee": {brokerage_fee} }} }} }}
  ]
}}"#,
        id = inv("a1"),
    )
}

#[test]
fn a_number_out_of_range_names_its_field() {
    // Both forms read the same: 1 × 100 = 100, fee 0.5, net 100.5.
    for text in [
        raw_document("1", "1", "0.5"),
        raw_document("\"1\"", "\"1\"", "\"0.5\""),
    ] {
        let parsed = parse_input(&text_input(&text));
        assert_eq!(parsed.entries[0].net_amount, dec("100.5"));
        assert_eq!(parsed.declared_positions[0].quantity, dec("1"));
    }

    // 10^29 has 30 digits, and 123456789012345678901234567890 too: more than an exact
    // decimal holds.
    let text = raw_document("123456789012345678901234567890", "1e29", "0");
    let parsed = parse_input(&text_input(&text));
    assert!(parsed.entries.is_empty(), "{parsed:?}");
    let reasons = reasons(&parsed);
    assert_eq!(reasons.len(), 2, "{reasons:?}");
    // The transaction, then the position of investment 1.
    assert_eq!(reasons[0].0, 1);
    assert!(reasons[0].1.contains("`quantity`"), "{}", reasons[0].1);
    assert!(reasons[0].1.contains("out_of_range"), "{}", reasons[0].1);
    assert_eq!(reasons[1].0, 1);
    assert!(reasons[1].1.contains("Investimento 1"), "{}", reasons[1].1);
    assert!(reasons[1].1.contains("`quantity`"), "{}", reasons[1].1);
    assert!(reasons[1].1.contains("out_of_range"), "{}", reasons[1].1);
    assert!(parsed.declared_positions.is_empty());

    // 1e-30 has 30 decimal places: out of range, in an expense.
    let parsed = parse_input(&text_input(&raw_document("1", "1", "1e-30")));
    assert!(parsed.entries.is_empty());
    assert!(
        parsed.unparsed_lines[0]
            .reason
            .contains("`expenses.brokerageFee`")
    );
    assert!(parsed.unparsed_lines[0].reason.contains("out_of_range"));

    // A text that is not a number is malformed.
    let parsed = parse_doc(&document(
        json!([investment("EQUITY", Some("STOCK"))]),
        json!([tx(
            "BUY",
            json!({ "quantity": "dez", "value": 100, "amount": 100 })
        )]),
    ));
    assert!(parsed.unparsed_lines[0].reason.contains("`quantity`"));
    assert!(parsed.unparsed_lines[0].reason.contains("malformed"));
}

#[test]
fn the_entry_date_is_the_civil_date_written_in_date() {
    let dates = [
        "2026-12-08T00:00:00.000Z",
        "2026-12-08T00:00:00Z",
        "2026-12-08T02:59:59Z",
        "2026-12-08T23:59:59.999Z",
        "2026-12-08",
    ];
    for raw in dates {
        let parsed = parse_doc(&document(
            json!([investment("EQUITY", Some("STOCK"))]),
            json!([tx(
                "BUY",
                json!({ "date": raw, "quantity": 1, "value": 100, "amount": 100 })
            )]),
        ));
        // Midnight UTC is still the day before in São Paulo: the date is not converted.
        assert_eq!(parsed.entries[0].date, date(2026, 12, 8), "{raw}");
    }
    let parsed = parse_doc(&document(
        json!([investment("EQUITY", Some("STOCK"))]),
        json!([tx(
            "BUY",
            json!({ "date": "08/12/2026", "quantity": 1, "value": 100, "amount": 100 })
        )]),
    ));
    assert!(parsed.entries.is_empty());
    assert!(parsed.unparsed_lines[0].reason.contains("`date`"));
}

fn reading_date_of(item: Value, read_at: Option<&str>) -> Result<Date, IngestError> {
    let mut doc = document(json!([investment("EQUITY", Some("STOCK"))]), json!([]));
    doc["item"] = item;
    match read_at {
        Some(r) => doc["read_at"] = json!(r),
        None => {
            doc.as_object_mut().unwrap().remove("read_at");
        }
    }
    PluggyApiImporter
        .parse(&json_input(&doc), &BTreeMap::new(), Some(ACCOUNT))
        .map(|p| p.declared_positions[0].date)
}

#[test]
fn the_reading_date_is_the_sao_paulo_date_of_last_updated_at() {
    // São Paulo is UTC−3: 02:59:59Z of 12-11 is 23:59:59 of 12-10.
    assert_eq!(
        reading_date_of(
            json!({ "lastUpdatedAt": "2026-12-11T02:59:59Z" }),
            Some("2026-12-11T12:00:00Z")
        )
        .unwrap(),
        date(2026, 12, 10)
    );
    // 03:00Z of 12-11 is midnight of 12-11.
    assert_eq!(
        reading_date_of(
            json!({ "lastUpdatedAt": "2026-12-11T03:00:00.000Z" }),
            Some("2026-12-12T12:00:00Z")
        )
        .unwrap(),
        date(2026, 12, 11)
    );
    // Without `lastUpdatedAt`, the São Paulo date of `read_at`: 01:00Z of 12-11 is 22:00 of 12-10.
    assert_eq!(
        reading_date_of(json!({ "status": "UPDATED" }), Some("2026-12-11T01:00:00Z")).unwrap(),
        date(2026, 12, 10)
    );
    assert_eq!(
        reading_date_of(
            json!({ "lastUpdatedAt": "ontem" }),
            Some("2026-12-11T01:00:00Z")
        )
        .unwrap(),
        date(2026, 12, 10)
    );
    // Neither: the document is refused.
    let err = reading_date_of(json!({}), None).unwrap_err();
    assert!(
        matches!(err, IngestError::ParseFailed(ref m) if m.contains("read_at")),
        "{err:?}"
    );
}

#[test]
fn missing_or_malformed_fields_become_unparsed_lines() {
    let cases: Vec<(Value, &str)> = vec![
        (json!("texto"), "não é um objeto"),
        (json!({ "investment_id": inv("a1") }), "`transaction`"),
        (
            json!({ "transaction": { "id": "x", "type": "BUY" } }),
            "`investment_id`",
        ),
        (
            tx_item(
                &inv("a1"),
                json!({ "type": "BUY", "date": "2026-12-08", "quantity": 1, "value": 1, "amount": 1 }),
            ),
            "`id`",
        ),
        (
            tx_item(
                &inv("a1"),
                json!({ "id": "t", "date": "2026-12-08", "quantity": 1, "value": 1, "amount": 1 }),
            ),
            "`type`",
        ),
        (
            tx_item(
                &inv("a1"),
                json!({ "id": "t", "type": "BUY", "quantity": 1, "value": 1, "amount": 1 }),
            ),
            "`date`",
        ),
        (
            tx("BUY", json!({ "value": 100, "amount": 100 })),
            "`quantity`",
        ),
        (
            tx("BUY", json!({ "quantity": 0, "value": 100, "amount": 100 })),
            "`quantity`",
        ),
        (tx("BUY", json!({ "quantity": 1 })), "`amount`"),
        (tx("AMORTIZATION", json!({ "quantity": 1 })), "`amount`"),
        (tx("AMORTIZATION", json!({ "amount": 0 })), "`amount`"),
        (tx("TAX", json!({})), "`amount`"),
        (
            tx(
                "SELL",
                json!({ "quantity": 1, "value": 100, "amount": 100, "expenses": 3 }),
            ),
            "`expenses`",
        ),
    ];
    for (item, in_reason) in cases {
        let parsed = parse_doc(&document(
            json!([investment("EQUITY", Some("STOCK"))]),
            json!([item.clone()]),
        ));
        assert!(parsed.entries.is_empty(), "{item}: {parsed:?}");
        let reasons = reasons(&parsed);
        assert_eq!(reasons.len(), 1, "{item}: {reasons:?}");
        assert_eq!(reasons[0].0, 1);
        assert!(reasons[0].1.contains(in_reason), "{item}: {}", reasons[0].1);
    }
}

#[test]
fn currency_comes_from_the_investment() {
    let mut usd = investment("EQUITY", Some("STOCK"));
    usd["currencyCode"] = json!("usd");
    let parsed = parse_doc(&document(
        json!([usd]),
        json!([tx(
            "BUY",
            json!({ "quantity": 1, "value": 100, "amount": 100 })
        )]),
    ));
    assert_eq!(parsed.entries[0].currency.as_str(), "USD");
    assert_eq!(parsed.new_assets[0].currency.as_str(), "USD");

    let mut bad = investment("EQUITY", Some("STOCK"));
    bad["currencyCode"] = json!("REAIS");
    let parsed = parse_doc(&document(
        json!([bad]),
        json!([tx(
            "BUY",
            json!({ "quantity": 1, "value": 100, "amount": 100 })
        )]),
    ));
    assert!(parsed.entries.is_empty());
    // The transaction and the position.
    assert_eq!(parsed.unparsed_lines.len(), 2);
    assert!(
        parsed
            .unparsed_lines
            .iter()
            .all(|u| u.reason.contains("`currencyCode`"))
    );
}

#[test]
fn positions_need_an_id_and_a_quantity_and_skip_unknown_empty_ones() {
    let mut no_id = investment("EQUITY", Some("STOCK"));
    no_id.as_object_mut().unwrap().remove("id");
    let mut no_qty = investment("ETF", Some("ETF"));
    no_qty["id"] = json!(inv("a2"));
    no_qty.as_object_mut().unwrap().remove("quantity");
    let mut empty = investment("EQUITY", Some("BDR"));
    empty["id"] = json!(inv("a3"));
    empty["code"] = json!("BDRF34");
    empty["quantity"] = json!(0);
    let mut negative = investment("EQUITY", Some("REAL_ESTATE_FUND"));
    negative["id"] = json!(inv("a4"));
    negative["code"] = json!("FIIF11");
    negative["quantity"] = json!(-1);
    let parsed = parse_doc(&document(
        json!([no_id, no_qty, empty, negative]),
        json!([]),
    ));
    let reasons = reasons(&parsed);
    assert_eq!(reasons.len(), 3, "{reasons:?}");
    assert_eq!(reasons[0].0, 1);
    assert!(reasons[0].1.contains("`id`"));
    assert_eq!(reasons[1].0, 2);
    assert!(reasons[1].1.contains("`quantity`"));
    assert_eq!(reasons[2].0, 4);
    assert!(reasons[2].1.contains("negativa"));
    // A zero position of an investment the catalog does not have adds nothing.
    assert!(parsed.declared_positions.is_empty());
    assert!(parsed.new_assets.is_empty());

    // Resolved by the adapter, the zero position is declared: the ledger may still hold one.
    let map = BTreeMap::from([(format!("{PLUGGY_INVESTMENT_MAP_PREFIX}{}", inv("a3")), 77)]);
    let parsed = PluggyApiImporter
        .parse(
            &json_input(&document(json!([empty_bdr()]), json!([]))),
            &map,
            Some(ACCOUNT),
        )
        .unwrap();
    assert_eq!(parsed.declared_positions.len(), 1);
    assert_eq!(parsed.declared_positions[0].asset_id, Some(77));
    assert_eq!(parsed.declared_positions[0].quantity, Decimal::ZERO);
    assert!(parsed.new_assets.is_empty());
}

fn empty_bdr() -> Value {
    let mut empty = investment("EQUITY", Some("BDR"));
    empty["id"] = json!(inv("a3"));
    empty["code"] = json!("BDRF34");
    empty["quantity"] = json!(0);
    empty
}

#[test]
fn a_listed_investment_without_code_uses_the_investment_reference() {
    let mut stock = investment("EQUITY", Some("STOCK"));
    stock.as_object_mut().unwrap().remove("code");
    let parsed = parse_doc(&document(
        json!([stock]),
        json!([tx(
            "BUY",
            json!({ "quantity": 1, "value": 100, "amount": 100 })
        )]),
    ));
    assert_eq!(
        parsed.entries[0].asset_symbol.as_deref(),
        Some(pluggy_ref("a1").as_str())
    );
    assert!(parsed.new_assets[0].ref_only);
}

#[test]
fn without_account_the_entries_have_none_and_no_institution_is_reported() {
    let parsed = PluggyApiImporter
        .parse(&fixture(), &BTreeMap::new(), None)
        .unwrap();
    assert!(parsed.entries.iter().all(|e| e.account_id.is_none()));
    assert!(
        parsed
            .declared_positions
            .iter()
            .all(|d| d.account_id.is_none())
    );
    assert!(parsed.unmapped_institutions.is_empty());
}

// ---------------------------------------------------------------------------
// Format and registry
// ---------------------------------------------------------------------------

#[test]
fn registry_recognizes_the_document() {
    let registry = ImporterRegistry::with_builtin();
    assert!(registry.list_names().contains(&"pluggy_api"));
    assert_eq!(registry.recognize_name(&fixture()), Some("pluggy_api"));
    let parsed = registry
        .parse(&fixture(), &BTreeMap::new(), Some(ACCOUNT))
        .unwrap();
    assert_eq!(parsed.importer, "pluggy_api");
    // The routine's form, with every number as text, is recognized too.
    let quoted = quote_json_numbers(&fixture_text()).unwrap();
    assert_eq!(
        registry.recognize_name(&text_input(&quoted)),
        Some("pluggy_api")
    );

    // A Coinbase document is not a Pluggy one.
    let coinbase = json!({ "format": "pfip.coinbase_api.v1", "read_at": "2026-12-10T23:05:00Z", "accounts": [], "transactions": [] });
    assert!(!PluggyApiImporter.recognize(&json_input(&coinbase)));
    assert_eq!(
        registry.recognize_name(&json_input(&coinbase)),
        Some("coinbase_api")
    );
}

#[test]
fn other_format_is_refused_with_the_unknown_format_message() {
    let registry = ImporterRegistry::with_builtin();
    let mut doc = fixture_doc();
    doc["format"] = json!("pfip.pluggy_api.v2");
    let err = registry
        .parse_by_name("pluggy_api", &json_input(&doc), &BTreeMap::new(), None)
        .unwrap_err();
    match err {
        IngestError::UnsupportedFormat(msg) => {
            assert!(msg.contains("formato desconhecido"), "{msg}");
            assert!(msg.contains("'pfip.pluggy_api.v2'"), "{msg}");
            assert!(msg.contains("`pluggy_api`"), "{msg}");
            assert!(msg.contains(PLUGGY_API_FORMAT), "{msg}");
        }
        other => panic!("unexpected error: {other:?}"),
    }
    doc.as_object_mut().unwrap().remove("format");
    let err = PluggyApiImporter
        .parse(&json_input(&doc), &BTreeMap::new(), None)
        .unwrap_err();
    assert!(matches!(err, IngestError::UnsupportedFormat(ref m) if m.contains("(ausente)")));
}

#[test]
fn a_document_that_is_not_json_or_lacks_its_lists_fails() {
    let err = PluggyApiImporter
        .parse(&text_input("não é json"), &BTreeMap::new(), None)
        .unwrap_err();
    assert!(matches!(err, IngestError::CorruptFile(_)), "{err:?}");
    let err = PluggyApiImporter
        .parse(&text_input("[1, 2]"), &BTreeMap::new(), None)
        .unwrap_err();
    assert!(matches!(err, IngestError::CorruptFile(_)), "{err:?}");
    for field in ["investments", "transactions"] {
        let mut doc = fixture_doc();
        doc.as_object_mut().unwrap().remove(field);
        let err = PluggyApiImporter
            .parse(&json_input(&doc), &BTreeMap::new(), None)
            .unwrap_err();
        assert!(
            matches!(err, IngestError::ParseFailed(ref m) if m.contains(field)),
            "{err:?}"
        );
    }
    // Bank accounts produce nothing, and the list is optional.
    let mut doc = fixture_doc();
    doc.as_object_mut().unwrap().remove("accounts");
    assert_eq!(parse_doc(&doc), parse_doc(&fixture_doc()));
}

// ---------------------------------------------------------------------------
// Adapter: the asset of each investment
// ---------------------------------------------------------------------------

fn asset(
    id: i64,
    kind: AssetKind,
    symbol: Option<&str>,
    name: &str,
    identifiers: Value,
    terms: Value,
) -> Asset {
    Asset {
        id,
        kind,
        symbol: symbol.map(str::to_string),
        name: name.to_string(),
        currency: Currency::brl(),
        identifiers,
        terms,
        reserved: false,
        price_source: None,
        status: AssetStatus::Active,
        created_at: "2026-11-01T00:00:00Z".to_string(),
        updated_at: "2026-11-01T00:00:00Z".to_string(),
    }
}

fn document_with_content(content: Vec<u8>) -> DocumentWithContent {
    DocumentWithContent {
        record: DocumentRecord {
            id: 1,
            sha256: "00".repeat(32),
            filename: "pluggy-2026-12-10.json".to_string(),
            mime: "application/json".to_string(),
            size_bytes: content.len() as i64,
            text: None,
            kind: DocumentKind::ConnectionData,
            account_id: Some(ACCOUNT),
            period_start: None,
            period_end: None,
            registered_by: "system:pluggy_sync".to_string(),
            registered_at: "2026-12-10T23:16:00Z".to_string(),
        },
        content,
    }
}

fn run_adapter(
    importer: Option<&str>,
    assets: &[Asset],
    institution_map: &BTreeMap<String, i64>,
) -> ImporterRunOutput {
    IngestImporterAdapter::new()
        .run_importer(
            importer,
            &document_with_content(fixture().content),
            &[],
            assets,
            institution_map,
            &[],
            &[],
        )
        .expect("adapter runs pluggy_api")
}

fn entry_assets(out: &ImporterRunOutput) -> Vec<(i64, Option<i64>, Option<String>)> {
    out.entries
        .iter()
        .map(|e| {
            let entry: NewLedgerEntry =
                serde_json::from_value(e.payload.clone()).expect("payload is an entry");
            (
                e.line_no,
                entry.asset_id,
                e.payload
                    .get("asset_ref")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            )
        })
        .collect()
}

fn proposed<'a>(out: &'a ImporterRunOutput, asset_ref: &str) -> Option<&'a ProposedNewAsset> {
    out.new_assets.iter().find(|a| a.asset_ref == asset_ref)
}

fn batch_ref(suffix: &str) -> String {
    pluggy_ref(suffix).to_ascii_uppercase()
}

#[test]
fn adapter_uses_the_investment_map_when_its_asset_is_active() {
    let cdb = asset(
        501,
        AssetKind::BankBond,
        None,
        "CDB escolhido na confirmação",
        json!({}),
        json!({}),
    );
    let map = BTreeMap::from([(format!("{PLUGGY_INVESTMENT_MAP_PREFIX}{}", inv("a1")), 501)]);
    let out = run_adapter(None, std::slice::from_ref(&cdb), &map);
    assert_eq!(out.importer_name, "pluggy_api");
    let a1: Vec<_> = entry_assets(&out)
        .into_iter()
        .filter(|(l, _, _)| *l <= 4)
        .collect();
    assert_eq!(
        a1,
        vec![
            (1, Some(501), None),
            (2, Some(501), None),
            (3, Some(501), None),
            (4, Some(501), None)
        ]
    );
    assert!(proposed(&out, &batch_ref("a1")).is_none());
    let declared = out
        .declared_positions
        .iter()
        .find(|d| d.quantity == dec("8"))
        .unwrap();
    assert_eq!(declared.asset_ref, "501");
    assert_eq!(declared.account_id, ACCOUNT);

    // The map names an asset the catalog no longer has active: a new asset, as without map.
    let inactive = Asset {
        status: AssetStatus::Inactive,
        ..cdb.clone()
    };
    for assets in [vec![], vec![inactive]] {
        let out = run_adapter(Some("pluggy_api"), &assets, &map);
        let first = &entry_assets(&out)[0];
        assert_eq!(first, &(1, None, Some(batch_ref("a1"))));
        assert!(proposed(&out, &batch_ref("a1")).is_some());
    }
}

#[test]
fn adapter_finds_assets_by_identifier_and_bond_terms() {
    let assets = vec![
        // Ticker.
        asset(
            601,
            AssetKind::StockBr,
            Some("FICT3"),
            "Companhia Fictícia",
            json!({}),
            json!({}),
        ),
        // Fund CNPJ, written with punctuation.
        asset(
            602,
            AssetKind::Fund,
            None,
            "Fundo Fictício",
            json!({ "cnpj": "22.222.222/0001-22" }),
            json!({}),
        ),
        // ISIN of the CDB.
        asset(
            603,
            AssetKind::BankBond,
            Some("CDBFICT0001"),
            "CDB Fictício",
            json!({ "isin": "brfictcdb001" }),
            json!({}),
        ),
        // Treasury: name and maturity.
        asset(
            604,
            AssetKind::Treasury,
            Some("TD-SELIC-2029"),
            "Tesouro Selic 2029",
            json!({}),
            json!({ "maturity_date": "2029-03-01" }),
        ),
        // Bank bond terms: issuer, maturity and 95% of the CDI (rate 95 / 100 = 0.95).
        asset(
            605,
            AssetKind::ExemptBond,
            None,
            "LCA Fictícia",
            json!({}),
            json!({
                "issuer_cnpj": "11111111000111", "maturity_date": "2027-06-01", "indexer": "CDI", "rate": "0.950"
            }),
        ),
    ];
    let out = run_adapter(None, &assets, &BTreeMap::new());
    let by_line: BTreeMap<i64, (Option<i64>, Option<String>)> = entry_assets(&out)
        .into_iter()
        .map(|(l, id, r)| (l, (id, r)))
        .collect();
    assert_eq!(by_line[&1], (Some(603), None));
    assert_eq!(by_line[&5], (Some(605), None));
    assert_eq!(by_line[&8], (Some(604), None));
    assert_eq!(by_line[&9], (Some(602), None));
    assert_eq!(by_line[&15], (Some(601), None));
    // The debenture has no match: a new asset.
    assert_eq!(by_line[&6], (None, Some(batch_ref("a3"))));

    let refs: Vec<&str> = out
        .new_assets
        .iter()
        .map(|a| a.asset_ref.as_str())
        .collect();
    assert_eq!(
        refs,
        vec![batch_ref("a3").as_str(), "FIIF11", "ETFF11", "BDRF34"]
    );

    let declared: Vec<(&str, Decimal)> = out
        .declared_positions
        .iter()
        .map(|d| (d.asset_ref.as_str(), d.quantity))
        .collect();
    assert_eq!(
        declared,
        vec![
            ("603", dec("8")),
            ("605", dec("5")),
            (batch_ref("a3").as_str(), dec("3")),
            ("604", dec("0.5")),
            ("602", dec("88.154322")),
            ("601", dec("60")),
            ("FIIF11", dec("20")),
            ("ETFF11", dec("15")),
            ("BDRF34", dec("6")),
        ]
    );

    // Two bonds with the same terms: no single match, a new asset.
    let mut twin = assets[4].clone();
    twin.id = 606;
    let mut assets_twins = assets.clone();
    assets_twins.push(twin);
    let out = run_adapter(None, &assets_twins, &BTreeMap::new());
    assert_eq!(entry_assets(&out)[4], (5, None, Some(batch_ref("a2"))));
}

#[test]
fn adapter_proposes_new_assets_with_identifiers_terms_and_no_symbol_for_fixed_income() {
    let out = run_adapter(None, &[], &BTreeMap::new());
    let cdb = proposed(&out, &batch_ref("a1")).expect("CDB proposed");
    assert_eq!(cdb.symbol, None);
    assert_eq!(cdb.kind, AssetKind::BankBond);
    assert_eq!(cdb.name, "CDB Banco Fictício 110% CDI");
    assert_eq!(cdb.identifiers, json!({ "isin": "BRFICTCDB001" }));
    assert_eq!(cdb.terms["indexer"], "CDI");
    assert_eq!(cdb.terms["rate"], "1.1");
    assert_eq!(cdb.terms["issuer_cnpj"], "11111111000111");
    assert!(cdb.kind_uncertain);

    let fund = proposed(&out, &batch_ref("a5")).expect("fund proposed");
    assert_eq!(fund.symbol, None);
    assert_eq!(fund.identifiers, json!({ "cnpj": "22222222000122" }));
    assert!(!fund.kind_uncertain);

    let stock = proposed(&out, "FICT3").expect("stock proposed");
    assert_eq!(stock.symbol.as_deref(), Some("FICT3"));
    assert_eq!(stock.identifiers, json!({ "isin": "BRFICTACNOR1" }));
    assert!(stock.kind_uncertain);

    assert_eq!(out.new_assets.len(), 9);
    // Entries name the new asset by its reference.
    assert_eq!(entry_assets(&out)[0], (1, None, Some(batch_ref("a1"))));
    let declared = &out.declared_positions[0];
    assert_eq!(declared.asset_ref, batch_ref("a1"));
    assert_eq!(declared.date, date(2026, 12, 10));
}

#[test]
fn adapter_warns_of_pension_and_unparsed_lines() {
    let out = run_adapter(None, &[], &BTreeMap::new());
    let skipped: Vec<&str> = out
        .warnings
        .iter()
        .filter(|w| w.code == "skipped_line")
        .map(|w| w.message.as_str())
        .collect();
    assert_eq!(skipped.len(), 1, "{skipped:?}");
    assert!(skipped[0].contains("previdência"), "{}", skipped[0]);
    assert!(skipped[0].contains("Linhas: 23, 24."), "{}", skipped[0]);
    let unparsed = out
        .warnings
        .iter()
        .filter(|w| w.code == "unparsed_line")
        .count();
    assert_eq!(unparsed, 7);
    assert!(
        out.warnings
            .iter()
            .all(|w| w.code != "unmapped_institution")
    );
    assert_eq!(out.entries.len(), 19);
    assert_eq!(out.period_start, Some(date(2026, 11, 30)));
    assert_eq!(out.period_end, Some(date(2026, 12, 9)));
}

#[test]
fn other_importers_keep_their_new_assets_unchanged() {
    // The new fields default to empty and are not written when empty.
    let entry: ParsedEntry = serde_json::from_value(json!({
        "line_no": 1, "source_ref": "x", "date": "2026-12-01", "type": "buy",
        "net_amount": "1", "currency": "BRL"
    }))
    .unwrap();
    assert_eq!(entry.asset_id, None);
    let back = serde_json::to_value(&entry).unwrap();
    assert!(back.get("asset_id").is_none());

    let parsed = PluggyApiImporter
        .parse(&fixture(), &BTreeMap::new(), Some(ACCOUNT))
        .unwrap();
    let stock = serde_json::to_value(&parsed.new_assets[5]).unwrap();
    assert!(stock.get("terms").is_none());
    assert!(stock.get("ref_only").is_none());
}
