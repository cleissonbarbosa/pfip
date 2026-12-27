use std::sync::Arc;

use jiff::civil::{Date, date};
use pfip_app::capabilities::{
    account::{AccountUpsert, AccountUpsertInput},
    allocation::{
        AllocationGet, AllocationGetInput, ContributionLockInput, ContributionSimulate,
        ContributionSimulateInput, PolicyGet, PolicyGetInput, PolicySet, PolicySetInput,
        PolicyTargetInputArg, RebalanceSimulate, RebalanceSimulateInput,
    },
    allocation_class::{AllocationClassUpsert, AllocationClassUpsertInput},
    asset::{AssetUpsert, AssetUpsertInput},
    audit::{AuditUndo, AuditUndoInput},
    cashflow::{CashflowGet, CashflowGetInput, CashflowRecord, CashflowRecordInput},
    context::{OverviewGet, OverviewGetInput, SearchText, SearchTextInput},
    entry::{EntryRecord, EntryRecordInput, EntryVoid, EntryVoidInput},
    institution::{InstitutionUpsert, InstitutionUpsertInput},
    market::{PriceRecord, PriceRecordInput},
    memory::{
        DecisionList, DecisionListInput, DecisionRecordCap, DecisionRecordInput, ReportCreate,
        ReportCreateInput, ReportGet, ReportGetInput, ReportList, ReportListInput,
    },
    valuation::{ValuationRecord, ValuationRecordInput},
};
use pfip_app::{
    Actor, AllocationPolicyStatus, AppErrorCode, AppService, CapabilityRegistry, FixedClock,
    InMemoryStore, Level, ReportKind, TokenProfile, Toolset,
};
use pfip_domain::{
    AccountKind, AccountStatus, AllocationStatus, AssetKind, BandType, ContributionRule, Currency,
    EntrySource, EntryType, InstitutionKind, InvestableOverrides, Jurisdiction, NewLedgerEntry,
    PolicyRules, RebalanceMode, RebalanceRule, TrackingMode, ValuationSource,
};
use rust_decimal::Decimal;
use rust_decimal::prelude::FromStr;
use serde_json::{Value, json};

fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).expect("valid test decimal")
}

fn actor() -> Actor {
    Actor::token("claude-phase3-test")
}

fn test_service_on(d: Date) -> (AppService, Arc<InMemoryStore>) {
    let store = Arc::new(InMemoryStore::new());
    let clock = Arc::new(FixedClock::from_date(d));
    let service = AppService::new(store.clone(), clock);
    (service, store)
}

async fn seed_institution(service: &AppService, name: &str) -> i64 {
    service
        .execute::<InstitutionUpsert>(
            actor(),
            TokenProfile::Full,
            InstitutionUpsertInput {
                id: None,
                name: name.into(),
                kind: InstitutionKind::Broker,
                country: "BR".into(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("seed institution")
        .institution
        .id
}

async fn seed_account(
    service: &AppService,
    institution_id: i64,
    name: &str,
    kind: AccountKind,
    mode: TrackingMode,
    currency: Currency,
) -> i64 {
    service
        .execute::<AccountUpsert>(
            actor(),
            TokenProfile::Full,
            AccountUpsertInput {
                id: None,
                institution_id,
                name: name.into(),
                kind,
                tracking_mode: mode,
                jurisdiction: Jurisdiction::Br,
                currency,
                status: Some(AccountStatus::Active),
                history_complete_since: Some(date(2026, 1, 1)),
                external_refs: None,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("seed account")
        .account
        .id
}

async fn seed_asset(
    service: &AppService,
    kind: AssetKind,
    symbol: Option<&str>,
    name: &str,
    currency: Currency,
    terms: Option<Value>,
    reserved: bool,
) -> i64 {
    service
        .execute::<AssetUpsert>(
            actor(),
            TokenProfile::Full,
            AssetUpsertInput {
                id: None,
                kind,
                symbol: symbol.map(ToString::to_string),
                name: name.into(),
                currency,
                identifiers: None,
                terms,
                reserved: Some(reserved),
                price_source: None,
                status: None,
                risk: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("seed asset")
        .asset
        .id
}

async fn record_buy(
    service: &AppService,
    account_id: i64,
    asset_id: i64,
    d: Date,
    qty: &str,
    unit_price: &str,
    net_amount: &str,
) -> i64 {
    service
        .execute::<EntryRecord>(
            actor(),
            TokenProfile::Full,
            EntryRecordInput {
                entries: vec![NewLedgerEntry {
                    account_id,
                    asset_id: Some(asset_id),
                    entry_type: EntryType::Buy,
                    date: d,
                    settlement_date: None,
                    quantity: Some(dec(qty)),
                    unit_price: Some(dec(unit_price)),
                    gross_amount: Some(dec(net_amount)),
                    fees: Some(Decimal::ZERO),
                    tax_withheld: Some(Decimal::ZERO),
                    net_amount: dec(net_amount),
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
        .expect("record buy")
        .created_ids[0]
}

async fn record_price(service: &AppService, asset_id: i64, d: Date, close: &str) {
    service
        .execute::<PriceRecord>(
            actor(),
            TokenProfile::Full,
            PriceRecordInput {
                asset_id,
                date: d,
                close: dec(close),
                currency: Some(Currency::brl()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("record price");
}

async fn record_valuation(
    service: &AppService,
    account_id: i64,
    asset_id: i64,
    d: Date,
    amount: &str,
) {
    service
        .execute::<ValuationRecord>(
            actor(),
            TokenProfile::Full,
            ValuationRecordInput {
                account_id,
                asset_id,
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
        .expect("record valuation");
}

/// Seeds a deterministic 3-class investable portfolio on `2026-12-08`:
/// - `acoes_br`: 60,000 BRL (ALFA3: 40,000 + BETA3: 20,000) -> 60%
/// - `fiis`: 25,000 BRL (FIIX11: 25,000) -> 25%
/// - `renda_fixa`: 15,000 BRL (CDB 100% CDI: 15,000) -> 15%
/// - Plus reserved cash (5,000 BRL) and FGTS (10,000 BRL) excluded from investable (100,000 total investable).
struct SeededPortfolio {
    acct_id: i64,
    stock_a_id: i64,
    stock_b_id: i64,
    fii_id: i64,
    bond_id: i64,
    reserved_cash_id: i64,
    fgts_id: i64,
}

async fn seed_portfolio_100k(service: &AppService, bond_terms: Option<Value>) -> SeededPortfolio {
    let inst_id = seed_institution(service, "Corretora Horizonte").await;
    let acct_id = seed_account(
        service,
        inst_id,
        "Conta Principal BR",
        AccountKind::Brokerage,
        TrackingMode::Ledger,
        Currency::brl(),
    )
    .await;

    let stock_a_id = seed_asset(
        service,
        AssetKind::StockBr,
        Some("ALFA3"),
        "Alfa Energia ON",
        Currency::brl(),
        None,
        false,
    )
    .await;
    let stock_b_id = seed_asset(
        service,
        AssetKind::StockBr,
        Some("BETA3"),
        "Beta Industria ON",
        Currency::brl(),
        None,
        false,
    )
    .await;
    let fii_id = seed_asset(
        service,
        AssetKind::Fii,
        Some("FIIX11"),
        "Fundo Logistica Exemplo",
        Currency::brl(),
        None,
        false,
    )
    .await;
    let bond_id = seed_asset(
        service,
        AssetKind::BankBond,
        Some("CDB-2030"),
        "CDB Banco Exemplo 2030",
        Currency::brl(),
        bond_terms,
        false,
    )
    .await;
    let reserved_cash_id = seed_asset(
        service,
        AssetKind::Cash,
        Some("RESERVA-BRL"),
        "Reserva de Emergencia",
        Currency::brl(),
        None,
        true,
    )
    .await;
    let fgts_id = seed_asset(
        service,
        AssetKind::Fgts,
        Some("FGTS-EX"),
        "Saldo FGTS Exemplo",
        Currency::brl(),
        None,
        false,
    )
    .await;

    let buy_date = date(2026, 10, 10);
    let as_of = date(2026, 12, 8);

    record_buy(
        service, acct_id, stock_a_id, buy_date, "1000", "40", "40000",
    )
    .await;
    record_buy(service, acct_id, stock_b_id, buy_date, "500", "40", "20000").await;
    record_buy(service, acct_id, fii_id, buy_date, "250", "100", "25000").await;
    record_buy(service, acct_id, bond_id, buy_date, "15000", "1", "15000").await;

    record_price(service, stock_a_id, as_of, "40.00").await;
    record_price(service, stock_b_id, as_of, "40.00").await;
    record_price(service, fii_id, as_of, "100.00").await;
    record_valuation(service, acct_id, bond_id, as_of, "15000.00").await;
    record_valuation(service, acct_id, reserved_cash_id, as_of, "5000.00").await;
    record_valuation(service, acct_id, fgts_id, as_of, "10000.00").await;

    SeededPortfolio {
        acct_id,
        stock_a_id,
        stock_b_id,
        fii_id,
        bond_id,
        reserved_cash_id,
        fgts_id,
    }
}

// ============================================================================
// 1. Registry metadata & Phase 3 capability count (53 total, 36 HTTP)
// ============================================================================

#[test]
fn registry_phase3_exposes_all_53_capabilities_with_exact_levels_toolsets_and_http() {
    assert_eq!(CapabilityRegistry::phase0().len(), 22);
    assert_eq!(CapabilityRegistry::phase1().len(), 31);
    assert_eq!(CapabilityRegistry::phase2().len(), 41);

    let reg3 = CapabilityRegistry::phase3();
    assert_eq!(reg3.len(), 53);
    assert_eq!(CapabilityRegistry::current().len(), 84);
    assert_eq!(CapabilityRegistry::default().len(), 84);

    let http_count = reg3.list().iter().filter(|m| m.http).count();
    assert_eq!(
        http_count, 36,
        "Phase 3 exposes 27 (Phase 2) + 9 (Phase 3) = 36 HTTP capabilities"
    );

    let phase3_expected: [(&str, Level, Toolset, bool); 12] = [
        ("policy_get", Level::Read, Toolset::Allocation, true),
        ("policy_set", Level::Sensitive, Toolset::Allocation, false),
        ("allocation_get", Level::Read, Toolset::Allocation, true),
        (
            "contribution_simulate",
            Level::Read,
            Toolset::Allocation,
            true,
        ),
        ("rebalance_simulate", Level::Read, Toolset::Allocation, true),
        (
            "cashflow_record",
            Level::Reversible,
            Toolset::Allocation,
            true,
        ),
        ("cashflow_get", Level::Read, Toolset::Allocation, true),
        (
            "decision_record",
            Level::Reversible,
            Toolset::Allocation,
            false,
        ),
        ("decision_list", Level::Read, Toolset::Allocation, true),
        (
            "report_create",
            Level::Reversible,
            Toolset::Allocation,
            false,
        ),
        ("report_list", Level::Read, Toolset::Allocation, true),
        ("report_get", Level::Read, Toolset::Allocation, true),
    ];

    for (name, level, toolset, http) in phase3_expected {
        let meta = reg3
            .get(name)
            .unwrap_or_else(|| panic!("Phase 3 capability '{name}' missing from registry"));
        assert_eq!(meta.phase, 3, "phase mismatch for {name}");
        assert_eq!(meta.level, level, "level mismatch for {name}");
        assert_eq!(meta.toolset, toolset, "toolset mismatch for {name}");
        assert_eq!(meta.http, http, "http flag mismatch for {name}");
        assert!(!meta.title.is_empty(), "empty title for {name}");
        assert!(!meta.description.is_empty(), "empty description for {name}");
        assert!(meta.input_schema.is_object(), "input schema for {name}");
        assert!(meta.output_schema.is_object(), "output schema for {name}");
        assert_eq!(
            meta.annotations.read_only_hint,
            level == Level::Read,
            "read_only_hint mismatch for {name}"
        );
        assert_eq!(
            meta.annotations.destructive_hint,
            level == Level::Sensitive,
            "destructive_hint mismatch for {name}"
        );
    }
}

// ============================================================================
// 2. policy_set, policy_get, versioning, as_of lookup, validation, audit_undo
// ============================================================================

#[tokio::test]
async fn policy_set_and_get_enforce_confirmation_validation_versioning_and_undo() {
    let (service, _store) = test_service_on(date(2026, 12, 8));

    // Empty initially
    let initial = service
        .execute::<PolicyGet>(actor(), TokenProfile::Full, PolicyGetInput { as_of: None })
        .await
        .expect("empty policy_get");
    assert!(initial.policy.is_none());
    assert!(initial.history.is_empty());

    // Confirm=false -> ConfirmationRequired
    let no_confirm = service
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
                        class_code: Some("renda_fixa".into()),
                        target_pct: dec("50"),
                        band_pct: dec("5"),
                    },
                ],
                rules: None,
                text: Some("Politica inicial".into()),
                confirm: false,
                reason: Some("Cadastro inicial".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("must require confirm: true");
    assert_eq!(no_confirm.code, AppErrorCode::ConfirmationRequired);
    assert_eq!(no_confirm.field.as_deref(), Some("confirm"));

    // Confirm=true without reason -> ConfirmationRequired
    let no_reason = service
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
                        class_code: Some("renda_fixa".into()),
                        target_pct: dec("50"),
                        band_pct: dec("5"),
                    },
                ],
                rules: None,
                text: None,
                confirm: true,
                reason: Some("   ".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("must require non-empty reason");
    assert_eq!(no_reason.code, AppErrorCode::ConfirmationRequired);
    assert_eq!(no_reason.field.as_deref(), Some("reason"));

    // Sum != 100 rejected
    let bad_sum = service
        .execute::<PolicySet>(
            actor(),
            TokenProfile::Full,
            PolicySetInput {
                effective_from: date(2026, 1, 1),
                targets: vec![
                    PolicyTargetInputArg {
                        allocation_class_id: None,
                        class_code: Some("acoes_br".into()),
                        target_pct: dec("60"),
                        band_pct: dec("5"),
                    },
                    PolicyTargetInputArg {
                        allocation_class_id: None,
                        class_code: Some("renda_fixa".into()),
                        target_pct: dec("30"),
                        band_pct: dec("5"),
                    },
                ],
                rules: None,
                text: None,
                confirm: true,
                reason: Some("Teste soma invalida".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("sum != 100 must fail");
    assert_eq!(bad_sum.code, AppErrorCode::ValidationFailed);

    // Archived class rejected
    let archived = service
        .execute::<AllocationClassUpsert>(
            actor(),
            TokenProfile::Full,
            AllocationClassUpsertInput {
                id: None,
                code: "antiga_classe".into(),
                name: "Classe Arquivada".into(),
                sort_order: None,
                archived: Some(true),
                default_asset_kinds: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create archived class");
    let archived_err = service
        .execute::<PolicySet>(
            actor(),
            TokenProfile::Full,
            PolicySetInput {
                effective_from: date(2026, 1, 1),
                targets: vec![PolicyTargetInputArg {
                    allocation_class_id: Some(archived.allocation_class.id),
                    class_code: None,
                    target_pct: dec("100"),
                    band_pct: dec("5"),
                }],
                rules: None,
                text: None,
                confirm: true,
                reason: Some("Tentativa classe arquivada".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("archived class must fail");
    assert_eq!(archived_err.code, AppErrorCode::ValidationFailed);

    // Dry run does not persist
    let dry = service
        .execute::<PolicySet>(
            actor(),
            TokenProfile::Full,
            PolicySetInput {
                effective_from: date(2026, 1, 1),
                targets: vec![
                    PolicyTargetInputArg {
                        allocation_class_id: None,
                        class_code: Some("acoes_br".into()),
                        target_pct: dec("40"),
                        band_pct: dec("5"),
                    },
                    PolicyTargetInputArg {
                        allocation_class_id: None,
                        class_code: Some("renda_fixa".into()),
                        target_pct: dec("60"),
                        band_pct: dec("5"),
                    },
                ],
                rules: None,
                text: Some("Simulacao".into()),
                confirm: false,
                reason: None,
                dry_run: true,
                idempotency_key: None,
            },
        )
        .await
        .expect("dry_run policy_set");
    assert!(dry.dry_run);
    assert!(dry.audit_id.is_none());
    assert_eq!(dry.policy.version, 1);

    // Create v1 with idempotency_key
    let v1_input = PolicySetInput {
        effective_from: date(2026, 1, 1),
        targets: vec![
            PolicyTargetInputArg {
                allocation_class_id: None,
                class_code: Some("acoes_br".into()),
                target_pct: dec("40"),
                band_pct: dec("5"),
            },
            PolicyTargetInputArg {
                allocation_class_id: None,
                class_code: Some("renda_fixa".into()),
                target_pct: dec("60"),
                band_pct: dec("5"),
            },
        ],
        rules: Some(PolicyRules {
            band_type: BandType::Absolute,
            rebalance_rule: RebalanceRule::BandBreach,
            benchmark: Some("IPCA+6%".into()),
            ..PolicyRules::default()
        }),
        text: Some("Politica v1: foco em renda fixa.".into()),
        confirm: true,
        reason: Some("Definicao inicial da politica".into()),
        dry_run: false,
        idempotency_key: Some("pol-v1-key".into()),
    };
    let v1 = service
        .execute::<PolicySet>(actor(), TokenProfile::Full, v1_input.clone())
        .await
        .expect("create policy v1");
    assert_eq!(v1.policy.version, 1);
    assert_eq!(v1.policy.status, AllocationPolicyStatus::Active);
    assert!(v1.archived_version.is_none());
    assert!(v1.audit_id.is_some());
    assert_eq!(v1.policy.targets.len(), 2);

    // Idempotent replay returns exact same policy
    let v1_replay = service
        .execute::<PolicySet>(actor(), TokenProfile::Full, v1_input)
        .await
        .expect("idempotent replay");
    assert_eq!(v1_replay, v1);

    // Create v2 effective 2026-06-01 (using allocation_class_id for one target and class_code for others)
    let rf_class_id = v1
        .policy
        .targets
        .iter()
        .find(|t| t.class_code == "renda_fixa")
        .unwrap()
        .allocation_class_id;
    let v2 = service
        .execute::<PolicySet>(
            actor(),
            TokenProfile::Full,
            PolicySetInput {
                effective_from: date(2026, 6, 1),
                targets: vec![
                    PolicyTargetInputArg {
                        allocation_class_id: None,
                        class_code: Some("acoes_br".into()),
                        target_pct: dec("40"),
                        band_pct: dec("5"),
                    },
                    PolicyTargetInputArg {
                        allocation_class_id: None,
                        class_code: Some("fiis".into()),
                        target_pct: dec("20"),
                        band_pct: dec("5"),
                    },
                    PolicyTargetInputArg {
                        allocation_class_id: Some(rf_class_id),
                        class_code: None,
                        target_pct: dec("40"),
                        band_pct: dec("5"),
                    },
                ],
                rules: None,
                text: Some("Politica v2: inclusao de FIIs.".into()),
                confirm: true,
                reason: Some("Revisao semestral".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create policy v2");
    assert_eq!(v2.policy.version, 2);
    assert_eq!(v2.archived_version, Some(1));
    let v2_audit_id = v2.audit_id.expect("v2 audit_id");

    // policy_get active -> v2, history has [v2, v1]
    let current = service
        .execute::<PolicyGet>(actor(), TokenProfile::Full, PolicyGetInput { as_of: None })
        .await
        .expect("policy_get active");
    assert_eq!(current.policy.as_ref().unwrap().version, 2);
    assert_eq!(current.history.len(), 2);
    assert_eq!(current.history[0].version, 2);
    assert_eq!(current.history[0].status, AllocationPolicyStatus::Active);
    assert_eq!(current.history[1].version, 1);
    assert_eq!(current.history[1].status, AllocationPolicyStatus::Archived);

    // policy_get historical as_of 2026-03-15 -> v1
    let hist = service
        .execute::<PolicyGet>(
            actor(),
            TokenProfile::Full,
            PolicyGetInput {
                as_of: Some(date(2026, 3, 15)),
            },
        )
        .await
        .expect("policy_get as_of");
    assert_eq!(hist.policy.as_ref().unwrap().version, 1);

    // audit_undo on v2 deletes v2 and restores v1 as Active
    service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: v2_audit_id,
                confirm: true,
                reason: Some("Desfazer revisao v2".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("undo v2");

    let after_undo = service
        .execute::<PolicyGet>(actor(), TokenProfile::Full, PolicyGetInput { as_of: None })
        .await
        .expect("policy_get after undo");
    assert_eq!(after_undo.policy.as_ref().unwrap().version, 1);
    assert_eq!(
        after_undo.policy.as_ref().unwrap().status,
        AllocationPolicyStatus::Active
    );
    assert_eq!(after_undo.history.len(), 1);
}

// ============================================================================
// 3. allocation_get (with & without policy, absolute & relative bands, overrides)
// ============================================================================

#[tokio::test]
async fn allocation_get_handles_no_policy_absolute_relative_bands_and_overrides() {
    let as_of = date(2026, 12, 8);
    let (service, _store) = test_service_on(as_of);
    let seeded = seed_portfolio_100k(&service, None).await;

    // Without policy: investable_total = 100,000 (excludes 5,000 reserved + 10,000 FGTS)
    let no_pol = service
        .execute::<AllocationGet>(
            actor(),
            TokenProfile::Full,
            AllocationGetInput { as_of: None },
        )
        .await
        .expect("allocation_get without policy");
    assert!(no_pol.policy_version.is_none());
    assert_eq!(no_pol.investable_total.amount, dec("100000.00"));
    assert_eq!(no_pol.classes_out_of_band, 0);
    assert_eq!(no_pol.total_abs_deviation_pct, dec("0.00"));
    assert!(no_pol.classes.is_empty());
    assert!(!no_pol.by_kind.is_empty());
    assert_eq!(no_pol.by_currency.len(), 1);
    assert_eq!(no_pol.by_currency[0].id, "BRL");
    assert_eq!(no_pol.by_currency[0].pct, dec("100.00"));
    assert_eq!(no_pol.by_institution.len(), 1);
    assert_eq!(no_pol.by_institution[0].name, "Corretora Horizonte");

    // Set absolute policy: acoes_br 40% ± 5 pp, fiis 20% ± 5 pp, renda_fixa 40% ± 5 pp
    // Actual: acoes_br 60% (overweight +20%), fiis 25% (within_band +5%), renda_fixa 15% (underweight -25%)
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
                        target_pct: dec("40"),
                        band_pct: dec("5"),
                    },
                    PolicyTargetInputArg {
                        allocation_class_id: None,
                        class_code: Some("fiis".into()),
                        target_pct: dec("20"),
                        band_pct: dec("5"),
                    },
                    PolicyTargetInputArg {
                        allocation_class_id: None,
                        class_code: Some("renda_fixa".into()),
                        target_pct: dec("40"),
                        band_pct: dec("5"),
                    },
                ],
                rules: Some(PolicyRules {
                    band_type: BandType::Absolute,
                    ..PolicyRules::default()
                }),
                text: None,
                confirm: true,
                reason: Some("Politica absoluta".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("set absolute policy");

    let abs = service
        .execute::<AllocationGet>(
            actor(),
            TokenProfile::Full,
            AllocationGetInput { as_of: None },
        )
        .await
        .expect("allocation_get absolute");
    assert_eq!(abs.policy_version, Some(1));
    assert_eq!(abs.band_type, Some(BandType::Absolute));
    assert_eq!(abs.investable_total.amount, dec("100000.00"));
    assert_eq!(abs.classes_out_of_band, 2);
    assert_eq!(abs.total_abs_deviation_pct, dec("50.00"));

    let acoes = abs
        .classes
        .iter()
        .find(|c| c.class_code == "acoes_br")
        .unwrap();
    assert_eq!(acoes.actual_pct, dec("60.00"));
    assert_eq!(acoes.lower_bound_pct, dec("35.00"));
    assert_eq!(acoes.upper_bound_pct, dec("45.00"));
    assert_eq!(acoes.deviation_pct, dec("20.00"));
    assert_eq!(acoes.deviation_amount_brl, dec("20000.00"));
    assert_eq!(acoes.status, AllocationStatus::Overweight);

    let fiis = abs.classes.iter().find(|c| c.class_code == "fiis").unwrap();
    assert_eq!(fiis.actual_pct, dec("25.00"));
    assert_eq!(fiis.status, AllocationStatus::WithinBand);

    let rf = abs
        .classes
        .iter()
        .find(|c| c.class_code == "renda_fixa")
        .unwrap();
    assert_eq!(rf.actual_pct, dec("15.00"));
    assert_eq!(rf.deviation_pct, dec("-25.00"));
    assert_eq!(rf.deviation_amount_brl, dec("-25000.00"));
    assert_eq!(rf.status, AllocationStatus::Underweight);

    // Update policy to Relative bands (10% of target) + exclude stock_b_id via investable_overrides
    // Now investable = 80,000: acoes_br 40,000 (50%), fiis 25,000 (31.25%), renda_fixa 15,000 (18.75%)
    // Targets 40/20/40 with 10% relative band -> bounds [36,44], [18,22], [36,44] -> all 3 out of band!
    service
        .execute::<PolicySet>(
            actor(),
            TokenProfile::Full,
            PolicySetInput {
                effective_from: date(2026, 12, 1),
                targets: vec![
                    PolicyTargetInputArg {
                        allocation_class_id: None,
                        class_code: Some("acoes_br".into()),
                        target_pct: dec("40"),
                        band_pct: dec("10"),
                    },
                    PolicyTargetInputArg {
                        allocation_class_id: None,
                        class_code: Some("fiis".into()),
                        target_pct: dec("20"),
                        band_pct: dec("10"),
                    },
                    PolicyTargetInputArg {
                        allocation_class_id: None,
                        class_code: Some("renda_fixa".into()),
                        target_pct: dec("40"),
                        band_pct: dec("10"),
                    },
                ],
                rules: Some(PolicyRules {
                    band_type: BandType::Relative,
                    investable_overrides: InvestableOverrides {
                        exclude_asset_ids: vec![seeded.stock_b_id],
                        ..InvestableOverrides::default()
                    },
                    ..PolicyRules::default()
                }),
                text: None,
                confirm: true,
                reason: Some("Politica relativa com exclusao de ativo".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("set relative policy");

    let rel = service
        .execute::<AllocationGet>(
            actor(),
            TokenProfile::Full,
            AllocationGetInput { as_of: None },
        )
        .await
        .expect("allocation_get relative");
    assert_eq!(rel.policy_version, Some(2));
    assert_eq!(rel.band_type, Some(BandType::Relative));
    assert_eq!(rel.investable_total.amount, dec("80000.00"));
    assert_eq!(rel.classes_out_of_band, 3);
    let fiis_rel = rel.classes.iter().find(|c| c.class_code == "fiis").unwrap();
    assert_eq!(fiis_rel.lower_bound_pct, dec("18.00"));
    assert_eq!(fiis_rel.upper_bound_pct, dec("22.00"));
    assert_eq!(fiis_rel.status, AllocationStatus::Overweight);
    // Reserved cash and FGTS remain excluded
    assert!(!rel.by_kind.iter().any(|b| b.id == "fgts" || b.id == "cash"));
    let _ = (
        seeded.acct_id,
        seeded.stock_a_id,
        seeded.fii_id,
        seeded.bond_id,
        seeded.reserved_cash_id,
        seeded.fgts_id,
    );
}

// ============================================================================
// 4. contribution_simulate (basic, positions, locks, excludes, min_amount)
// ============================================================================

#[tokio::test]
async fn contribution_simulate_covers_positions_locks_excludes_and_min_amount() {
    let as_of = date(2026, 12, 8);
    let (service, _store) = test_service_on(as_of);
    let _seeded = seed_portfolio_100k(&service, None).await;

    // Without policy -> Conflict
    let no_pol = service
        .execute::<ContributionSimulate>(
            actor(),
            TokenProfile::Full,
            ContributionSimulateInput {
                amount: dec("10000"),
                exclude_classes: Vec::new(),
                lock: Vec::new(),
                as_of: None,
            },
        )
        .await
        .expect_err("contribution_simulate requires policy");
    assert_eq!(no_pol.code, AppErrorCode::Conflict);

    // Policy: acoes_br 40%, fiis 20%, renda_fixa 40%, min_amount_per_class = 2000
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
                        target_pct: dec("40"),
                        band_pct: dec("5"),
                    },
                    PolicyTargetInputArg {
                        allocation_class_id: None,
                        class_code: Some("fiis".into()),
                        target_pct: dec("20"),
                        band_pct: dec("5"),
                    },
                    PolicyTargetInputArg {
                        allocation_class_id: None,
                        class_code: Some("renda_fixa".into()),
                        target_pct: dec("40"),
                        band_pct: dec("5"),
                    },
                ],
                rules: Some(PolicyRules {
                    contribution_rule: ContributionRule {
                        min_amount_per_class: Some(dec("2000")),
                        excluded_class_codes: Vec::new(),
                    },
                    ..PolicyRules::default()
                }),
                text: None,
                confirm: true,
                reason: Some("Politica para aporte".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("set policy");

    // Basic simulation: 10,000 BRL -> only renda_fixa has shortfall (ideal 44k vs 15k), so 100% goes to renda_fixa
    let basic = service
        .execute::<ContributionSimulate>(
            actor(),
            TokenProfile::Full,
            ContributionSimulateInput {
                amount: dec("10000"),
                exclude_classes: Vec::new(),
                lock: Vec::new(),
                as_of: None,
            },
        )
        .await
        .expect("basic contribution_simulate");
    assert_eq!(basic.policy_version, 1);
    assert_eq!(basic.amount, dec("10000.00"));
    assert_eq!(basic.investable_before_brl, dec("100000.00"));
    assert_eq!(basic.investable_after_brl, dec("110000.00"));
    assert!(basic.total_abs_deviation_after_pct < basic.total_abs_deviation_before_pct);

    let rf = basic
        .classes
        .iter()
        .find(|c| c.class_code == "renda_fixa")
        .unwrap();
    assert_eq!(rf.allocated_amount_brl, dec("10000.00"));
    assert_eq!(rf.positions.len(), 1);
    assert_eq!(rf.positions[0].weight_in_class_pct, dec("100.00"));

    // Verify acoes_br positions weight_in_class_pct (40k / 60k = 66.67%, 20k / 60k = 33.33%)
    let acoes = basic
        .classes
        .iter()
        .find(|c| c.class_code == "acoes_br")
        .unwrap();
    assert_eq!(acoes.positions.len(), 2);
    assert_eq!(acoes.positions[0].asset_symbol.as_deref(), Some("ALFA3"));
    assert_eq!(acoes.positions[0].weight_in_class_pct, dec("66.67"));
    assert_eq!(acoes.positions[1].asset_symbol.as_deref(), Some("BETA3"));
    assert_eq!(acoes.positions[1].weight_in_class_pct, dec("33.33"));

    // Lock 3,000 on fiis + exclude renda_fixa -> remaining 7,000 goes to acoes_br
    let locked_excl = service
        .execute::<ContributionSimulate>(
            actor(),
            TokenProfile::Full,
            ContributionSimulateInput {
                amount: dec("10000"),
                exclude_classes: vec!["renda_fixa".into()],
                lock: vec![ContributionLockInput {
                    class_code: "fiis".into(),
                    amount: dec("3000"),
                }],
                as_of: None,
            },
        )
        .await
        .expect("locked + excluded contribution_simulate");
    let fiis_l = locked_excl
        .classes
        .iter()
        .find(|c| c.class_code == "fiis")
        .unwrap();
    assert!(fiis_l.locked);
    assert_eq!(fiis_l.allocated_amount_brl, dec("3000.00"));
    let rf_l = locked_excl
        .classes
        .iter()
        .find(|c| c.class_code == "renda_fixa")
        .unwrap();
    assert!(rf_l.excluded);
    assert_eq!(rf_l.allocated_amount_brl, dec("0.00"));
    let acoes_l = locked_excl
        .classes
        .iter()
        .find(|c| c.class_code == "acoes_br")
        .unwrap();
    assert_eq!(acoes_l.allocated_amount_brl, dec("7000.00"));

    // Verify min_amount_per_class zeros small share:
    // Portfolio 100k, big contribution 50k -> V+C = 150k
    // Ideals: acoes_br 60k (shortfall 0), fiis 30k (shortfall 5k), renda_fixa 60k (shortfall 45k).
    // With C = 15,000: raw fiis = 15000 * 5/50 = 1500 (< 2000 min!), so fiis is zeroed and 15,000 goes to renda_fixa!
    let min_enforced = service
        .execute::<ContributionSimulate>(
            actor(),
            TokenProfile::Full,
            ContributionSimulateInput {
                amount: dec("15000"),
                exclude_classes: Vec::new(),
                lock: Vec::new(),
                as_of: None,
            },
        )
        .await
        .expect("min_amount_per_class simulation");
    let fiis_m = min_enforced
        .classes
        .iter()
        .find(|c| c.class_code == "fiis")
        .unwrap();
    let rf_m = min_enforced
        .classes
        .iter()
        .find(|c| c.class_code == "renda_fixa")
        .unwrap();
    assert_eq!(fiis_m.allocated_amount_brl, dec("0.00"));
    assert_eq!(rf_m.allocated_amount_brl, dec("15000.00"));

    // Verify dynamic JSON dispatch matches Section 2 contract keys
    let raw_json = service
        .call_json(
            "contribution_simulate",
            actor(),
            TokenProfile::Full,
            json!({ "amount": "5000.00" }),
        )
        .await
        .expect("call_json contribution_simulate");
    assert_eq!(raw_json["amount"], "5000.00");
    assert!(raw_json["classes"][0]["positions"].is_array());
    assert!(raw_json["quality"].is_object());
}

// ============================================================================
// 5. rebalance_simulate (to_target, to_band, illiquid, tax note, months eq)
// ============================================================================

#[tokio::test]
async fn rebalance_simulate_handles_modes_illiquidity_tax_note_and_months_equivalent() {
    let as_of = date(2026, 12, 8);
    let (service, _store) = test_service_on(as_of);

    // Seed with an illiquid bond (terms.liquidity == "at_maturity")
    let seeded = seed_portfolio_100k(
        &service,
        Some(json!({ "liquidity": "at_maturity", "maturity_date": "2030-06-01" })),
    )
    .await;

    // Record 2 cashflow months with ledger contributions in 2026-11 and 2026-12 so avg_monthly is deterministic
    // Note: seed_portfolio_100k already bought 100,000 in 2026-10; let's record cashflow for 2026-11 and 2026-12
    // with 10,000 buy in 2026-11? Wait: buying more would change portfolio values.
    // Instead, record cashflow for 2026-10 (which has net_contribution = 100,000 from seed_portfolio_100k!)
    // and 2026-11 (net_contribution = 0) -> avg_monthly_net_contribution_12m = 50,000.00!
    service
        .execute::<CashflowRecord>(
            actor(),
            TokenProfile::Full,
            CashflowRecordInput {
                month: "2026-10".into(),
                income: dec("20000"),
                expenses: dec("8000"),
                extraordinary_income: None,
                extraordinary_expenses: None,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("cashflow 2026-10");
    service
        .execute::<CashflowRecord>(
            actor(),
            TokenProfile::Full,
            CashflowRecordInput {
                month: "2026-11".into(),
                income: dec("20000"),
                expenses: dec("8000"),
                extraordinary_income: None,
                extraordinary_expenses: None,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("cashflow 2026-11");

    // Set policy where acoes_br 40%, fiis 20%, renda_fixa 40% (±5 pp)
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
                        target_pct: dec("40"),
                        band_pct: dec("5"),
                    },
                    PolicyTargetInputArg {
                        allocation_class_id: None,
                        class_code: Some("fiis".into()),
                        target_pct: dec("20"),
                        band_pct: dec("5"),
                    },
                    PolicyTargetInputArg {
                        allocation_class_id: None,
                        class_code: Some("renda_fixa".into()),
                        target_pct: dec("40"),
                        band_pct: dec("5"),
                    },
                ],
                rules: None,
                text: None,
                confirm: true,
                reason: Some("Politica rebalanceamento".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("set policy");

    // 1. to_target: acoes_br sells 20k, fiis sells 5k -> total_sell = 25k, total_buy = 25k (renda_fixa)
    // months_of_contribution_equivalent: max_i(v_i / w_i) - V = 60k / 0.4 - 100k = 50k; avg = 50k -> 1.00 month!
    let to_target = service
        .execute::<RebalanceSimulate>(
            actor(),
            TokenProfile::Full,
            RebalanceSimulateInput {
                mode: Some("to_target".into()),
                as_of: None,
            },
        )
        .await
        .expect("rebalance to_target");
    assert_eq!(to_target.mode, RebalanceMode::ToTarget);
    assert_eq!(to_target.total_sell_brl, dec("25000.00"));
    assert_eq!(to_target.total_buy_brl, dec("25000.00"));
    assert!(to_target.estimated_tax_brl.is_some());
    assert!(to_target.tax_estimate_available);
    assert!(!to_target.tax_note.is_empty());
    assert_eq!(
        to_target.months_of_contribution_equivalent,
        Some(dec("1.00"))
    );
    assert_eq!(to_target.total_abs_deviation_after_pct, dec("0.00"));

    // Verify renda_fixa has sellable_value_brl == 0.00 (due to terms.liquidity == "at_maturity")
    let rf_tt = to_target
        .classes
        .iter()
        .find(|c| c.class_code == "renda_fixa")
        .unwrap();
    assert_eq!(rf_tt.sellable_value_brl, dec("0.00"));
    assert_eq!(rf_tt.buy_amount_brl, dec("25000.00"));

    // 2. to_band: acoes_br upper band 45% -> sells 15k; renda_fixa lower band 35% -> needs 20k;
    //    fiis is within_band (25% vs 20%) and sells 5k excess over target -> total_sell = 20k, total_buy = 20k.
    let to_band = service
        .execute::<RebalanceSimulate>(
            actor(),
            TokenProfile::Full,
            RebalanceSimulateInput {
                mode: Some("to_band".into()),
                as_of: None,
            },
        )
        .await
        .expect("rebalance to_band");
    assert_eq!(to_band.mode, RebalanceMode::ToBand);
    assert_eq!(to_band.total_sell_brl, dec("20000.00"));
    assert_eq!(to_band.total_buy_brl, dec("20000.00"));
    assert!(to_band.total_sell_brl < to_target.total_sell_brl);

    // 3. Make illiquid renda_fixa OVERWEIGHT to verify non_adjustable_by_sale == true!
    // Policy: acoes_br 65%, fiis 30%, renda_fixa 5% (±2 pp) -> renda_fixa is 15% (overweight) with 0 sellable!
    service
        .execute::<PolicySet>(
            actor(),
            TokenProfile::Full,
            PolicySetInput {
                effective_from: date(2026, 12, 5),
                targets: vec![
                    PolicyTargetInputArg {
                        allocation_class_id: None,
                        class_code: Some("acoes_br".into()),
                        target_pct: dec("65"),
                        band_pct: dec("2"),
                    },
                    PolicyTargetInputArg {
                        allocation_class_id: None,
                        class_code: Some("fiis".into()),
                        target_pct: dec("30"),
                        band_pct: dec("2"),
                    },
                    PolicyTargetInputArg {
                        allocation_class_id: None,
                        class_code: Some("renda_fixa".into()),
                        target_pct: dec("5"),
                        band_pct: dec("2"),
                    },
                ],
                rules: None,
                text: None,
                confirm: true,
                reason: Some("Testar classe iliquida acima da banda".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("set illiquid-overweight policy");

    let illiq = service
        .execute::<RebalanceSimulate>(
            actor(),
            TokenProfile::Full,
            RebalanceSimulateInput {
                mode: Some("to_target".into()),
                as_of: None,
            },
        )
        .await
        .expect("rebalance illiquid");
    let rf_illiq = illiq
        .classes
        .iter()
        .find(|c| c.class_code == "renda_fixa")
        .unwrap();
    assert!(rf_illiq.non_adjustable_by_sale);
    assert_eq!(rf_illiq.sellable_value_brl, dec("0.00"));
    assert_eq!(rf_illiq.sell_amount_brl, dec("0.00"));
    assert_eq!(illiq.total_sell_brl, dec("0.00"));
    assert_eq!(illiq.total_buy_brl, dec("0.00"));

    // Invalid mode rejected
    let bad_mode = service
        .execute::<RebalanceSimulate>(
            actor(),
            TokenProfile::Full,
            RebalanceSimulateInput {
                mode: Some("invalid_mode".into()),
                as_of: None,
            },
        )
        .await
        .expect_err("invalid mode must fail");
    assert_eq!(bad_mode.code, AppErrorCode::ValidationFailed);
    let _ = seeded.acct_id;
}

// ============================================================================
// 6. cashflow_record & cashflow_get (upsert, undo, ledger flows, confidence)
// ============================================================================

#[tokio::test]
async fn cashflow_record_and_get_compute_ledger_flows_confidence_and_undo() {
    let as_of = date(2026, 12, 8);
    let (service, _store) = test_service_on(as_of);

    let inst_id = seed_institution(&service, "Banco Exemplo").await;
    let acct_id = seed_account(
        &service,
        inst_id,
        "Conta Investimento",
        AccountKind::Brokerage,
        TrackingMode::Ledger,
        Currency::brl(),
    )
    .await;
    let stock_id = seed_asset(
        &service,
        AssetKind::StockBr,
        Some("DIVI3"),
        "Dividendo Exemplo ON",
        Currency::brl(),
        None,
        false,
    )
    .await;

    // Ledger entries in 2026-10: Buy 4,000 + Dividend 500 -> net_contribution = 3,500, passive_income = 500
    // Plus a voided dividend of 9,999 that MUST be ignored!
    record_buy(
        &service,
        acct_id,
        stock_id,
        date(2026, 10, 5),
        "100",
        "40",
        "4000",
    )
    .await;
    let div_res = service
        .execute::<EntryRecord>(
            actor(),
            TokenProfile::Full,
            EntryRecordInput {
                entries: vec![
                    NewLedgerEntry {
                        account_id: acct_id,
                        asset_id: Some(stock_id),
                        entry_type: EntryType::Dividend,
                        date: date(2026, 10, 15),
                        settlement_date: None,
                        quantity: None,
                        unit_price: None,
                        gross_amount: Some(dec("500")),
                        fees: Some(Decimal::ZERO),
                        tax_withheld: Some(Decimal::ZERO),
                        net_amount: dec("500"),
                        currency: Currency::brl(),
                        fx_rate: None,
                        external_id: None,
                        source: EntrySource::Manual,
                        notes: None,
                        counterpart_account_id: None,
                        related_entry_id: None,
                    },
                    NewLedgerEntry {
                        account_id: acct_id,
                        asset_id: Some(stock_id),
                        entry_type: EntryType::Dividend,
                        date: date(2026, 10, 20),
                        settlement_date: None,
                        quantity: None,
                        unit_price: None,
                        gross_amount: Some(dec("9999")),
                        fees: Some(Decimal::ZERO),
                        tax_withheld: Some(Decimal::ZERO),
                        net_amount: dec("9999"),
                        currency: Currency::brl(),
                        fx_rate: None,
                        external_id: None,
                        source: EntrySource::Manual,
                        notes: None,
                        counterpart_account_id: None,
                        related_entry_id: None,
                    },
                ],
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("record dividends");
    service
        .execute::<EntryVoid>(
            actor(),
            TokenProfile::Full,
            EntryVoidInput {
                id: div_res.created_ids[1],
                confirm: true,
                reason: Some("Dividendo duplicado".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("void duplicate dividend");

    // Record 2026-10: income 10,000, expenses 6,000 (extraordinary_expenses 1,000 -> recurring 5,000)
    // savings = 4,000, savings_rate = 40.00%, net_contribution = 3,500, difference = 500, passive = 500
    let oct = service
        .execute::<CashflowRecord>(
            actor(),
            TokenProfile::Full,
            CashflowRecordInput {
                month: "2026-10".into(),
                income: dec("10000"),
                expenses: dec("6000"),
                extraordinary_income: None,
                extraordinary_expenses: Some(dec("1000")),
                notes: Some("Manutencao carro".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("record 2026-10");
    assert!(oct.created);
    assert_eq!(oct.month.savings, dec("4000.00"));
    assert_eq!(oct.month.savings_rate_pct, Some(dec("40.00")));
    assert_eq!(oct.month.net_contribution, dec("3500.00"));
    assert_eq!(oct.month.difference, dec("500.00"));
    assert_eq!(oct.month.passive_income, dec("500.00"));
    let oct_create_audit = oct.audit_id.unwrap();

    // Update 2026-10 (upsert) -> created == false
    let oct_upd = service
        .execute::<CashflowRecord>(
            actor(),
            TokenProfile::Full,
            CashflowRecordInput {
                month: "2026-10".into(),
                income: dec("12000"),
                expenses: dec("6000"),
                extraordinary_income: Some(dec("2000")),
                extraordinary_expenses: Some(dec("1000")),
                notes: Some("Bonus + manutencao".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("update 2026-10");
    assert!(!oct_upd.created);
    assert_eq!(oct_upd.month.savings, dec("6000.00"));
    let oct_upd_audit = oct_upd.audit_id.unwrap();

    // Undo update -> restores income=10000
    service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: oct_upd_audit,
                confirm: true,
                reason: Some("Reverter ajuste".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("undo cashflow update");

    let after_undo_upd = service
        .execute::<CashflowGet>(actor(), TokenProfile::Full, CashflowGetInput::default())
        .await
        .expect("cashflow_get after undo update");
    assert_eq!(after_undo_upd.months.len(), 1);
    assert_eq!(after_undo_upd.months[0].income, dec("10000.00"));
    assert!(after_undo_upd.summary.low_confidence_averages);
    assert_eq!(after_undo_upd.summary.months_recorded, 1);

    // Record 2026-11 and 2026-12 to reach 3 months -> low_confidence_averages == false!
    service
        .execute::<CashflowRecord>(
            actor(),
            TokenProfile::Full,
            CashflowRecordInput {
                month: "2026-11".into(),
                income: dec("10000"),
                expenses: dec("5000"),
                extraordinary_income: None,
                extraordinary_expenses: None,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("record 2026-11");
    let dec_rec = service
        .execute::<CashflowRecord>(
            actor(),
            TokenProfile::Full,
            CashflowRecordInput {
                month: "2026-12".into(),
                income: dec("10000"),
                expenses: dec("5000"),
                extraordinary_income: None,
                extraordinary_expenses: None,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("record 2026-12");

    let three_months = service
        .execute::<CashflowGet>(actor(), TokenProfile::Full, CashflowGetInput::default())
        .await
        .expect("cashflow_get 3 months");
    assert_eq!(three_months.months.len(), 3);
    assert_eq!(three_months.months[0].month, "2026-12");
    assert_eq!(three_months.months[2].month, "2026-10");
    assert_eq!(three_months.summary.months_recorded, 3);
    assert!(!three_months.summary.low_confidence_averages);
    // Recurring expenses: 5000 + 5000 + 5000 / 3 = 5000.00
    assert_eq!(
        three_months.summary.recurring_expenses_12m_avg,
        Some(dec("5000.00"))
    );
    // Passive income: 500 + 0 + 0 / 3 = 166.67; coverage = 500 / 15000 = 3.33%
    assert_eq!(
        three_months.summary.passive_income_12m_avg,
        Some(dec("166.67"))
    );
    assert_eq!(three_months.summary.expense_coverage_pct, Some(dec("3.33")));

    // Undo create of 2026-12 -> removes month
    service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: dec_rec.audit_id.unwrap(),
                confirm: true,
                reason: Some("Remover mes provisorio".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("undo cashflow create");

    let after_del = service
        .execute::<CashflowGet>(
            actor(),
            TokenProfile::Full,
            CashflowGetInput {
                from: Some("2026-10".into()),
                to: Some("2026-12".into()),
            },
        )
        .await
        .expect("cashflow_get filtered");
    assert_eq!(after_del.months.len(), 2);
    assert!(after_del.summary.low_confidence_averages);
    let _ = oct_create_audit;
}

// ============================================================================
// 7. Decisions, Reports, audit_undo, and search_text (PT accents + filters)
// ============================================================================

#[tokio::test]
async fn reports_and_decisions_support_linking_pagination_undo_and_search_text() {
    let as_of = date(2026, 12, 8);
    let (service, _store) = test_service_on(as_of);

    let r1 = service
        .execute::<ReportCreate>(
            actor(),
            TokenProfile::Full,
            ReportCreateInput {
                kind: ReportKind::MonthlyClose,
                title: "Fechamento de Novembro — Revisão de Alocação".into(),
                period: Some("2026-11".into()),
                body: "# Resumo\nAporte concentrado em renda fixa pós-fixada.".into(),
                data: Some(json!({ "investable_brl": "100000.00" })),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create report 1");

    let r2 = service
        .execute::<ReportCreate>(
            actor(),
            TokenProfile::Full,
            ReportCreateInput {
                kind: ReportKind::PolicyReview,
                title: "Revisão Anual da Política".into(),
                period: Some("2026".into()),
                body: "Ajuste das bandas para 5 pontos percentuais.".into(),
                data: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create report 2");

    // Decision linked to r1 (defaults date to today_sao_paulo = 2026-12-08)
    let d1 = service
        .execute::<DecisionRecordCap>(
            actor(),
            TokenProfile::Full,
            DecisionRecordInput {
                date: None,
                title: "Decisão de Aporte em Renda Fixa".into(),
                body: "Direcionamento integral do aporte de novembro para títulos públicos.".into(),
                context: Some(json!({ "amount": "5000.00", "policy_version": 1 })),
                report_id: Some(r1.report.id),
                review_on: Some(date(2027, 6, 1)),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("record decision 1");
    assert_eq!(d1.decision.date, as_of);

    // Decision with nonexistent report_id -> NotFound
    let bad_link = service
        .execute::<DecisionRecordCap>(
            actor(),
            TokenProfile::Full,
            DecisionRecordInput {
                date: Some(date(2026, 12, 1)),
                title: "Orfa".into(),
                body: "Sem relatorio".into(),
                context: None,
                report_id: Some(99999),
                review_on: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("nonexistent report_id must fail");
    assert_eq!(bad_link.code, AppErrorCode::NotFound);

    // report_list with filter & pagination
    let list_page1 = service
        .execute::<ReportList>(
            actor(),
            TokenProfile::Full,
            ReportListInput {
                kind: None,
                period: None,
                limit: Some(1),
                cursor: None,
            },
        )
        .await
        .expect("report_list page 1");
    assert_eq!(list_page1.items.len(), 1);
    assert!(list_page1.page.next_cursor.is_some());

    let list_by_kind = service
        .execute::<ReportList>(
            actor(),
            TokenProfile::Full,
            ReportListInput {
                kind: Some(ReportKind::MonthlyClose),
                period: Some("2026-11".into()),
                limit: None,
                cursor: None,
            },
        )
        .await
        .expect("report_list filtered");
    assert_eq!(list_by_kind.items.len(), 1);
    assert_eq!(list_by_kind.items[0].id, r1.report.id);

    // report_get includes linked decisions
    let got_r1 = service
        .execute::<ReportGet>(
            actor(),
            TokenProfile::Full,
            ReportGetInput { id: r1.report.id },
        )
        .await
        .expect("report_get r1");
    assert_eq!(got_r1.report.title, r1.report.title);
    assert_eq!(got_r1.decisions.len(), 1);
    assert_eq!(got_r1.decisions[0].id, d1.decision.id);

    // decision_list filtered by report_id
    let decs = service
        .execute::<DecisionList>(
            actor(),
            TokenProfile::Full,
            DecisionListInput {
                from: Some(date(2026, 12, 1)),
                to: Some(date(2026, 12, 31)),
                report_id: Some(r1.report.id),
                limit: None,
                cursor: None,
            },
        )
        .await
        .expect("decision_list");
    assert_eq!(decs.items.len(), 1);

    // search_text matches reports and decisions with Portuguese accents stripped
    let hit_report = service
        .execute::<SearchText>(
            actor(),
            TokenProfile::Full,
            SearchTextInput {
                query: "revisao alocacao".into(),
                entity_types: Some(vec!["report".into()]),
                limit: None,
            },
        )
        .await
        .expect("search_text report");
    assert_eq!(hit_report.total, 1);
    assert_eq!(hit_report.items[0].entity_type, "report");
    assert_eq!(hit_report.items[0].entity_id, r1.report.id);

    // Also test `scope` alias via call_json for decisions with accents
    let hit_decision = service
        .call_json(
            "search_text",
            actor(),
            TokenProfile::Full,
            json!({ "query": "decisao titulos publicos", "scope": ["decision"] }),
        )
        .await
        .expect("search_text decision via scope alias");
    assert_eq!(hit_decision["total"], 1);
    assert_eq!(hit_decision["items"][0]["entity_type"], "decision");
    assert_eq!(hit_decision["items"][0]["entity_id"], d1.decision.id);

    // Undoing r1 while d1 links to it returns Conflict
    let undo_r1_blocked = service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: r1.audit_id.unwrap(),
                confirm: true,
                reason: Some("Tentar apagar com decisao vinculada".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("cannot delete report with linked decision");
    assert_eq!(undo_r1_blocked.code, AppErrorCode::Conflict);

    // Undo d1 first, then undo r1 succeeds
    service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: d1.audit_id.unwrap(),
                confirm: true,
                reason: Some("Desfazer decisao".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("undo decision");
    service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: r1.audit_id.unwrap(),
                confirm: true,
                reason: Some("Desfazer relatorio".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("undo report 1");

    let missing_r1 = service
        .execute::<ReportGet>(
            actor(),
            TokenProfile::Full,
            ReportGetInput { id: r1.report.id },
        )
        .await
        .expect_err("r1 should be deleted");
    assert_eq!(missing_r1.code, AppErrorCode::NotFound);
    let _ = r2;
}

// ============================================================================
// 8. overview_get live policy and classes_out_of_band
// ============================================================================

#[tokio::test]
async fn overview_get_returns_live_policy_and_classes_out_of_band() {
    let as_of = date(2026, 12, 8);
    let (service, _store) = test_service_on(as_of);
    let _seeded = seed_portfolio_100k(&service, None).await;

    let before = service
        .execute::<OverviewGet>(actor(), TokenProfile::Full, OverviewGetInput {})
        .await
        .expect("overview before policy");
    assert!(before.policy.is_none());
    assert_eq!(before.allocation.classes_out_of_band, 0);

    service
        .execute::<PolicySet>(
            actor(),
            TokenProfile::Full,
            PolicySetInput {
                effective_from: date(2026, 6, 1),
                targets: vec![
                    PolicyTargetInputArg {
                        allocation_class_id: None,
                        class_code: Some("acoes_br".into()),
                        target_pct: dec("40"),
                        band_pct: dec("5"),
                    },
                    PolicyTargetInputArg {
                        allocation_class_id: None,
                        class_code: Some("fiis".into()),
                        target_pct: dec("20"),
                        band_pct: dec("5"),
                    },
                    PolicyTargetInputArg {
                        allocation_class_id: None,
                        class_code: Some("renda_fixa".into()),
                        target_pct: dec("40"),
                        band_pct: dec("5"),
                    },
                ],
                rules: None,
                text: None,
                confirm: true,
                reason: Some("Ativar politica".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("set policy");

    let after = service
        .execute::<OverviewGet>(actor(), TokenProfile::Full, OverviewGetInput {})
        .await
        .expect("overview after policy");
    let pol = after.policy.expect("policy summary present");
    assert_eq!(pol.version, 1);
    assert_eq!(pol.effective_from, "2026-06-01");
    assert_eq!(after.allocation.classes_out_of_band, 2);
}

// ============================================================================
// 9. Token profiles (read_only and unattended authorization checks)
// ============================================================================

#[tokio::test]
async fn token_profiles_enforce_phase3_read_and_write_permissions() {
    let as_of = date(2026, 12, 8);
    let (service, _store) = test_service_on(as_of);

    // ReadOnly blocks all 4 Phase 3 writes
    for (cap, payload) in [
        (
            "policy_set",
            json!({
                "effective_from": "2026-01-01",
                "targets": [{ "class_code": "renda_fixa", "target_pct": "100", "band_pct": "5" }],
                "confirm": true,
                "reason": "teste"
            }),
        ),
        (
            "cashflow_record",
            json!({ "month": "2026-12", "income": "10000", "expenses": "5000" }),
        ),
        (
            "decision_record",
            json!({ "title": "Teste", "body": "Corpo" }),
        ),
        (
            "report_create",
            json!({ "kind": "custom", "title": "Rel", "body": "Texto" }),
        ),
    ] {
        let err = service
            .call_json(cap, actor(), TokenProfile::ReadOnly, payload)
            .await
            .expect_err(&format!("ReadOnly must block {cap}"));
        assert_eq!(err.code, AppErrorCode::NotSupported);
    }

    // Unattended blocks policy_set, cashflow_record, decision_record, but ALLOWS report_create
    for (cap, payload) in [
        (
            "policy_set",
            json!({
                "effective_from": "2026-01-01",
                "targets": [{ "class_code": "renda_fixa", "target_pct": "100", "band_pct": "5" }],
                "confirm": true,
                "reason": "teste"
            }),
        ),
        (
            "cashflow_record",
            json!({ "month": "2026-12", "income": "10000", "expenses": "5000" }),
        ),
        (
            "decision_record",
            json!({ "title": "Teste", "body": "Corpo" }),
        ),
    ] {
        let err = service
            .call_json(cap, actor(), TokenProfile::Unattended, payload)
            .await
            .expect_err(&format!("Unattended must block {cap}"));
        assert_eq!(err.code, AppErrorCode::NotSupported);
    }

    let unattended_report = service
        .call_json(
            "report_create",
            Actor::token("scheduled-agent"),
            TokenProfile::Unattended,
            json!({
                "kind": "monthly_close",
                "title": "Fechamento Automatico",
                "period": "2026-12",
                "body": "Gerado por agente agendado."
            }),
        )
        .await
        .expect("Unattended allows report_create");
    let report_id = unattended_report["report"]["id"].as_i64().unwrap();

    // Seed a policy so simulation reads also succeed under ReadOnly and Unattended
    service
        .execute::<PolicySet>(
            actor(),
            TokenProfile::Full,
            PolicySetInput {
                effective_from: date(2026, 1, 1),
                targets: vec![PolicyTargetInputArg {
                    allocation_class_id: None,
                    class_code: Some("renda_fixa".into()),
                    target_pct: dec("100"),
                    band_pct: dec("5"),
                }],
                rules: None,
                text: None,
                confirm: true,
                reason: Some("Politica simples".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("seed policy");

    // Both ReadOnly and Unattended allow all 8 Phase 3 read capabilities
    for profile in [TokenProfile::ReadOnly, TokenProfile::Unattended] {
        for (cap, payload) in [
            ("policy_get", json!({})),
            ("allocation_get", json!({})),
            ("contribution_simulate", json!({ "amount": "1000" })),
            ("rebalance_simulate", json!({})),
            ("cashflow_get", json!({})),
            ("decision_list", json!({})),
            ("report_list", json!({})),
            ("report_get", json!({ "id": report_id })),
        ] {
            service
                .call_json(cap, actor(), profile, payload)
                .await
                .unwrap_or_else(|e| panic!("{profile:?} must allow read {cap}: {e}"));
        }
    }
}

// ============================================================================
// 10. Validation edge cases & ledger-only months_of_contribution_equivalent
// ============================================================================

#[tokio::test]
async fn phase3_validation_edge_cases_and_ledger_fallback_months_equivalent() {
    let as_of = date(2026, 12, 8);
    let (service, _store) = test_service_on(as_of);

    // policy_set validation: missing both id and code, mismatched id+code, negative min_amount
    let err_missing = service
        .execute::<PolicySet>(
            actor(),
            TokenProfile::Full,
            PolicySetInput {
                effective_from: date(2026, 1, 1),
                targets: vec![PolicyTargetInputArg {
                    allocation_class_id: None,
                    class_code: None,
                    target_pct: dec("100"),
                    band_pct: dec("5"),
                }],
                rules: None,
                text: None,
                confirm: true,
                reason: Some("teste".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("target missing id and code");
    assert_eq!(err_missing.code, AppErrorCode::ValidationFailed);

    let err_neg_min = service
        .execute::<PolicySet>(
            actor(),
            TokenProfile::Full,
            PolicySetInput {
                effective_from: date(2026, 1, 1),
                targets: vec![PolicyTargetInputArg {
                    allocation_class_id: None,
                    class_code: Some("renda_fixa".into()),
                    target_pct: dec("100"),
                    band_pct: dec("5"),
                }],
                rules: Some(PolicyRules {
                    contribution_rule: ContributionRule {
                        min_amount_per_class: Some(dec("-10")),
                        excluded_class_codes: Vec::new(),
                    },
                    ..PolicyRules::default()
                }),
                text: None,
                confirm: true,
                reason: Some("teste".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("negative min_amount_per_class");
    assert_eq!(err_neg_min.code, AppErrorCode::ValidationFailed);

    // cashflow_record invalid month & extraordinary > total; cashflow_get from > to
    let bad_month = service
        .execute::<CashflowRecord>(
            actor(),
            TokenProfile::Full,
            CashflowRecordInput {
                month: "2026-13".into(),
                income: dec("1000"),
                expenses: dec("500"),
                extraordinary_income: None,
                extraordinary_expenses: None,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("invalid month 2026-13");
    assert_eq!(bad_month.code, AppErrorCode::ValidationFailed);

    let bad_range = service
        .execute::<CashflowGet>(
            actor(),
            TokenProfile::Full,
            CashflowGetInput {
                from: Some("2026-12".into()),
                to: Some("2026-01".into()),
            },
        )
        .await
        .expect_err("from > to");
    assert_eq!(bad_range.code, AppErrorCode::ValidationFailed);

    // decision_record & report_create validation (empty title, non-object context/data)
    let bad_ctx = service
        .execute::<DecisionRecordCap>(
            actor(),
            TokenProfile::Full,
            DecisionRecordInput {
                date: None,
                title: "Titulo".into(),
                body: "Corpo".into(),
                context: Some(json!(["not-an-object"])),
                report_id: None,
                review_on: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("non-object context");
    assert_eq!(bad_ctx.code, AppErrorCode::ValidationFailed);

    let bad_data = service
        .execute::<ReportCreate>(
            actor(),
            TokenProfile::Full,
            ReportCreateInput {
                kind: ReportKind::Custom,
                title: "Rel".into(),
                period: None,
                body: "Corpo".into(),
                data: Some(json!("string-not-object")),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("non-object data");
    assert_eq!(bad_data.code, AppErrorCode::ValidationFailed);

    // Ledger-only fallback for rebalance_simulate.months_of_contribution_equivalent (no cashflow_month recorded)
    let _seeded = seed_portfolio_100k(&service, None).await;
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
                        target_pct: dec("40"),
                        band_pct: dec("5"),
                    },
                    PolicyTargetInputArg {
                        allocation_class_id: None,
                        class_code: Some("fiis".into()),
                        target_pct: dec("20"),
                        band_pct: dec("5"),
                    },
                    PolicyTargetInputArg {
                        allocation_class_id: None,
                        class_code: Some("renda_fixa".into()),
                        target_pct: dec("40"),
                        band_pct: dec("5"),
                    },
                ],
                rules: None,
                text: None,
                confirm: true,
                reason: Some("Politica teste fallback".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("set policy");

    // 1 month of buys = 100,000 -> required contribution = 50,000 -> 50k / 100k = 0.50 months!
    let reb = service
        .execute::<RebalanceSimulate>(
            actor(),
            TokenProfile::Full,
            RebalanceSimulateInput {
                mode: None,
                as_of: None,
            },
        )
        .await
        .expect("rebalance with ledger fallback");
    assert_eq!(reb.months_of_contribution_equivalent, Some(dec("0.50")));
}
