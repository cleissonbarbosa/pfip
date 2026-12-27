//! Phase 7 capabilities TDD tests (`docs/roadmap/especificacoes/fase-7-impostos.md`, section 5):
//!
//! 1. Registry: 81 capabilities (53 HTTP), all 7 `tax_*` tools in `Toolset::Tax` with `scenario`.
//! 2. `tax_month_get`, `tax_darf_list`, `tax_year_get`, `tax_rules_get`, `tax_estimate`.
//! 3. `tax_payment_record` & `tax_carryforward_set`: validation, `dry_run`, idempotency,
//!    audit log, `audit_undo`, and profile enforcement (`full` vs `unattended` / `read_only`).
//! 4. `rebalance_simulate` with tax estimate shrinking buys proportionally.
//! 5. `overview_get.pending.darfs_due` and `darf_due` alert lifecycle (open -> urgent ->
//!    resolved on payment -> reopened on `audit_undo`), driven by `tax_month_assess` and
//!    `darf_due_reminder`.
//! 6. `scenario` isolation on tax reads and writes.

use std::str::FromStr;
use std::sync::Arc;

use jiff::civil::{Date, date};
use pfip_app::alerts::run_alert_routine;
use pfip_app::capabilities::account::{AccountUpsert, AccountUpsertInput};
use pfip_app::capabilities::allocation::{
    PolicySet, PolicySetInput, PolicyTargetInputArg, RebalanceSimulate, RebalanceSimulateInput,
};
use pfip_app::capabilities::asset::{AssetUpsert, AssetUpsertInput};
use pfip_app::capabilities::audit::{AuditList, AuditListInput, AuditUndo, AuditUndoInput};
use pfip_app::capabilities::context::{OverviewGet, OverviewGetInput};
use pfip_app::capabilities::entry::{EntryRecord, EntryRecordInput};
use pfip_app::capabilities::institution::{InstitutionUpsert, InstitutionUpsertInput};
use pfip_app::capabilities::market::{PriceRecord, PriceRecordInput};
use pfip_app::capabilities::routines::{AlertList, AlertListInput};
use pfip_app::capabilities::scenarios::{ScenarioCreate, ScenarioCreateInput};
use pfip_app::capabilities::tax::{
    TaxCarryforwardSet, TaxCarryforwardSetInput, TaxDarfList, TaxDarfListInput, TaxEstimate,
    TaxEstimateInput, TaxMonthGet, TaxMonthGetInput, TaxPaymentRecordCap, TaxPaymentRecordInput,
    TaxRulesGet, TaxRulesGetInput, TaxYearGet, TaxYearGetInput,
};
use pfip_app::{
    Actor, AppErrorCode, AppService, CapabilityRegistry, FixedClock, InMemoryScenarioPort,
    InMemoryStore, Level, Store, StoreExt, TokenProfile, Toolset, UpsertHoliday,
};
use pfip_domain::{
    AccountKind, AlertKind, AlertSeverity, AlertStatus, AssetKind, Currency, EntrySource,
    EntryType, InstitutionKind, Jurisdiction, NewLedgerEntry, TrackingMode, br_national_holidays,
};
use pfip_tax::{DarfStatus, EstimateRegime, TaxCategory};
use rust_decimal::Decimal;
use serde_json::json;

fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).expect("decimal")
}

fn actor() -> Actor {
    Actor::token("claude-phase7-test")
}

fn clock_on(d: Date) -> Arc<FixedClock> {
    let ts = format!("{d}T15:00:00Z").parse().expect("valid timestamp");
    Arc::new(FixedClock::new(ts))
}

async fn service_on(d: Date) -> (Arc<AppService>, Arc<InMemoryStore>) {
    let store = Arc::new(InMemoryStore::new());
    store
        .with_write(false, |tx| {
            for year in 2024_i16..=2027_i16 {
                for h in br_national_holidays(year) {
                    tx.upsert_holiday(&UpsertHoliday {
                        calendar: h.calendar,
                        date: h.date,
                        name: h.name,
                    })?;
                }
            }
            Ok(())
        })
        .await
        .expect("seed br holidays");
    let scenarios = Arc::new(InMemoryScenarioPort::new(Arc::clone(&store)));
    let dyn_store: Arc<dyn Store> = Arc::clone(&store) as Arc<dyn Store>;
    let service = Arc::new(AppService::new(dyn_store, clock_on(d)).with_scenarios(scenarios));
    (service, store)
}

async fn setup_br_broker(service: &AppService) -> (i64, i64) {
    let inst = service
        .execute::<InstitutionUpsert>(
            actor(),
            TokenProfile::Full,
            InstitutionUpsertInput {
                id: None,
                name: "Corretora Teste".into(),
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
    let acct = service
        .execute::<AccountUpsert>(
            actor(),
            TokenProfile::Full,
            AccountUpsertInput {
                id: None,
                institution_id: inst,
                name: "Conta Bolsa BR".into(),
                kind: AccountKind::Brokerage,
                tracking_mode: TrackingMode::Ledger,
                jurisdiction: Jurisdiction::Br,
                currency: Currency::brl(),
                status: None,
                history_complete_since: Some(date(2024, 1, 1)),
                external_refs: Some(json!({})),
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("account")
        .account
        .id;
    (inst, acct)
}

async fn add_asset(service: &AppService, kind: AssetKind, symbol: &str, name: &str) -> i64 {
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
                identifiers: Some(json!({})),
                terms: Some(json!({})),
                risk: None,
                reserved: Some(false),
                price_source: None,
                status: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("asset")
        .asset
        .id
}

async fn record_entry(service: &AppService, item: NewLedgerEntry) {
    service
        .execute::<EntryRecord>(
            actor(),
            TokenProfile::Full,
            EntryRecordInput {
                entries: vec![item],
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("entry_record");
}

fn trade_item(
    account_id: i64,
    asset_id: i64,
    date: Date,
    entry_type: EntryType,
    qty: &str,
    price: &str,
    tax_withheld: Option<&str>,
) -> NewLedgerEntry {
    let q = dec(qty);
    let p = dec(price);
    let gross = q * p;
    let withheld = tax_withheld.map(dec);
    let net = match entry_type {
        EntryType::Buy => gross,
        EntryType::Sell => gross - withheld.unwrap_or(Decimal::ZERO),
        _ => gross,
    };
    NewLedgerEntry {
        account_id,
        date,
        settlement_date: Some(date),
        entry_type,
        asset_id: Some(asset_id),
        quantity: Some(q),
        unit_price: Some(p),
        gross_amount: Some(gross),
        fees: Some(Decimal::ZERO),
        tax_withheld: withheld,
        net_amount: net,
        fx_rate: None,
        currency: Currency::brl(),
        counterpart_account_id: None,
        related_entry_id: None,
        external_id: None,
        source: EntrySource::Manual,
        notes: None,
    }
}

// ============================================================================
// 1. Registry & metadata
// ============================================================================

#[test]
fn registry_phase7_exposes_81_capabilities_and_53_http() {
    let reg = CapabilityRegistry::phase7();
    assert_eq!(reg.len(), 81);
    // Phase 8 adds `wallet_balance_get` and `connection_list`.
    assert_eq!(CapabilityRegistry::current().len(), 84);
    assert_eq!(CapabilityRegistry::default().len(), 84);

    let http_count = reg.list().iter().filter(|c| c.http).count();
    assert_eq!(http_count, 53);

    let expected: [(&str, Level, bool); 7] = [
        ("tax_month_get", Level::Read, true),
        ("tax_darf_list", Level::Read, true),
        ("tax_payment_record", Level::Reversible, false),
        ("tax_carryforward_set", Level::Reversible, false),
        ("tax_estimate", Level::Read, false),
        ("tax_year_get", Level::Read, true),
        ("tax_rules_get", Level::Read, false),
    ];
    for (name, level, http) in expected {
        let meta = reg.get(name).unwrap_or_else(|| panic!("missing {name}"));
        assert_eq!(meta.phase, 7, "{name}");
        assert_eq!(meta.toolset, Toolset::Tax, "{name}");
        assert_eq!(meta.level, level, "{name}");
        assert_eq!(meta.http, http, "{name}");
        assert!(meta.scenario, "{name} must accept scenario");
    }
}

// ============================================================================
// 2. Rules, monthly assessment, DARFs, payment, carryforward, undo & profiles
// ============================================================================

#[tokio::test]
async fn tax_rules_get_covers_all_rule_sets_and_rejects_before_2024() {
    let (service, _) = service_on(date(2026, 8, 15)).await;

    for (d, expected_id, not_reverified) in [
        (date(2025, 6, 1), "br-2024-01", false),
        (date(2026, 2, 1), "br-2026-01", false),
        (date(2026, 4, 1), "br-2026-03", false),
        (date(2026, 8, 15), "br-2026-07", false),
        (date(2027, 1, 15), "br-2026-07", true),
    ] {
        let out = service
            .execute::<TaxRulesGet>(
                actor(),
                TokenProfile::ReadOnly,
                TaxRulesGetInput { date: Some(d) },
            )
            .await
            .expect("tax_rules_get");
        assert_eq!(out.rule_set.id, expected_id);
        assert_eq!(out.rules_not_reverified, not_reverified);
        assert_eq!(out.rule_sets.len(), 4);
        assert!(!out.disclaimer.is_empty());
    }

    let err = service
        .execute::<TaxRulesGet>(
            actor(),
            TokenProfile::ReadOnly,
            TaxRulesGetInput {
                date: Some(date(2023, 12, 31)),
            },
        )
        .await
        .expect_err("before 2024 must return rules_unavailable");
    assert_eq!(err.code, AppErrorCode::RulesUnavailable);
}

#[tokio::test]
async fn tax_month_darf_payment_carryforward_undo_profiles_and_alerts() {
    // Clock on 2026-08-10: July 2026 is closed; DARF 6015 is due 2026-08-31 (21 days away -> Attention).
    let (service, store) = service_on(date(2026, 8, 10)).await;
    let (_, acct) = setup_br_broker(&service).await;
    let stock = add_asset(&service, AssetKind::StockBr, "ALFA3", "Alfa ON").await;

    // Buy 1,000 at 20.00 in June, sell 1,000 at 25.00 in July -> gross 25,000 (> 20k), gain 5,000.
    // Tax = 15% * 5,000 = 750.00; IRRF recorded = 1.25 -> due = 748.75.
    record_entry(
        &service,
        trade_item(
            acct,
            stock,
            date(2026, 6, 10),
            EntryType::Buy,
            "1000",
            "20",
            None,
        ),
    )
    .await;
    record_entry(
        &service,
        trade_item(
            acct,
            stock,
            date(2026, 7, 15),
            EntryType::Sell,
            "1000",
            "25",
            Some("1.25"),
        ),
    )
    .await;

    // Period before 2024 is refused with rules_unavailable; future month is refused with validation.
    let old = service
        .execute::<TaxMonthGet>(
            actor(),
            TokenProfile::ReadOnly,
            TaxMonthGetInput {
                month: "2023-12".into(),
            },
        )
        .await
        .expect_err("2023-12");
    assert_eq!(old.code, AppErrorCode::RulesUnavailable);

    let future = service
        .execute::<TaxMonthGet>(
            actor(),
            TokenProfile::ReadOnly,
            TaxMonthGetInput {
                month: "2026-09".into(),
            },
        )
        .await
        .expect_err("future month");
    assert_eq!(future.code, AppErrorCode::ValidationFailed);

    // Closed July assessment:
    let july = service
        .execute::<TaxMonthGet>(
            actor(),
            TokenProfile::Unattended,
            TaxMonthGetInput {
                month: "2026-07".into(),
            },
        )
        .await
        .expect("july assessment");
    assert!(july.closed);
    assert_eq!(july.rule_set.id, "br-2026-07");
    assert_eq!(july.exchange_tax_brl, dec("750.00"));
    assert_eq!(july.exchange_tax_due_brl, dec("748.75"));
    assert_eq!(july.darfs.len(), 1);
    assert_eq!(july.darfs[0].revenue_code, "6015");
    assert_eq!(july.darfs[0].balance_brl, dec("748.75"));
    assert_eq!(july.darfs[0].status, DarfStatus::Due);
    assert_eq!(july.darfs[0].due_date, date(2026, 8, 31));
    assert!(!july.disclaimer.is_empty());

    // Open August assessment has closed=false and no DARF yet.
    let aug = service
        .execute::<TaxMonthGet>(
            actor(),
            TokenProfile::ReadOnly,
            TaxMonthGetInput {
                month: "2026-08".into(),
            },
        )
        .await
        .expect("aug assessment");
    assert!(!aug.closed);
    assert!(aug.darfs.is_empty());

    // overview_get reports 1 DARF due.
    let overview = service
        .execute::<OverviewGet>(actor(), TokenProfile::ReadOnly, OverviewGetInput {})
        .await
        .expect("overview");
    assert_eq!(overview.pending.darfs_due, 1);

    // Run `tax_month_assess`: opens Attention alert for 2026-07 DARF.
    let summary = run_alert_routine(&service, "tax_month_assess")
        .await
        .expect("tax_month_assess");
    assert_eq!(summary["created"], 1);
    let open_alerts = service
        .execute::<AlertList>(actor(), TokenProfile::ReadOnly, AlertListInput::default())
        .await
        .expect("alerts");
    assert_eq!(open_alerts.items.len(), 1);
    assert_eq!(open_alerts.items[0].kind, AlertKind::DarfDue);
    assert_eq!(open_alerts.items[0].severity, AlertSeverity::Attention);
    // Title and body must never carry currency amounts.
    assert!(!open_alerts.items[0].title.contains("748"));
    assert!(!open_alerts.items[0].body.contains("748"));

    // Escalate to Urgent on 2026-08-26 (5 days before 2026-08-31 <= urgent_days=7).
    let service_late = Arc::new(AppService::new(
        Arc::clone(&store) as Arc<dyn Store>,
        clock_on(date(2026, 8, 26)),
    ));
    let reminder_summary = run_alert_routine(&service_late, "darf_due_reminder")
        .await
        .expect("darf_due_reminder");
    assert_eq!(reminder_summary["escalated"], 1);
    let escalated = service_late
        .execute::<AlertList>(actor(), TokenProfile::ReadOnly, AlertListInput::default())
        .await
        .expect("alerts");
    assert_eq!(escalated.items[0].severity, AlertSeverity::Urgent);

    // Profiles: ReadOnly and Unattended cannot write tax_carryforward_set or tax_payment_record.
    for profile in [TokenProfile::ReadOnly, TokenProfile::Unattended] {
        let cf_err = service_late
            .execute::<TaxCarryforwardSet>(
                actor(),
                profile,
                TaxCarryforwardSetInput {
                    category: TaxCategory::ExchangeCommon,
                    period: "2026-01".into(),
                    loss: dec("1000"),
                    notes: None,
                    dry_run: false,
                    idempotency_key: None,
                },
            )
            .await
            .expect_err("carryforward must require full profile");
        assert_eq!(cf_err.code, AppErrorCode::NotSupported);

        let pay_err = service_late
            .execute::<TaxPaymentRecordCap>(
                actor(),
                profile,
                TaxPaymentRecordInput {
                    period: "2026-07".into(),
                    revenue_code: "6015".into(),
                    amount: dec("748.75"),
                    paid_on: date(2026, 8, 26),
                    fine: None,
                    interest: None,
                    document_id: None,
                    notes: None,
                    dry_run: false,
                    idempotency_key: None,
                },
            )
            .await
            .expect_err("payment must require full profile");
        assert_eq!(pay_err.code, AppErrorCode::NotSupported);
    }

    // Carryforward: dry_run does not persist; real call reduces tax from 750 -> 600 (1,000 loss * 15% = 150).
    let cf_dry = service_late
        .execute::<TaxCarryforwardSet>(
            actor(),
            TokenProfile::Full,
            TaxCarryforwardSetInput {
                category: TaxCategory::ExchangeCommon,
                period: "2026-01".into(),
                loss: dec("1000"),
                notes: Some("Prejuízo 2025".into()),
                dry_run: true,
                idempotency_key: None,
            },
        )
        .await
        .expect("dry_run carryforward");
    assert!(cf_dry.dry_run);
    assert!(cf_dry.audit_id.is_none());

    let cf_real = service_late
        .execute::<TaxCarryforwardSet>(
            actor(),
            TokenProfile::Full,
            TaxCarryforwardSetInput {
                category: TaxCategory::ExchangeCommon,
                period: "2026-01".into(),
                loss: dec("1000"),
                notes: Some("Prejuízo 2025".into()),
                dry_run: false,
                idempotency_key: Some("cf-k1".into()),
            },
        )
        .await
        .expect("real carryforward");
    let cf_audit_id = cf_real.audit_id.expect("audit_id");
    // Idempotency replay returns identical result.
    let cf_replay = service_late
        .execute::<TaxCarryforwardSet>(
            actor(),
            TokenProfile::Full,
            TaxCarryforwardSetInput {
                category: TaxCategory::ExchangeCommon,
                period: "2026-01".into(),
                loss: dec("1000"),
                notes: Some("Prejuízo 2025".into()),
                dry_run: false,
                idempotency_key: Some("cf-k1".into()),
            },
        )
        .await
        .expect("idempotent replay");
    assert_eq!(cf_replay.carryforward.id, cf_real.carryforward.id);

    // Now July due tax is (5000 - 1000) * 15% - 1.25 = 600.00 - 1.25 = 598.75.
    let july_after_cf = service_late
        .execute::<TaxMonthGet>(
            actor(),
            TokenProfile::ReadOnly,
            TaxMonthGetInput {
                month: "2026-07".into(),
            },
        )
        .await
        .expect("july after cf");
    assert_eq!(july_after_cf.exchange_tax_due_brl, dec("598.75"));

    // Validation errors on payment: unknown code, future date, non-positive amount.
    for (code, amount, paid_on) in [
        ("9999", "598.75", date(2026, 8, 26)),
        ("6015", "0", date(2026, 8, 26)),
        ("6015", "598.75", date(2026, 8, 27)),
    ] {
        let err = service_late
            .execute::<TaxPaymentRecordCap>(
                actor(),
                TokenProfile::Full,
                TaxPaymentRecordInput {
                    period: "2026-07".into(),
                    revenue_code: code.into(),
                    amount: dec(amount),
                    paid_on,
                    fine: None,
                    interest: None,
                    document_id: None,
                    notes: None,
                    dry_run: false,
                    idempotency_key: None,
                },
            )
            .await
            .expect_err("invalid payment must be refused");
        assert_eq!(err.code, AppErrorCode::ValidationFailed);
    }

    // Record payment (598.75): marks DARF paid and resolves the darf_due alert immediately!
    let paid = service_late
        .execute::<TaxPaymentRecordCap>(
            actor(),
            TokenProfile::Full,
            TaxPaymentRecordInput {
                period: "2026-07".into(),
                revenue_code: "6015".into(),
                amount: dec("598.75"),
                paid_on: date(2026, 8, 26),
                fine: None,
                interest: None,
                document_id: None,
                notes: Some("Pago no banco".into()),
                dry_run: false,
                idempotency_key: Some("pay-k1".into()),
            },
        )
        .await
        .expect("record payment");
    let pay_audit_id = paid.audit_id.expect("payment audit_id");
    assert_eq!(paid.darf.as_ref().expect("darf").status, DarfStatus::Paid);

    let darfs = service_late
        .execute::<TaxDarfList>(
            actor(),
            TokenProfile::ReadOnly,
            TaxDarfListInput {
                year: Some(2026),
                status: None,
            },
        )
        .await
        .expect("tax_darf_list");
    assert_eq!(darfs.items.len(), 1);
    assert_eq!(darfs.items[0].status, DarfStatus::Paid);
    assert_eq!(darfs.totals.due_brl, dec("0.00"));
    assert_eq!(darfs.totals.paid_brl, dec("598.75"));

    let alerts_after_pay = service_late
        .execute::<AlertList>(actor(), TokenProfile::ReadOnly, AlertListInput::default())
        .await
        .expect("open alerts after pay");
    assert!(
        alerts_after_pay.items.is_empty(),
        "darf_due alert must close when DARF is paid"
    );

    // Undo payment -> DARF is due again and darf_due alert reopens!
    service_late
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: pay_audit_id,
                confirm: true,
                reason: Some("Pagamento lançado na competência errada".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("undo payment");
    let alerts_reopened = service_late
        .execute::<AlertList>(actor(), TokenProfile::ReadOnly, AlertListInput::default())
        .await
        .expect("alerts after undo");
    assert_eq!(alerts_reopened.items.len(), 1);
    assert_eq!(alerts_reopened.items[0].status, AlertStatus::Open);

    // Undo carryforward -> July tax reverts to 748.75.
    service_late
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: cf_audit_id,
                confirm: true,
                reason: Some("Saldo inicial incorreto".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("undo carryforward");
    let july_reverted = service_late
        .execute::<TaxMonthGet>(
            actor(),
            TokenProfile::ReadOnly,
            TaxMonthGetInput {
                month: "2026-07".into(),
            },
        )
        .await
        .expect("july reverted");
    assert_eq!(july_reverted.exchange_tax_due_brl, dec("748.75"));

    // Verify audit entries exist for both tax write capabilities.
    let audit_entries = service_late
        .execute::<AuditList>(actor(), TokenProfile::ReadOnly, AuditListInput::default())
        .await
        .expect("audit list");
    assert!(
        audit_entries
            .items
            .iter()
            .any(|a| a.capability == "tax_payment_record")
    );
    assert!(
        audit_entries
            .items
            .iter()
            .any(|a| a.capability == "tax_carryforward_set")
    );
}

// ============================================================================
// 3. tax_estimate, tax_year_get, rebalance_simulate with tax, and scenarios
// ============================================================================

#[tokio::test]
async fn tax_estimate_year_rebalance_and_scenario_isolation() {
    let today = date(2026, 8, 15);
    let (service, _) = service_on(today).await;
    let (_, acct) = setup_br_broker(&service).await;
    let stock = add_asset(&service, AssetKind::StockBr, "BETA3", "Beta ON").await;
    let fii = add_asset(&service, AssetKind::Fii, "GAMA11", "FII Gama").await;

    // Buy 2,000 BETA3 @ 10.00 (cost 20,000) and 100 GAMA11 @ 100.00 (cost 10,000).
    record_entry(
        &service,
        trade_item(
            acct,
            stock,
            date(2026, 2, 10),
            EntryType::Buy,
            "2000",
            "10",
            None,
        ),
    )
    .await;
    record_entry(
        &service,
        trade_item(
            acct,
            fii,
            date(2026, 2, 10),
            EntryType::Buy,
            "100",
            "100",
            None,
        ),
    )
    .await;
    // Current prices: BETA3 = 20.00 (value 40,000, +100% gain!), GAMA11 = 100.00 (value 10,000).
    for (asset_id, price) in [(stock, "20.00"), (fii, "100.00")] {
        service
            .execute::<PriceRecord>(
                actor(),
                TokenProfile::Full,
                PriceRecordInput {
                    asset_id,
                    date: today,
                    close: dec(price),
                    currency: Some(Currency::brl()),
                    dry_run: false,
                    idempotency_key: None,
                },
            )
            .await
            .expect("price_record");
    }

    // Already sold 500 BETA3 @ 20.00 in August (gross 10,000 <= 20,000 -> currently exempt, gain 5,000).
    record_entry(
        &service,
        trade_item(
            acct,
            stock,
            date(2026, 8, 5),
            EntryType::Sell,
            "500",
            "20",
            None,
        ),
    )
    .await;

    // Estimating selling another 600 BETA3 @ 20.00 (gross 12,000) pushes month sales to 22,000 (> 20k):
    // total gain 5,000 + 6,000 = 11,000 becomes taxable -> marginal tax = 15% * 11,000 = 1,650.00!
    let est = service
        .execute::<TaxEstimate>(
            actor(),
            TokenProfile::ReadOnly,
            TaxEstimateInput {
                asset_id: stock,
                account_id: Some(acct),
                quantity: Some(dec("600")),
                amount: None,
                unit_price: None,
                date: None,
            },
        )
        .await
        .expect("tax_estimate");
    assert!(est.estimate);
    assert_eq!(est.result.regime, EstimateRegime::Monthly);
    assert_eq!(est.result.gain_brl, dec("6000.00"));
    assert_eq!(est.result.tax_brl, dec("1650.00"));
    let effect = est.result.month_effect.expect("month_effect");
    assert!(effect.exemption_lost);
    assert_eq!(effect.sales_before_brl, dec("10000.00"));
    assert_eq!(effect.sales_after_brl, dec("22000.00"));

    // Annual report for 2026 is partial (`closed: false`), lists BETA3 and GAMA11 in assets.
    let year = service
        .execute::<TaxYearGet>(
            actor(),
            TokenProfile::ReadOnly,
            TaxYearGetInput { year: 2026 },
        )
        .await
        .expect("tax_year_get");
    assert!(!year.closed);
    assert_eq!(year.report.assets.len(), 2);
    assert!(!year.disclaimer.is_empty());

    // Rebalance: portfolio is 30,000 BETA3 (75%) + 10,000 GAMA11 (25%) = 40,000.
    // Policy: acoes_br 40%, fiis 60% -> needs to sell 14,000 of acoes_br (700 BETA3).
    // Month sales go 10,000 -> 24,000 (> 20k): total gain 5,000 + 7,000 = 12,000 -> tax = 1,800.00!
    // Total buys shrink to 14,000 - 1,800 = 12,200.00!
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
                        target_pct: dec("60"),
                        band_pct: dec("5"),
                    },
                ],
                rules: None,
                text: None,
                confirm: true,
                reason: Some("Política teste imposto rebalanceamento".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("policy_set");

    let reb = service
        .execute::<RebalanceSimulate>(
            actor(),
            TokenProfile::Full,
            RebalanceSimulateInput {
                mode: Some("to_target".into()),
                as_of: None,
            },
        )
        .await
        .expect("rebalance_simulate");
    assert!(reb.tax_estimate_available);
    assert_eq!(reb.total_sell_brl, dec("14000.00"));
    assert_eq!(reb.estimated_tax_brl, Some(dec("1800.00")));
    assert_eq!(reb.total_buy_brl, dec("12200.00"));
    let acoes_class = reb
        .classes
        .iter()
        .find(|c| c.class_code == "acoes_br")
        .expect("acoes_br");
    assert_eq!(acoes_class.estimated_tax_brl, dec("1800.00"));

    // Scenario isolation: setting a loss carryforward inside a scenario does not change main.
    let scenario = service
        .execute::<ScenarioCreate>(
            actor(),
            TokenProfile::Full,
            ScenarioCreateInput {
                name: "Prejuízo hipotético".into(),
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("scenario_create")
        .scenario;

    service
        .call_json(
            "tax_carryforward_set",
            actor(),
            TokenProfile::Full,
            json!({
                "scenario": scenario.id,
                "category": "exchange_common",
                "period": "2026-01",
                "loss": "11000.00"
            }),
        )
        .await
        .expect("scenario carryforward");

    let est_in_scenario = service
        .call_json(
            "tax_estimate",
            actor(),
            TokenProfile::ReadOnly,
            json!({
                "scenario": scenario.id,
                "asset_id": stock,
                "account_id": acct,
                "quantity": "600"
            }),
        )
        .await
        .expect("scenario estimate");
    assert_eq!(
        dec(est_in_scenario["tax_brl"].as_str().unwrap()),
        Decimal::ZERO
    );
    assert_eq!(est_in_scenario["scenario"]["id"], scenario.id);

    // Main store is untouched: still 1650.00!
    let est_main = service
        .call_json(
            "tax_estimate",
            actor(),
            TokenProfile::ReadOnly,
            json!({
                "asset_id": stock,
                "account_id": acct,
                "quantity": "600"
            }),
        )
        .await
        .expect("main estimate");
    assert_eq!(est_main["tax_brl"], "1650.00");
}
