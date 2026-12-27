use std::collections::BTreeMap;

use jiff::civil::{Date, date};
use pfip_domain::{
    Account, AccountKind, AccountStatus, Asset, AssetKind, AssetStatus, Currency, DomainError,
    DomainErrorCode, EntrySource, EntryType, FreshnessStatus, GroupBy, Holding, Institution,
    InstitutionKind, Jurisdiction, LedgerEntry, Money, NewLedgerEntry, Position, QualityBlock,
    QualityIssue, Quantity, Rate, Scope, TrackingMode, Valuation, ValuationMethod, ValuationSource,
    assign_sequence_priority, canonical_decimal, compute_networth, evaluate_positions,
    parse_canonical_decimal, reprocess_ledger, round_output_2, validate_entry,
};
use rust_decimal::Decimal;
use serde_json::json;

fn d(s: &str) -> Decimal {
    Decimal::from_str_exact(s).expect("valid test decimal")
}

fn mk_account(
    id: i64,
    institution_id: i64,
    name: &str,
    kind: AccountKind,
    tracking_mode: TrackingMode,
    jurisdiction: Jurisdiction,
    status: AccountStatus,
) -> Account {
    Account {
        id,
        institution_id,
        name: name.to_string(),
        kind,
        tracking_mode,
        jurisdiction,
        currency: Currency::brl(),
        status,
        history_complete_since: Some(date(2024, 1, 1)),
        synthetic_asset_id: None,
        external_refs: json!({}),
        notes: None,
        created_at: "2026-01-01T00:00:00Z".to_string(),
        updated_at: "2026-01-01T00:00:00Z".to_string(),
    }
}

fn mk_asset(id: i64, kind: AssetKind, currency: Currency, reserved: bool) -> Asset {
    Asset {
        id,
        kind,
        symbol: Some(format!("AST{id}")),
        name: format!("Ativo {id}"),
        currency,
        identifiers: json!({}),
        terms: json!({}),
        reserved,
        price_source: None,
        status: AssetStatus::Active,
        created_at: "2026-01-01T00:00:00Z".to_string(),
        updated_at: "2026-01-01T00:00:00Z".to_string(),
    }
}

fn base_new_entry(entry_type: EntryType) -> NewLedgerEntry {
    NewLedgerEntry {
        account_id: 1,
        date: date(2026, 6, 15),
        settlement_date: None,
        entry_type,
        asset_id: Some(10),
        quantity: None,
        unit_price: None,
        gross_amount: None,
        fees: None,
        tax_withheld: None,
        net_amount: Decimal::ZERO,
        currency: Currency::brl(),
        fx_rate: None,
        counterpart_account_id: None,
        related_entry_id: None,
        external_id: None,
        source: EntrySource::Manual,
        notes: None,
    }
}

fn mk_persisted(
    id: i64,
    account_id: i64,
    entry_date: Date,
    sequence: i64,
    entry_type: EntryType,
    asset_id: Option<i64>,
) -> LedgerEntry {
    LedgerEntry {
        id,
        account_id,
        date: entry_date,
        settlement_date: None,
        sequence,
        entry_type,
        asset_id,
        quantity: None,
        unit_price: None,
        gross_amount: None,
        fees: None,
        tax_withheld: None,
        net_amount: Decimal::ZERO,
        currency: Currency::brl(),
        fx_rate: None,
        counterpart_account_id: None,
        related_entry_id: None,
        external_id: None,
        fingerprint: format!("cov-{id}"),
        source: EntrySource::Manual,
        notes: None,
        created_by: "test".to_string(),
        created_at: "2026-01-01T00:00:00Z".to_string(),
        voided_at: None,
        voided_by: None,
        void_reason: None,
    }
}

// ============================================================================
// money.rs coverage
// ============================================================================

#[test]
fn money_currency_validation_and_helpers() {
    assert_eq!(Currency::new("BRL").unwrap(), Currency::brl());
    assert_eq!(Currency::new(" USD ").unwrap(), Currency::usd());
    assert_eq!(Currency::new("EUR").unwrap(), Currency::eur());
    assert_eq!(Currency::default(), Currency::brl());
    assert!(Currency::brl().is_brl());
    assert!(!Currency::usd().is_brl());
    assert_eq!(format!("{}", Currency::eur()), "EUR");
    assert_eq!(Currency::usd().as_ref(), "USD");

    for invalid in ["", "BR", "BRLX", "brl", "Usd", "B1L", "BRÇ", "R$ "] {
        let err = Currency::new(invalid).unwrap_err();
        assert_eq!(err.code, DomainErrorCode::ValidationFailed);
        assert_eq!(err.field.as_deref(), Some("currency"));
    }
}

#[test]
fn money_arithmetic_conversion_rounding_and_errors() {
    let a = Money::brl(d("100.50"));
    let b = Money::brl(d("25.25"));
    assert_eq!(Money::zero(Currency::brl()), Money::brl(Decimal::ZERO));
    assert_eq!(a.checked_add(&b).unwrap(), Money::brl(d("125.75")));
    assert_eq!(a.checked_sub(&b).unwrap(), Money::brl(d("75.25")));
    assert_eq!(a.checked_mul(d("2")).unwrap(), Money::brl(d("201.00")));
    assert_eq!(a.checked_div(d("2")).unwrap(), Money::brl(d("50.25")));

    // Overflow & underflow checks
    assert_eq!(
        Money::brl(Decimal::MAX)
            .checked_add(&Money::brl(Decimal::ONE))
            .unwrap_err()
            .code,
        DomainErrorCode::ValidationFailed
    );
    assert_eq!(
        Money::brl(Decimal::MIN)
            .checked_sub(&Money::brl(Decimal::ONE))
            .unwrap_err()
            .code,
        DomainErrorCode::ValidationFailed
    );
    assert_eq!(
        Money::brl(Decimal::MAX)
            .checked_mul(d("2"))
            .unwrap_err()
            .code,
        DomainErrorCode::ValidationFailed
    );

    // Division by zero and overflow
    let div_zero = a.checked_div(Decimal::ZERO).unwrap_err();
    assert_eq!(div_zero.code, DomainErrorCode::ValidationFailed);
    assert_eq!(div_zero.field.as_deref(), Some("divisor"));
    assert_eq!(
        Money::brl(Decimal::MAX)
            .checked_div(d("0.1"))
            .unwrap_err()
            .code,
        DomainErrorCode::ValidationFailed
    );

    // Currency conversion
    let usd = Money::usd(d("100.00"));
    let brl = usd
        .convert_to(Currency::brl(), Rate::new(d("5.4321")))
        .unwrap();
    assert_eq!(brl, Money::brl(d("543.21")));
    assert_eq!(
        usd.convert_to(Currency::brl(), Rate::new(Decimal::ZERO))
            .unwrap_err()
            .field
            .as_deref(),
        Some("fx_rate")
    );
    assert_eq!(
        usd.convert_to(Currency::brl(), Rate::new(d("-5.00")))
            .unwrap_err()
            .code,
        DomainErrorCode::ValidationFailed
    );
    assert_eq!(
        Money::usd(Decimal::MAX)
            .convert_to(Currency::brl(), Rate::new(d("2")))
            .unwrap_err()
            .code,
        DomainErrorCode::ValidationFailed
    );

    // rounded_2 (half-to-even)
    assert_eq!(Money::brl(d("10.025")).rounded_2(), Money::brl(d("10.02")));
    assert_eq!(Money::brl(d("10.035")).rounded_2(), Money::brl(d("10.04")));

    // Quantity and Rate helpers
    let q_zero = Quantity::zero();
    let q_pos = Quantity::new(d("3.5"));
    let q_neg = Quantity::new(d("-1.25"));
    assert!(q_zero.is_zero() && !q_zero.is_positive() && !q_zero.is_negative());
    assert!(q_pos.is_positive() && !q_pos.is_zero() && !q_pos.is_negative());
    assert!(q_neg.is_negative() && !q_neg.is_zero() && !q_neg.is_positive());
    assert_eq!(format!("{q_pos}"), "3.5");

    let r = Rate::new(d("0.125"));
    assert_eq!(r.value(), d("0.125"));
    assert_eq!(r.to_percent_2(), d("12.50"));
    assert_eq!(Rate::new(d("0.00025")).to_percent_2(), d("0.02"));
    assert_eq!(Rate::new(d("0.00035")).to_percent_2(), d("0.04"));
    assert_eq!(format!("{r}"), "0.125");
}

#[test]
fn canonical_decimal_and_parse_edge_cases() {
    assert_eq!(canonical_decimal(Decimal::ZERO), "0");
    assert_eq!(canonical_decimal(d("-0.000")), "0");
    assert_eq!(canonical_decimal(d("42.000")), "42");
    assert_eq!(canonical_decimal(d("-0.000100")), "-0.0001");
    assert_eq!(
        canonical_decimal(d("0.000000000000000001")),
        "0.000000000000000001"
    );

    assert_eq!(parse_canonical_decimal("0").unwrap(), Decimal::ZERO);
    assert_eq!(parse_canonical_decimal("-0").unwrap(), Decimal::ZERO);
    assert_eq!(
        parse_canonical_decimal("12345.6789").unwrap(),
        d("12345.6789")
    );

    for bad in [
        "",
        "-",
        " 10",
        "10 ",
        "+10",
        "1e5",
        "1E-3",
        "1,234.56",
        "1_000",
        ".5",
        "5.",
        "12.3.4",
        "abc",
        "99999999999999999999999999999999999999",
    ] {
        let err = parse_canonical_decimal(bad).unwrap_err();
        assert_eq!(err.code, DomainErrorCode::ValidationFailed, "input={bad}");
    }
}

// ============================================================================
// error.rs coverage
// ============================================================================

#[test]
fn domain_error_constructors_and_display() {
    let e1 = DomainError::new(DomainErrorCode::Conflict, "Conflito de estado");
    assert_eq!(e1.code, DomainErrorCode::Conflict);
    assert_eq!(format!("{e1}"), "Conflito de estado");
    assert!(e1.field.is_none() && e1.hint.is_none());

    let e2 = DomainError::duplicate("external_id", "Duplicado", "Revise o extrato");
    assert_eq!(e2.code, DomainErrorCode::Duplicate);
    assert_eq!(e2.field.as_deref(), Some("external_id"));

    let e3 = DomainError::conflict("Versão desatualizada", "Recarregue antes de salvar");
    assert_eq!(e3.code, DomainErrorCode::Conflict);
    assert!(e3.hint.is_some());

    let e4 = DomainError::not_found("Registro não encontrado");
    assert_eq!(e4.code, DomainErrorCode::NotFound);

    let e5 = DomainError::stale_data("Cotação vencida", "Atualize as cotações");
    assert_eq!(e5.code, DomainErrorCode::StaleData);
}

// ============================================================================
// asset.rs coverage — all 22 AssetKind variants
// ============================================================================

#[test]
fn asset_kind_exhaustive_properties_all_22_variants() {
    let all_kinds = [
        (
            AssetKind::Cash,
            "cash",
            ValuationMethod::Declared,
            false,
            false,
            35,
            "caixa",
        ),
        (
            AssetKind::Treasury,
            "treasury",
            ValuationMethod::MarketPrice,
            false,
            false,
            35,
            "renda_fixa",
        ),
        (
            AssetKind::BankBond,
            "bank_bond",
            ValuationMethod::Curve,
            true,
            false,
            35,
            "renda_fixa",
        ),
        (
            AssetKind::ExemptBond,
            "exempt_bond",
            ValuationMethod::Curve,
            true,
            false,
            35,
            "renda_fixa",
        ),
        (
            AssetKind::CorporateBond,
            "corporate_bond",
            ValuationMethod::Curve,
            true,
            false,
            35,
            "renda_fixa",
        ),
        (
            AssetKind::Fund,
            "fund",
            ValuationMethod::FundQuota,
            false,
            false,
            35,
            "fundos",
        ),
        (
            AssetKind::StockBr,
            "stock_br",
            ValuationMethod::MarketPrice,
            false,
            false,
            35,
            "acoes_br",
        ),
        (
            AssetKind::Fii,
            "fii",
            ValuationMethod::MarketPrice,
            false,
            false,
            35,
            "fiis",
        ),
        (
            AssetKind::Fiagro,
            "fiagro",
            ValuationMethod::MarketPrice,
            false,
            false,
            35,
            "fiis",
        ),
        (
            AssetKind::EtfBr,
            "etf_br",
            ValuationMethod::MarketPrice,
            false,
            false,
            35,
            "acoes_br",
        ),
        (
            AssetKind::EtfFixedIncomeBr,
            "etf_fixed_income_br",
            ValuationMethod::MarketPrice,
            false,
            false,
            35,
            "renda_fixa",
        ),
        (
            AssetKind::Bdr,
            "bdr",
            ValuationMethod::MarketPrice,
            false,
            false,
            35,
            "exterior",
        ),
        (
            AssetKind::StockForeign,
            "stock_foreign",
            ValuationMethod::MarketPrice,
            false,
            false,
            35,
            "exterior",
        ),
        (
            AssetKind::EtfForeign,
            "etf_foreign",
            ValuationMethod::MarketPrice,
            false,
            false,
            35,
            "exterior",
        ),
        (
            AssetKind::Reit,
            "reit",
            ValuationMethod::MarketPrice,
            false,
            false,
            35,
            "exterior",
        ),
        (
            AssetKind::Crypto,
            "crypto",
            ValuationMethod::MarketPrice,
            false,
            false,
            35,
            "cripto",
        ),
        (
            AssetKind::Stablecoin,
            "stablecoin",
            ValuationMethod::MarketPrice,
            false,
            false,
            35,
            "caixa_usd",
        ),
        (
            AssetKind::Pension,
            "pension",
            ValuationMethod::Declared,
            false,
            false,
            100,
            "previdencia",
        ),
        (
            AssetKind::Fgts,
            "fgts",
            ValuationMethod::Declared,
            false,
            true,
            100,
            "nao_investivel",
        ),
        (
            AssetKind::TradingBalance,
            "trading_balance",
            ValuationMethod::Declared,
            false,
            false,
            35,
            "trading",
        ),
        (
            AssetKind::RealEstate,
            "real_estate",
            ValuationMethod::Declared,
            false,
            true,
            370,
            "nao_investivel",
        ),
        (
            AssetKind::Vehicle,
            "vehicle",
            ValuationMethod::Declared,
            false,
            true,
            190,
            "nao_investivel",
        ),
    ];
    assert_eq!(all_kinds.len(), 22);

    for (
        kind,
        expected_str,
        expected_method,
        expected_lot,
        expected_excl,
        expected_stale,
        expected_class,
    ) in all_kinds
    {
        assert_eq!(kind.as_str(), expected_str);
        assert_eq!(serde_json::to_value(kind).unwrap(), json!(expected_str));
        assert_eq!(kind.valuation_method(), expected_method);
        assert_eq!(kind.is_fixed_income_lot(), expected_lot);
        assert_eq!(kind.is_excluded_from_investable(), expected_excl);
        assert_eq!(kind.default_staleness_days(), expected_stale);
        let (class_code, class_name) = kind.default_allocation_class();
        assert_eq!(class_code, expected_class);
        assert!(!class_name.is_empty());

        let normal = mk_asset(1, kind, Currency::brl(), false);
        assert_eq!(normal.is_investable(), !expected_excl);
        let reserved = mk_asset(2, kind, Currency::brl(), true);
        assert!(!reserved.is_investable());
    }
}

// ============================================================================
// ledger.rs coverage — all 24 EntryType variants & validation branches
// ============================================================================

#[test]
fn entry_type_all_24_variants_as_str_balance_and_priority() {
    let all_types = [
        (EntryType::OpeningPosition, "opening_position", true),
        (EntryType::Buy, "buy", false),
        (EntryType::Sell, "sell", false),
        (EntryType::Subscription, "subscription", false),
        (EntryType::Redemption, "redemption", false),
        (EntryType::Dividend, "dividend", false),
        (EntryType::Jcp, "jcp", false),
        (EntryType::FundDistribution, "fund_distribution", false),
        (EntryType::Interest, "interest", true),
        (EntryType::Amortization, "amortization", false),
        (EntryType::Reward, "reward", false),
        (EntryType::Split, "split", false),
        (EntryType::ReverseSplit, "reverse_split", false),
        (EntryType::BonusShares, "bonus_shares", false),
        (EntryType::SymbolChange, "symbol_change", false),
        (EntryType::TransferOut, "transfer_out", false),
        (EntryType::TransferIn, "transfer_in", false),
        (EntryType::Deposit, "deposit", true),
        (EntryType::Withdrawal, "withdrawal", true),
        (EntryType::FxConversion, "fx_conversion", false),
        (EntryType::Fee, "fee", true),
        (EntryType::TaxWithheld, "tax_withheld", true),
        (EntryType::ComeCotas, "come_cotas", false),
        (EntryType::Adjustment, "adjustment", false),
    ];
    assert_eq!(all_types.len(), 24);

    for (entry_type, expected_str, expected_balance_ok) in all_types {
        assert_eq!(entry_type.as_str(), expected_str);
        assert_eq!(
            serde_json::to_value(entry_type).unwrap(),
            json!(expected_str)
        );
        assert_eq!(entry_type.allowed_in_balance_account(), expected_balance_ok);
        assert!(assign_sequence_priority(entry_type) >= 10);
    }
}

#[test]
fn validate_entry_all_types_valid_and_invalid_branches() {
    let as_of = date(2026, 12, 7);
    let ledger_acct = mk_account(
        1,
        1,
        "Corretora",
        AccountKind::Brokerage,
        TrackingMode::Ledger,
        Jurisdiction::Br,
        AccountStatus::Active,
    );
    let balance_acct = mk_account(
        2,
        1,
        "Previdência",
        AccountKind::Pension,
        TrackingMode::Balance,
        Jurisdiction::Br,
        AccountStatus::Active,
    );
    let stock = mk_asset(10, AssetKind::StockBr, Currency::brl(), false);
    let fund = mk_asset(11, AssetKind::Fund, Currency::brl(), false);

    // settlement_date < date
    let mut bad_settle = base_new_entry(EntryType::Deposit);
    bad_settle.asset_id = None;
    bad_settle.net_amount = d("100.00");
    bad_settle.settlement_date = Some(date(2026, 6, 14));
    assert_eq!(
        validate_entry(&bad_settle, &ledger_acct, None, as_of)
            .unwrap_err()
            .field
            .as_deref(),
        Some("settlement_date")
    );

    // BRL with non-positive fx_rate
    let mut bad_brl_fx = base_new_entry(EntryType::Deposit);
    bad_brl_fx.asset_id = None;
    bad_brl_fx.net_amount = d("100.00");
    bad_brl_fx.fx_rate = Some(Decimal::ZERO);
    assert_eq!(
        validate_entry(&bad_brl_fx, &ledger_acct, None, as_of)
            .unwrap_err()
            .field
            .as_deref(),
        Some("fx_rate")
    );

    // Non-negative sign rules on non-adjustment types
    for (field, mutate) in [
        (
            "quantity",
            (|e: &mut NewLedgerEntry| e.quantity = Some(d("-1"))) as fn(&mut NewLedgerEntry),
        ),
        ("unit_price", |e| e.unit_price = Some(d("-1"))),
        ("gross_amount", |e| e.gross_amount = Some(d("-1"))),
        ("fees", |e| e.fees = Some(d("-0.50"))),
        ("tax_withheld", |e| e.tax_withheld = Some(d("-0.50"))),
        ("net_amount", |e| e.net_amount = d("-10")),
    ] {
        let mut e = base_new_entry(EntryType::Buy);
        e.quantity = Some(d("10"));
        e.unit_price = Some(d("10"));
        e.gross_amount = Some(d("100"));
        e.net_amount = d("100");
        mutate(&mut e);
        let err = validate_entry(&e, &ledger_acct, Some(&stock), as_of).unwrap_err();
        assert_eq!(err.code, DomainErrorCode::ValidationFailed);
        assert_eq!(err.field.as_deref(), Some(field));
    }

    // Missing asset_id vs unknown asset
    let mut no_asset = base_new_entry(EntryType::Buy);
    no_asset.asset_id = None;
    assert_eq!(
        validate_entry(&no_asset, &ledger_acct, None, as_of)
            .unwrap_err()
            .field
            .as_deref(),
        Some("asset_id")
    );
    let unknown_asset = base_new_entry(EntryType::Buy);
    assert_eq!(
        validate_entry(&unknown_asset, &ledger_acct, None, as_of)
            .unwrap_err()
            .code,
        DomainErrorCode::NotFound
    );

    // OpeningPosition valid & gross mismatch
    let mut op = base_new_entry(EntryType::OpeningPosition);
    op.quantity = Some(d("10"));
    op.unit_price = Some(d("15.00"));
    op.gross_amount = Some(d("150.00"));
    op.net_amount = d("150.00");
    assert!(validate_entry(&op, &ledger_acct, Some(&stock), as_of).is_ok());
    op.gross_amount = Some(d("999.00"));
    assert_eq!(
        validate_entry(&op, &ledger_acct, Some(&stock), as_of)
            .unwrap_err()
            .field
            .as_deref(),
        Some("gross_amount")
    );

    // Buy & Subscription valid + coherence failures
    for ty in [EntryType::Buy, EntryType::Subscription] {
        let mut e = base_new_entry(ty);
        e.quantity = Some(d("10"));
        e.unit_price = Some(d("20.00"));
        e.gross_amount = Some(d("200.00"));
        e.fees = Some(d("1.00"));
        e.net_amount = d("201.00");
        assert!(validate_entry(&e, &ledger_acct, Some(&stock), as_of).is_ok());
        e.net_amount = d("250.00");
        assert_eq!(
            validate_entry(&e, &ledger_acct, Some(&stock), as_of)
                .unwrap_err()
                .field
                .as_deref(),
            Some("net_amount")
        );
    }

    // Sell & Redemption valid + coherence failures
    for ty in [EntryType::Sell, EntryType::Redemption] {
        let mut e = base_new_entry(ty);
        e.quantity = Some(d("10"));
        e.unit_price = Some(d("20.00"));
        e.gross_amount = Some(d("200.00"));
        e.fees = Some(d("1.00"));
        e.tax_withheld = Some(d("2.00"));
        e.net_amount = d("197.00");
        assert!(validate_entry(&e, &ledger_acct, Some(&stock), as_of).is_ok());
        e.net_amount = d("200.00");
        assert_eq!(
            validate_entry(&e, &ledger_acct, Some(&stock), as_of)
                .unwrap_err()
                .field
                .as_deref(),
            Some("net_amount")
        );
    }

    // Dividend, Jcp, FundDistribution, Amortization, Interest
    for ty in [
        EntryType::Dividend,
        EntryType::Jcp,
        EntryType::FundDistribution,
        EntryType::Amortization,
    ] {
        let mut e = base_new_entry(ty);
        e.gross_amount = Some(d("50.00"));
        e.tax_withheld = Some(d("7.50"));
        e.net_amount = d("42.50");
        assert!(validate_entry(&e, &ledger_acct, Some(&stock), as_of).is_ok());
        e.gross_amount = None;
        assert_eq!(
            validate_entry(&e, &ledger_acct, Some(&stock), as_of)
                .unwrap_err()
                .field
                .as_deref(),
            Some("gross_amount")
        );
    }
    let mut interest = base_new_entry(EntryType::Interest);
    interest.asset_id = None;
    interest.gross_amount = Some(d("10.00"));
    interest.net_amount = d("10.00");
    assert!(validate_entry(&interest, &balance_acct, None, as_of).is_ok());

    // Reward: unit_price only, gross_amount only, both, neither
    let mut rew = base_new_entry(EntryType::Reward);
    rew.quantity = Some(d("2"));
    assert_eq!(
        validate_entry(&rew, &ledger_acct, Some(&stock), as_of)
            .unwrap_err()
            .field
            .as_deref(),
        Some("gross_amount")
    );
    rew.unit_price = Some(d("10.00"));
    assert!(validate_entry(&rew, &ledger_acct, Some(&stock), as_of).is_ok());
    rew.gross_amount = Some(d("20.00"));
    assert!(validate_entry(&rew, &ledger_acct, Some(&stock), as_of).is_ok());
    rew.gross_amount = Some(d("99.00"));
    assert_eq!(
        validate_entry(&rew, &ledger_acct, Some(&stock), as_of)
            .unwrap_err()
            .field
            .as_deref(),
        Some("gross_amount")
    );

    // Split, ReverseSplit, BonusShares, SymbolChange
    for ty in [
        EntryType::Split,
        EntryType::ReverseSplit,
        EntryType::SymbolChange,
    ] {
        let mut e = base_new_entry(ty);
        assert_eq!(
            validate_entry(&e, &ledger_acct, Some(&stock), as_of)
                .unwrap_err()
                .field
                .as_deref(),
            Some("quantity")
        );
        e.quantity = Some(d("2"));
        assert!(validate_entry(&e, &ledger_acct, Some(&stock), as_of).is_ok());
    }
    let mut bonus = base_new_entry(EntryType::BonusShares);
    bonus.quantity = Some(d("10"));
    bonus.unit_price = Some(d("5.00"));
    bonus.gross_amount = Some(d("50.00"));
    assert!(validate_entry(&bonus, &ledger_acct, Some(&stock), as_of).is_ok());
    bonus.gross_amount = Some(d("75.00"));
    assert_eq!(
        validate_entry(&bonus, &ledger_acct, Some(&stock), as_of)
            .unwrap_err()
            .field
            .as_deref(),
        Some("gross_amount")
    );

    // TransferOut & TransferIn
    for ty in [EntryType::TransferOut, EntryType::TransferIn] {
        let mut tx = base_new_entry(ty);
        tx.quantity = Some(d("10"));
        assert_eq!(
            validate_entry(&tx, &ledger_acct, Some(&stock), as_of)
                .unwrap_err()
                .field
                .as_deref(),
            Some("counterpart_account_id")
        );
        tx.counterpart_account_id = Some(2);
        assert!(validate_entry(&tx, &ledger_acct, Some(&stock), as_of).is_ok());
    }

    // ComeCotas on Fund succeeds
    let mut cc = base_new_entry(EntryType::ComeCotas);
    cc.asset_id = Some(11);
    cc.quantity = Some(d("3.5"));
    assert!(validate_entry(&cc, &ledger_acct, Some(&fund), as_of).is_ok());

    // Deposit, Withdrawal, Fee, TaxWithheld
    for ty in [
        EntryType::Deposit,
        EntryType::Withdrawal,
        EntryType::Fee,
        EntryType::TaxWithheld,
    ] {
        let mut e = base_new_entry(ty);
        e.asset_id = None;
        assert_eq!(
            validate_entry(&e, &balance_acct, None, as_of)
                .unwrap_err()
                .field
                .as_deref(),
            Some("net_amount")
        );
        e.net_amount = d("25.00");
        assert!(validate_entry(&e, &balance_acct, None, as_of).is_ok());
    }

    // FxConversion
    let mut fx = base_new_entry(EntryType::FxConversion);
    fx.asset_id = None;
    fx.net_amount = d("1000.00");
    assert_eq!(
        validate_entry(&fx, &ledger_acct, None, as_of)
            .unwrap_err()
            .field
            .as_deref(),
        Some("fx_rate")
    );
    fx.fx_rate = Some(d("5.25"));
    assert!(validate_entry(&fx, &ledger_acct, None, as_of).is_ok());
}

// ============================================================================
// position.rs coverage — error paths, cross-jurisdiction transfer, partial symbol change,
// adjustments, FIFO exhaustion, as_of cutoff, cash/income no-op entries
// ============================================================================

#[test]
fn position_reprocess_error_paths_and_edge_cases() {
    let mut accounts = BTreeMap::new();
    accounts.insert(
        1,
        mk_account(
            1,
            1,
            "BR",
            AccountKind::Brokerage,
            TrackingMode::Ledger,
            Jurisdiction::Br,
            AccountStatus::Active,
        ),
    );
    accounts.insert(
        2,
        mk_account(
            2,
            2,
            "US",
            AccountKind::Brokerage,
            TrackingMode::Ledger,
            Jurisdiction::Foreign,
            AccountStatus::Active,
        ),
    );
    let mut assets = BTreeMap::new();
    assets.insert(10, mk_asset(10, AssetKind::StockBr, Currency::brl(), false));
    assets.insert(11, mk_asset(11, AssetKind::StockBr, Currency::brl(), false));
    assets.insert(
        20,
        mk_asset(20, AssetKind::BankBond, Currency::brl(), false),
    );

    // Missing account -> NotFound
    let bad_acct = mk_persisted(1, 999, date(2026, 1, 1), 1, EntryType::Deposit, None);
    assert_eq!(
        reprocess_ledger(&[bad_acct], &accounts, &assets, None)
            .unwrap_err()
            .code,
        DomainErrorCode::NotFound
    );

    // Missing asset on Buy -> NotFound
    let bad_asset = mk_persisted(1, 1, date(2026, 1, 1), 1, EntryType::Buy, Some(999));
    assert_eq!(
        reprocess_ledger(&[bad_asset], &accounts, &assets, None)
            .unwrap_err()
            .code,
        DomainErrorCode::NotFound
    );

    // Foreign currency buy missing fx_rate -> ValidationFailed
    let mut no_fx = mk_persisted(1, 2, date(2026, 1, 1), 1, EntryType::Buy, Some(10));
    no_fx.quantity = Some(d("10"));
    no_fx.unit_price = Some(d("50"));
    no_fx.currency = Currency::usd();
    assert_eq!(
        reprocess_ledger(&[no_fx], &accounts, &assets, None)
            .unwrap_err()
            .field
            .as_deref(),
        Some("fx_rate")
    );

    // Split / ReverseSplit with non-positive factor -> ValidationFailed
    for ty in [EntryType::Split, EntryType::ReverseSplit] {
        let mut e = mk_persisted(1, 1, date(2026, 1, 1), 1, ty, Some(10));
        e.quantity = Some(Decimal::ZERO);
        assert_eq!(
            reprocess_ledger(&[e], &accounts, &assets, None)
                .unwrap_err()
                .code,
            DomainErrorCode::ValidationFailed
        );
    }

    // ComeCotas, TransferOut, SymbolChange, negative Adjustment exceeding position -> InsufficientPosition
    for ty in [
        EntryType::ComeCotas,
        EntryType::TransferOut,
        EntryType::SymbolChange,
    ] {
        let mut e = mk_persisted(1, 1, date(2026, 1, 1), 1, ty, Some(10));
        e.quantity = Some(d("5"));
        assert_eq!(
            reprocess_ledger(&[e], &accounts, &assets, None)
                .unwrap_err()
                .code,
            DomainErrorCode::InsufficientPosition
        );
    }
    let mut neg_adj = mk_persisted(1, 1, date(2026, 1, 1), 1, EntryType::Adjustment, Some(10));
    neg_adj.quantity = Some(d("-5"));
    assert_eq!(
        reprocess_ledger(&[neg_adj], &accounts, &assets, None)
            .unwrap_err()
            .code,
        DomainErrorCode::InsufficientPosition
    );

    // Cross-jurisdiction transfer (BR -> Foreign) carries proportional cost basis
    let mut buy_br = mk_persisted(1, 1, date(2026, 1, 1), 1, EntryType::Buy, Some(10));
    buy_br.quantity = Some(d("100"));
    buy_br.unit_price = Some(d("20.00"));
    buy_br.gross_amount = Some(d("2000.00"));
    let mut tx_out = mk_persisted(2, 1, date(2026, 2, 1), 1, EntryType::TransferOut, Some(10));
    tx_out.quantity = Some(d("40"));
    tx_out.counterpart_account_id = Some(2);
    let mut tx_in = mk_persisted(3, 2, date(2026, 2, 1), 1, EntryType::TransferIn, Some(10));
    tx_in.quantity = Some(d("40"));
    tx_in.counterpart_account_id = Some(1);
    tx_in.related_entry_id = Some(2);

    let cross =
        reprocess_ledger(&[buy_br.clone(), tx_out, tx_in], &accounts, &assets, None).unwrap();
    let h_br = cross.holding(10, Jurisdiction::Br).unwrap();
    let h_for = cross.holding(10, Jurisdiction::Foreign).unwrap();
    assert_eq!(h_br.quantity, Quantity::new(d("60")));
    assert_eq!(h_br.total_cost, d("1200.00"));
    assert_eq!(h_for.quantity, Quantity::new(d("40")));
    assert_eq!(h_for.total_cost, d("800.00"));

    // Positive & negative adjustment + zeroing out via adjustment + cash/income no-ops + as_of cutoff
    let mut pos_adj = mk_persisted(2, 1, date(2026, 2, 1), 1, EntryType::Adjustment, Some(10));
    pos_adj.quantity = Some(d("10"));
    pos_adj.gross_amount = Some(d("200.00"));
    let mut div = mk_persisted(3, 1, date(2026, 2, 15), 1, EntryType::Dividend, Some(10));
    div.gross_amount = Some(d("50.00"));
    div.net_amount = d("50.00");
    let mut zero_adj = mk_persisted(4, 1, date(2026, 3, 1), 1, EntryType::Adjustment, Some(10));
    zero_adj.quantity = Some(d("-110"));

    let mid = reprocess_ledger(
        &[
            buy_br.clone(),
            pos_adj.clone(),
            div.clone(),
            zero_adj.clone(),
        ],
        &accounts,
        &assets,
        Some(date(2026, 2, 20)),
    )
    .unwrap();
    assert_eq!(
        mid.holding(10, Jurisdiction::Br).unwrap().quantity,
        Quantity::new(d("110"))
    );
    assert_eq!(
        mid.holding(10, Jurisdiction::Br).unwrap().total_cost,
        d("2200.00")
    );

    let end =
        reprocess_ledger(&[buy_br, pos_adj, div, zero_adj], &accounts, &assets, None).unwrap();
    assert_eq!(
        end.holding(10, Jurisdiction::Br).unwrap().quantity,
        Quantity::zero()
    );
    assert_eq!(
        end.holding(10, Jurisdiction::Br).unwrap().total_cost,
        Decimal::ZERO
    );
    assert!(end.realized_gain(999).is_none());
    assert!(end.position(999, 999).is_none());

    // Fixed-income FIFO full lot exhaustion
    let mut cdb1 = mk_persisted(10, 1, date(2025, 1, 1), 1, EntryType::Buy, Some(20));
    cdb1.quantity = Some(d("500"));
    cdb1.unit_price = Some(d("1.00"));
    cdb1.gross_amount = Some(d("500.00"));
    let mut cdb2 = mk_persisted(11, 1, date(2025, 6, 1), 1, EntryType::Buy, Some(20));
    cdb2.quantity = Some(d("500"));
    cdb2.unit_price = Some(d("1.00"));
    cdb2.gross_amount = Some(d("500.00"));
    let mut redeem_all = mk_persisted(12, 1, date(2026, 1, 1), 1, EntryType::Redemption, Some(20));
    redeem_all.quantity = Some(d("1000"));
    redeem_all.unit_price = Some(d("1.10"));
    redeem_all.gross_amount = Some(d("1100.00"));

    let fifo_done = reprocess_ledger(&[cdb1, cdb2, redeem_all], &accounts, &assets, None).unwrap();
    assert!(
        fifo_done
            .lots_for(1, 20)
            .iter()
            .all(|l| l.remaining_quantity.is_zero())
    );
    assert_eq!(
        fifo_done.holding(20, Jurisdiction::Br).unwrap().total_cost,
        Decimal::ZERO
    );
    assert_eq!(fifo_done.realized_gain(12).unwrap().amount, d("100.00"));
}

// ============================================================================
// quality.rs coverage
// ============================================================================

#[test]
fn quality_block_record_date_and_merge_deduplication() {
    let as_of = date(2026, 12, 7);
    let mut q1 = QualityBlock::empty(as_of);
    assert!(q1.oldest_data.is_none());

    q1.record_data_date(date(2026, 12, 5));
    assert_eq!(q1.oldest_data, Some(date(2026, 12, 5)));
    q1.record_data_date(date(2026, 12, 6)); // newer must NOT overwrite older
    assert_eq!(q1.oldest_data, Some(date(2026, 12, 5)));
    q1.record_data_date(date(2026, 11, 20)); // older replaces
    assert_eq!(q1.oldest_data, Some(date(2026, 11, 20)));

    let issue_a = QualityIssue {
        account_id: 1,
        account_name: "Conta A".to_string(),
        asset_id: Some(10),
        asset_name: Some("EXEM3".to_string()),
        last_date: Some(date(2026, 10, 1)),
        age_days: Some(67),
        threshold_days: Some(35),
        reason: "Valor antigo".to_string(),
    };
    let issue_b = QualityIssue {
        account_id: 2,
        account_name: "Conta B".to_string(),
        asset_id: None,
        asset_name: None,
        last_date: None,
        age_days: None,
        threshold_days: None,
        reason: "Sem valor".to_string(),
    };

    q1.stale.push(issue_a.clone());
    q1.missing.push(issue_b.clone());

    let mut q2 = QualityBlock::empty(as_of);
    q2.record_data_date(date(2026, 10, 15));
    q2.stale.push(issue_a); // duplicate
    q2.incomplete_history.push(issue_b);

    q1.merge(&q2);
    assert_eq!(q1.oldest_data, Some(date(2026, 10, 15)));
    assert_eq!(q1.stale.len(), 1);
    assert_eq!(q1.missing.len(), 1);
    assert_eq!(q1.incomplete_history.len(), 1);
}

// ============================================================================
// valuation.rs & networth.rs additional branches
// ============================================================================

#[test]
fn valuation_declared_only_cash_missing_fx_holdings_and_stale_networth() {
    let as_of = date(2026, 12, 7);
    let mut institutions = BTreeMap::new();
    institutions.insert(
        1,
        Institution {
            id: 1,
            name: "Banco Teste".to_string(),
            kind: InstitutionKind::Bank,
            country: "BR".to_string(),
            created_at: "2026-01-01T00:00:00Z".to_string(),
        },
    );

    let mut accounts = BTreeMap::new();
    accounts.insert(
        1,
        mk_account(
            1,
            1,
            "Banco Ativo",
            AccountKind::Bank,
            TrackingMode::Balance,
            Jurisdiction::Br,
            AccountStatus::Active,
        ),
    );
    accounts.insert(
        2,
        mk_account(
            2,
            1,
            "FGTS Vazio",
            AccountKind::Fgts,
            TrackingMode::Balance,
            Jurisdiction::Br,
            AccountStatus::Active,
        ),
    );
    accounts.insert(
        3,
        mk_account(
            3,
            1,
            "Conta Encerrada",
            AccountKind::Bank,
            TrackingMode::Balance,
            Jurisdiction::Br,
            AccountStatus::Closed,
        ),
    );

    let mut assets = BTreeMap::new();
    assets.insert(1, mk_asset(1, AssetKind::Cash, Currency::brl(), false));
    assets.insert(
        2,
        mk_asset(2, AssetKind::StockForeign, Currency::usd(), false),
    );

    let positions = vec![Position {
        account_id: 1,
        asset_id: 2,
        quantity: Quantity::new(d("10")),
    }];
    let holdings = vec![Holding {
        asset_id: 2,
        jurisdiction: Jurisdiction::Br,
        quantity: Quantity::new(d("10")),
        total_cost: d("1000.00"),
        avg_price: d("100.00"),
        currency: Currency::usd(),
        total_cost_brl: d("5000.00"),
        avg_price_brl: d("500.00"),
    }];

    // Cash asset 1 has NO ledger position, only a stale declared valuation (40 days old > 35)
    // StockForeign asset 2 has a USD valuation with NO fx_rate -> treated as Missing
    let valuations = vec![
        Valuation {
            id: 1,
            account_id: 1,
            asset_id: 1,
            date: date(2026, 10, 28),
            amount: d("1000.00"),
            currency: Currency::brl(),
            fx_rate: None,
            source: ValuationSource::Statement,
            notes: None,
            created_by: "test".to_string(),
            created_at: "2026-10-28T00:00:00Z".to_string(),
            voided_at: None,
        },
        Valuation {
            id: 2,
            account_id: 1,
            asset_id: 1,
            date: date(2026, 10, 28),
            amount: d("2500.00"), // higher id on same date wins
            currency: Currency::brl(),
            fx_rate: None,
            source: ValuationSource::Statement,
            notes: None,
            created_by: "test".to_string(),
            created_at: "2026-10-28T01:00:00Z".to_string(),
            voided_at: None,
        },
        Valuation {
            id: 3,
            account_id: 1,
            asset_id: 2,
            date: date(2026, 12, 6),
            amount: d("1200.00"),
            currency: Currency::usd(),
            fx_rate: None, // missing fx -> Missing
            source: ValuationSource::Manual,
            notes: None,
            created_by: "test".to_string(),
            created_at: "2026-12-06T00:00:00Z".to_string(),
            voided_at: None,
        },
    ];

    let evals = evaluate_positions(
        &positions,
        &holdings,
        &valuations,
        &accounts,
        &assets,
        as_of,
    );
    assert_eq!(evals.len(), 2);

    let cash_ev = evals.iter().find(|e| e.asset_id == 1).unwrap();
    assert_eq!(cash_ev.value_brl, Some(d("2500.00")));
    assert_eq!(cash_ev.freshness, FreshnessStatus::Stale);

    let usd_ev = evals.iter().find(|e| e.asset_id == 2).unwrap();
    assert_eq!(usd_ev.freshness, FreshnessStatus::Missing);
    assert_eq!(usd_ev.total_cost_brl, Some(d("5000.00")));

    // Compute networth with Scope::Investable & GroupBy::Account
    let nw = compute_networth(
        &evals,
        &accounts,
        &institutions,
        &assets,
        as_of,
        GroupBy::Account,
        Scope::Investable,
    );
    assert_eq!(nw.net_worth.value.amount, round_output_2(d("2500.00")));
    assert_eq!(nw.investable.value.amount, d("2500.00"));
    assert_eq!(nw.net_worth.quality.stale.len(), 1);
    assert_eq!(nw.investable.quality.stale.len(), 1);
    // Only account 1 appears in Investable Account groups (FGTS #2 is non-investable, Closed #3 omitted)
    assert_eq!(nw.groups.len(), 1);
    assert_eq!(nw.groups[0].id, "1");
    assert_eq!(nw.groups[0].quality.stale.len(), 1);
}
