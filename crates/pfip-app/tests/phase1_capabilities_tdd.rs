use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use jiff::civil::date;
use pfip_app::capabilities::{
    account::{AccountUpsert, AccountUpsertInput},
    allocation_class::{
        AllocationClassList, AllocationClassListInput, AllocationClassUpsert,
        AllocationClassUpsertInput,
    },
    asset::{AssetUpsert, AssetUpsertInput},
    audit::{AuditUndo, AuditUndoInput},
    context::{OverviewGet, OverviewGetInput},
    entry::{EntryRecord, EntryRecordInput},
    institution::{InstitutionUpsert, InstitutionUpsertInput},
    market::{
        FxGet, FxGetInput, IndexGet, IndexGetInput, PriceGet, PriceGetInput, PriceRecord,
        PriceRecordInput, PriceRefresh, PriceRefreshInput,
    },
    portfolio::{
        NetworthGet, NetworthGetInput, NetworthHistory, NetworthHistoryInput,
        NetworthHistoryPeriod, PositionList, PositionListInput,
    },
    quality::{DataQualityGet, DataQualityGetInput},
    valuation::{ValuationRecord, ValuationRecordInput},
};
use pfip_app::{
    Actor, AppError, AppErrorCode, AppService, CapabilityRegistry, FixedClock, InMemoryStore,
    Level, MarketRefreshBatch, MarketRefreshFailure, MarketRefreshPort, MarketRefreshRequest,
    StoreExt, TokenProfile, Toolset, UpsertFxRate, UpsertHoliday, UpsertIndexValue, UpsertPrice,
};
use pfip_domain::{
    AccountKind, AccountStatus, AssetKind, BR_CALENDAR, Currency, EntrySource, EntryType,
    FreshnessStatus, GroupBy, HistoryGranularity, IndexKind, InstitutionKind, Jurisdiction,
    NewLedgerEntry, Period, PortfolioSnapshot, Scope, TrackingMode, ValuationSource,
};
use rust_decimal::Decimal;
use rust_decimal::prelude::FromStr;
use serde_json::json;

fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).expect("valid test decimal")
}

fn actor() -> Actor {
    Actor::token("claude-phase1-test")
}

fn test_service_on(d: jiff::civil::Date) -> (AppService, Arc<InMemoryStore>) {
    let store = Arc::new(InMemoryStore::new());
    let clock = Arc::new(FixedClock::from_date(d));
    let service = AppService::new(store.clone(), clock);
    (service, store)
}

async fn create_institution(service: &AppService, name: &str, country: &str) -> i64 {
    service
        .execute::<InstitutionUpsert>(
            actor(),
            TokenProfile::Full,
            InstitutionUpsertInput {
                id: None,
                name: name.into(),
                kind: InstitutionKind::Broker,
                country: country.into(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create institution")
        .institution
        .id
}

async fn create_account(
    service: &AppService,
    institution_id: i64,
    name: &str,
    jurisdiction: Jurisdiction,
    currency: Currency,
    history_complete_since: Option<jiff::civil::Date>,
) -> i64 {
    service
        .execute::<AccountUpsert>(
            actor(),
            TokenProfile::Full,
            AccountUpsertInput {
                id: None,
                institution_id,
                name: name.into(),
                kind: AccountKind::Brokerage,
                tracking_mode: TrackingMode::Ledger,
                jurisdiction,
                currency,
                status: Some(AccountStatus::Active),
                history_complete_since,
                external_refs: None,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create account")
        .account
        .id
}

async fn create_asset(
    service: &AppService,
    kind: AssetKind,
    symbol: Option<&str>,
    name: &str,
    currency: Currency,
    terms: Option<serde_json::Value>,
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
                reserved: Some(false),
                price_source: None,
                status: None,
                risk: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create asset")
        .asset
        .id
}

#[allow(clippy::too_many_arguments)]
async fn record_buy(
    service: &AppService,
    account_id: i64,
    asset_id: i64,
    d: jiff::civil::Date,
    qty: &str,
    unit_price: &str,
    currency: Currency,
    fx_rate: Option<&str>,
) {
    let q = dec(qty);
    let p = dec(unit_price);
    let total = q * p;
    service
        .execute::<EntryRecord>(
            actor(),
            TokenProfile::Full,
            EntryRecordInput {
                entries: vec![NewLedgerEntry {
                    account_id,
                    date: d,
                    settlement_date: None,
                    entry_type: EntryType::Buy,
                    asset_id: Some(asset_id),
                    quantity: Some(q),
                    unit_price: Some(p),
                    gross_amount: Some(total),
                    fees: Some(Decimal::ZERO),
                    tax_withheld: None,
                    net_amount: total,
                    currency,
                    fx_rate: fx_rate.map(dec),
                    counterpart_account_id: None,
                    related_entry_id: None,
                    external_id: None,
                    source: EntrySource::Manual,
                    notes: None,
                }],
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("record buy");
}

// ============================================================================
// 1. Registry, HTTP exposure, toolset, and openWorldHint metadata tests
// ============================================================================

#[test]
fn registry_phase1_exposes_all_31_capabilities_with_exact_http_and_annotations() {
    let reg0 = CapabilityRegistry::phase0();
    assert_eq!(reg0.len(), 22, "Phase 0 registry remains 22 capabilities");

    let reg1 = CapabilityRegistry::phase1();
    assert_eq!(reg1.len(), 31, "Phase 1 registry exposes 31 capabilities");
    assert_eq!(CapabilityRegistry::current().len(), 84);
    assert_eq!(CapabilityRegistry::default().len(), 84);

    let expected: Vec<(&str, Level, Toolset, u8, bool, bool)> = vec![
        // (name, level, toolset, phase, http, open_world_hint)
        ("overview_get", Level::Read, Toolset::Core, 0, true, false),
        (
            "data_quality_get",
            Level::Read,
            Toolset::Core,
            1,
            true,
            false,
        ),
        ("schema_get", Level::Read, Toolset::Core, 0, true, false),
        ("sql_query", Level::Read, Toolset::Core, 0, false, false),
        (
            "institution_list",
            Level::Read,
            Toolset::Core,
            0,
            true,
            false,
        ),
        (
            "institution_upsert",
            Level::Reversible,
            Toolset::Core,
            0,
            false,
            false,
        ),
        ("account_list", Level::Read, Toolset::Core, 0, true, false),
        (
            "account_upsert",
            Level::Reversible,
            Toolset::Core,
            0,
            false,
            false,
        ),
        ("asset_search", Level::Read, Toolset::Core, 0, true, false),
        ("asset_get", Level::Read, Toolset::Core, 0, true, false),
        (
            "asset_upsert",
            Level::Reversible,
            Toolset::Core,
            0,
            false,
            false,
        ),
        (
            "allocation_class_list",
            Level::Read,
            Toolset::Core,
            1,
            true,
            false,
        ),
        (
            "allocation_class_upsert",
            Level::Reversible,
            Toolset::Core,
            1,
            false,
            false,
        ),
        ("entry_list", Level::Read, Toolset::Core, 0, true, false),
        (
            "entry_record",
            Level::Reversible,
            Toolset::Core,
            0,
            false,
            false,
        ),
        (
            "entry_update",
            Level::Reversible,
            Toolset::Core,
            0,
            false,
            false,
        ),
        (
            "entry_void",
            Level::Sensitive,
            Toolset::Core,
            0,
            false,
            false,
        ),
        (
            "valuation_record",
            Level::Reversible,
            Toolset::Core,
            0,
            true,
            false,
        ),
        ("valuation_list", Level::Read, Toolset::Core, 0, true, false),
        ("networth_get", Level::Read, Toolset::Core, 0, true, false),
        ("position_list", Level::Read, Toolset::Core, 0, true, false),
        (
            "networth_history",
            Level::Read,
            Toolset::Core,
            1,
            true,
            false,
        ),
        ("price_get", Level::Read, Toolset::Market, 1, true, false),
        (
            "price_record",
            Level::Reversible,
            Toolset::Market,
            1,
            false,
            false,
        ),
        (
            "price_refresh",
            Level::Reversible,
            Toolset::Market,
            1,
            false,
            true,
        ),
        ("index_get", Level::Read, Toolset::Market, 1, true, false),
        ("fx_get", Level::Read, Toolset::Market, 1, true, false),
        ("audit_list", Level::Read, Toolset::Core, 0, true, false),
        (
            "audit_undo",
            Level::Sensitive,
            Toolset::Core,
            0,
            true,
            false,
        ),
        (
            "restore_point_create",
            Level::Reversible,
            Toolset::Core,
            0,
            false,
            false,
        ),
        (
            "restore_point_list",
            Level::Read,
            Toolset::Core,
            0,
            true,
            false,
        ),
    ];

    let actual_names: Vec<&str> = reg1.list().iter().map(|m| m.name).collect();
    let expected_names: Vec<&str> = expected.iter().map(|e| e.0).collect();
    assert_eq!(actual_names, expected_names);

    let unique: BTreeSet<&str> = actual_names.iter().copied().collect();
    assert_eq!(unique.len(), 31);

    let mut http_count = 0;
    for (name, level, toolset, phase, http, open_world) in expected {
        let meta = reg1.get(name).expect("capability present in registry");
        assert_eq!(meta.level, level, "level mismatch for {name}");
        assert_eq!(meta.toolset, toolset, "toolset mismatch for {name}");
        assert_eq!(meta.phase, phase, "phase mismatch for {name}");
        assert_eq!(meta.http, http, "http flag mismatch for {name}");
        assert_eq!(
            meta.open_world_hint, open_world,
            "open_world_hint mismatch for {name}"
        );
        assert_eq!(
            meta.annotations.open_world_hint, open_world,
            "annotations.open_world_hint mismatch for {name}"
        );
        assert!(!meta.title.trim().is_empty());
        assert!(meta.description.trim().len() >= 20);
        assert_eq!(meta.input_schema["type"], json!("object"));
        assert_eq!(meta.output_schema["type"], json!("object"));
        if http {
            http_count += 1;
        }
    }
    assert_eq!(
        http_count, 20,
        "18 read (all 19 reads except sql_query) + 2 dashboard writes (valuation_record, audit_undo)"
    );
}

// ============================================================================
// 2. allocation_class_list, allocation_class_upsert, dry_run, idempotency, undo
// ============================================================================

#[tokio::test]
async fn allocation_class_crud_default_kinds_dry_run_idempotency_and_undo() {
    let (service, _) = test_service_on(date(2026, 12, 7));

    // Default seeded classes from migration 0002 equivalent
    let initial = service
        .execute::<AllocationClassList>(
            actor(),
            TokenProfile::Full,
            AllocationClassListInput::default(),
        )
        .await
        .expect("list default classes");
    assert_eq!(initial.items.len(), 9);
    assert_eq!(initial.items[0].code, "caixa");
    assert!(
        initial.items[0]
            .default_asset_kinds
            .contains(&AssetKind::Cash)
    );

    // dry_run does not persist
    let dry = service
        .execute::<AllocationClassUpsert>(
            actor(),
            TokenProfile::Full,
            AllocationClassUpsertInput {
                id: None,
                code: "renda_fixa_ipca".into(),
                name: "Renda fixa IPCA+".into(),
                sort_order: Some(10),
                archived: Some(false),
                default_asset_kinds: Some(vec![AssetKind::Treasury]),
                dry_run: true,
                idempotency_key: None,
            },
        )
        .await
        .expect("dry_run succeeds");
    assert!(dry.dry_run);
    assert!(dry.created);
    assert_eq!(dry.audit_id, None);
    let after_dry = service
        .execute::<AllocationClassList>(
            actor(),
            TokenProfile::Full,
            AllocationClassListInput::default(),
        )
        .await
        .unwrap();
    assert_eq!(after_dry.items.len(), 9);

    // Real create with idempotency_key and default_asset_kinds reassignment
    let created = service
        .execute::<AllocationClassUpsert>(
            actor(),
            TokenProfile::Full,
            AllocationClassUpsertInput {
                id: None,
                code: "renda_fixa_ipca".into(),
                name: "Renda fixa IPCA+".into(),
                sort_order: Some(10),
                archived: Some(false),
                default_asset_kinds: Some(vec![AssetKind::Treasury]),
                dry_run: false,
                idempotency_key: Some("idem-class-1".into()),
            },
        )
        .await
        .expect("create allocation class");
    assert!(created.created);
    assert!(created.audit_id.is_some());
    assert_eq!(created.default_asset_kinds, vec![AssetKind::Treasury]);

    // Idempotent replay returns exact same result without duplicating
    let replay = service
        .execute::<AllocationClassUpsert>(
            actor(),
            TokenProfile::Full,
            AllocationClassUpsertInput {
                id: None,
                code: "renda_fixa_ipca".into(),
                name: "Renda fixa IPCA+".into(),
                sort_order: Some(10),
                archived: Some(false),
                default_asset_kinds: Some(vec![AssetKind::Treasury]),
                dry_run: false,
                idempotency_key: Some("idem-class-1".into()),
            },
        )
        .await
        .expect("idempotent replay");
    assert_eq!(replay, created);

    // Update & archive class
    let updated = service
        .execute::<AllocationClassUpsert>(
            actor(),
            TokenProfile::Full,
            AllocationClassUpsertInput {
                id: Some(created.allocation_class.id),
                code: "renda_fixa_ipca".into(),
                name: "Tesouro IPCA+".into(),
                sort_order: Some(10),
                archived: Some(true),
                default_asset_kinds: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("archive class");
    assert!(!updated.created);
    assert!(updated.allocation_class.archived);

    let active_only = service
        .execute::<AllocationClassList>(
            actor(),
            TokenProfile::Full,
            AllocationClassListInput {
                include_archived: false,
            },
        )
        .await
        .unwrap();
    assert_eq!(active_only.items.len(), 9);
    let with_archived = service
        .execute::<AllocationClassList>(
            actor(),
            TokenProfile::Full,
            AllocationClassListInput {
                include_archived: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(with_archived.items.len(), 10);

    // Undo update -> restores active state and original name
    service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: updated.audit_id.unwrap(),
                confirm: true,
                reason: Some("Desfazer arquivamento".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("undo update");

    // Undo create -> removes class AND restores AssetKind::Treasury back to `renda_fixa`
    service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: created.audit_id.unwrap(),
                confirm: true,
                reason: Some("Remover classe criada em teste".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("undo create");

    let restored = service
        .execute::<AllocationClassList>(
            actor(),
            TokenProfile::Full,
            AllocationClassListInput {
                include_archived: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(restored.items.len(), 9);
    let renda_fixa = restored
        .items
        .iter()
        .find(|c| c.code == "renda_fixa")
        .unwrap();
    assert!(
        renda_fixa
            .default_asset_kinds
            .contains(&AssetKind::Treasury)
    );

    // Validation errors
    let bad_code = service
        .execute::<AllocationClassUpsert>(
            actor(),
            TokenProfile::Full,
            AllocationClassUpsertInput {
                id: None,
                code: "123-invalido!".into(),
                name: "Inválida".into(),
                sort_order: None,
                archived: None,
                default_asset_kinds: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("invalid code rejected");
    assert_eq!(bad_code.code, AppErrorCode::ValidationFailed);
}

// ============================================================================
// 3. price_record, price_get, manual prevalence, and audit_undo
// ============================================================================

#[tokio::test]
async fn price_record_and_price_get_manual_prevalence_and_undo() {
    let (service, store) = test_service_on(date(2026, 12, 7));
    let asset_id = create_asset(
        &service,
        AssetKind::StockBr,
        Some("TEST3"),
        "Teste S.A.",
        Currency::brl(),
        None,
    )
    .await;

    // Seed external price on 2026-12-04
    store
        .with_write(false, move |tx| {
            tx.upsert_price(&UpsertPrice {
                asset_id,
                date: date(2026, 12, 4),
                close: dec("25.00"),
                currency: Currency::brl(),
                source: "brapi".into(),
                collected_at: "2026-12-04T21:00:00Z".into(),
                suspect: false,
            })
        })
        .await
        .unwrap();

    // Record manual price on 2026-12-04 (overrides external brapi price)
    let manual = service
        .execute::<PriceRecord>(
            actor(),
            TokenProfile::Full,
            PriceRecordInput {
                asset_id,
                date: date(2026, 12, 4),
                close: dec("26.50"),
                currency: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("record manual price");
    assert_eq!(manual.price.source, "manual");
    assert_eq!(manual.price.close, dec("26.50"));
    assert!(manual.replaced_existing);

    // Subsequent external upsert on the same (asset_id, date) MUST NOT overwrite manual price!
    let external_attempt = store
        .with_write(false, move |tx| {
            tx.upsert_price(&UpsertPrice {
                asset_id,
                date: date(2026, 12, 4),
                close: dec("24.00"),
                currency: Currency::brl(),
                source: "brapi".into(),
                collected_at: "2026-12-05T21:00:00Z".into(),
                suspect: false,
            })
        })
        .await
        .unwrap();
    assert_eq!(external_attempt.source, "manual");
    assert_eq!(external_attempt.close, dec("26.50"));

    // Point query on Sunday 2026-12-06 falls back to latest price <= date (2026-12-04)
    let point = service
        .execute::<PriceGet>(
            actor(),
            TokenProfile::Full,
            PriceGetInput {
                asset_id,
                date: Some(date(2026, 12, 6)),
                from: None,
                to: None,
                limit: None,
                cursor: None,
            },
        )
        .await
        .expect("price_get point");
    assert_eq!(point.items.len(), 1);
    assert_eq!(point.items[0].close, dec("26.50"));
    assert_eq!(point.items[0].date, date(2026, 12, 4));

    // Undo manual price -> restores original brapi 25.00 price!
    service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: manual.audit_id.unwrap(),
                confirm: true,
                reason: Some("Restaurar cotação da brapi".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("undo manual override");

    let restored = service
        .execute::<PriceGet>(
            actor(),
            TokenProfile::Full,
            PriceGetInput {
                asset_id,
                date: Some(date(2026, 12, 4)),
                from: None,
                to: None,
                limit: None,
                cursor: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(restored.items[0].source, "brapi");
    assert_eq!(restored.items[0].close, dec("25.00"));

    // Record brand-new manual price on 2026-12-07 and undo -> removes it
    let new_manual = service
        .execute::<PriceRecord>(
            actor(),
            TokenProfile::Full,
            PriceRecordInput {
                asset_id,
                date: date(2026, 12, 7),
                close: dec("27.00"),
                currency: Some(Currency::brl()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .unwrap();
    assert!(!new_manual.replaced_existing);

    service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: new_manual.audit_id.unwrap(),
                confirm: true,
                reason: Some("Cotação lançada por engano".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .unwrap();

    let series = service
        .execute::<PriceGet>(
            actor(),
            TokenProfile::Full,
            PriceGetInput {
                asset_id,
                date: None,
                from: Some(date(2026, 12, 1)),
                to: Some(date(2026, 12, 7)),
                limit: None,
                cursor: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(series.items.len(), 1);
    assert_eq!(series.items[0].date, date(2026, 12, 4));

    // Validation: future date and non-positive close rejected
    let err_future = service
        .execute::<PriceRecord>(
            actor(),
            TokenProfile::Full,
            PriceRecordInput {
                asset_id,
                date: date(2026, 12, 8),
                close: dec("30.00"),
                currency: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("future price rejected");
    assert_eq!(err_future.code, AppErrorCode::ValidationFailed);

    let err_zero = service
        .execute::<PriceRecord>(
            actor(),
            TokenProfile::Full,
            PriceRecordInput {
                asset_id,
                date: date(2026, 12, 7),
                close: dec("0"),
                currency: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("zero price rejected");
    assert_eq!(err_zero.code, AppErrorCode::ValidationFailed);
}

// ============================================================================
// 4. index_get and fx_get
// ============================================================================

#[tokio::test]
async fn index_get_computes_exact_accumulation_even_when_paginated() {
    let (service, store) = test_service_on(date(2026, 12, 7));

    store
        .with_write(false, |tx| {
            tx.upsert_index_value(&UpsertIndexValue {
                index_code: "CDI".into(),
                date: date(2026, 12, 3),
                value: dec("0.0004"),
                source: "bcb".into(),
                collected_at: "2026-12-04T00:00:00Z".into(),
            })?;
            tx.upsert_index_value(&UpsertIndexValue {
                index_code: "CDI".into(),
                date: date(2026, 12, 4),
                value: dec("0.0004"),
                source: "bcb".into(),
                collected_at: "2026-12-05T00:00:00Z".into(),
            })?;
            tx.upsert_index_value(&UpsertIndexValue {
                index_code: "IBOV".into(),
                date: date(2026, 12, 3),
                value: dec("120000"),
                source: "brapi".into(),
                collected_at: "2026-12-04T00:00:00Z".into(),
            })?;
            tx.upsert_index_value(&UpsertIndexValue {
                index_code: "IBOV".into(),
                date: date(2026, 12, 4),
                value: dec("126000"),
                source: "brapi".into(),
                collected_at: "2026-12-05T00:00:00Z".into(),
            })?;
            tx.upsert_index_value(&UpsertIndexValue {
                index_code: "SELIC_META".into(),
                date: date(2026, 12, 4),
                value: dec("0.1125"),
                source: "bcb".into(),
                collected_at: "2026-12-05T00:00:00Z".into(),
            })?;
            Ok(())
        })
        .await
        .unwrap();

    // Paginated CDI (limit=1) still accumulates across BOTH observations: (1.0004)^2 = 1.00080016
    let cdi = service
        .execute::<IndexGet>(
            actor(),
            TokenProfile::Full,
            IndexGetInput {
                index_code: "cdi".into(),
                from: Some(date(2026, 12, 1)),
                to: Some(date(2026, 12, 7)),
                limit: Some(1),
                cursor: None,
            },
        )
        .await
        .expect("index_get CDI");
    assert_eq!(cdi.index_code, "CDI");
    assert_eq!(cdi.items.len(), 1);
    assert_eq!(cdi.page.next_cursor.as_deref(), Some("1"));
    let acc = cdi.accumulation.expect("CDI accumulation present");
    assert_eq!(acc.kind, IndexKind::DailyRate);
    assert_eq!(acc.observations, 2);
    assert_eq!(acc.factor, dec("1.00080016"));
    assert_eq!(acc.accumulated_pct, dec("0.08"));

    // Level index IBOV: 126000 / 120000 = 1.05 (+5.00%)
    let ibov = service
        .execute::<IndexGet>(
            actor(),
            TokenProfile::Full,
            IndexGetInput {
                index_code: "IBOV".into(),
                from: None,
                to: None,
                limit: None,
                cursor: None,
            },
        )
        .await
        .expect("index_get IBOV");
    assert_eq!(ibov.accumulation.unwrap().accumulated_pct, dec("5.00"));

    // Annual rate SELIC_META returns None for accumulation
    let selic_meta = service
        .execute::<IndexGet>(
            actor(),
            TokenProfile::Full,
            IndexGetInput {
                index_code: "SELIC_META".into(),
                from: None,
                to: None,
                limit: None,
                cursor: None,
            },
        )
        .await
        .expect("index_get SELIC_META");
    assert_eq!(selic_meta.accumulation, None);
    assert_eq!(selic_meta.items.len(), 1);
}

#[tokio::test]
async fn fx_get_handles_business_day_fallback_brl_identity_and_series() {
    let (service, store) = test_service_on(date(2026, 12, 7));

    store
        .with_write(false, |tx| {
            tx.upsert_fx_rate(&UpsertFxRate {
                currency: Currency::new("USD")?,
                date: date(2026, 12, 4),
                buy: dec("5.8000"),
                sell: dec("5.8500"),
                source: "bcb_ptax".into(),
                collected_at: "2026-12-04T20:00:00Z".into(),
            })?;
            Ok(())
        })
        .await
        .unwrap();

    // Sunday 2026-12-06 falls back to Friday 2026-12-04
    let sunday = service
        .execute::<FxGet>(
            actor(),
            TokenProfile::Full,
            FxGetInput {
                currency: Currency::new("USD").unwrap(),
                date: Some(date(2026, 12, 6)),
                from: None,
                to: None,
                limit: None,
                cursor: None,
            },
        )
        .await
        .expect("fx_get Sunday fallback");
    assert!(sunday.fallback_applied);
    assert_eq!(sunday.requested_date, Some(date(2026, 12, 6)));
    let resolved = sunday.resolved.expect("resolved PTAX");
    assert_eq!(resolved.date, date(2026, 12, 4));
    assert_eq!(resolved.sell, dec("5.8500"));

    // Exact Friday date -> fallback_applied == false
    let friday = service
        .execute::<FxGet>(
            actor(),
            TokenProfile::Full,
            FxGetInput {
                currency: Currency::new("USD").unwrap(),
                date: Some(date(2026, 12, 4)),
                from: None,
                to: None,
                limit: None,
                cursor: None,
            },
        )
        .await
        .unwrap();
    assert!(!friday.fallback_applied);

    // BRL identity
    let brl = service
        .execute::<FxGet>(
            actor(),
            TokenProfile::Full,
            FxGetInput {
                currency: Currency::brl(),
                date: Some(date(2026, 12, 6)),
                from: None,
                to: None,
                limit: None,
                cursor: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(brl.resolved.unwrap().sell, Decimal::ONE);
    assert!(!brl.fallback_applied);

    // Series query
    let series = service
        .execute::<FxGet>(
            actor(),
            TokenProfile::Full,
            FxGetInput {
                currency: Currency::new("USD").unwrap(),
                date: None,
                from: Some(date(2026, 12, 1)),
                to: Some(date(2026, 12, 7)),
                limit: Some(10),
                cursor: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(series.items.len(), 1);
    assert_eq!(series.resolved, None);
}

// ============================================================================
// 5. price_refresh: external call OUTSIDE write tx, dry_run, idempotency, manual precedence
// ============================================================================

struct MockMarketRefresh {
    store: Arc<InMemoryStore>,
    calls: Arc<AtomicUsize>,
    stock_id: i64,
}

#[async_trait]
impl MarketRefreshPort for MockMarketRefresh {
    async fn refresh(
        &self,
        request: &MarketRefreshRequest,
    ) -> Result<MarketRefreshBatch, AppError> {
        self.calls.fetch_add(1, Ordering::SeqCst);

        // Prove we are NOT holding a write lock on the store: a read succeeds concurrently!
        let _ = self.store.with_read(|r| r.list_all_assets()).await?;

        let mut usage_deltas = BTreeMap::new();
        usage_deltas.insert("brapi".to_string(), 1);
        usage_deltas.insert("bcb".to_string(), 2);

        Ok(MarketRefreshBatch {
            prices: vec![UpsertPrice {
                asset_id: self.stock_id,
                date: request.as_of,
                close: dec("32.40"),
                currency: Currency::brl(),
                source: "brapi".into(),
                collected_at: "2026-12-07T19:00:00Z".into(),
                suspect: false,
            }],
            fx_rates: vec![UpsertFxRate {
                currency: Currency::new("USD")?,
                date: request.as_of,
                buy: dec("5.82"),
                sell: dec("5.86"),
                source: "bcb_ptax".into(),
                collected_at: "2026-12-07T19:00:00Z".into(),
            }],
            index_values: vec![UpsertIndexValue {
                index_code: "CDI".into(),
                date: request.as_of,
                value: dec("0.00041"),
                source: "bcb".into(),
                collected_at: "2026-12-07T19:00:00Z".into(),
            }],
            holidays: vec![UpsertHoliday {
                calendar: BR_CALENDAR.into(),
                date: date(2026, 12, 25),
                name: "Natal".into(),
            }],
            usage_deltas,
            warnings: vec!["Fonte secundária não acionada.".into()],
            failures: vec![MarketRefreshFailure {
                source: "coingecko".into(),
                target: Some("BTC".into()),
                message: "Limite temporário atingido.".into(),
            }],
        })
    }
}

#[tokio::test]
async fn price_refresh_runs_outside_tx_saves_atomically_supports_dry_run_and_idempotency() {
    let store = Arc::new(InMemoryStore::new());
    let clock = Arc::new(FixedClock::from_date(date(2026, 12, 7)));
    let base_service = AppService::new(store.clone(), clock.clone());

    let inst_id = create_institution(&base_service, "Corretora Mercado", "BR").await;
    let acct_id = create_account(
        &base_service,
        inst_id,
        "Ações Mercado",
        Jurisdiction::Br,
        Currency::brl(),
        Some(date(2026, 1, 1)),
    )
    .await;
    let stock_id = create_asset(
        &base_service,
        AssetKind::StockBr,
        Some("MKT3"),
        "Mercado S.A.",
        Currency::brl(),
        None,
    )
    .await;
    record_buy(
        &base_service,
        acct_id,
        stock_id,
        date(2026, 12, 1),
        "10",
        "30.00",
        Currency::brl(),
        None,
    )
    .await;

    // Default NoopMarketRefreshPort returns graceful warning
    let noop_out = base_service
        .execute::<PriceRefresh>(actor(), TokenProfile::Full, PriceRefreshInput::default())
        .await
        .expect("noop price_refresh succeeds");
    assert_eq!(noop_out.prices_saved, 0);
    assert!(!noop_out.warnings.is_empty());

    // Attach mock provider
    let calls = Arc::new(AtomicUsize::new(0));
    let service =
        AppService::new(store.clone(), clock).with_market_refresh(Arc::new(MockMarketRefresh {
            store: store.clone(),
            calls: calls.clone(),
            stock_id,
        }));

    // dry_run collects and simulates without persisting
    let dry = service
        .execute::<PriceRefresh>(
            actor(),
            TokenProfile::Full,
            PriceRefreshInput {
                dry_run: true,
                ..PriceRefreshInput::default()
            },
        )
        .await
        .expect("price_refresh dry_run");
    assert!(dry.dry_run);
    assert_eq!(dry.audit_id, None);
    assert_eq!(dry.assets_requested, 1);
    assert_eq!(dry.prices_saved, 1);
    assert_eq!(dry.fx_rates_saved, 1);
    assert_eq!(dry.index_values_saved, 1);
    assert_eq!(dry.holidays_saved, 1);
    assert_eq!(dry.failures.len(), 1);
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // Nothing persisted after dry_run
    let persisted_prices = store.with_read(|r| r.list_all_prices()).await.unwrap();
    assert!(persisted_prices.is_empty());

    // Real refresh with idempotency_key
    let live = service
        .execute::<PriceRefresh>(
            actor(),
            TokenProfile::Full,
            PriceRefreshInput {
                idempotency_key: Some("refresh-2026-12-07".into()),
                ..PriceRefreshInput::default()
            },
        )
        .await
        .expect("price_refresh live");
    assert!(!live.dry_run);
    assert!(live.audit_id.is_some());
    assert_eq!(live.prices_saved, 1);
    assert_eq!(calls.load(Ordering::SeqCst), 2);

    // Idempotent replay does NOT call MarketRefreshPort again!
    let replay = service
        .execute::<PriceRefresh>(
            actor(),
            TokenProfile::Full,
            PriceRefreshInput {
                idempotency_key: Some("refresh-2026-12-07".into()),
                ..PriceRefreshInput::default()
            },
        )
        .await
        .expect("price_refresh idempotent replay");
    assert_eq!(replay, live);
    assert_eq!(
        calls.load(Ordering::SeqCst),
        2,
        "idempotent replay must not trigger external refresh"
    );

    // Verify usage was recorded in market_usage
    let brapi_usage = store
        .with_read(|r| r.get_market_usage("brapi", "2026-12"))
        .await
        .unwrap()
        .expect("brapi usage recorded");
    assert_eq!(brapi_usage.calls, 1);

    // audit_undo on price_refresh returns NotSupported
    let undo_err = service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: live.audit_id.unwrap(),
                confirm: true,
                reason: Some("Tentando desfazer refresh".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("price_refresh cannot be batch undone");
    assert_eq!(undo_err.code, AppErrorCode::NotSupported);
}

// ============================================================================
// 6. Upgraded networth_get, position_list, overview_get, and networth_history
// ============================================================================

#[tokio::test]
async fn networth_position_overview_and_history_use_market_curve_fx_and_snapshots() {
    // Reference date: Sunday 2026-12-06
    let (service, store) = test_service_on(date(2026, 12, 6));

    let inst_br = create_institution(&service, "Corretora BR", "BR").await;
    let inst_us = create_institution(&service, "Broker US", "US").await;
    let acct_br = create_account(
        &service,
        inst_br,
        "Conta BR",
        Jurisdiction::Br,
        Currency::brl(),
        Some(date(2025, 1, 1)),
    )
    .await;
    let acct_us = create_account(
        &service,
        inst_us,
        "Conta US",
        Jurisdiction::Foreign,
        Currency::new("USD").unwrap(),
        Some(date(2025, 1, 1)),
    )
    .await;

    // 1. Stock BR: 100 units, price = 20.00 BRL -> 2000.00 BRL
    let stock_br = create_asset(
        &service,
        AssetKind::StockBr,
        Some("VALE3"),
        "Vale ON",
        Currency::brl(),
        None,
    )
    .await;
    record_buy(
        &service,
        acct_br,
        stock_br,
        date(2026, 1, 10),
        "100",
        "15.00",
        Currency::brl(),
        None,
    )
    .await;

    // 2. Foreign stock USD: 10 units, price = 50.00 USD, Friday PTAX sell = 6.00 -> 3000.00 BRL
    let stock_us = create_asset(
        &service,
        AssetKind::StockForeign,
        Some("VOO"),
        "Vanguard S&P 500",
        Currency::new("USD").unwrap(),
        None,
    )
    .await;
    record_buy(
        &service,
        acct_us,
        stock_us,
        date(2026, 1, 10),
        "10",
        "45.00",
        Currency::new("USD").unwrap(),
        Some("5.50"),
    )
    .await;

    // 3. BankBond prefixado 12% a.a.: buy 1000.00 exactly 252 business days before 2026-12-06
    // Find exact date 252 business days before 2026-12-06 using BR calendar.
    let cal = pfip_domain::BusinessCalendar::br_national(2025, 2026);
    let mut start_date = date(2026, 12, 6);
    let mut counted = 0;
    while counted < 252 {
        if cal.is_business_day(start_date) {
            counted += 1;
        }
        start_date = start_date.yesterday().unwrap();
    }
    assert_eq!(
        cal.business_days_between(start_date, date(2026, 12, 6)),
        252
    );

    let cdb = create_asset(
        &service,
        AssetKind::BankBond,
        Some("CDB-PRE-12"),
        "CDB Prefixado 12%",
        Currency::brl(),
        Some(json!({ "indexer": "PRE", "rate": "0.12" })),
    )
    .await;
    record_buy(
        &service,
        acct_br,
        cdb,
        start_date,
        "1",
        "1000.00",
        Currency::brl(),
        None,
    )
    .await;

    // Persist market prices, Friday PTAX, historical snapshots, and routine runs
    store
        .with_write(false, move |tx| {
            tx.upsert_price(&UpsertPrice {
                asset_id: stock_br,
                date: date(2026, 12, 4),
                close: dec("20.00"),
                currency: Currency::brl(),
                source: "brapi".into(),
                collected_at: "2026-12-04T21:00:00Z".into(),
                suspect: false,
            })?;
            tx.upsert_price(&UpsertPrice {
                asset_id: stock_us,
                date: date(2026, 12, 4),
                close: dec("50.00"),
                currency: Currency::new("USD")?,
                source: "twelvedata".into(),
                collected_at: "2026-12-04T21:00:00Z".into(),
                suspect: false,
            })?;
            tx.upsert_fx_rate(&UpsertFxRate {
                currency: Currency::new("USD")?,
                date: date(2026, 12, 4),
                buy: dec("5.95"),
                sell: dec("6.00"),
                source: "bcb_ptax".into(),
                collected_at: "2026-12-04T20:00:00Z".into(),
            })?;

            // Historical snapshots: 2025-12-31 (5000), 2026-11-06 (30d ago: 5500), 2026-11-30 (6000), 2026-12-05 (6100)
            for (d, nw_val) in [
                (date(2025, 12, 31), dec("5000.00")),
                (date(2026, 11, 6), dec("5500.00")),
                (date(2026, 11, 30), dec("6000.00")),
                (date(2026, 12, 5), dec("6100.00")),
            ] {
                tx.upsert_portfolio_snapshot(
                    &PortfolioSnapshot {
                        date: d,
                        net_worth_brl: nw_val,
                        investable_brl: nw_val,
                        daily_flow_brl: Decimal::ZERO,
                        oldest_data: Some(d),
                        missing_count: 0,
                        stale_count: 0,
                        computed_at: "2026-12-06T00:00:00Z".into(),
                    },
                    &[],
                )?;
            }

            tx.update_routine_schedule("price_refresh", Some("2026-12-06T19:00:00Z"), None)?;
            tx.update_routine_schedule("daily_snapshot", Some("2026-12-06T21:30:00Z"), None)?;
            Ok(())
        })
        .await
        .unwrap();

    // Total expected = 2000.00 (VALE3) + 3000.00 (VOO @ 6.00 PTAX) + 1120.00 (CDB 12% 252 DU) = 6120.00
    let nw = service
        .execute::<NetworthGet>(
            actor(),
            TokenProfile::Full,
            NetworthGetInput {
                as_of: Some(date(2026, 12, 6)),
                group_by: Some(GroupBy::Class),
                scope: Some(Scope::Total),
            },
        )
        .await
        .expect("networth_get with market+curve+fx+snapshots");
    assert_eq!(nw.net_worth.value.amount, dec("6120.00"));
    assert_eq!(nw.investable.value.amount, dec("6120.00"));
    assert_eq!(nw.groups.len(), 3);
    assert_eq!(nw.groups[0].id, "exterior"); // 3000.00
    assert_eq!(nw.groups[1].id, "acoes_br"); // 2000.00
    assert_eq!(nw.groups[2].id, "renda_fixa"); // 1120.00

    // Real Day/Month/Year changes computed from snapshots!
    let day_change = nw.changes.iter().find(|c| c.period == Period::Day).unwrap();
    assert_eq!(day_change.from, Some(date(2026, 12, 5)));
    assert_eq!(day_change.amount.as_ref().unwrap().amount, dec("20.00"));

    let month_change = nw
        .changes
        .iter()
        .find(|c| c.period == Period::Month)
        .unwrap();
    assert_eq!(month_change.from, Some(date(2026, 11, 30)));
    assert_eq!(month_change.amount.as_ref().unwrap().amount, dec("120.00"));
    assert_eq!(month_change.pct, Some(dec("2.00")));

    let year_change = nw
        .changes
        .iter()
        .find(|c| c.period == Period::Year)
        .unwrap();
    assert_eq!(year_change.from, Some(date(2025, 12, 31)));
    assert_eq!(year_change.amount.as_ref().unwrap().amount, dec("1120.00"));
    assert_eq!(year_change.pct, Some(dec("22.40")));

    // overview_get shows real 30d change ((6120 - 5500) / 5500 * 100 = 11.27%) and last_routines
    let ov = service
        .execute::<OverviewGet>(actor(), TokenProfile::Full, OverviewGetInput {})
        .await
        .expect("overview_get Phase 1");
    assert_eq!(ov.net_worth.amount, dec("6120.00"));
    assert_eq!(ov.change_30d_pct, Some(dec("11.27")));
    assert_eq!(
        ov.last_routines.price_refresh.as_deref(),
        Some("2026-12-06T19:00:00Z")
    );
    assert_eq!(
        ov.last_routines.daily_snapshot.as_deref(),
        Some("2026-12-06T21:30:00Z")
    );

    // position_list returns all 3 evaluated positions as Fresh
    let pos = service
        .execute::<PositionList>(actor(), TokenProfile::Full, PositionListInput::default())
        .await
        .expect("position_list");
    assert_eq!(pos.items.len(), 3);
    assert!(
        pos.items
            .iter()
            .all(|p| p.freshness == FreshnessStatus::Fresh)
    );

    let largest = service
        .execute::<PositionList>(
            actor(),
            TokenProfile::Full,
            PositionListInput {
                sort_by_value: true,
                limit: Some(1),
                ..PositionListInput::default()
            },
        )
        .await
        .expect("largest position");
    assert_eq!(largest.items[0].asset_id, stock_us);
    // 3000 / (2000 + 3000 + 1120) × 100 = 49.02%.
    assert_eq!(largest.items[0].share_pct, Some(dec("49.02")));

    for (period, expected) in [
        (NetworthHistoryPeriod::Last3Months, 3),
        (NetworthHistoryPeriod::Last6Months, 3),
        (NetworthHistoryPeriod::Last12Months, 4),
        (NetworthHistoryPeriod::YearToDate, 3),
        (NetworthHistoryPeriod::All, 4),
    ] {
        let history = service
            .execute::<NetworthHistory>(
                actor(),
                TokenProfile::Full,
                NetworthHistoryInput {
                    period: Some(period),
                    ..NetworthHistoryInput::default()
                },
            )
            .await
            .expect("history for selected period");
        assert_eq!(history.points.len(), expected, "{period:?}");
    }

    // networth_history: day granularity reports gaps; month/year aggregate properly
    let hist_day = service
        .execute::<NetworthHistory>(
            actor(),
            TokenProfile::Full,
            NetworthHistoryInput {
                from: Some(date(2025, 12, 31)),
                to: Some(date(2026, 12, 6)),
                granularity: Some(HistoryGranularity::Day),
                period: None,
            },
        )
        .await
        .expect("networth_history day");
    assert_eq!(hist_day.points.len(), 4);
    assert_eq!(hist_day.gaps.len(), 3);

    let hist_month = service
        .execute::<NetworthHistory>(
            actor(),
            TokenProfile::Full,
            NetworthHistoryInput {
                from: Some(date(2025, 12, 31)),
                to: Some(date(2026, 12, 6)),
                granularity: Some(HistoryGranularity::Month),
                period: None,
            },
        )
        .await
        .expect("networth_history month");
    assert_eq!(hist_month.points.len(), 3); // Dec 2025, Nov 2026, Dec 2026

    let hist_year = service
        .execute::<NetworthHistory>(
            actor(),
            TokenProfile::Full,
            NetworthHistoryInput {
                from: None,
                to: None,
                granularity: Some(HistoryGranularity::Year),
                period: None,
            },
        )
        .await
        .expect("networth_history year");
    assert_eq!(hist_year.points.len(), 2); // 2025, 2026
}

// ============================================================================
// 7. data_quality_get
// ============================================================================

#[tokio::test]
async fn data_quality_get_surfaces_all_five_issue_categories() {
    let (service, store) = test_service_on(date(2026, 12, 7));

    let inst_id = create_institution(&service, "Corretora Qualidade", "BR").await;
    // Account WITHOUT history_complete_since -> triggers incomplete_history
    let acct_id = create_account(
        &service,
        inst_id,
        "Conta Sem Histórico",
        Jurisdiction::Br,
        Currency::brl(),
        None,
    )
    .await;

    // 1. Stock without price -> missing_prices
    let missing_stock = create_asset(
        &service,
        AssetKind::StockBr,
        Some("SEM3"),
        "Sem Cotação S.A.",
        Currency::brl(),
        None,
    )
    .await;
    record_buy(
        &service,
        acct_id,
        missing_stock,
        date(2026, 10, 1),
        "10",
        "10.00",
        Currency::brl(),
        None,
    )
    .await;

    // 2. Stock with stale valuation (older than 35 days) -> stale_valuations
    let stale_stock = create_asset(
        &service,
        AssetKind::StockBr,
        Some("VELH3"),
        "Antiga S.A.",
        Currency::brl(),
        None,
    )
    .await;
    record_buy(
        &service,
        acct_id,
        stale_stock,
        date(2026, 9, 1),
        "5",
        "20.00",
        Currency::brl(),
        None,
    )
    .await;
    service
        .execute::<ValuationRecord>(
            actor(),
            TokenProfile::Full,
            ValuationRecordInput {
                account_id: acct_id,
                asset_id: stale_stock,
                date: date(2026, 10, 1),
                amount: dec("110.00"),
                currency: Currency::brl(),
                fx_rate: None,
                source: ValuationSource::Manual,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .unwrap();

    // 3. Suspect price -> suspect_prices
    store
        .with_write(false, move |tx| {
            tx.upsert_price(&UpsertPrice {
                asset_id: stale_stock,
                date: date(2026, 12, 6),
                close: dec("999.00"),
                currency: Currency::brl(),
                source: "brapi".into(),
                collected_at: "2026-12-06T21:00:00Z".into(),
                suspect: true,
            })?;
            Ok(())
        })
        .await
        .unwrap();

    // Add a separate Cash asset with stale valuation (>35 days) so stale_valuations has 1 entry
    let cash_asset = create_asset(
        &service,
        AssetKind::Cash,
        None,
        "Saldo em Conta",
        Currency::brl(),
        None,
    )
    .await;
    service
        .execute::<ValuationRecord>(
            actor(),
            TokenProfile::Full,
            ValuationRecordInput {
                account_id: acct_id,
                asset_id: cash_asset,
                date: date(2026, 10, 1),
                amount: dec("500.00"),
                currency: Currency::brl(),
                fx_rate: None,
                source: ValuationSource::Statement,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .unwrap();

    // 4. Manual adjustment entry -> unexplained_adjustments
    service
        .execute::<EntryRecord>(
            actor(),
            TokenProfile::Full,
            EntryRecordInput {
                entries: vec![NewLedgerEntry {
                    account_id: acct_id,
                    date: date(2026, 11, 15),
                    settlement_date: None,
                    entry_type: EntryType::Adjustment,
                    asset_id: None,
                    quantity: None,
                    unit_price: None,
                    gross_amount: None,
                    fees: None,
                    tax_withheld: None,
                    net_amount: dec("50.00"),
                    currency: Currency::brl(),
                    fx_rate: None,
                    counterpart_account_id: None,
                    related_entry_id: None,
                    external_id: None,
                    source: EntrySource::Manual,
                    notes: Some("Ajuste de conferência".into()),
                }],
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .unwrap();

    let report = service
        .execute::<DataQualityGet>(
            actor(),
            TokenProfile::Full,
            DataQualityGetInput {
                as_of: Some(date(2026, 12, 7)),
            },
        )
        .await
        .expect("data_quality_get");

    assert_eq!(report.as_of, date(2026, 12, 7));
    assert_eq!(report.missing_prices.len(), 1);
    assert_eq!(report.missing_prices[0].asset_id, Some(missing_stock));
    assert_eq!(report.stale_valuations.len(), 1);
    assert_eq!(report.stale_valuations[0].asset_id, Some(cash_asset));
    assert_eq!(report.incomplete_history.len(), 1);
    assert_eq!(report.incomplete_history[0].account_id, acct_id);
    assert_eq!(report.suspect_prices.len(), 1);
    assert_eq!(report.suspect_prices[0].asset_id, stale_stock);
    assert_eq!(report.unexplained_adjustments.len(), 1);
    assert_eq!(report.total_issues, 5);
}

// ============================================================================
// 8. TokenProfile enforcement across all 9 Phase 1 capabilities
// ============================================================================

#[tokio::test]
async fn token_profiles_enforce_phase1_reads_and_writes() {
    let (service, _) = test_service_on(date(2026, 12, 7));
    let asset_id = create_asset(
        &service,
        AssetKind::StockBr,
        Some("PROF3"),
        "Perfil S.A.",
        Currency::brl(),
        None,
    )
    .await;

    for profile in [TokenProfile::ReadOnly, TokenProfile::Unattended] {
        // All 6 Phase 1 reads succeed
        service
            .execute::<DataQualityGet>(actor(), profile, DataQualityGetInput::default())
            .await
            .expect("data_quality_get allowed");
        service
            .execute::<AllocationClassList>(actor(), profile, AllocationClassListInput::default())
            .await
            .expect("allocation_class_list allowed");
        service
            .execute::<NetworthHistory>(actor(), profile, NetworthHistoryInput::default())
            .await
            .expect("networth_history allowed");
        service
            .execute::<PriceGet>(
                actor(),
                profile,
                PriceGetInput {
                    asset_id,
                    date: None,
                    from: None,
                    to: None,
                    limit: None,
                    cursor: None,
                },
            )
            .await
            .expect("price_get allowed");
        service
            .execute::<IndexGet>(
                actor(),
                profile,
                IndexGetInput {
                    index_code: "CDI".into(),
                    from: None,
                    to: None,
                    limit: None,
                    cursor: None,
                },
            )
            .await
            .expect("index_get allowed");
        service
            .execute::<FxGet>(
                actor(),
                profile,
                FxGetInput {
                    currency: Currency::new("USD").unwrap(),
                    date: None,
                    from: None,
                    to: None,
                    limit: None,
                    cursor: None,
                },
            )
            .await
            .expect("fx_get allowed");

        // All 3 Phase 1 writes blocked with NotSupported
        let e1 = service
            .execute::<AllocationClassUpsert>(
                actor(),
                profile,
                AllocationClassUpsertInput {
                    id: None,
                    code: "nova_classe".into(),
                    name: "Nova Classe".into(),
                    sort_order: None,
                    archived: None,
                    default_asset_kinds: None,
                    dry_run: false,
                    idempotency_key: None,
                },
            )
            .await
            .expect_err("allocation_class_upsert blocked");
        assert_eq!(e1.code, AppErrorCode::NotSupported);

        let e2 = service
            .execute::<PriceRecord>(
                actor(),
                profile,
                PriceRecordInput {
                    asset_id,
                    date: date(2026, 12, 7),
                    close: dec("10.00"),
                    currency: None,
                    dry_run: false,
                    idempotency_key: None,
                },
            )
            .await
            .expect_err("price_record blocked");
        assert_eq!(e2.code, AppErrorCode::NotSupported);

        let e3 = service
            .execute::<PriceRefresh>(actor(), profile, PriceRefreshInput::default())
            .await
            .expect_err("price_refresh blocked");
        assert_eq!(e3.code, AppErrorCode::NotSupported);
    }
}

// ============================================================================
// 9. Phase 1 InMemoryStore routine, dashboard session, and login code flows
// ============================================================================

#[tokio::test]
async fn in_memory_store_handles_routines_dashboard_sessions_and_login_codes() {
    let store = Arc::new(InMemoryStore::new());

    // Routines seeded + run lifecycle
    let routines = store.with_read(|r| r.list_routines()).await.unwrap();
    // The routines of migrations 0002, 0006, 0007, 0009, 0010 (Phase 8) and 0011 (Phase 9).
    assert_eq!(routines.len(), 15);

    let run = store
        .with_write(false, |tx| {
            let started = tx.insert_routine_run("price_refresh", "2026-12-07T19:00:00Z")?;
            let finished = tx.finish_routine_run(
                started.id,
                "2026-12-07T19:00:05Z",
                "ok",
                &json!({"prices_saved": 12}),
                None,
            )?;
            tx.update_routine_schedule(
                "price_refresh",
                Some("2026-12-07T19:00:05Z"),
                Some("2026-12-08T19:00:00Z"),
            )?;
            Ok(finished)
        })
        .await
        .unwrap();
    assert_eq!(run.status, "ok");
    let runs = store
        .with_read(|r| r.list_routine_runs(Some("price_refresh"), 10))
        .await
        .unwrap();
    assert_eq!(runs.len(), 1);

    // One-time login code: consumes once, rejects replay, rejects expired
    store
        .with_write(false, |tx| {
            tx.insert_login_code("hash-valid", "2026-12-07T12:00:00Z", "2026-12-07T12:01:00Z")?;
            tx.insert_login_code(
                "hash-expired",
                "2026-12-07T12:00:00Z",
                "2026-12-07T12:01:00Z",
            )?;
            Ok(())
        })
        .await
        .unwrap();

    let first_consume = store
        .with_write(false, |tx| {
            tx.consume_login_code("hash-valid", "2026-12-07T12:00:30Z")
        })
        .await
        .unwrap();
    assert!(first_consume.is_some());
    let second_consume = store
        .with_write(false, |tx| {
            tx.consume_login_code("hash-valid", "2026-12-07T12:00:31Z")
        })
        .await
        .unwrap();
    assert!(second_consume.is_none());
    let expired_consume = store
        .with_write(false, |tx| {
            tx.consume_login_code("hash-expired", "2026-12-07T12:02:00Z")
        })
        .await
        .unwrap();
    assert!(expired_consume.is_none());

    // Dashboard session lifecycle: create -> lookup -> touch -> active -> revoke all
    let session = store
        .with_write(false, |tx| {
            tx.insert_dashboard_session(
                "sess-hash-1",
                "2026-12-07T12:00:30Z",
                "2027-01-06T12:00:30Z",
            )
        })
        .await
        .unwrap();
    store
        .with_write(false, move |tx| {
            tx.touch_dashboard_session(session.id, "2026-12-08T10:00:00Z", "2027-01-07T10:00:00Z")
        })
        .await
        .unwrap();

    let fetched = store
        .with_read(|r| r.get_dashboard_session_by_hash("sess-hash-1"))
        .await
        .unwrap()
        .expect("session found");
    assert_eq!(fetched.last_seen_at, "2026-12-08T10:00:00Z");

    let active = store
        .with_read(|r| r.list_active_dashboard_sessions("2026-12-08T12:00:00Z"))
        .await
        .unwrap();
    assert_eq!(active.len(), 1);

    let revoked_count = store
        .with_write(false, |tx| {
            tx.revoke_all_dashboard_sessions("2026-12-08T12:01:00Z")
        })
        .await
        .unwrap();
    assert_eq!(revoked_count, 1);

    let active_after = store
        .with_read(|r| r.list_active_dashboard_sessions("2026-12-08T12:02:00Z"))
        .await
        .unwrap();
    assert!(active_after.is_empty());
}

#[tokio::test]
async fn call_json_dispatches_phase1_capabilities_and_preserves_manual_price_on_refresh() {
    let store = Arc::new(InMemoryStore::new());
    let clock = Arc::new(FixedClock::from_date(date(2026, 12, 7)));
    let base = AppService::new(store.clone(), clock.clone());

    let inst_id = create_institution(&base, "Corretora JSON", "BR").await;
    let acct_id = create_account(
        &base,
        inst_id,
        "Conta JSON",
        Jurisdiction::Br,
        Currency::brl(),
        Some(date(2026, 1, 1)),
    )
    .await;
    let stock_id = create_asset(
        &base,
        AssetKind::StockBr,
        Some("JSON3"),
        "JSON S.A.",
        Currency::brl(),
        None,
    )
    .await;
    record_buy(
        &base,
        acct_id,
        stock_id,
        date(2026, 12, 1),
        "10",
        "20.00",
        Currency::brl(),
        None,
    )
    .await;

    let calls = Arc::new(AtomicUsize::new(0));
    let service =
        AppService::new(store.clone(), clock).with_market_refresh(Arc::new(MockMarketRefresh {
            store: store.clone(),
            calls,
            stock_id,
        }));

    // Record manual price via call_json
    let manual_json = service
        .call_json(
            "price_record",
            actor(),
            TokenProfile::Full,
            json!({
                "asset_id": stock_id,
                "date": "2026-12-07",
                "close": "40.00"
            }),
        )
        .await
        .expect("call_json price_record");
    assert_eq!(manual_json["price"]["source"], json!("manual"));
    assert_eq!(manual_json["price"]["close"], json!("40.00"));

    // Run price_refresh via call_json -> manual price 40.00 MUST prevail over mock's 32.40!
    let refresh_json = service
        .call_json("price_refresh", actor(), TokenProfile::Full, json!({}))
        .await
        .expect("call_json price_refresh");
    assert_eq!(refresh_json["prices_saved"], json!(0));

    let fetched = service
        .call_json(
            "price_get",
            actor(),
            TokenProfile::Full,
            json!({ "asset_id": stock_id, "date": "2026-12-07" }),
        )
        .await
        .expect("call_json price_get");
    assert_eq!(fetched["items"][0]["close"], json!("40.00"));
    assert_eq!(fetched["items"][0]["source"], json!("manual"));

    // Verify other Phase 1 tools via call_json
    let classes = service
        .call_json(
            "allocation_class_list",
            actor(),
            TokenProfile::Full,
            json!({}),
        )
        .await
        .expect("call_json allocation_class_list");
    assert_eq!(classes["items"].as_array().unwrap().len(), 9);

    let dq = service
        .call_json("data_quality_get", actor(), TokenProfile::Full, json!({}))
        .await
        .expect("call_json data_quality_get");
    assert_eq!(dq["total_issues"], json!(0));

    let hist = service
        .call_json("networth_history", actor(), TokenProfile::Full, json!({}))
        .await
        .expect("call_json networth_history");
    assert_eq!(hist["points"], json!([]));
}
