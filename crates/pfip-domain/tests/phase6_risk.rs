//! Phase 6 hand-checked risk cases (`docs/roadmap/especificacoes/fase-6-risco-e-projecoes.md`).
//!
//! Every expected number below was computed by hand (40-digit decimal arithmetic) before the
//! code existed: attributes per kind, exposure, concentration, FGC, liquidity, stress and the
//! historical measures.

use std::collections::BTreeMap;

use jiff::civil::Date;
use pfip_domain::account::{Account, AccountKind, AccountStatus, Jurisdiction, TrackingMode};
use pfip_domain::alert::{
    AlertKind, AlertSeverity, AlertSubjectKind, concentration_conditions, fgc_conditions,
    reserve_condition, sharp_drop_condition,
};
use pfip_domain::allocation::{BandType, PolicyTargetInput};
use pfip_domain::asset::{Asset, AssetKind, AssetStatus, ValuationMethod};
use pfip_domain::institution::{Institution, InstitutionKind};
use pfip_domain::money::{Currency, round_output_2};
use pfip_domain::networth::Scope;
use pfip_domain::performance::TwrPoint;
use pfip_domain::risk::{
    COUNTRY_FOREIGN_UNSPECIFIED, COUNTRY_NONE, CURRENCY_CRYPTO, ExposureDimension, Indexer,
    LiquidityBand, ReserveStatus, RiskAttributes, RiskLimits, RiskOverrides, RiskPosition,
    StressFactor, compute_concentration, compute_exposure, compute_fgc, compute_liquidity,
    derive_risk_attributes, parse_risk_overrides,
};
use pfip_domain::risk_history::{compute_risk_history, period_return_pct};
use pfip_domain::rules::fgc::fgc_rules_for;
use pfip_domain::stress::{Shocks, StressInput, run_stress};
use rust_decimal::Decimal;
use serde_json::{Value, json};

fn d(s: &str) -> Decimal {
    Decimal::from_str_exact(s).expect("decimal")
}

fn date(y: i16, m: i8, day: i8) -> Date {
    Date::new(y, m, day).expect("date")
}

fn institution(id: i64, name: &str, kind: InstitutionKind, country: &str) -> Institution {
    Institution {
        id,
        name: name.to_string(),
        kind,
        country: country.to_string(),
        created_at: "2026-01-01T00:00:00Z".to_string(),
    }
}

fn account(id: i64, institution_id: i64, jurisdiction: Jurisdiction) -> Account {
    Account {
        id,
        institution_id,
        name: format!("Conta {id}"),
        kind: AccountKind::Brokerage,
        tracking_mode: TrackingMode::Ledger,
        jurisdiction,
        currency: Currency::brl(),
        status: AccountStatus::Active,
        history_complete_since: None,
        synthetic_asset_id: None,
        external_refs: json!({}),
        notes: None,
        created_at: "2026-01-01T00:00:00Z".to_string(),
        updated_at: "2026-01-01T00:00:00Z".to_string(),
    }
}

fn asset(
    id: i64,
    kind: AssetKind,
    symbol: Option<&str>,
    name: &str,
    currency: Currency,
    terms: Value,
) -> Asset {
    Asset {
        id,
        kind,
        symbol: symbol.map(str::to_string),
        name: name.to_string(),
        currency,
        identifiers: json!({}),
        terms,
        reserved: false,
        price_source: None,
        status: AssetStatus::Active,
        created_at: "2026-01-01T00:00:00Z".to_string(),
        updated_at: "2026-01-01T00:00:00Z".to_string(),
    }
}

fn bank() -> Institution {
    institution(1, "Banco Exemplo", InstitutionKind::Bank, "BR")
}

fn broker() -> Institution {
    institution(2, "Corretora Exemplo", InstitutionKind::Broker, "BR")
}

fn foreign_broker() -> Institution {
    institution(3, "Broker Exterior", InstitutionKind::Broker, "US")
}

fn attrs_of(a: &Asset, inst: &Institution) -> RiskAttributes {
    let acc = account(10, inst.id, Jurisdiction::Br);
    derive_risk_attributes(a, &acc, Some(inst), &RiskOverrides::default())
}

fn brl(id: i64, kind: AssetKind, symbol: Option<&str>, name: &str, terms: Value) -> Asset {
    asset(id, kind, symbol, name, Currency::brl(), terms)
}

// ---------------------------------------------------------------------------
// 2.1 Attributes per kind
// ---------------------------------------------------------------------------

#[test]
fn attributes_follow_the_kind_rules() {
    let cash = attrs_of(&brl(1, AssetKind::Cash, None, "Saldo", json!({})), &bank());
    assert_eq!(cash.exposure_currency, "BRL");
    assert_eq!(cash.country, "BR");
    assert_eq!(cash.issuer.as_deref(), Some("Banco Exemplo"));
    assert_eq!(cash.indexer, Indexer::PostFixed);
    assert_eq!(cash.liquidity, LiquidityBand::Immediate);
    assert!(cash.fgc_covered, "cash at a bank is a demand deposit");
    assert_eq!(cash.stress_factor, None);

    let cash_usd = attrs_of(
        &asset(
            2,
            AssetKind::Cash,
            None,
            "Saldo em dólar",
            Currency::usd(),
            json!({}),
        ),
        &foreign_broker(),
    );
    assert_eq!(cash_usd.exposure_currency, "USD");
    assert_eq!(cash_usd.country, "US");
    assert_eq!(cash_usd.indexer, Indexer::Fx);
    assert!(
        !cash_usd.fgc_covered,
        "a broker balance is not a bank deposit"
    );

    let pre = attrs_of(
        &brl(
            3,
            AssetKind::Treasury,
            Some("Tesouro Prefixado 2029"),
            "Tesouro Prefixado 2029",
            json!({"maturity_date": "2029-01-01"}),
        ),
        &broker(),
    );
    assert_eq!(pre.issuer.as_deref(), Some("Tesouro Nacional"));
    assert_eq!(pre.indexer, Indexer::PreFixed);
    assert_eq!(pre.liquidity, LiquidityBand::Days);
    assert!(!pre.fgc_covered);
    assert_eq!(pre.stress_factor, Some(StressFactor::InterestRate));

    let selic = attrs_of(
        &brl(
            4,
            AssetKind::Treasury,
            None,
            "Tesouro Selic 2029",
            json!({}),
        ),
        &broker(),
    );
    assert_eq!(selic.indexer, Indexer::PostFixed);
    assert_eq!(
        selic.stress_factor, None,
        "Selic is post-fixed: no rate shock"
    );

    let ipca = attrs_of(
        &brl(
            5,
            AssetKind::Treasury,
            None,
            "Tesouro IPCA+ 2035",
            json!({}),
        ),
        &broker(),
    );
    assert_eq!(ipca.indexer, Indexer::Inflation);
    assert_eq!(ipca.stress_factor, Some(StressFactor::InterestRate));

    let cdb = attrs_of(
        &brl(
            6,
            AssetKind::BankBond,
            None,
            "CDB Banco Alfa",
            json!({"issuer": "Banco Alfa", "indexer": "CDI", "rate": "1.10", "maturity_date": "2027-06-15"}),
        ),
        &broker(),
    );
    assert_eq!(cdb.issuer.as_deref(), Some("Banco Alfa"));
    assert_eq!(cdb.issuer_group.as_deref(), Some("Banco Alfa"));
    assert_eq!(cdb.indexer, Indexer::PostFixed);
    assert_eq!(cdb.liquidity, LiquidityBand::AtMaturity);
    assert!(cdb.fgc_covered);
    assert!(cdb.incomplete.is_empty());

    let daily = attrs_of(
        &brl(
            7,
            AssetKind::BankBond,
            None,
            "CDB liquidez diária",
            json!({"issuer": "Banco Alfa", "indexer": "CDI", "daily_liquidity": true}),
        ),
        &broker(),
    );
    assert_eq!(daily.liquidity, LiquidityBand::Immediate);

    let lci = attrs_of(
        &brl(
            8,
            AssetKind::ExemptBond,
            None,
            "LCI Banco Beta",
            json!({"issuer": "Banco Beta", "indexer": "IPCA_PLUS", "product": "lci"}),
        ),
        &broker(),
    );
    assert!(lci.fgc_covered);
    assert_eq!(lci.indexer, Indexer::Inflation);

    let cri = attrs_of(
        &brl(
            9,
            AssetKind::ExemptBond,
            None,
            "CRI Securitizadora",
            json!({"issuer": "Securitizadora", "indexer": "PRE", "product": "cri"}),
        ),
        &broker(),
    );
    assert!(!cri.fgc_covered);
    assert_eq!(cri.indexer, Indexer::PreFixed);

    let no_product = attrs_of(
        &brl(
            10,
            AssetKind::ExemptBond,
            None,
            "LCA sem produto",
            json!({"issuer": "Banco Beta", "indexer": "CDI"}),
        ),
        &broker(),
    );
    assert!(
        !no_product.fgc_covered,
        "an exempt bond without product is not assumed covered"
    );
    assert_eq!(no_product.incomplete, vec!["product".to_string()]);

    let no_issuer = attrs_of(
        &brl(
            11,
            AssetKind::BankBond,
            None,
            "CDB sem emissor",
            json!({"indexer": "PRE"}),
        ),
        &broker(),
    );
    assert_eq!(no_issuer.issuer, None);
    assert_eq!(no_issuer.incomplete, vec!["issuer".to_string()]);

    let stock = attrs_of(
        &brl(12, AssetKind::StockBr, Some("PETR4"), "Petro PN", json!({})),
        &broker(),
    );
    assert_eq!(stock.issuer.as_deref(), Some("PETR"));
    assert_eq!(stock.indexer, Indexer::Equity);
    assert_eq!(stock.stress_factor, Some(StressFactor::EquityBr));
    assert_eq!(stock.country, "BR");

    let fii = attrs_of(
        &brl(
            13,
            AssetKind::Fii,
            Some("ABCD11"),
            "Fundo Imobiliário Exemplo",
            json!({}),
        ),
        &broker(),
    );
    assert_eq!(fii.issuer.as_deref(), Some("Fundo Imobiliário Exemplo"));
    assert_eq!(fii.stress_factor, Some(StressFactor::RealEstateFunds));

    let bdr = attrs_of(
        &brl(14, AssetKind::Bdr, Some("ABCD34"), "BDR Exemplo", json!({})),
        &broker(),
    );
    assert_eq!(bdr.exposure_currency, "USD");
    assert_eq!(bdr.country, COUNTRY_FOREIGN_UNSPECIFIED);
    assert_eq!(bdr.stress_factor, Some(StressFactor::EquityForeign));

    let foreign = attrs_of(
        &asset(
            15,
            AssetKind::StockForeign,
            Some("ABC"),
            "Empresa Exemplo",
            Currency::usd(),
            json!({}),
        ),
        &foreign_broker(),
    );
    assert_eq!(foreign.exposure_currency, "USD");
    assert_eq!(foreign.country, COUNTRY_FOREIGN_UNSPECIFIED);

    let crypto = attrs_of(
        &asset(
            16,
            AssetKind::Crypto,
            Some("BTC"),
            "Bitcoin",
            Currency::usd(),
            json!({}),
        ),
        &broker(),
    );
    assert_eq!(crypto.exposure_currency, CURRENCY_CRYPTO);
    assert_eq!(crypto.country, COUNTRY_NONE);
    assert_eq!(crypto.issuer, None);
    assert_eq!(crypto.indexer, Indexer::Crypto);
    assert_eq!(crypto.stress_factor, Some(StressFactor::Crypto));

    let stable = attrs_of(
        &asset(
            17,
            AssetKind::Stablecoin,
            Some("USDX"),
            "Dólar digital",
            Currency::usd(),
            json!({}),
        ),
        &broker(),
    );
    assert_eq!(stable.exposure_currency, "USD");
    assert_eq!(stable.country, COUNTRY_NONE);
    assert_eq!(stable.issuer.as_deref(), Some("Dólar digital"));
    assert_eq!(stable.indexer, Indexer::Fx);

    let fund = attrs_of(
        &brl(18, AssetKind::Fund, None, "Fundo Exemplo", json!({})),
        &broker(),
    );
    assert_eq!(fund.indexer, Indexer::Other);
    assert_eq!(fund.liquidity, LiquidityBand::Month);

    let pension = attrs_of(
        &brl(19, AssetKind::Pension, None, "Plano Exemplo", json!({})),
        &bank(),
    );
    assert_eq!(pension.liquidity, LiquidityBand::Restricted);
    assert_eq!(pension.issuer.as_deref(), Some("Banco Exemplo"));
    assert!(!pension.fgc_covered);

    let fgts = attrs_of(&brl(20, AssetKind::Fgts, None, "FGTS", json!({})), &bank());
    assert_eq!(fgts.liquidity, LiquidityBand::Restricted);

    let house = attrs_of(
        &brl(21, AssetKind::RealEstate, None, "Apartamento", json!({})),
        &bank(),
    );
    assert_eq!(house.indexer, Indexer::Goods);
    assert_eq!(house.liquidity, LiquidityBand::Illiquid);
    assert_eq!(house.stress_factor, Some(StressFactor::Property));
    assert_eq!(house.issuer, None);

    let car = attrs_of(
        &brl(22, AssetKind::Vehicle, None, "Carro", json!({})),
        &bank(),
    );
    assert_eq!(car.liquidity, LiquidityBand::Illiquid);
    assert_eq!(car.stress_factor, None);
}

#[test]
fn overrides_replace_the_kind_rules_and_are_marked() {
    let a = asset(
        30,
        AssetKind::StockForeign,
        Some("XYZ"),
        "Empresa Exemplo Inc",
        Currency::usd(),
        json!({}),
    );
    let acc = account(10, 3, Jurisdiction::Foreign);
    let ov =
        parse_risk_overrides(&json!({"country": "us", "issuer": "Empresa Exemplo Inc"})).unwrap();
    let attrs = derive_risk_attributes(&a, &acc, Some(&foreign_broker()), &ov);
    assert_eq!(attrs.country, "US");
    assert_eq!(attrs.issuer.as_deref(), Some("Empresa Exemplo Inc"));
    assert!(attrs.adjusted.contains("country"));
    assert!(attrs.adjusted.contains("issuer"));
    assert!(!attrs.adjusted.contains("liquidity"));

    let etf = brl(
        31,
        AssetKind::EtfBr,
        Some("IVVX11"),
        "ETF de índice estrangeiro",
        json!({}),
    );
    let ov = parse_risk_overrides(
        &json!({"exposure_currency": "USD", "stress_factor": "equity_foreign"}),
    )
    .unwrap();
    let attrs = derive_risk_attributes(&etf, &acc, Some(&broker()), &ov);
    assert_eq!(attrs.exposure_currency, "USD");
    assert_eq!(attrs.stress_factor, Some(StressFactor::EquityForeign));

    let ov = parse_risk_overrides(
        &json!({"stress_factor": "none", "fgc_covered": true, "issuer_group": "Grupo Delta"}),
    )
    .unwrap();
    let attrs = derive_risk_attributes(&etf, &acc, Some(&broker()), &ov);
    assert_eq!(attrs.stress_factor, None);
    assert!(attrs.fgc_covered);
    assert_eq!(attrs.issuer_group.as_deref(), Some("Grupo Delta"));

    assert!(parse_risk_overrides(&json!({"country": "Brasil"})).is_err());
    assert!(parse_risk_overrides(&json!({"exposure_currency": "dolar"})).is_err());
    assert!(parse_risk_overrides(&json!({"liquidity": "weekly"})).is_err());
    assert!(parse_risk_overrides(&json!({"stress_factor": "gold"})).is_err());
    assert!(parse_risk_overrides(&json!({"issuer": "  "})).is_err());
    assert!(parse_risk_overrides(&json!({"colour": "blue"})).is_err());
    assert!(parse_risk_overrides(&json!("text")).is_err());
    assert_eq!(
        parse_risk_overrides(&json!({})).unwrap(),
        RiskOverrides::default()
    );
    assert_eq!(
        parse_risk_overrides(&Value::Null).unwrap(),
        RiskOverrides::default()
    );
}

// ---------------------------------------------------------------------------
// Positions for 2.2 to 2.5
// ---------------------------------------------------------------------------

struct Pos {
    account_id: i64,
    asset: Asset,
    inst: Institution,
    value: Option<&'static str>,
    investable: bool,
    class: (&'static str, &'static str, i64),
    overrides: Value,
}

fn pos(
    account_id: i64,
    asset: Asset,
    inst: Institution,
    value: &'static str,
    class: (&'static str, &'static str, i64),
) -> Pos {
    Pos {
        account_id,
        asset,
        inst,
        value: Some(value),
        investable: true,
        class,
        overrides: json!({}),
    }
}

fn build(items: Vec<Pos>) -> Vec<RiskPosition> {
    items
        .into_iter()
        .map(|p| {
            let acc = account(p.account_id, p.inst.id, Jurisdiction::Br);
            let ov = parse_risk_overrides(&p.overrides).unwrap();
            let attrs = derive_risk_attributes(&p.asset, &acc, Some(&p.inst), &ov);
            let maturity = p
                .asset
                .terms
                .get("maturity_date")
                .and_then(Value::as_str)
                .map(|s| s.parse::<Date>().unwrap());
            let method: ValuationMethod = p.asset.kind.valuation_method();
            RiskPosition {
                account_id: p.account_id,
                asset_id: p.asset.id,
                asset_name: p.asset.name.clone(),
                asset_kind: p.asset.kind,
                institution_id: Some(p.inst.id),
                institution_name: Some(p.inst.name.clone()),
                class_id: p.class.2,
                class_code: p.class.0.to_string(),
                class_name: p.class.1.to_string(),
                investable: p.investable,
                value_brl: p.value.map(d),
                method,
                maturity_date: maturity,
                attrs,
            }
        })
        .collect()
}

const ACOES: (&str, &str, i64) = ("acoes_br", "Ações Brasil", 1);
const EXTERIOR: (&str, &str, i64) = ("exterior", "Exterior", 2);
const RENDA_FIXA: (&str, &str, i64) = ("renda_fixa", "Renda fixa", 3);
const CAIXA: (&str, &str, i64) = ("caixa", "Caixa", 4);
const CRIPTO: (&str, &str, i64) = ("cripto", "Cripto", 5);
const BENS: (&str, &str, i64) = ("bens", "Fora da carteira investível", 6);

// ---------------------------------------------------------------------------
// 2.2 Exposure
// ---------------------------------------------------------------------------

#[test]
fn exposure_by_currency_sums_to_the_total_and_sorts_by_value() {
    let mut reserved = pos(
        1,
        brl(5, AssetKind::Cash, None, "Reserva", json!({})),
        bank(),
        "400.00",
        CAIXA,
    );
    reserved.investable = false;
    let mut unvalued = pos(
        1,
        brl(
            6,
            AssetKind::StockBr,
            Some("WXYZ3"),
            "Sem cotação",
            json!({}),
        ),
        broker(),
        "0",
        ACOES,
    );
    unvalued.value = None;
    let positions = build(vec![
        pos(
            1,
            brl(1, AssetKind::Cash, None, "Saldo", json!({})),
            bank(),
            "1000.00",
            CAIXA,
        ),
        pos(
            2,
            asset(
                2,
                AssetKind::StockForeign,
                Some("ABC"),
                "Empresa Exemplo",
                Currency::usd(),
                json!({}),
            ),
            foreign_broker(),
            "3000.00",
            EXTERIOR,
        ),
        pos(
            1,
            asset(
                3,
                AssetKind::Crypto,
                Some("BTC"),
                "Bitcoin",
                Currency::usd(),
                json!({}),
            ),
            broker(),
            "500.00",
            CRIPTO,
        ),
        pos(
            1,
            brl(4, AssetKind::StockBr, Some("PETR4"), "Petro PN", json!({})),
            broker(),
            "1500.00",
            ACOES,
        ),
        reserved,
        unvalued,
    ]);

    let total = compute_exposure(&positions, ExposureDimension::Currency, Scope::Total);
    assert_eq!(total.total, d("6400.00"));
    assert_eq!(total.unvalued, 1);
    let keys: Vec<&str> = total.items.iter().map(|i| i.key.as_str()).collect();
    assert_eq!(keys, vec!["USD", "BRL", "crypto"]);
    assert_eq!(total.items[0].value_brl, d("3000.00"));
    assert_eq!(total.items[1].value_brl, d("2900.00"));
    let sum: Decimal = total.items.iter().map(|i| i.value_brl).sum();
    assert_eq!(sum, total.total);

    let inv = compute_exposure(&positions, ExposureDimension::Currency, Scope::Investable);
    assert_eq!(inv.total, d("6000.00"));
    assert_eq!(round_output_2(inv.items[0].share_pct), d("50.00"));
    assert_eq!(round_output_2(inv.items[1].share_pct), d("41.67"));
    assert_eq!(round_output_2(inv.items[2].share_pct), d("8.33"));
    assert_eq!(inv.items[1].label, "Real");
    assert_eq!(inv.items[2].label, "Cripto");

    let by_country = compute_exposure(&positions, ExposureDimension::Country, Scope::Investable);
    let labels: Vec<&str> = by_country.items.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(
        labels,
        vec!["Exterior, país não informado", "Brasil", "Sem país"]
    );

    let by_liquidity =
        compute_exposure(&positions, ExposureDimension::Liquidity, Scope::Investable);
    assert_eq!(by_liquidity.items[0].key, "days");
    assert_eq!(by_liquidity.items[0].value_brl, d("5000.00"));

    for dimension in ExposureDimension::ALL {
        let e = compute_exposure(&positions, dimension, Scope::Total);
        let sum: Decimal = e.items.iter().map(|i| i.value_brl).sum();
        assert_eq!(sum, e.total, "{dimension:?} categories sum to the total");
    }
}

// ---------------------------------------------------------------------------
// 2.3 Concentration and policy limits
// ---------------------------------------------------------------------------

fn concentration_positions() -> Vec<RiskPosition> {
    let alfa = |id: i64, name: &str, issuer: &str| {
        brl(
            id,
            AssetKind::BankBond,
            None,
            name,
            json!({"issuer": issuer, "indexer": "CDI"}),
        )
    };
    let stock = |id: i64, symbol: &str, name: &str| {
        brl(id, AssetKind::StockBr, Some(symbol), name, json!({}))
    };
    build(vec![
        pos(
            1,
            alfa(1, "CDB A", "Banco Alfa"),
            broker(),
            "3000.00",
            RENDA_FIXA,
        ),
        pos(
            2,
            alfa(1, "CDB A", "Banco Alfa"),
            bank(),
            "2000.00",
            RENDA_FIXA,
        ),
        pos(
            1,
            alfa(2, "CDB B", "banco ALFA "),
            broker(),
            "3000.00",
            RENDA_FIXA,
        ),
        pos(1, stock(3, "PETR4", "Petro PN"), broker(), "1000.00", ACOES),
        pos(1, stock(4, "VALE3", "Vale ON"), broker(), "500.00", ACOES),
        pos(1, stock(5, "ITUB4", "Banco PN"), broker(), "300.00", ACOES),
        pos(
            1,
            stock(6, "BBAS3", "Outro Banco ON"),
            broker(),
            "200.00",
            ACOES,
        ),
    ])
}

#[test]
fn concentration_top_positions_index_and_limits() {
    let positions = concentration_positions();
    let limits = RiskLimits::parse(
        &json!({"max_asset_pct": "30", "max_issuer_pct": "50", "max_institution_pct": "90"}),
    )
    .unwrap();
    let c = compute_concentration(&positions, 10, Some(&limits));

    assert_eq!(c.investable_total, d("10000.00"));
    let shares: Vec<Decimal> = c.top_positions.iter().map(|p| p.share_pct).collect();
    assert_eq!(
        shares,
        vec![d("50"), d("30"), d("10"), d("5"), d("3"), d("2")]
    );
    assert_eq!(
        c.top_positions[0].asset_id, 1,
        "the same asset is summed across accounts"
    );
    assert_eq!(c.top5_share_pct, d("98"));
    assert_eq!(c.concentration_index, d("0.3538"));

    let issuer = c.largest_issuer.as_ref().unwrap();
    assert_eq!(
        issuer.label, "Banco Alfa",
        "issuers compare without case or edge spaces"
    );
    assert_eq!(issuer.value_brl, d("8000.00"));
    assert_eq!(issuer.share_pct, d("80"));

    let inst = c.largest_institution.as_ref().unwrap();
    assert_eq!(inst.label, "Corretora Exemplo");
    assert_eq!(inst.share_pct, d("80"));

    // Asset A is above 30%; asset B is exactly at 30% and does not breach.
    let breaches: Vec<(String, String, Decimal)> = c
        .limit_breaches
        .iter()
        .map(|b| (b.scope.as_str().to_string(), b.label.clone(), b.excess_brl))
        .collect();
    assert_eq!(
        breaches,
        vec![
            ("asset".to_string(), "CDB A".to_string(), d("2000.00")),
            ("issuer".to_string(), "Banco Alfa".to_string(), d("3000.00")),
        ]
    );

    let top3 = compute_concentration(&positions, 3, None);
    assert_eq!(top3.top_positions.len(), 3);
    assert!(top3.limit_breaches.is_empty());

    assert!(RiskLimits::parse(&json!({"max_asset_pct": "0"})).is_err());
    assert!(RiskLimits::parse(&json!({"max_asset_pct": "101"})).is_err());
    assert!(
        RiskLimits::parse(&json!({"reserve": {"amount": "1000", "months_of_expenses": "3"}}))
            .is_err()
    );
    assert!(RiskLimits::parse(&json!({"reserve": {}})).is_err());
    assert!(RiskLimits::parse(&json!({"sharp_drop": {"pct": "10", "days": 0}})).is_err());
    assert!(RiskLimits::parse(&json!({"unknown": 1})).is_err());
    assert_eq!(
        RiskLimits::parse(&json!({})).unwrap(),
        RiskLimits::default()
    );
}

// ---------------------------------------------------------------------------
// 2.3 FGC
// ---------------------------------------------------------------------------

fn fgc_positions() -> Vec<RiskPosition> {
    let bond = |id: i64, kind: AssetKind, issuer: &str, product: &str| {
        brl(
            id,
            kind,
            None,
            &format!("Título {id}"),
            json!({"issuer": issuer, "indexer": "CDI", "product": product}),
        )
    };
    let mut delta_a = pos(
        1,
        bond(5, AssetKind::BankBond, "Banco Delta", "cdb"),
        broker(),
        "150000.00",
        RENDA_FIXA,
    );
    delta_a.overrides = json!({"issuer_group": "Grupo Delta"});
    let mut delta_b = pos(
        1,
        bond(6, AssetKind::BankBond, "Delta Financeira", "lc"),
        broker(),
        "150000.00",
        RENDA_FIXA,
    );
    delta_b.overrides = json!({"issuer_group": "Grupo Delta"});
    let mut reserve = pos(
        2,
        bond(9, AssetKind::BankBond, "Banco Gama", "cdb"),
        broker(),
        "100000.00",
        RENDA_FIXA,
    );
    reserve.investable = false;
    build(vec![
        pos(
            1,
            bond(1, AssetKind::BankBond, "Banco Alfa", "cdb"),
            broker(),
            "200000.00",
            RENDA_FIXA,
        ),
        pos(
            1,
            bond(2, AssetKind::ExemptBond, "Banco Alfa", "lci"),
            broker(),
            "50000.00",
            RENDA_FIXA,
        ),
        pos(
            1,
            bond(3, AssetKind::BankBond, "Banco Beta", "cdb"),
            broker(),
            "300000.00",
            RENDA_FIXA,
        ),
        pos(
            1,
            bond(4, AssetKind::ExemptBond, "Banco Beta", "cri"),
            broker(),
            "100000.00",
            RENDA_FIXA,
        ),
        delta_a,
        delta_b,
        pos(
            1,
            bond(7, AssetKind::BankBond, "Banco Épsilon", "cdb"),
            broker(),
            "200000.00",
            RENDA_FIXA,
        ),
        pos(
            1,
            bond(8, AssetKind::BankBond, "banco epsilon", "rdb"),
            broker(),
            "50000.00",
            RENDA_FIXA,
        ),
        reserve,
        pos(
            1,
            brl(
                10,
                AssetKind::Treasury,
                None,
                "Tesouro Selic 2029",
                json!({}),
            ),
            broker(),
            "500000.00",
            RENDA_FIXA,
        ),
    ])
}

#[test]
fn fgc_groups_within_and_above_limit_with_conglomerate_and_global_cap() {
    let rules = fgc_rules_for(date(2026, 12, 8)).expect("rule set in force");
    let positions = fgc_positions();
    assert_eq!(rules.per_institution_limit, d("250000.00"));
    assert_eq!(rules.global_cap, d("1000000.00"));
    assert_eq!(rules.global_cap_period_years, 4);
    assert!(
        fgc_rules_for(date(2017, 12, 21)).is_none(),
        "the rule set starts on 2017-12-22"
    );

    let fgc = compute_fgc(&positions, rules);
    let groups: Vec<(&str, Decimal, Decimal, Decimal)> = fgc
        .groups
        .iter()
        .map(|g| {
            (
                g.label.as_str(),
                g.covered_brl,
                g.within_limit_brl,
                g.above_limit_brl,
            )
        })
        .collect();
    assert_eq!(
        groups,
        vec![
            ("Banco Beta", d("300000.00"), d("250000.00"), d("50000.00")),
            ("Grupo Delta", d("300000.00"), d("250000.00"), d("50000.00")),
            ("Banco Alfa", d("250000.00"), d("250000.00"), d("0")),
            ("Banco Épsilon", d("250000.00"), d("250000.00"), d("0")),
            ("Banco Gama", d("100000.00"), d("100000.00"), d("0")),
        ]
    );
    assert_eq!(fgc.within_limit_total, d("1100000.00"));
    assert_eq!(fgc.above_global_cap, d("100000.00"));
}

// ---------------------------------------------------------------------------
// 2.4 Liquidity
// ---------------------------------------------------------------------------

#[test]
fn liquidity_buckets_maturities_and_reserve() {
    let as_of = date(2026, 12, 8);
    let cdb = |id: i64, maturity: Option<&str>| {
        let mut terms = json!({"issuer": "Banco Alfa", "indexer": "CDI"});
        if let Some(m) = maturity {
            terms["maturity_date"] = json!(m);
        }
        brl(id, AssetKind::BankBond, None, &format!("CDB {id}"), terms)
    };
    let mut house = pos(
        1,
        brl(8, AssetKind::RealEstate, None, "Apartamento", json!({})),
        bank(),
        "300000.00",
        BENS,
    );
    house.investable = false;
    let positions = build(vec![
        pos(
            1,
            brl(1, AssetKind::Cash, None, "Saldo", json!({})),
            bank(),
            "10000.00",
            CAIXA,
        ),
        pos(
            1,
            brl(2, AssetKind::StockBr, Some("PETR4"), "Petro PN", json!({})),
            broker(),
            "20000.00",
            ACOES,
        ),
        pos(
            1,
            brl(3, AssetKind::Fund, None, "Fundo Exemplo", json!({})),
            broker(),
            "5000.00",
            RENDA_FIXA,
        ),
        pos(
            1,
            cdb(4, Some("2027-01-15")),
            broker(),
            "8000.00",
            RENDA_FIXA,
        ),
        pos(
            1,
            cdb(5, Some("2026-11-30")),
            broker(),
            "2000.00",
            RENDA_FIXA,
        ),
        pos(1, cdb(6, None), broker(), "3000.00", RENDA_FIXA),
        pos(
            1,
            cdb(9, Some("2029-06-01")),
            broker(),
            "1000.00",
            RENDA_FIXA,
        ),
        pos(
            1,
            brl(7, AssetKind::Pension, None, "Plano Exemplo", json!({})),
            bank(),
            "7000.00",
            RENDA_FIXA,
        ),
        house,
    ]);

    let reserve = RiskLimits::parse(&json!({"reserve": {"amount": "12000"}})).unwrap();
    let l = compute_liquidity(&positions, as_of, 24, reserve.reserve.as_ref(), None);
    assert_eq!(l.total, d("356000.00"));
    let buckets: Vec<(&str, Decimal)> = l
        .buckets
        .iter()
        .map(|b| (b.band.as_str(), b.value_brl))
        .collect();
    assert_eq!(
        buckets,
        vec![
            ("immediate", d("10000.00")),
            ("days", d("20000.00")),
            ("month", d("5000.00")),
            ("at_maturity", d("14000.00")),
            ("restricted", d("7000.00")),
            ("illiquid", d("300000.00")),
        ]
    );
    assert_eq!(l.available_immediate, d("10000.00"));
    assert_eq!(l.available_5_business_days, d("30000.00"));

    let months: Vec<(&str, Decimal, usize)> = l
        .maturities
        .iter()
        .map(|m| (m.month.as_str(), m.amount, m.items.len()))
        .collect();
    assert_eq!(
        months,
        vec![("2026-12", d("2000.00"), 1), ("2027-01", d("8000.00"), 1)]
    );
    assert!(
        l.maturities[0].items[0].matured,
        "a past maturity enters the current month as matured"
    );
    assert!(!l.maturities[1].items[0].matured);
    assert_eq!(l.incomplete.len(), 1);
    assert_eq!(l.incomplete[0].asset_id, 6);
    assert_eq!(l.incomplete[0].missing, "maturity_date");

    assert_eq!(l.reserve.status, ReserveStatus::Short);
    assert_eq!(l.reserve.required, Some(d("12000.00")));
    assert_eq!(l.reserve.shortfall, Some(d("2000.00")));

    let months_reserve =
        RiskLimits::parse(&json!({"reserve": {"months_of_expenses": "3"}})).unwrap();
    let l = compute_liquidity(
        &positions,
        as_of,
        24,
        months_reserve.reserve.as_ref(),
        Some(d("4000.00")),
    );
    assert_eq!(l.reserve.required, Some(d("12000.00")));
    assert_eq!(l.reserve.status, ReserveStatus::Short);
    let l = compute_liquidity(&positions, as_of, 24, months_reserve.reserve.as_ref(), None);
    assert_eq!(l.reserve.status, ReserveStatus::Unavailable);
    let l = compute_liquidity(&positions, as_of, 24, None, None);
    assert_eq!(l.reserve.status, ReserveStatus::NotDefined);
    let enough = RiskLimits::parse(&json!({"reserve": {"amount": "10000"}})).unwrap();
    let l = compute_liquidity(&positions, as_of, 24, enough.reserve.as_ref(), None);
    assert_eq!(
        l.reserve.status,
        ReserveStatus::Ok,
        "exactly the reserve is enough"
    );
    assert_eq!(l.reserve.shortfall, Some(d("0")));

    let short_horizon = compute_liquidity(&positions, as_of, 1, None, None);
    assert_eq!(
        short_horizon.maturities.len(),
        1,
        "a one-month horizon keeps only the current month"
    );
}

// ---------------------------------------------------------------------------
// 2.5 Stress
// ---------------------------------------------------------------------------

fn stress_positions() -> Vec<RiskPosition> {
    let mut house = pos(
        1,
        brl(8, AssetKind::RealEstate, None, "Apartamento", json!({})),
        bank(),
        "200000.00",
        BENS,
    );
    house.investable = false;
    build(vec![
        pos(
            1,
            brl(1, AssetKind::StockBr, Some("PETR4"), "Petro PN", json!({})),
            broker(),
            "10000.00",
            ACOES,
        ),
        pos(
            2,
            asset(
                2,
                AssetKind::StockForeign,
                Some("ABC"),
                "Empresa Exemplo",
                Currency::usd(),
                json!({}),
            ),
            foreign_broker(),
            "5000.00",
            EXTERIOR,
        ),
        pos(
            2,
            asset(
                3,
                AssetKind::Cash,
                None,
                "Saldo em dólar",
                Currency::usd(),
                json!({}),
            ),
            foreign_broker(),
            "2000.00",
            CAIXA,
        ),
        pos(
            1,
            brl(
                4,
                AssetKind::Treasury,
                None,
                "Tesouro Prefixado 2029",
                json!({"maturity_date": "2029-01-01"}),
            ),
            broker(),
            "4000.00",
            RENDA_FIXA,
        ),
        pos(
            1,
            brl(
                5,
                AssetKind::BankBond,
                None,
                "CDB prefixado",
                json!({"issuer": "Banco Alfa", "indexer": "PRE", "maturity_date": "2028-01-01"}),
            ),
            broker(),
            "3000.00",
            RENDA_FIXA,
        ),
        pos(
            1,
            asset(
                6,
                AssetKind::Crypto,
                Some("BTC"),
                "Bitcoin",
                Currency::usd(),
                json!({}),
            ),
            broker(),
            "1000.00",
            CRIPTO,
        ),
        pos(
            2,
            asset(
                7,
                AssetKind::Cash,
                None,
                "Saldo em euro",
                Currency::eur(),
                json!({}),
            ),
            foreign_broker(),
            "500.00",
            CAIXA,
        ),
        house,
    ])
}

fn targets() -> Vec<PolicyTargetInput> {
    let t = |id: i64, code: &str, name: &str, target: &str| PolicyTargetInput {
        allocation_class_id: id,
        class_code: code.to_string(),
        class_name: name.to_string(),
        target_pct: d(target),
        band_pct: d("5"),
    };
    vec![
        t(1, "acoes_br", "Ações Brasil", "40"),
        t(2, "exterior", "Exterior", "30"),
        t(3, "renda_fixa", "Renda fixa", "30"),
    ]
}

#[test]
fn stress_composes_shocks_and_applies_rate_by_term() {
    let positions = stress_positions();
    // Tesouro Prefixado: 504 business days to maturity, so D = 2.
    let bdays = BTreeMap::from([((1, 4), 504i64)]);
    let shocks = Shocks::parse(&json!({
        "equity_br": "-30", "equity_foreign": "-20", "usd_brl": "25",
        "crypto": "-60", "interest_rate_pp": "2", "property": "-10"
    }))
    .unwrap();
    let t = targets();
    let out = run_stress(&StressInput {
        positions: &positions,
        business_days_to_maturity: &bdays,
        shocks: &shocks,
        targets: &t,
        band_type: BandType::Absolute,
    });

    assert!(!out.empty);
    assert_eq!(out.total.before, d("225500.00"));
    assert_eq!(out.total.after, d("202240.00"));
    assert_eq!(out.total.loss, d("23260.00"));
    assert_eq!(round_output_2(out.total.loss_pct), d("10.31"));
    assert_eq!(out.investable.before, d("25500.00"));
    assert_eq!(out.investable.after, d("22240.00"));
    assert_eq!(out.investable.loss, d("3260.00"));
    assert_eq!(round_output_2(out.investable.loss_pct), d("12.78"));

    let contributors: Vec<(i64, Decimal)> = out
        .top_contributors
        .iter()
        .map(|c| (c.asset_id, c.loss))
        .collect();
    assert_eq!(
        contributors,
        vec![
            (8, d("20000.00")),
            (1, d("3000.00")),
            (6, d("600.00")),
            (4, d("160.00"))
        ],
        "only positions that lose enter, largest first"
    );

    let acoes = out
        .loss_by_class
        .iter()
        .find(|c| c.class_code == "acoes_br")
        .unwrap();
    assert_eq!(
        (acoes.before, acoes.after, acoes.loss),
        (d("10000.00"), d("7000.00"), d("3000.00"))
    );
    let caixa = out
        .loss_by_class
        .iter()
        .find(|c| c.class_code == "caixa")
        .unwrap();
    assert_eq!(
        caixa.loss,
        d("-500.00"),
        "the dollar balance gains with the dollar"
    );

    assert_eq!(out.curve_rate_sensitive, d("3000.00"));
    assert_eq!(out.not_shocked.len(), 1);
    assert_eq!(out.not_shocked[0].asset_id, 7);
    assert!(
        !out.approximations.is_empty(),
        "the rate approximation is stated"
    );

    let acoes_after = out
        .allocation_after
        .classes
        .iter()
        .find(|c| c.class_code == "acoes_br")
        .unwrap();
    assert_eq!(acoes_after.actual_pct, d("31.47"));
    assert_eq!(acoes_after.status.as_str(), "underweight");
}

#[test]
fn stress_floors_at_zero_validates_and_reports_empty() {
    let positions = stress_positions();
    let bdays = BTreeMap::from([((1, 4), 504i64)]);
    let t = targets();
    let shocks = Shocks::parse(&json!({"equity_br": "-100", "interest_rate_pp": "60"})).unwrap();
    let out = run_stress(&StressInput {
        positions: &positions,
        business_days_to_maturity: &bdays,
        shocks: &shocks,
        targets: &t,
        band_type: BandType::Absolute,
    });
    let petro = out
        .top_contributors
        .iter()
        .find(|c| c.asset_id == 1)
        .unwrap();
    assert_eq!(petro.loss, d("10000.00"));
    let tesouro = out
        .top_contributors
        .iter()
        .find(|c| c.asset_id == 4)
        .unwrap();
    assert_eq!(
        tesouro.loss,
        d("4000.00"),
        "1 − 2 × 0.60 is negative and floors at zero"
    );

    let empty = Shocks::parse(&json!({})).unwrap();
    assert!(empty.is_empty());
    let out = run_stress(&StressInput {
        positions: &positions,
        business_days_to_maturity: &bdays,
        shocks: &empty,
        targets: &t,
        band_type: BandType::Absolute,
    });
    assert!(out.empty);
    assert_eq!(out.total.loss, Decimal::ZERO);

    assert!(Shocks::parse(&json!({"equity_br": "-101"})).is_err());
    assert!(Shocks::parse(&json!({"gold": "-10"})).is_err());
    assert!(
        Shocks::parse(&json!({"usd_brl": 10})).is_err(),
        "shocks are decimal text"
    );
}

// ---------------------------------------------------------------------------
// 2.6 Historical measures
// ---------------------------------------------------------------------------

fn daily_series(returns: &[Decimal], start: Date) -> Vec<TwrPoint> {
    let mut index = Decimal::ONE;
    let mut points = vec![TwrPoint {
        date: start,
        cumulative: Decimal::ZERO,
    }];
    let mut day = start;
    for r in returns {
        index *= Decimal::ONE + r;
        day = day.tomorrow().unwrap();
        points.push(TwrPoint {
            date: day,
            cumulative: index - Decimal::ONE,
        });
    }
    points
}

#[test]
fn volatility_and_drawdown_on_a_hand_written_series() {
    let mut returns: Vec<Decimal> = (0..60)
        .map(|i| if i % 2 == 0 { d("0.01") } else { d("-0.01") })
        .collect();
    for r in returns.iter_mut().take(35).skip(30) {
        *r = d("-0.02");
    }
    let start = date(2026, 1, 1);
    let points = daily_series(&returns, start);
    let h = compute_risk_history(&points, date(2026, 3, 2));
    assert_eq!(h.daily_returns, 60);
    assert_eq!(round_output_2(h.volatility_pct.unwrap()), d("17.66"));
    let dd = h.max_drawdown.unwrap();
    assert_eq!(round_output_2(dd.pct), d("-11.64"));
    assert_eq!(dd.peak_date, date(2026, 1, 2));
    assert_eq!(dd.trough_date, date(2026, 3, 2));
    assert_eq!(
        h.complete_months, 1,
        "January starts inside the series; February is complete"
    );
    assert!(h.worst_month.is_none());
    assert!(h.negative_months_pct.is_none());

    let short = daily_series(&returns[..59], start);
    let h = compute_risk_history(&short, date(2026, 3, 1));
    assert_eq!(h.daily_returns, 59);
    assert!(h.volatility_pct.is_none(), "59 returns are not enough");
    assert!(h.max_drawdown.is_none());
    assert!(h.insufficient.contains(&"volatility".to_string()));
}

#[test]
fn worst_month_and_negative_months_need_six_complete_months() {
    let ends = [
        (date(2025, 12, 31), "0"),
        (date(2026, 1, 31), "0.02"),
        (date(2026, 2, 28), "-0.0106"),
        (date(2026, 3, 31), "-0.000706"),
        (date(2026, 4, 30), "-0.01069894"),
        (date(2026, 5, 31), "0.0189800918"),
        (date(2026, 6, 30), "0.0240749922590"),
    ];
    let points: Vec<TwrPoint> = ends
        .iter()
        .map(|(dt, c)| TwrPoint {
            date: *dt,
            cumulative: d(c),
        })
        .collect();
    let h = compute_risk_history(&points, date(2026, 6, 30));
    assert_eq!(h.complete_months, 6);
    let worst = h.worst_month.unwrap();
    assert_eq!(worst.month, "2026-02");
    assert_eq!(round_output_2(worst.return_pct), d("-3.00"));
    assert_eq!(round_output_2(h.negative_months_pct.unwrap()), d("33.33"));

    let h = compute_risk_history(&points[..6], date(2026, 5, 31));
    assert_eq!(h.complete_months, 5);
    assert!(
        h.worst_month.is_none(),
        "five complete months are not enough"
    );
}

// ---------------------------------------------------------------------------
// 2.7 Risk alerts
// ---------------------------------------------------------------------------

#[test]
fn concentration_and_fgc_alert_conditions() {
    let limits =
        RiskLimits::parse(&json!({"max_asset_pct": "30", "max_issuer_pct": "50"})).unwrap();
    let c = compute_concentration(&concentration_positions(), 10, Some(&limits));
    let conditions = concentration_conditions(&c.limit_breaches);
    let keys: Vec<&str> = conditions.iter().map(|c| c.group_key.as_str()).collect();
    assert_eq!(
        keys,
        vec![
            "concentration_limit:asset:1",
            "concentration_limit:issuer:banco alfa"
        ]
    );
    assert!(
        conditions
            .iter()
            .all(|c| c.kind == AlertKind::ConcentrationLimit
                && c.severity == AlertSeverity::Attention
                && !c.title.contains("R$")
                && !c.body.contains("R$"))
    );
    assert_eq!(conditions[0].subject_kind, AlertSubjectKind::Asset);
    assert_eq!(conditions[0].subject_ref, "1");
    assert_eq!(conditions[1].subject_kind, AlertSubjectKind::Issuer);
    assert_eq!(conditions[0].data["share_pct"], "50.00");
    assert_eq!(conditions[0].data["limit_pct"], "30.00");
    assert_eq!(conditions[0].data["excess_brl"], "2000.00");
    assert_eq!(
        conditions[0].body,
        "Ativo com 50% da carteira investível; o teto da política é 30%."
    );

    let rules = fgc_rules_for(date(2026, 12, 8)).unwrap();
    let fgc = compute_fgc(&fgc_positions(), rules);
    let conditions = fgc_conditions(&fgc);
    let keys: Vec<&str> = conditions.iter().map(|c| c.group_key.as_str()).collect();
    assert_eq!(
        keys,
        vec![
            "fgc_limit:issuer:banco beta",
            "fgc_limit:issuer:grupo delta"
        ]
    );
    assert!(conditions.iter().all(|c| c.kind == AlertKind::FgcLimit
        && c.subject_kind == AlertSubjectKind::Issuer
        && !c.body.contains("R$")));
    assert_eq!(conditions[0].data["above_limit_brl"], "50000.00");
    assert_eq!(conditions[0].data["limit_brl"], "250000.00");
}

#[test]
fn reserve_and_sharp_drop_alert_conditions() {
    let short = pfip_domain::risk::check_reserve(
        Some(&pfip_domain::risk::ReserveRule::Amount(d("12000"))),
        None,
        d("10000"),
    );
    let condition = reserve_condition(&short).expect("short reserve alerts");
    assert_eq!(condition.kind, AlertKind::ReserveShortfall);
    assert_eq!(condition.group_key, "reserve_shortfall");
    assert_eq!(condition.subject_kind, AlertSubjectKind::Portfolio);
    assert_eq!(condition.data["shortfall_brl"], "2000.00");
    assert_eq!(
        condition.body,
        "O disponível imediato cobre 83,33% da reserva pedida pela política."
    );
    let enough = pfip_domain::risk::check_reserve(
        Some(&pfip_domain::risk::ReserveRule::Amount(d("10000"))),
        None,
        d("10000"),
    );
    assert!(
        reserve_condition(&enough).is_none(),
        "exactly the reserve does not alert"
    );
    let unavailable = pfip_domain::risk::check_reserve(
        Some(&pfip_domain::risk::ReserveRule::MonthsOfExpenses(d("6"))),
        None,
        d("10000"),
    );
    assert!(reserve_condition(&unavailable).is_none());

    // Index 1.00 on 2026-11-01, 0.88 on 2026-12-01: a 12% fall in 30 days.
    let points = vec![
        TwrPoint {
            date: date(2026, 10, 1),
            cumulative: d("0"),
        },
        TwrPoint {
            date: date(2026, 11, 1),
            cumulative: d("0"),
        },
        TwrPoint {
            date: date(2026, 11, 20),
            cumulative: d("-0.05"),
        },
        TwrPoint {
            date: date(2026, 12, 1),
            cumulative: d("-0.12"),
        },
    ];
    assert_eq!(
        period_return_pct(&points, date(2026, 12, 1), 30),
        Some(d("-12"))
    );
    assert_eq!(
        period_return_pct(&points, date(2026, 12, 1), 90),
        None,
        "the series does not reach 90 days back"
    );
    let rule = RiskLimits::parse(&json!({"sharp_drop": {"pct": "10", "days": 30}}))
        .unwrap()
        .sharp_drop
        .unwrap();
    let condition = sharp_drop_condition(&rule, Some(d("-12"))).expect("12% is above 10%");
    assert_eq!(condition.kind, AlertKind::SharpDrop);
    assert_eq!(condition.group_key, "sharp_drop");
    assert_eq!(
        condition.body,
        "A carteira investível caiu 12% em 30 dias; o aviso da política é para quedas acima de 10%."
    );
    assert!(
        sharp_drop_condition(&rule, Some(d("-10"))).is_none(),
        "exactly the limit"
    );
    assert!(sharp_drop_condition(&rule, Some(d("5"))).is_none());
    assert!(sharp_drop_condition(&rule, None).is_none());
}
