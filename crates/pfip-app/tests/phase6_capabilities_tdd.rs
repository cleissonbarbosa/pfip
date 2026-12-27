//! Phase 6 application tests (`fase-6-risco-e-projecoes.md`): risk reads, stress, goals,
//! projection with simulation, "what if" scenarios, the `risk_check` routine and the
//! changes to `policy_set`, `asset_upsert` and `overview_get`.
//!
//! Hand-checked portfolio on 2026-12-08, all investable, in reais:
//! - `ABCD3` (stock_br, acoes_br): 100 × 30 = 3000 (30%);
//! - `WXYZ11` (fii, fiis): 10 × 100 = 1000 (10%);
//! - CDB of "Banco Exemplo" (bank_bond, renda_fixa), maturing 2027-02-15: 6000 (60%).

use std::sync::Arc;

use jiff::civil::{Date, date};
use pfip_app::alerts::run_alert_routine;
use pfip_app::capabilities::{
    account::{AccountUpsert, AccountUpsertInput},
    allocation::{PolicySet, PolicySetInput, PolicyTargetInputArg},
    asset::{AssetUpsert, AssetUpsertInput},
    audit::{AuditUndo, AuditUndoInput},
    context::{OverviewGet, OverviewGetInput},
    entry::{EntryRecord, EntryRecordInput, EntryVoid, EntryVoidInput},
    goals::{
        GoalList, GoalListInput, GoalUpsert, GoalUpsertInput, ProjectionRun, ProjectionRunInput,
        SimulationRequest,
    },
    institution::{InstitutionUpsert, InstitutionUpsertInput},
    market::{PriceRecord, PriceRecordInput},
    risk::{
        ConcentrationGet, ConcentrationGetInput, ExposureGet, ExposureGetInput, LiquidityGet,
        LiquidityGetInput, StressScenarioUpsert, StressScenarioUpsertInput, StressTestRun,
        StressTestRunInput,
    },
    routines::{AlertList, AlertListInput},
    scenarios::{
        ScenarioCreate, ScenarioCreateInput, ScenarioDiff, ScenarioDiffInput, ScenarioDiscard,
        ScenarioDiscardInput, ScenarioList, ScenarioListInput, prune_discarded_scenarios,
    },
    valuation::{ValuationRecord, ValuationRecordInput},
};
use pfip_app::{
    Actor, AlertFilter, AlertRecord, AppError, AppErrorCode, AppService, CapabilityRegistry,
    FixedClock, InMemoryScenarioPort, InMemoryStore, Level, StoreExt, TokenProfile, Toolset,
};
use pfip_domain::risk::ExposureDimension;
use pfip_domain::{
    AccountKind, AccountStatus, AlertKind, AlertStatus, AssetKind, Currency, EntrySource,
    EntryType, GoalKind, InstitutionKind, Jurisdiction, NewLedgerEntry, PolicyRules, Scope,
    TrackingMode, ValuationSource,
};
use rust_decimal::Decimal;
use serde_json::{Value, json};

const TODAY: Date = date(2026, 12, 8);

fn dec(s: &str) -> Decimal {
    s.parse().expect("valid test decimal")
}

fn actor() -> Actor {
    Actor::token("claude-phase6-test")
}

/// A service on `d` over `store`, with in-memory scenario copies.
fn service_with(
    store: &Arc<InMemoryStore>,
    port: &Arc<InMemoryScenarioPort>,
    d: Date,
) -> AppService {
    AppService::new(store.clone(), Arc::new(FixedClock::from_date(d))).with_scenarios(port.clone())
}

struct Fixture {
    service: AppService,
    store: Arc<InMemoryStore>,
    port: Arc<InMemoryScenarioPort>,
    account: i64,
    stock: i64,
    cdb: i64,
}

async fn upsert_asset(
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

fn entry(
    account: i64,
    asset: i64,
    kind: EntryType,
    d: Date,
    qty: &str,
    price: &str,
) -> NewLedgerEntry {
    let net = (dec(qty) * dec(price)).round_dp(2);
    NewLedgerEntry {
        account_id: account,
        asset_id: Some(asset),
        entry_type: kind,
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
    }
}

async fn record(service: &AppService, entries: Vec<NewLedgerEntry>) {
    service
        .execute::<EntryRecord>(
            actor(),
            TokenProfile::Full,
            EntryRecordInput {
                entries,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("entries");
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

async fn fixture() -> Fixture {
    let store = Arc::new(InMemoryStore::new());
    let port = Arc::new(InMemoryScenarioPort::new(store.clone()));
    let service = service_with(&store, &port, TODAY);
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
    let account = service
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
        .id;
    let stock = upsert_asset(&service, AssetKind::StockBr, "ABCD3", "Ação Exemplo", None).await;
    let fii = upsert_asset(&service, AssetKind::Fii, "WXYZ11", "Fundo Exemplo", None).await;
    let cdb = upsert_asset(
        &service,
        AssetKind::BankBond,
        "CDB-EX",
        "CDB Exemplo",
        Some(json!({ "issuer": "Banco Exemplo", "maturity_date": "2027-02-15" })),
    )
    .await;
    record(
        &service,
        vec![
            entry(
                account,
                stock,
                EntryType::Buy,
                date(2026, 6, 1),
                "100",
                "20",
            ),
            entry(account, fii, EntryType::Buy, date(2026, 6, 1), "10", "100"),
            entry(account, cdb, EntryType::Buy, date(2026, 6, 1), "6000", "1"),
        ],
    )
    .await;
    price(&service, stock, TODAY, "30").await;
    price(&service, fii, TODAY, "100").await;
    service
        .execute::<ValuationRecord>(
            actor(),
            TokenProfile::Full,
            ValuationRecordInput {
                account_id: account,
                asset_id: cdb,
                date: TODAY,
                amount: dec("6000"),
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
    Fixture {
        service,
        store,
        port,
        account,
        stock,
        cdb,
    }
}

fn target(code: &str, pct: &str) -> PolicyTargetInputArg {
    PolicyTargetInputArg {
        allocation_class_id: None,
        class_code: Some(code.into()),
        target_pct: dec(pct),
        band_pct: dec("5"),
    }
}

/// The 30/10/60 policy of the fixture, with `assumptions` and `risk_limits`.
async fn set_policy(
    service: &AppService,
    assumptions: Value,
    risk_limits: Value,
) -> Result<(), AppError> {
    let rules = PolicyRules {
        assumptions,
        risk_limits,
        ..PolicyRules::default()
    };
    service
        .execute::<PolicySet>(
            actor(),
            TokenProfile::Full,
            PolicySetInput {
                effective_from: date(2026, 1, 1),
                targets: vec![
                    target("acoes_br", "30"),
                    target("fiis", "10"),
                    target("renda_fixa", "60"),
                ],
                rules: Some(rules),
                text: None,
                confirm: true,
                reason: Some("Política de teste".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .map(|_| ())
}

/// Real returns of zero and 1000 a month: the investable grows exactly 1000 a month.
fn flat_assumptions() -> Value {
    json!({
        "expected_real_return": { "acoes_br": "0", "fiis": "0", "renda_fixa": "0" },
        "monthly_contribution": "1000"
    })
}

async fn undo(service: &AppService, audit_id: i64) -> Result<(), AppError> {
    service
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
        .map(|_| ())
}

async fn exposure(service: &AppService, dimension: ExposureDimension) -> Value {
    let out = service
        .execute::<ExposureGet>(
            actor(),
            TokenProfile::Full,
            ExposureGetInput {
                dimension,
                scope: Some(Scope::Investable),
                as_of: None,
            },
        )
        .await
        .expect("exposure");
    serde_json::to_value(out).expect("json")
}

fn item<'a>(items: &'a Value, key: &str) -> &'a Value {
    items
        .as_array()
        .expect("items")
        .iter()
        .find(|i| i["key"] == json!(key))
        .unwrap_or_else(|| panic!("item {key} in {items}"))
}

// ============================================================================
// 1. Registry and profiles
// ============================================================================

#[test]
fn registry_phase6_exposes_74_capabilities_and_50_http() {
    let reg = CapabilityRegistry::phase6();
    assert_eq!(reg.len(), 74);
    assert_eq!(CapabilityRegistry::current().len(), 84);
    assert_eq!(reg.list().iter().filter(|m| m.http).count(), 50);

    for (name, level, http) in [
        ("exposure_get", Level::Read, true),
        ("concentration_get", Level::Read, true),
        ("liquidity_get", Level::Read, true),
        ("stress_test_run", Level::Read, true),
        ("stress_scenario_upsert", Level::Reversible, false),
        ("risk_history_get", Level::Read, true),
        ("goal_list", Level::Read, true),
        ("goal_upsert", Level::Reversible, false),
        ("projection_run", Level::Read, true),
        ("scenario_create", Level::Reversible, false),
        ("scenario_list", Level::Read, false),
        ("scenario_diff", Level::Read, false),
        ("scenario_discard", Level::Sensitive, false),
    ] {
        let meta = reg.get(name).unwrap_or_else(|| panic!("{name} registered"));
        assert_eq!(meta.phase, 6, "{name}");
        assert_eq!(meta.level, level, "{name}");
        assert_eq!(meta.toolset, Toolset::Risk, "{name}");
        assert_eq!(meta.http, http, "{name}");
    }
    // The unattended profile reads everything and cannot create or discard scenarios.
    assert!(TokenProfile::Unattended.allows("projection_run", Level::Read));
    assert!(!TokenProfile::Unattended.allows("scenario_create", Level::Reversible));
    assert!(!TokenProfile::Unattended.allows("scenario_discard", Level::Sensitive));
}

#[test]
fn scenario_parameter_is_in_the_schema_of_the_tools_that_accept_it() {
    let reg = CapabilityRegistry::phase6();
    let has = |name: &str| {
        reg.get(name).expect("registered").input_schema["properties"]
            .get("scenario")
            .is_some()
    };
    assert!(has("exposure_get"));
    assert!(has("entry_record"));
    assert!(has("goal_upsert"));
    // Routines, alerts, price collection and restore points live only on the main database.
    assert!(!has("alert_list"));
    assert!(!has("routine_run"));
    assert!(!has("price_refresh"));
    assert!(!has("restore_point_create"));
    // The scenario tools take `scenario` as their own field, not as a route.
    assert!(!has("scenario_create"));
    assert!(has("scenario_diff"));
    assert!(
        reg.get("exposure_get").unwrap().output_schema["properties"]
            .get("scenario")
            .is_some()
    );
}

// ============================================================================
// 2. Exposure, concentration, liquidity
// ============================================================================

#[tokio::test]
async fn exposure_by_class_sums_to_the_total() {
    let f = fixture().await;
    let out = exposure(&f.service, ExposureDimension::Class).await;
    assert_eq!(out["total_brl"], json!("10000.00"));
    assert_eq!(
        item(&out["items"], "renda_fixa")["value_brl"],
        json!("6000.00")
    );
    assert_eq!(
        item(&out["items"], "renda_fixa")["share_pct"],
        json!("60.00")
    );
    assert_eq!(item(&out["items"], "acoes_br")["share_pct"], json!("30.00"));
    assert_eq!(item(&out["items"], "fiis")["share_pct"], json!("10.00"));
}

fn stock_with_risk(f: &Fixture, risk: Value) -> AssetUpsertInput {
    AssetUpsertInput {
        id: Some(f.stock),
        kind: AssetKind::StockBr,
        symbol: Some("ABCD3".into()),
        name: "Ação Exemplo".into(),
        currency: Currency::brl(),
        identifiers: None,
        terms: None,
        reserved: Some(false),
        price_source: None,
        status: None,
        risk: Some(risk),
        dry_run: false,
        idempotency_key: None,
    }
}

#[tokio::test]
async fn asset_risk_override_changes_exposure_and_is_undone() {
    let f = fixture().await;
    let out = f
        .service
        .execute::<AssetUpsert>(
            actor(),
            TokenProfile::Full,
            stock_with_risk(&f, json!({ "exposure_currency": "USD" })),
        )
        .await
        .expect("asset with risk");
    assert_eq!(out.risk, Some(json!({ "exposure_currency": "USD" })));

    let by_currency = exposure(&f.service, ExposureDimension::Currency).await;
    assert_eq!(
        item(&by_currency["items"], "USD")["value_brl"],
        json!("3000.00")
    );
    assert_eq!(item(&by_currency["items"], "USD")["adjusted"], json!(true));
    assert_eq!(
        item(&by_currency["items"], "BRL")["value_brl"],
        json!("7000.00")
    );

    undo(&f.service, out.audit_id.expect("audited"))
        .await
        .expect("undo");
    let by_currency = exposure(&f.service, ExposureDimension::Currency).await;
    assert_eq!(
        item(&by_currency["items"], "BRL")["value_brl"],
        json!("10000.00")
    );
    assert_eq!(by_currency["items"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn invalid_asset_risk_override_is_refused() {
    let f = fixture().await;
    let err = f
        .service
        .execute::<AssetUpsert>(
            actor(),
            TokenProfile::Full,
            stock_with_risk(&f, json!({ "country": "Brasil" })),
        )
        .await
        .expect_err("country must have two letters");
    assert_eq!(err.code, AppErrorCode::ValidationFailed);
}

async fn concentration(
    service: &AppService,
) -> pfip_app::capabilities::risk::ConcentrationGetOutput {
    service
        .execute::<ConcentrationGet>(
            actor(),
            TokenProfile::Full,
            ConcentrationGetInput {
                top: None,
                as_of: None,
            },
        )
        .await
        .expect("concentration")
}

#[tokio::test]
async fn concentration_index_top5_and_limit_at_and_above() {
    let f = fixture().await;
    let out = concentration(&f.service).await;
    assert_eq!(out.investable_total_brl, dec("10000.00"));
    // 0.6² + 0.3² + 0.1² = 0.46.
    assert_eq!(out.concentration_index, dec("0.4600"));
    assert_eq!(out.top5_share_pct, dec("100.00"));
    assert_eq!(out.top_positions[0].asset_id, f.cdb);
    assert!(out.limit_breaches.is_empty());
    // The CDB is covered by the FGC and far below the limit per institution.
    let fgc = out.fgc.expect("fgc rule set in force");
    assert_eq!(fgc.groups.len(), 1);
    assert_eq!(fgc.groups[0].covered_brl, dec("6000.00"));
    assert_eq!(fgc.groups[0].above_limit_brl, dec("0.00"));

    // A ceiling equal to the share is not a breach.
    set_policy(&f.service, json!({}), json!({ "max_asset_pct": "60" }))
        .await
        .expect("policy");
    assert!(concentration(&f.service).await.limit_breaches.is_empty());

    set_policy(&f.service, json!({}), json!({ "max_asset_pct": "50" }))
        .await
        .expect("policy");
    let breaches = concentration(&f.service).await.limit_breaches;
    assert_eq!(breaches.len(), 1);
    assert_eq!(breaches[0].key, f.cdb.to_string());
    assert_eq!(breaches[0].excess_brl, dec("1000.00"));
}

#[tokio::test]
async fn liquidity_lists_the_maturity_and_overview_shows_it() {
    let f = fixture().await;
    let out = f
        .service
        .execute::<LiquidityGet>(
            actor(),
            TokenProfile::Full,
            LiquidityGetInput {
                horizon_months: Some(6),
                as_of: None,
            },
        )
        .await
        .expect("liquidity");
    assert_eq!(out.total_brl, dec("10000.00"));
    let month = out
        .maturities
        .iter()
        .find(|m| m.month == "2027-02")
        .expect("February maturity");
    assert_eq!(month.amount, dec("6000.00"));
    assert_eq!(month.items[0].asset_id, f.cdb);

    let overview = f
        .service
        .execute::<OverviewGet>(actor(), TokenProfile::Full, OverviewGetInput::default())
        .await
        .expect("overview");
    assert_eq!(overview.next_maturities.len(), 1);
    assert_eq!(overview.next_maturities[0].asset_id, f.cdb);
    assert_eq!(overview.next_maturities[0].maturity_date, date(2027, 2, 15));
    assert_eq!(overview.next_maturities[0].value_brl, dec("6000.00"));
}

// ============================================================================
// 3. Stress
// ============================================================================

async fn stress(
    service: &AppService,
    input: StressTestRunInput,
) -> Result<pfip_app::capabilities::risk::StressTestRunOutput, AppError> {
    service
        .execute::<StressTestRun>(actor(), TokenProfile::Full, input)
        .await
}

#[tokio::test]
async fn stress_with_inline_shocks_and_empty_builtin_examples() {
    let f = fixture().await;
    let out = stress(
        &f.service,
        StressTestRunInput {
            stress_scenario_id: None,
            shocks: Some(json!({ "equity_br": "-30" })),
            as_of: None,
        },
    )
    .await
    .expect("stress");
    assert_eq!(out.results.len(), 1);
    let r = &out.results[0];
    // Only the stock falls: 30% of 3000.
    assert_eq!(r.total.loss, dec("900.00"));
    assert_eq!(r.total.after, dec("9100.00"));
    assert_eq!(r.total.loss_pct, dec("9.00"));
    assert!(!r.empty);

    // Without a scenario or shocks, every active scenario runs; the five builtin examples
    // have no percentages yet (Q-62) and say so.
    let all = stress(&f.service, StressTestRunInput::default())
        .await
        .expect("stress all");
    assert_eq!(all.results.len(), 5);
    assert!(all.results.iter().all(|r| r.empty));
    assert!(
        all.results
            .iter()
            .all(|r| r.stress_scenario.as_ref().is_some_and(|s| s.builtin))
    );

    // Both a scenario and shocks: refused.
    let err = stress(
        &f.service,
        StressTestRunInput {
            stress_scenario_id: Some(all.results[0].stress_scenario.as_ref().unwrap().id),
            shocks: Some(json!({})),
            as_of: None,
        },
    )
    .await
    .expect_err("one or the other");
    assert_eq!(err.code, AppErrorCode::ValidationFailed);
}

#[tokio::test]
async fn stress_scenario_upsert_is_audited_and_undone() {
    let f = fixture().await;
    let out = f
        .service
        .execute::<StressScenarioUpsert>(
            actor(),
            TokenProfile::Full,
            StressScenarioUpsertInput {
                id: None,
                name: "Bolsa em queda".into(),
                shocks: json!({ "equity_br": "-30", "real_estate_funds": "-10" }),
                notes: None,
                active: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("upsert");
    assert!(out.created);
    let by_id = |id| StressTestRunInput {
        stress_scenario_id: Some(id),
        shocks: None,
        as_of: None,
    };
    let id = out.stress_scenario.id;
    let run = stress(&f.service, by_id(id)).await.expect("run");
    // 900 on the stock + 100 on the FII.
    assert_eq!(run.results[0].total.loss, dec("1000.00"));

    undo(&f.service, out.audit_id.expect("audited"))
        .await
        .expect("undo");
    let err = stress(&f.service, by_id(id))
        .await
        .expect_err("deleted by the undo");
    assert_eq!(err.code, AppErrorCode::NotFound);
}

// ============================================================================
// 4. Policy validation
// ============================================================================

#[tokio::test]
async fn policy_set_validates_assumptions_and_risk_limits() {
    let f = fixture().await;
    let err = set_policy(&f.service, json!({}), json!({ "max_asset_pct": "150" }))
        .await
        .expect_err("ceiling above 100");
    assert_eq!(err.code, AppErrorCode::ValidationFailed);
    let err = set_policy(
        &f.service,
        json!({ "expected_real_return": "6" }),
        json!({}),
    )
    .await
    .expect_err("returns by class");
    assert_eq!(err.code, AppErrorCode::ValidationFailed);
    // A policy without the new fields stays valid.
    set_policy(&f.service, json!({}), json!({}))
        .await
        .expect("plain policy");
}

// ============================================================================
// 5. Goals and projection
// ============================================================================

fn goal_input(name: &str, scope: Option<&str>, amount: &str, by: Option<Date>) -> GoalUpsertInput {
    GoalUpsertInput {
        id: None,
        name: name.into(),
        kind: GoalKind::Amount,
        scope: scope.map(Into::into),
        target_amount: Some(dec(amount)),
        target_date: by,
        priority: None,
        notes: None,
        status: None,
        dry_run: false,
        idempotency_key: None,
    }
}

async fn create_goal(
    service: &AppService,
    input: GoalUpsertInput,
) -> Result<pfip_app::capabilities::goals::GoalUpsertOutput, AppError> {
    service
        .execute::<GoalUpsert>(actor(), TokenProfile::Full, input)
        .await
}

async fn goals(service: &AppService) -> pfip_app::capabilities::goals::GoalListOutput {
    service
        .execute::<GoalList>(actor(), TokenProfile::Full, GoalListInput::default())
        .await
        .expect("goal list")
}

#[tokio::test]
async fn projection_without_assumptions_asks_for_them() {
    let f = fixture().await;
    set_policy(&f.service, json!({}), json!({}))
        .await
        .expect("policy");
    let err = f
        .service
        .execute::<ProjectionRun>(actor(), TokenProfile::Full, ProjectionRunInput::default())
        .await
        .expect_err("no returns");
    assert_eq!(err.code, AppErrorCode::AssumptionsMissing);
    // In the order of the allocation classes.
    assert_eq!(err.suggestions, vec!["renda_fixa", "acoes_br", "fiis"]);

    // goal_list degrades: no dates, and a warning saying what is missing.
    create_goal(
        &f.service,
        goal_input("Reserva da casa", None, "16000", Some(date(2027, 10, 8))),
    )
    .await
    .expect("goal");
    let list = goals(&f.service).await;
    assert_eq!(list.warnings[0].code, "assumptions_missing");
    assert!(list.items[0].projected.is_empty());
    assert_eq!(list.items[0].progress_pct, Some(dec("62.50")));
}

#[tokio::test]
async fn goal_date_required_contribution_and_slack_by_hand() {
    let f = fixture().await;
    set_policy(&f.service, flat_assumptions(), json!({}))
        .await
        .expect("policy");
    // 10000 + 1000 a month reaches 16000 in month 6; the goal date is month 10.
    let goal = create_goal(
        &f.service,
        goal_input("Reserva da casa", None, "16000", Some(date(2027, 10, 8))),
    )
    .await
    .expect("goal")
    .goal
    .id;
    let list = goals(&f.service).await;
    let item = &list.items[0];
    assert_eq!(item.goal.id, goal);
    assert_eq!(item.current_brl, dec("10000.00"));
    assert_eq!(item.target_brl, Some(dec("16000.00")));
    assert_eq!(item.projected["base"], Some(date(2027, 6, 8)));
    // (16000 − 10000) / 10 months.
    assert_eq!(item.required_monthly_contribution_brl, Some(dec("600.00")));
    assert_eq!(item.slack_months, Some(4));
    assert_eq!(
        list.assumptions_used.sources["expected_real_return"],
        "policy"
    );
    assert_eq!(
        list.assumptions_used.sources["monthly_contribution"],
        "policy"
    );
}

async fn projection(
    service: &AppService,
    simulation: Option<SimulationRequest>,
    volatility: Option<&str>,
) -> Result<pfip_app::capabilities::goals::ProjectionRunOutput, AppError> {
    let assumptions = volatility
        .map(|v| json!({ "expected_volatility": { "acoes_br": v, "fiis": v, "renda_fixa": v } }));
    service
        .execute::<ProjectionRun>(
            actor(),
            TokenProfile::Full,
            ProjectionRunInput {
                months: Some(24),
                simulation,
                assumptions,
                ..ProjectionRunInput::default()
            },
        )
        .await
}

#[tokio::test]
async fn projection_points_milestones_and_simulation() {
    let f = fixture().await;
    set_policy(&f.service, flat_assumptions(), json!({}))
        .await
        .expect("policy");
    create_goal(
        &f.service,
        goal_input("Reserva da casa", None, "16000", None),
    )
    .await
    .expect("goal");
    let out = projection(&f.service, None, None)
        .await
        .expect("projection");
    assert_eq!(out.scenarios.len(), 1);
    let base = &out.scenarios[0];
    assert_eq!(base.name, "base");
    // Yearly points: months 0, 12 and 24.
    let months: Vec<u32> = base.points.iter().map(|p| p.point.month).collect();
    assert_eq!(months, vec![0, 12, 24]);
    // Each point carries its date, so the dashboard does not compute dates.
    let dates: Vec<Option<Date>> = base.points.iter().map(|p| p.date).collect();
    assert_eq!(
        dates,
        vec![
            Some(date(2026, 12, 8)),
            Some(date(2027, 12, 8)),
            Some(date(2028, 12, 8))
        ]
    );
    assert_eq!(base.points[1].point.real, dec("22000.00"));
    assert_eq!(base.points[2].point.contributed, dec("24000.00"));
    assert_eq!(base.goals[0].month, Some(6));
    assert!(out.warnings.iter().any(|w| w.code == "nominal_unavailable"));
    assert_eq!(
        out.assumptions_used.sources["expected_volatility"],
        "missing"
    );

    // The simulation asks for the volatility of every class.
    let err = projection(&f.service, Some(SimulationRequest::default()), None)
        .await
        .expect_err("no volatility");
    assert_eq!(err.code, AppErrorCode::AssumptionsMissing);

    // Zero volatility gives the deterministic projection in every percentile.
    let zero = projection(&f.service, Some(SimulationRequest::default()), Some("0"))
        .await
        .expect("simulation");
    assert_eq!(
        zero.assumptions_used.sources["expected_volatility"],
        "input"
    );
    let sim = zero.simulation.expect("simulation block");
    assert_eq!(sim.runs, 1000);
    let at12 = sim
        .bands
        .iter()
        .find(|b| b.band.month == 12)
        .expect("month 12");
    assert_eq!(at12.date, Some(date(2027, 12, 8)));
    assert_eq!(
        (at12.band.p10, at12.band.p50, at12.band.p90),
        (dec("22000.00"), dec("22000.00"), dec("22000.00"))
    );

    // The same seed gives the same result.
    let request = SimulationRequest {
        runs: Some(200),
        seed: Some(42),
    };
    let a = projection(&f.service, Some(request.clone()), Some("15"))
        .await
        .expect("a");
    let b = projection(&f.service, Some(request), Some("15"))
        .await
        .expect("b");
    assert_eq!(a.simulation, b.simulation);
}

#[tokio::test]
async fn goal_upsert_validates_scope_and_is_undone() {
    let f = fixture().await;
    let err = create_goal(
        &f.service,
        goal_input("Meta", Some("class:inexistente"), "1000", None),
    )
    .await
    .expect_err("unknown class");
    assert_eq!(err.code, AppErrorCode::ValidationFailed);

    let out = create_goal(
        &f.service,
        goal_input("Meta de ações", Some("class:acoes_br"), "6000", None),
    )
    .await
    .expect("goal");
    let list = goals(&f.service).await;
    assert_eq!(list.items[0].current_brl, dec("3000.00"));
    assert_eq!(list.items[0].progress_pct, Some(dec("50.00")));

    undo(&f.service, out.audit_id.expect("audited"))
        .await
        .expect("undo");
    assert!(goals(&f.service).await.items.is_empty());
}

// ============================================================================
// 6. Scenarios
// ============================================================================

fn scenario_input(name: &str, dry_run: bool) -> ScenarioCreateInput {
    ScenarioCreateInput {
        name: name.into(),
        notes: Some("Hipótese de teste".into()),
        dry_run,
        idempotency_key: None,
    }
}

async fn create_scenario(
    service: &AppService,
    input: ScenarioCreateInput,
) -> Result<pfip_app::capabilities::scenarios::ScenarioOutput, AppError> {
    service
        .execute::<ScenarioCreate>(actor(), TokenProfile::Full, input)
        .await
}

async fn discard(service: &AppService, id: i64) -> Option<i64> {
    service
        .execute::<ScenarioDiscard>(
            actor(),
            TokenProfile::Full,
            ScenarioDiscardInput {
                scenario: id,
                confirm: true,
                reason: Some("Hipótese descartada".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("discard")
        .audit_id
}

async fn diff(service: &AppService, id: i64) -> Result<Value, AppError> {
    service
        .execute::<ScenarioDiff>(
            actor(),
            TokenProfile::Full,
            ScenarioDiffInput {
                scenario: id,
                as_of: None,
            },
        )
        .await
        .map(|o| serde_json::to_value(o).expect("json"))
}

async fn exposure_in(service: &AppService, scenario: i64) -> Result<Value, AppError> {
    service
        .call_json(
            "exposure_get",
            actor(),
            TokenProfile::Full,
            json!({ "dimension": "class", "scope": "investable", "scenario": scenario }),
        )
        .await
}

#[tokio::test]
async fn a_write_in_a_scenario_does_not_reach_the_main_database() {
    let f = fixture().await;
    let id = create_scenario(&f.service, scenario_input("Vender as ações", false))
        .await
        .expect("create")
        .scenario
        .id;

    // Sell the stock in the scenario only.
    f.service
        .execute_in_scenario::<EntryRecord>(
            id,
            actor(),
            TokenProfile::Full,
            EntryRecordInput {
                entries: vec![entry(
                    f.account,
                    f.stock,
                    EntryType::Sell,
                    TODAY,
                    "100",
                    "30",
                )],
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("sell in the scenario");

    // Main: the stock is still there.
    let main = exposure(&f.service, ExposureDimension::Class).await;
    assert_eq!(
        item(&main["items"], "acoes_br")["value_brl"],
        json!("3000.00")
    );

    // Through the JSON route, with `scenario`, the answer says where it was computed.
    let in_scenario = exposure_in(&f.service, id).await.expect("in the scenario");
    assert_eq!(
        in_scenario["scenario"],
        json!({ "id": id, "name": "Vender as ações" })
    );
    assert!(
        in_scenario["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["key"] != json!("acoes_br"))
    );

    // The diff, in domain terms.
    let d = diff(&f.service, id).await.expect("diff");
    assert_eq!(d["entries"]["total"], json!(1));
    assert_eq!(d["entries"]["items"][0]["change"], json!("created"));
    let position = d["positions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["asset_id"] == json!(f.stock))
        .expect("stock changed");
    assert_eq!(position["main_quantity"], json!("100"));
    assert_eq!(position["scenario_quantity"], json!("0"));
    assert!(d["policy"].is_null());
}

#[tokio::test]
async fn scenario_diff_compares_allocation_voided_entries_policy_and_goal_dates() {
    let f = fixture().await;
    set_policy(&f.service, flat_assumptions(), json!({}))
        .await
        .expect("policy");
    // 10000 + 1000 a month reaches 16000 in month 6 (2027-06-08).
    let goal = create_goal(
        &f.service,
        goal_input("Reserva da casa", None, "16000", None),
    )
    .await
    .expect("goal")
    .goal
    .id;
    let id = create_scenario(&f.service, scenario_input("Sem as ações", false))
        .await
        .expect("create")
        .scenario
        .id;

    // In the scenario: void the stock purchase and set a 20/20/60 policy.
    let entries = f
        .service
        .call_json("entry_list", actor(), TokenProfile::Full, json!({}))
        .await
        .expect("entry_list");
    let stock_buy = entries["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["asset_id"] == json!(f.stock))
        .expect("stock purchase")["id"]
        .as_i64()
        .unwrap();
    f.service
        .execute_in_scenario::<EntryVoid>(
            id,
            actor(),
            TokenProfile::Full,
            EntryVoidInput {
                id: stock_buy,
                confirm: true,
                reason: Some("Hipótese: vender tudo".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("void in the scenario");
    f.service
        .execute_in_scenario::<PolicySet>(
            id,
            actor(),
            TokenProfile::Full,
            PolicySetInput {
                effective_from: date(2026, 1, 1),
                targets: vec![
                    target("acoes_br", "20"),
                    target("fiis", "20"),
                    target("renda_fixa", "60"),
                ],
                rules: Some(PolicyRules {
                    assumptions: flat_assumptions(),
                    ..PolicyRules::default()
                }),
                text: None,
                confirm: true,
                reason: Some("Política do cenário".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("policy in the scenario");

    let d = diff(&f.service, id).await.expect("diff");

    // Investable: 3000 + 1000 + 6000 in the main database, 1000 + 6000 in the scenario.
    assert_eq!(d["investable"]["main_brl"], json!("10000.00"));
    assert_eq!(d["investable"]["scenario_brl"], json!("7000.00"));

    // Allocation by class: stocks leave; 1000 ÷ 7000 and 6000 ÷ 7000.
    let class = |code: &str| {
        d["allocation"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["class_code"] == json!(code))
            .unwrap_or_else(|| panic!("class {code}"))
            .clone()
    };
    let stocks = class("acoes_br");
    assert_eq!(stocks["main_value_brl"], json!("3000.00"));
    assert_eq!(stocks["scenario_value_brl"], json!("0.00"));
    assert_eq!(stocks["main_pct"], json!("30.00"));
    assert_eq!(stocks["scenario_pct"], json!("0.00"));
    assert_eq!(class("fiis")["scenario_pct"], json!("14.29"));
    assert_eq!(class("renda_fixa")["scenario_pct"], json!("85.71"));

    // The voided purchase is the only entry change.
    assert_eq!(d["entries"]["total"], json!(1));
    assert_eq!(d["entries"]["items"][0]["change"], json!("voided"));
    assert_eq!(d["entries"]["items"][0]["entry"]["id"], json!(stock_buy));

    // Policy version 1 in the main database, 2 in the scenario.
    assert_eq!(d["policy"]["main"]["version"], json!(1));
    assert_eq!(d["policy"]["scenario"]["version"], json!(2));

    // Goal: 7000 + 1000 a month reaches 16000 in month 9 (2027-09-08).
    assert_eq!(
        d["goals"],
        json!([{
            "goal_id": goal,
            "name": "Reserva da casa",
            "main_date": "2027-06-08",
            "scenario_date": "2027-09-08"
        }])
    );

    // The main database is untouched.
    let main = exposure(&f.service, ExposureDimension::Class).await;
    assert_eq!(
        item(&main["items"], "acoes_br")["value_brl"],
        json!("3000.00")
    );
}

#[tokio::test]
async fn tools_without_scenario_refuse_it() {
    let f = fixture().await;
    let id = create_scenario(&f.service, scenario_input("Teste", false))
        .await
        .expect("create")
        .scenario
        .id;
    let err = f
        .service
        .call_json(
            "alert_list",
            actor(),
            TokenProfile::Full,
            json!({ "scenario": id }),
        )
        .await
        .expect_err("alerts live on the main database");
    assert_eq!(err.code, AppErrorCode::NotSupported);
    let err = f
        .service
        .execute_in_scenario::<AlertList>(
            id,
            actor(),
            TokenProfile::Full,
            AlertListInput::default(),
        )
        .await
        .expect_err("typed route too");
    assert_eq!(err.code, AppErrorCode::NotSupported);
    let err = exposure_in(&f.service, 999)
        .await
        .expect_err("unknown scenario");
    assert_eq!(err.code, AppErrorCode::NotFound);
}

#[tokio::test]
async fn unattended_cannot_create_scenarios() {
    let f = fixture().await;
    let err = f
        .service
        .execute::<ScenarioCreate>(
            actor(),
            TokenProfile::Unattended,
            scenario_input("Rotina", false),
        )
        .await
        .expect_err("refused");
    assert_eq!(err.code, AppErrorCode::NotSupported);
}

#[tokio::test]
async fn at_most_five_open_scenarios_and_undo_of_create_discards() {
    let f = fixture().await;
    let mut ids = Vec::new();
    for n in 1..=5 {
        let out = create_scenario(&f.service, scenario_input(&format!("Cenário {n}"), false))
            .await
            .expect("create");
        ids.push(out.scenario.id);
    }
    let err = create_scenario(&f.service, scenario_input("Sexto", false))
        .await
        .expect_err("limit");
    assert_eq!(err.code, AppErrorCode::LimitExceeded);
    let err = create_scenario(&f.service, scenario_input("Sexto", true))
        .await
        .expect_err("dry_run checks the limit too");
    assert_eq!(err.code, AppErrorCode::LimitExceeded);

    // Undoing a creation discards that scenario and frees a place.
    discard(&f.service, ids[4]).await;
    let out = create_scenario(&f.service, scenario_input("Desfeito", false))
        .await
        .expect("create after discard");
    undo(&f.service, out.audit_id.expect("audited"))
        .await
        .expect("undo create");
    let list = f
        .service
        .execute::<ScenarioList>(actor(), TokenProfile::Full, ScenarioListInput::default())
        .await
        .expect("list");
    assert_eq!(list.items.len(), 4);
    assert_eq!(list.max_open, 5);
    assert!(list.items.iter().all(|s| s.copy_available));
}

#[tokio::test]
async fn discarded_scenario_is_reopened_by_undo_and_pruned_after_30_days() {
    let f = fixture().await;
    let id = create_scenario(&f.service, scenario_input("Hipótese", false))
        .await
        .expect("create")
        .scenario
        .id;
    let audit = discard(&f.service, id).await.expect("audited");

    let err = diff(&f.service, id).await.expect_err("discarded");
    assert_eq!(err.code, AppErrorCode::Conflict);
    let err = exposure_in(&f.service, id)
        .await
        .expect_err("no tool runs on a discarded scenario");
    assert_eq!(err.code, AppErrorCode::Conflict);

    // Within 30 days, `audit_undo` reopens it.
    undo(&f.service, audit).await.expect("undo discard");
    diff(&f.service, id).await.expect("open again");

    // Discarded again, the copy stays 30 days and then the backup step removes it.
    let again = discard(&f.service, id).await.expect("audited");
    let day_29 = service_with(&f.store, &f.port, date(2027, 1, 6));
    assert_eq!(prune_discarded_scenarios(&day_29).await.expect("prune"), 0);
    let day_31 = service_with(&f.store, &f.port, date(2027, 1, 8));
    assert_eq!(prune_discarded_scenarios(&day_31).await.expect("prune"), 1);
    let list = day_31
        .execute::<ScenarioList>(
            actor(),
            TokenProfile::Full,
            ScenarioListInput {
                include_discarded: true,
            },
        )
        .await
        .expect("list");
    assert_eq!(list.items.len(), 1);
    assert!(!list.items[0].copy_available);

    // Without the copy, the undo of the discard cannot reopen it.
    let err = undo(&day_31, again).await.expect_err("copy gone");
    assert_eq!(err.code, AppErrorCode::Conflict);
}

// ============================================================================
// 7. risk_check
// ============================================================================

async fn live_alerts(service: &AppService) -> Vec<AlertRecord> {
    service
        .store()
        .with_read(|r| {
            r.list_alerts(&AlertFilter {
                statuses: vec![AlertStatus::Open, AlertStatus::Seen, AlertStatus::Dismissed],
                ..AlertFilter::default()
            })
        })
        .await
        .expect("list alerts")
}

#[tokio::test]
async fn risk_check_raises_and_resolves_the_concentration_alert() {
    let f = fixture().await;
    set_policy(&f.service, json!({}), json!({ "max_asset_pct": "50" }))
        .await
        .expect("policy");
    let summary = run_alert_routine(&f.service, "risk_check")
        .await
        .expect("run");
    assert_eq!(summary["created"], json!(1), "{summary}");
    let live = live_alerts(&f.service).await;
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].kind, AlertKind::ConcentrationLimit);
    assert_eq!(
        live[0].group_key,
        format!("concentration_limit:asset:{}", f.cdb)
    );
    // Title and body without money; the values are in `data`.
    assert!(!live[0].title.contains("R$") && !live[0].body.contains("R$"));
    assert_eq!(live[0].data["excess_brl"], json!("1000.00"));

    // The same run again changes nothing.
    let summary = run_alert_routine(&f.service, "risk_check")
        .await
        .expect("run");
    assert_eq!(summary["created"], json!(0), "{summary}");

    // A ceiling at the share resolves it.
    set_policy(&f.service, json!({}), json!({ "max_asset_pct": "60" }))
        .await
        .expect("policy");
    let summary = run_alert_routine(&f.service, "risk_check")
        .await
        .expect("run");
    assert_eq!(summary["resolved"], json!(1), "{summary}");
    assert!(live_alerts(&f.service).await.is_empty());
}

#[tokio::test]
async fn risk_check_reserve_by_amount_and_in_months_without_cash_flow() {
    let f = fixture().await;
    // Nothing is immediately available: the reserve of 1000 is short.
    set_policy(
        &f.service,
        json!({}),
        json!({ "reserve": { "amount": "1000" } }),
    )
    .await
    .expect("policy");
    let summary = run_alert_routine(&f.service, "risk_check")
        .await
        .expect("run");
    assert_eq!(summary["created"], json!(1), "{summary}");
    assert_eq!(
        live_alerts(&f.service).await[0].kind,
        AlertKind::ReserveShortfall
    );

    // In months of expenses, without cash flow: not evaluated, the alert stays, and the
    // summary says why.
    set_policy(
        &f.service,
        json!({}),
        json!({ "reserve": { "months_of_expenses": "6" } }),
    )
    .await
    .expect("policy");
    let summary = run_alert_routine(&f.service, "risk_check")
        .await
        .expect("run");
    assert_eq!(summary["resolved"], json!(0), "{summary}");
    assert!(
        summary["notes"][0]
            .as_str()
            .is_some_and(|n| n.contains("reserva não foi avaliada")),
        "{summary}"
    );
    assert_eq!(live_alerts(&f.service).await.len(), 1);
}
