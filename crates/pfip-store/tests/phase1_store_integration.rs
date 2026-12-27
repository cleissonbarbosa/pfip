//! Phase 1 integration tests for `pfip-store` backed by FerrousDB 0.1.0.
//!
//! Covers:
//! 1. Fresh 0 -> 2 migration AND populated v1 -> v2 encrypted upgrade migration (including FDB-17 & FDB-18).
//! 2. All Phase 1 CRUD repositories (allocation_class, asset_kind_class, asset.allocation_class_id,
//!    price + manual precedence, fx_rate, index_value, holiday, market_usage, portfolio_snapshot +
//!    snapshot_position under `allow_unfiltered_write: false`, routine + routine_run,
//!    dashboard_login_code single-use + dashboard_session lifecycle).
//! 3. Phase 1 SQL views (`v_price_latest`, `v_networth_daily`, `v_allocation_daily`) & `schema_metadata`.
//! 4. `subscribe_cdc_bounded` streaming committed events (and zero events on `dry_run` rollback).
//! 5. Full `AppService` Phase 1 capabilities end-to-end over encrypted `FerrousStore`.
//! 6. Logical JSONL export/import round-trip across ALL 25 tables (Phase 0 + Phase 1).

use std::fs;
use std::str::FromStr;
use std::sync::Arc;
use std::sync::mpsc::TryRecvError;

use ferrous_db::Database;
use jiff::civil::Date;
use pfip_app::capabilities::allocation_class::{
    AllocationClassList, AllocationClassListInput, AllocationClassUpsert,
    AllocationClassUpsertInput,
};
use pfip_app::capabilities::audit::{AuditUndo, AuditUndoInput};
use pfip_app::capabilities::market::{
    FxGet, FxGetInput, IndexGet, IndexGetInput, PriceGet, PriceGetInput, PriceRecord,
    PriceRecordInput,
};
use pfip_app::capabilities::portfolio::{
    NetworthGet, NetworthGetInput, NetworthHistory, NetworthHistoryInput,
};
use pfip_app::capabilities::quality::{DataQualityGet, DataQualityGetInput};
use pfip_app::{
    Actor, AppErrorCode, AppService, FixedClock, FxFilter, IdempotencyRecord, IndexFilter,
    InsertLedgerEntry, Level, NewAccount, NewApiToken, NewAsset, NewAuditEntry, NewInstitution,
    NewValuation, PriceFilter, SchemaObjectKind, SnapshotFilter, StoreExt, TokenProfile,
    UpsertAllocationClass, UpsertFxRate, UpsertHoliday, UpsertIndexValue, UpsertPrice,
};
use pfip_domain::{
    AccountKind, AccountStatus, AssetKind, AssetStatus, Currency, EntrySource, EntryType,
    FreshnessStatus, GroupBy, HistoryGranularity, InstitutionKind, Jurisdiction, NewLedgerEntry,
    Period, PortfolioSnapshot, Quantity, Scope, SnapshotPosition, TrackingMode, ValuationMethod,
    ValuationSource, compute_fingerprint,
};
use pfip_store::migrations::{MIGRATION_0001_SQL, split_sql_statements};
use pfip_store::{CURRENT_SCHEMA_VERSION, CdcEvent, FerrousStore};
use rust_decimal::Decimal;
use serde_json::json;
use tempfile::tempdir;

const TEST_KEY: [u8; 32] = [0xC3; 32];

fn d(s: &str) -> Decimal {
    Decimal::from_str(s).expect("valid decimal literal")
}

fn date(y: i16, m: i8, day: i8) -> Date {
    Date::new(y, m, day).expect("valid civil date")
}

fn sample_institution() -> NewInstitution {
    NewInstitution {
        name: "Corretora Fase1".to_string(),
        kind: InstitutionKind::Broker,
        country: "BR".to_string(),
        created_at: "2026-01-01T12:00:00Z".to_string(),
    }
}

fn sample_account(institution_id: i64, name: &str, jurisdiction: Jurisdiction) -> NewAccount {
    NewAccount {
        institution_id,
        name: name.to_string(),
        kind: AccountKind::Brokerage,
        tracking_mode: TrackingMode::Ledger,
        jurisdiction,
        currency: if jurisdiction == Jurisdiction::Br {
            Currency::brl()
        } else {
            Currency::usd()
        },
        status: AccountStatus::Active,
        history_complete_since: Some(date(2026, 1, 1)),
        synthetic_asset_id: None,
        external_refs: json!({}),
        notes: None,
        created_at: "2026-01-01T12:00:00Z".to_string(),
        updated_at: "2026-01-01T12:00:00Z".to_string(),
    }
}

fn sample_asset(kind: AssetKind, symbol: Option<&str>, name: &str, currency: Currency) -> NewAsset {
    NewAsset {
        kind,
        symbol: symbol.map(str::to_string),
        name: name.to_string(),
        currency,
        identifiers: json!({}),
        terms: json!({}),
        reserved: false,
        price_source: Some("brapi".to_string()),
        status: AssetStatus::Active,
        created_at: "2026-01-01T12:00:00Z".to_string(),
        updated_at: "2026-01-01T12:00:00Z".to_string(),
    }
}

// ============================================================================
// 1. Fresh 0 -> 2 migration & Populated v1 -> v2 encrypted upgrade migration
// ============================================================================

#[tokio::test]
async fn fresh_migration_0_to_2_seeds_defaults_and_preserves_unique_indexes() {
    let store = FerrousStore::open_in_memory().expect("open in-memory");
    assert_eq!(store.schema_version().expect("initial version"), 0);

    let report = store.migrate().expect("migrate 0 -> 2");
    assert_eq!(report.from_version, 0);
    assert_eq!(report.to_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(
        report.applied,
        vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14]
    );
    assert_eq!(
        store.schema_version().expect("schema version"),
        CURRENT_SCHEMA_VERSION
    );

    let integrity = store.check_integrity().expect("integrity check");
    assert!(integrity.integrity_ok);
    assert_eq!(integrity.foreign_key_violations, 0);
    assert!(integrity.derived_consistent);

    // Seeded defaults: 9 allocation classes, 19 asset_kind_class mappings, 5 routines.
    let (classes, kind_classes, routines) = store
        .with_read(|tx| {
            Ok((
                tx.list_allocation_classes(true)?,
                tx.list_asset_kind_classes()?,
                tx.list_routines()?,
            ))
        })
        .await
        .expect("read seeded defaults");

    assert_eq!(classes.len(), 9);
    assert_eq!(classes[0].code, "caixa");
    assert_eq!(classes[8].code, "outros");
    assert_eq!(kind_classes.len(), 19);
    // Five Phase 1 routines, the four of Phase 5 (migration 0006), `risk_check` (0007), the two
    // of Phase 7 (0009) and the two of Phase 8 (0010).
    // Phase 9 adds `pluggy_sync`.
    assert_eq!(routines.len(), 15);
    assert!(routines.iter().any(|r| r.name == "price_refresh"));
    assert!(routines.iter().any(|r| r.name == "daily_snapshot"));
    assert!(routines.iter().any(|r| r.name == "backup"));

    // FERROUSDB(FDB-18): idx_asset_kind_symbol uniqueness survives ALTER TABLE asset ADD COLUMN.
    store
        .with_write(false, |tx| {
            tx.insert_asset(&sample_asset(
                AssetKind::StockBr,
                Some("SYN13"),
                "Sintética Um",
                Currency::brl(),
            ))
        })
        .await
        .expect("insert first asset");
    let dup = store
        .with_write(false, |tx| {
            tx.insert_asset(&sample_asset(
                AssetKind::StockBr,
                Some("SYN13"),
                "Sintética Duplicada",
                Currency::brl(),
            ))
        })
        .await
        .expect_err("duplicate (kind, symbol) must still be rejected after v2");
    assert_eq!(dup.code, AppErrorCode::Duplicate);
}

#[tokio::test]
async fn upgrade_populated_v1_encrypted_db_to_v2_preserves_all_data_and_rehearses_cleanly() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("upgrade_v1_v2.ferrous");

    // Step 1: Manually initialize an encrypted v1 database and populate Phase 0 tables.
    {
        let db = Database::open_encrypted(&db_path, TEST_KEY).expect("open encrypted v1");
        let mut conn = db.connect();
        conn.begin().expect("begin v1");
        for stmt in split_sql_statements(MIGRATION_0001_SQL) {
            conn.execute(&stmt).expect("execute v1 stmt");
        }
        conn.execute("PRAGMA user_version = 1").expect("set v1");
        conn.commit().expect("commit v1");

        conn.begin().expect("begin seed v1");
        conn.execute(
            "INSERT INTO institution (name, kind, country, created_at) \
             VALUES ('Banco Legado', 'bank', 'BR', '2026-01-01T10:00:00Z')",
        )
        .expect("insert v1 institution");
        conn.execute(
            "INSERT INTO asset (kind, symbol, name, currency, identifiers, terms, reserved, status, created_at, updated_at) \
             VALUES ('stock_br', 'LEGD3', 'Legado SA', 'BRL', '{}', '{}', false, 'active', '2026-01-01T10:00:00Z', '2026-01-01T10:00:00Z')",
        )
        .expect("insert v1 asset");
        conn.execute(
            "INSERT INTO account (institution_id, name, kind, tracking_mode, jurisdiction, currency, status, external_refs, created_at, updated_at) \
             VALUES (1, 'Conta Legada', 'brokerage', 'ledger', 'br', 'BRL', 'active', '{}', '2026-01-01T10:00:00Z', '2026-01-01T10:00:00Z')",
        )
        .expect("insert v1 account");
        conn.commit().expect("commit seed v1");
    }

    // Step 2: Open with FerrousStore, verify version 1, rehearse upgrade (live stays v1).
    let store = FerrousStore::open_encrypted(&db_path, TEST_KEY).expect("open store");
    assert_eq!(store.schema_version().expect("v1 version"), 1);

    let rehearsal = store
        .rehearse_migrations()
        .expect("rehearse v1 -> v2 upgrade");
    assert_eq!(rehearsal.from_version, 1);
    assert_eq!(rehearsal.to_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(
        rehearsal.applied,
        vec![2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14]
    );
    assert!(rehearsal.integrity_ok);
    assert_eq!(rehearsal.foreign_key_violations, 0);
    assert_eq!(
        store.schema_version().expect("live still v1"),
        1,
        "rehearsal must not alter live v1 database"
    );

    // Step 3: Run real upgrade migration v1 -> v2.
    let report = store.migrate().expect("migrate v1 -> v2");
    assert_eq!(report.from_version, 1);
    assert_eq!(report.to_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(
        report.applied,
        vec![2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14]
    );
    assert_eq!(report.restore_point.as_deref(), Some("pre-migration-1"));

    let integrity = store.check_integrity().expect("post-upgrade integrity");
    assert!(integrity.integrity_ok);
    assert_eq!(integrity.foreign_key_violations, 0);

    // Step 4: Verify existing v1 rows survived, allocation_class_id is NULL, and uniqueness holds.
    let (asset, class_map, classes) = store
        .with_read(|tx| {
            Ok((
                tx.get_asset_by_kind_symbol(AssetKind::StockBr, "LEGD3")?,
                tx.get_asset_allocation_class_map()?,
                tx.list_allocation_classes(false)?,
            ))
        })
        .await
        .expect("read upgraded data");

    let asset = asset.expect("existing v1 asset preserved");
    assert_eq!(asset.name, "Legado SA");
    assert!(class_map.is_empty());
    assert_eq!(classes.len(), 9);

    let dup = store
        .with_write(false, |tx| {
            tx.insert_asset(&sample_asset(
                AssetKind::StockBr,
                Some("LEGD3"),
                "Duplicado Pós Upgrade",
                Currency::brl(),
            ))
        })
        .await
        .expect_err("duplicate against pre-existing v1 asset must fail after v2 upgrade");
    assert_eq!(dup.code, AppErrorCode::Duplicate);
}

// ============================================================================
// 2. All Phase 1 CRUD repositories
// ============================================================================

#[tokio::test]
async fn crud_allocation_classes_kind_mappings_and_asset_overrides() {
    let store = FerrousStore::open_in_memory().expect("open");
    store.migrate().expect("migrate");

    // Upsert new class (create).
    let (created_class, was_created) = store
        .with_write(false, |tx| {
            tx.upsert_allocation_class(&UpsertAllocationClass {
                id: None,
                code: "renda_fixa_ipca".to_string(),
                name: "Renda Fixa IPCA+".to_string(),
                sort_order: 35,
                archived: false,
            })
        })
        .await
        .expect("create allocation class");
    assert!(was_created);
    assert_eq!(created_class.code, "renda_fixa_ipca");

    // Upsert by code (update existing).
    let (updated_by_code, was_created_2) = store
        .with_write(false, |tx| {
            tx.upsert_allocation_class(&UpsertAllocationClass {
                id: None,
                code: "renda_fixa_ipca".to_string(),
                name: "Renda Fixa Inflação".to_string(),
                sort_order: 36,
                archived: true,
            })
        })
        .await
        .expect("update allocation class by code");
    assert!(!was_created_2);
    assert_eq!(updated_by_code.id, created_class.id);
    assert!(updated_by_code.archived);

    // Archived filtering.
    let active_only = store
        .with_read(|tx| tx.list_allocation_classes(false))
        .await
        .expect("list active");
    let with_archived = store
        .with_read(|tx| tx.list_allocation_classes(true))
        .await
        .expect("list all");
    assert_eq!(active_only.len(), 9);
    assert_eq!(with_archived.len(), 10);

    // Upsert by id with duplicate code -> Duplicate error.
    let dup_err = store
        .with_write(false, move |tx| {
            tx.upsert_allocation_class(&UpsertAllocationClass {
                id: Some(created_class.id),
                code: "caixa".to_string(),
                name: "Colisão".to_string(),
                sort_order: 1,
                archived: false,
            })
        })
        .await
        .expect_err("duplicate code must fail");
    assert_eq!(dup_err.code, AppErrorCode::Duplicate);

    // Upsert by non-existent id -> NotFound.
    let nf_err = store
        .with_write(false, |tx| {
            tx.upsert_allocation_class(&UpsertAllocationClass {
                id: Some(99_999),
                code: "nao_existe".to_string(),
                name: "Inexistente".to_string(),
                sort_order: 1,
                archived: false,
            })
        })
        .await
        .expect_err("unknown id must fail");
    assert_eq!(nf_err.code, AppErrorCode::NotFound);

    // Upsert by id (unarchive & rename), then restore snapshot.
    let cid = created_class.id;
    let (renamed, created_flag) = store
        .with_write(false, move |tx| {
            tx.upsert_allocation_class(&UpsertAllocationClass {
                id: Some(cid),
                code: "renda_fixa_ipca".to_string(),
                name: "IPCA+ Longo Prazo".to_string(),
                sort_order: 37,
                archived: false,
            })
        })
        .await
        .expect("update by id");
    assert!(!created_flag);
    assert_eq!(renamed.name, "IPCA+ Longo Prazo");

    // Map asset_kind_class and asset.allocation_class_id.
    let asset = store
        .with_write(false, move |tx| {
            tx.set_asset_kind_class(AssetKind::CorporateBond, cid)?;
            let a = tx.insert_asset(&sample_asset(
                AssetKind::CorporateBond,
                Some("DEB-SYN-1"),
                "Debênture Sintética",
                Currency::brl(),
            ))?;
            tx.set_asset_allocation_class(a.id, Some(cid))?;
            Ok(a)
        })
        .await
        .expect("map kind & asset");

    let (map, kind_list) = store
        .with_read(|tx| {
            Ok((
                tx.get_asset_allocation_class_map()?,
                tx.list_asset_kind_classes()?,
            ))
        })
        .await
        .expect("read mappings");
    assert_eq!(map.get(&asset.id), Some(&cid));
    assert!(
        kind_list
            .iter()
            .any(|k| k.asset_kind == AssetKind::CorporateBond && k.allocation_class_id == cid)
    );

    // Deleting referenced class -> Conflict.
    let del_conflict = store
        .with_write(false, move |tx| tx.delete_allocation_class(cid))
        .await
        .expect_err("cannot delete referenced allocation class");
    assert_eq!(del_conflict.code, AppErrorCode::Conflict);

    // Clear references, delete class, then restore_allocation_class (re-inserts deleted row).
    let snap = created_class.clone();
    store
        .with_write(false, move |tx| {
            tx.set_asset_allocation_class(asset.id, None)?;
            tx.remove_asset_kind_class(AssetKind::CorporateBond)?;
            tx.delete_allocation_class(cid)?;
            assert!(tx.get_allocation_class(cid)?.is_none());
            tx.restore_allocation_class(&snap)?;
            Ok(())
        })
        .await
        .expect("clear, delete, and restore");

    let restored = store
        .with_read(move |tx| tx.get_allocation_class(cid))
        .await
        .expect("read restored")
        .expect("restored exists");
    assert_eq!(restored, created_class);
}

#[tokio::test]
async fn crud_prices_manual_precedence_fx_indices_holidays_and_usage() {
    let store = FerrousStore::open_in_memory().expect("open");
    store.migrate().expect("migrate");

    let asset = store
        .with_write(false, |tx| {
            tx.insert_asset(&sample_asset(
                AssetKind::StockBr,
                Some("PX11"),
                "Fundo Sintético PX",
                Currency::brl(),
            ))
        })
        .await
        .expect("insert asset");

    // 1. Prices & manual precedence over external sources.
    let (p_ext, p_manual, p_after_ext, p_manual2) = store
        .with_write(false, move |tx| {
            let p1 = tx.upsert_price(&UpsertPrice {
                asset_id: asset.id,
                date: date(2026, 12, 4),
                close: d("100.50"),
                currency: Currency::brl(),
                source: "brapi".to_string(),
                collected_at: "2026-12-04T20:00:00Z".to_string(),
                suspect: false,
            })?;
            // Manual overrides external on same (asset_id, date), preserving row id.
            let p2 = tx.upsert_price(&UpsertPrice {
                asset_id: asset.id,
                date: date(2026, 12, 4),
                close: d("101.25"),
                currency: Currency::brl(),
                source: "manual".to_string(),
                collected_at: "2026-12-04T21:00:00Z".to_string(),
                suspect: false,
            })?;
            // External MUST NOT overwrite manual on same (asset_id, date).
            let p3 = tx.upsert_price(&UpsertPrice {
                asset_id: asset.id,
                date: date(2026, 12, 4),
                close: d("99.99"),
                currency: Currency::brl(),
                source: "brapi".to_string(),
                collected_at: "2026-12-04T22:00:00Z".to_string(),
                suspect: true,
            })?;
            // Manual CAN overwrite manual.
            let p4 = tx.upsert_price(&UpsertPrice {
                asset_id: asset.id,
                date: date(2026, 12, 4),
                close: d("102.00"),
                currency: Currency::brl(),
                source: "manual".to_string(),
                collected_at: "2026-12-04T22:30:00Z".to_string(),
                suspect: false,
            })?;
            // Second date for series + latest queries.
            tx.upsert_price(&UpsertPrice {
                asset_id: asset.id,
                date: date(2026, 12, 7),
                close: d("104.75"),
                currency: Currency::brl(),
                source: "brapi".to_string(),
                collected_at: "2026-12-07T20:00:00Z".to_string(),
                suspect: true,
            })?;
            Ok((p1, p2, p3, p4))
        })
        .await
        .expect("price upserts");

    assert_eq!(p_ext.id, p_manual.id);
    assert_eq!(p_after_ext.close, d("101.25"));
    assert_eq!(p_after_ext.source, "manual");
    assert_eq!(p_manual2.close, d("102.00"));

    // Read queries: get_latest_price, list_prices with filters & pagination, delete + restore_price.
    let (latest_mid, filtered_manual, all_prices) = store
        .with_read(move |tx| {
            Ok((
                tx.get_latest_price(asset.id, date(2026, 12, 6))?,
                tx.list_prices(&PriceFilter {
                    asset_id: Some(asset.id),
                    from: Some(date(2026, 12, 1)),
                    to: Some(date(2026, 12, 10)),
                    source: Some("manual".to_string()),
                    limit: 10,
                    offset: 0,
                })?,
                tx.list_all_prices()?,
            ))
        })
        .await
        .expect("read prices");

    assert_eq!(latest_mid.expect("latest on Dec 6").date, date(2026, 12, 4));
    assert_eq!(filtered_manual.len(), 1);
    assert_eq!(all_prices.len(), 2);

    let snap_p = p_manual2.clone();
    store
        .with_write(false, move |tx| {
            tx.delete_price(asset.id, date(2026, 12, 4))?;
            assert!(tx.get_price(asset.id, date(2026, 12, 4))?.is_none());
            tx.restore_price(&snap_p)?;
            Ok(())
        })
        .await
        .expect("delete & restore price");
    let got_restored = store
        .with_read(move |tx| tx.get_price(asset.id, date(2026, 12, 4)))
        .await
        .expect("read restored price")
        .expect("exists");
    assert_eq!(got_restored, p_manual2);

    // 2. FX rates, index values, holidays, market_usage.
    store
        .with_write(false, |tx| {
            tx.upsert_fx_rate(&UpsertFxRate {
                currency: Currency::usd(),
                date: date(2026, 12, 4),
                buy: d("5.8012"),
                sell: d("5.8020"),
                source: "bcb_ptax".to_string(),
                collected_at: "2026-12-04T19:00:00Z".to_string(),
            })?;
            tx.upsert_fx_rate(&UpsertFxRate {
                currency: Currency::usd(),
                date: date(2026, 12, 4),
                buy: d("5.8100"),
                sell: d("5.8108"),
                source: "bcb_ptax".to_string(),
                collected_at: "2026-12-04T19:30:00Z".to_string(),
            })?;
            tx.upsert_index_value(&UpsertIndexValue {
                index_code: "cdi".to_string(),
                date: date(2026, 12, 4),
                value: d("0.0004"),
                source: "bcb_sgs".to_string(),
                collected_at: "2026-12-04T19:00:00Z".to_string(),
            })?;
            tx.upsert_index_value(&UpsertIndexValue {
                index_code: "CDI".to_string(),
                date: date(2026, 12, 7),
                value: d("0.0004"),
                source: "bcb_sgs".to_string(),
                collected_at: "2026-12-07T19:00:00Z".to_string(),
            })?;
            tx.upsert_holiday(&UpsertHoliday {
                calendar: "BR".to_string(),
                date: date(2026, 12, 25),
                name: "Natal".to_string(),
            })?;
            tx.upsert_holiday(&UpsertHoliday {
                calendar: "US".to_string(),
                date: date(2026, 7, 4),
                name: "Independence Day".to_string(),
            })?;
            let u1 = tx.increment_market_usage("brapi", "2026-12", 5)?;
            assert_eq!(u1.calls, 5);
            let u2 = tx.increment_market_usage("brapi", "2026-12", 7)?;
            assert_eq!(u2.calls, 12);
            tx.increment_market_usage("twelvedata", "2026-11", 3)?;
            Ok(())
        })
        .await
        .expect("upsert market data");

    let (fx_usd, cdi_lower, holidays_br, usage_dec, usage_all) = store
        .with_read(|tx| {
            Ok((
                tx.list_fx_rates(&FxFilter {
                    currency: Some(Currency::usd()),
                    from: Some(date(2026, 12, 1)),
                    to: Some(date(2026, 12, 10)),
                    limit: 10,
                    offset: 0,
                })?,
                tx.list_index_values(&IndexFilter {
                    index_code: Some("cdi".to_string()),
                    from: Some(date(2026, 12, 1)),
                    to: Some(date(2026, 12, 10)),
                    limit: 10,
                    offset: 0,
                })?,
                tx.list_holidays(Some("BR"))?,
                tx.list_market_usage(Some("2026-12"))?,
                tx.list_market_usage(None)?,
            ))
        })
        .await
        .expect("read market data");

    assert_eq!(fx_usd.len(), 1);
    assert_eq!(fx_usd[0].sell, d("5.8108"));
    assert_eq!(cdi_lower.len(), 2);
    assert_eq!(cdi_lower[0].index_code, "CDI");
    assert_eq!(holidays_br.len(), 1);
    assert_eq!(holidays_br[0].name, "Natal");
    assert_eq!(usage_dec.len(), 1);
    assert_eq!(usage_dec[0].calls, 12);
    assert_eq!(usage_all.len(), 2);
}

#[tokio::test]
async fn crud_snapshots_routines_and_dashboard_sessions() {
    let store = FerrousStore::open_in_memory().expect("open");
    store.migrate().expect("migrate");

    let (acct, a1, a2, class_id) = store
        .with_write(false, |tx| {
            let inst = tx.insert_institution(&sample_institution())?;
            let acct =
                tx.insert_account(&sample_account(inst.id, "Conta Snap", Jurisdiction::Br))?;
            let a1 = tx.insert_asset(&sample_asset(
                AssetKind::StockBr,
                Some("SNP3"),
                "Ativo Snap 1",
                Currency::brl(),
            ))?;
            let a2 = tx.insert_asset(&sample_asset(
                AssetKind::Fii,
                Some("SNP11"),
                "Ativo Snap 2",
                Currency::brl(),
            ))?;
            let class = tx
                .get_allocation_class_by_code("acoes_br")?
                .expect("seeded acoes_br");
            Ok((acct, a1, a2, class.id))
        })
        .await
        .expect("seed snapshot fixtures");

    // 1. Portfolio snapshot + snapshot_position upsert & overwrite (exercises filtered DELETE under allow_unfiltered_write=false).
    let snap1 = PortfolioSnapshot {
        date: date(2026, 12, 6),
        net_worth_brl: d("10000.00"),
        investable_brl: d("10000.00"),
        daily_flow_brl: d("500.00"),
        oldest_data: Some(date(2026, 12, 4)),
        missing_count: 1,
        stale_count: 0,
        computed_at: "2026-12-06T20:15:00Z".to_string(),
    };
    let pos1 = vec![
        SnapshotPosition {
            date: date(2026, 12, 6),
            account_id: acct.id,
            asset_id: a1.id,
            quantity: Quantity::new(d("100")),
            price_used: Some(d("100.00")),
            price_date: Some(date(2026, 12, 4)),
            valuation_method: ValuationMethod::MarketPrice,
            value_original: Some(d("10000.00")),
            currency: Currency::brl(),
            value_brl: Some(d("10000.00")),
            allocation_class_id: Some(class_id),
            freshness: FreshnessStatus::Fresh,
        },
        SnapshotPosition {
            date: date(2026, 12, 6),
            account_id: acct.id,
            asset_id: a2.id,
            quantity: Quantity::new(d("10")),
            price_used: None,
            price_date: None,
            valuation_method: ValuationMethod::MarketPrice,
            value_original: None,
            currency: Currency::brl(),
            value_brl: None,
            allocation_class_id: None,
            freshness: FreshnessStatus::Missing,
        },
    ];

    let snap1_clone = snap1.clone();
    let pos1_clone = pos1.clone();
    store
        .with_write(false, move |tx| {
            tx.upsert_portfolio_snapshot(&snap1_clone, &pos1_clone)
        })
        .await
        .expect("insert snapshot");

    // Overwrite same date with updated values and only 1 position.
    let snap1_updated = PortfolioSnapshot {
        net_worth_brl: d("10500.00"),
        investable_brl: d("10500.00"),
        missing_count: 0,
        stale_count: 1,
        computed_at: "2026-12-06T21:00:00Z".to_string(),
        ..snap1
    };
    let pos1_updated = vec![SnapshotPosition {
        value_original: Some(d("10500.00")),
        value_brl: Some(d("10500.00")),
        freshness: FreshnessStatus::Stale,
        ..pos1[0].clone()
    }];
    let snap_u_clone = snap1_updated.clone();
    let pos_u_clone = pos1_updated.clone();
    store
        .with_write(false, move |tx| {
            tx.upsert_portfolio_snapshot(&snap_u_clone, &pos_u_clone)
        })
        .await
        .expect("overwrite snapshot on same date");

    let (snaps, positions) = store
        .with_read(|tx| {
            Ok((
                tx.list_portfolio_snapshots(&SnapshotFilter {
                    from: Some(date(2026, 12, 1)),
                    to: Some(date(2026, 12, 31)),
                })?,
                tx.list_snapshot_positions(date(2026, 12, 6))?,
            ))
        })
        .await
        .expect("read snapshots");
    assert_eq!(snaps, vec![snap1_updated]);
    assert_eq!(positions, pos1_updated);

    // 2. Routines & routine_run.
    let (run1, run2) = store
        .with_write(false, |tx| {
            tx.update_routine_schedule(
                "price_refresh",
                Some("2026-12-06T19:30:00Z"),
                Some("2026-12-07T19:30:00Z"),
            )?;
            // Passing None for last_run_at preserves previous last_run_at.
            tx.update_routine_schedule("price_refresh", None, Some("2026-12-08T19:30:00Z"))?;

            let r1 = tx.insert_routine_run("price_refresh", "2026-12-06T19:30:00Z")?;
            let r1 = tx.finish_routine_run(
                r1.id,
                "2026-12-06T19:30:05Z",
                "ok",
                &json!({"updated": 12}),
                None,
            )?;
            let r2 = tx.insert_routine_run("daily_snapshot", "2026-12-06T20:15:00Z")?;
            let r2 = tx.finish_routine_run(
                r2.id,
                "2026-12-06T20:15:02Z",
                "error",
                &json!({}),
                Some("falha sintética"),
            )?;
            Ok((r1, r2))
        })
        .await
        .expect("routine lifecycle");

    assert_eq!(run1.status, "ok");
    assert_eq!(run2.error.as_deref(), Some("falha sintética"));

    let (routines, runs_all, runs_limited) = store
        .with_read(|tx| {
            Ok((
                tx.list_routines()?,
                tx.list_routine_runs(None, 0)?,
                tx.list_routine_runs(Some("price_refresh"), 1)?,
            ))
        })
        .await
        .expect("read routines");
    let pr = routines
        .iter()
        .find(|r| r.name == "price_refresh")
        .expect("price_refresh");
    assert_eq!(pr.last_run_at.as_deref(), Some("2026-12-06T19:30:00Z"));
    assert_eq!(pr.next_run_at.as_deref(), Some("2026-12-08T19:30:00Z"));
    assert_eq!(runs_all.len(), 2);
    assert_eq!(runs_all[0].id, run2.id); // newest first
    assert_eq!(runs_limited.len(), 1);
    assert_eq!(runs_limited[0].id, run1.id);

    // 3. Dashboard login codes (single-use + expiry) & sessions lifecycle.
    let (consumed_ok, consumed_twice, consumed_expired, revoked_count) = store
        .with_write(false, |tx| {
            tx.insert_login_code("hash-valid", "2026-12-07T12:00:00Z", "2026-12-07T12:01:00Z")?;
            tx.insert_login_code(
                "hash-expired",
                "2026-12-07T11:00:00Z",
                "2026-12-07T11:01:00Z",
            )?;

            let c1 = tx.consume_login_code("hash-valid", "2026-12-07T12:00:30Z")?;
            let c2 = tx.consume_login_code("hash-valid", "2026-12-07T12:00:35Z")?;
            let c3 = tx.consume_login_code("hash-expired", "2026-12-07T12:00:30Z")?;

            let s1 = tx.insert_dashboard_session(
                "sess-hash-1",
                "2026-12-07T12:00:30Z",
                "2026-12-07T20:00:30Z",
            )?;
            let _s2 = tx.insert_dashboard_session(
                "sess-hash-2",
                "2026-12-07T10:00:00Z",
                "2026-12-07T11:00:00Z", // already expired at 12:05
            )?;
            tx.touch_dashboard_session(s1.id, "2026-12-07T12:05:00Z", "2026-12-07T20:05:00Z")?;

            let found = tx
                .get_dashboard_session_by_hash("sess-hash-1")?
                .expect("session 1 found");
            assert_eq!(found.last_seen_at, "2026-12-07T12:05:00Z");

            let active = tx.list_active_dashboard_sessions("2026-12-07T12:05:00Z")?;
            assert_eq!(active.len(), 1);
            assert_eq!(active[0].id, s1.id);

            let revoked = tx.revoke_all_dashboard_sessions("2026-12-07T12:10:00Z")?;
            let active_after = tx.list_active_dashboard_sessions("2026-12-07T12:10:00Z")?;
            assert!(active_after.is_empty());

            Ok((c1, c2, c3, revoked))
        })
        .await
        .expect("dashboard auth lifecycle");

    assert!(consumed_ok.is_some());
    assert!(consumed_twice.is_none());
    assert!(consumed_expired.is_none());
    assert_eq!(revoked_count, 2);
}

// ============================================================================
// 3. Phase 1 SQL Views & schema_metadata
// ============================================================================

#[tokio::test]
async fn phase1_views_and_schema_metadata_work_through_sql_query() {
    let store = FerrousStore::open_in_memory().expect("open");
    store.migrate().expect("migrate");

    // Verify schema_metadata includes all 25 tables & 5 views.
    let schema = store
        .with_read(|tx| tx.schema_metadata())
        .await
        .expect("schema metadata");
    let table_count = schema
        .iter()
        .filter(|o| o.kind == SchemaObjectKind::Table)
        .count();
    let view_count = schema
        .iter()
        .filter(|o| o.kind == SchemaObjectKind::View)
        .count();
    assert_eq!(table_count, 43);
    assert_eq!(view_count, 6);
    for view in [
        "v_entry",
        "v_position",
        "v_price_latest",
        "v_networth_daily",
        "v_allocation_daily",
    ] {
        assert!(schema.iter().any(|o| o.name == view), "missing view {view}");
    }
    let asset_meta = schema.iter().find(|o| o.name == "asset").expect("asset");
    assert!(
        asset_meta
            .columns
            .iter()
            .any(|c| c.name == "allocation_class_id")
    );

    // Seed 2 assets with multiple price dates & a snapshot, then query all 3 Phase 1 views!
    store
        .with_write(false, |tx| {
            let inst = tx.insert_institution(&sample_institution())?;
            let acct =
                tx.insert_account(&sample_account(inst.id, "Conta Views", Jurisdiction::Br))?;
            let a1 = tx.insert_asset(&sample_asset(
                AssetKind::StockBr,
                Some("VW13"),
                "View Ativo 1",
                Currency::brl(),
            ))?;
            let a2 = tx.insert_asset(&sample_asset(
                AssetKind::StockBr,
                Some("VW23"),
                "View Ativo 2",
                Currency::brl(),
            ))?;

            tx.upsert_price(&UpsertPrice {
                asset_id: a1.id,
                date: date(2026, 12, 4),
                close: d("10.00"),
                currency: Currency::brl(),
                source: "brapi".to_string(),
                collected_at: "2026-12-04T20:00:00Z".to_string(),
                suspect: false,
            })?;
            tx.upsert_price(&UpsertPrice {
                asset_id: a1.id,
                date: date(2026, 12, 7),
                close: d("12.50"),
                currency: Currency::brl(),
                source: "brapi".to_string(),
                collected_at: "2026-12-07T20:00:00Z".to_string(),
                suspect: false,
            })?;
            tx.upsert_price(&UpsertPrice {
                asset_id: a2.id,
                date: date(2026, 12, 5),
                close: d("25.00"),
                currency: Currency::brl(),
                source: "manual".to_string(),
                collected_at: "2026-12-05T20:00:00Z".to_string(),
                suspect: false,
            })?;

            let class = tx
                .get_allocation_class_by_code("acoes_br")?
                .expect("acoes_br");
            tx.upsert_portfolio_snapshot(
                &PortfolioSnapshot {
                    date: date(2026, 12, 7),
                    net_worth_brl: d("1250.00"),
                    investable_brl: d("1250.00"),
                    daily_flow_brl: d("0"),
                    oldest_data: Some(date(2026, 12, 7)),
                    missing_count: 0,
                    stale_count: 0,
                    computed_at: "2026-12-07T20:15:00Z".to_string(),
                },
                &[SnapshotPosition {
                    date: date(2026, 12, 7),
                    account_id: acct.id,
                    asset_id: a1.id,
                    quantity: Quantity::new(d("100")),
                    price_used: Some(d("12.50")),
                    price_date: Some(date(2026, 12, 7)),
                    valuation_method: ValuationMethod::MarketPrice,
                    value_original: Some(d("1250.00")),
                    currency: Currency::brl(),
                    value_brl: Some(d("1250.00")),
                    allocation_class_id: Some(class.id),
                    freshness: FreshnessStatus::Fresh,
                }],
            )?;
            Ok(())
        })
        .await
        .expect("seed views");

    // 1. v_price_latest returns ONLY the latest date per asset (FERROUSDB FDB-17 LEFT JOIN anti-join).
    let latest_rs = store
        .sql_query(
            "SELECT asset_symbol, date, close, close_approx FROM v_price_latest ORDER BY asset_symbol ASC",
            50,
        )
        .expect("query v_price_latest");
    assert_eq!(latest_rs.row_count, 2);
    assert_eq!(latest_rs.rows[0][0], json!("VW13"));
    assert_eq!(latest_rs.rows[0][1], json!("2026-12-07"));
    assert_eq!(latest_rs.rows[0][2], json!("12.5"));
    assert_eq!(latest_rs.rows[1][0], json!("VW23"));
    assert_eq!(latest_rs.rows[1][1], json!("2026-12-05"));

    // 2. v_networth_daily.
    let nw_rs = store
        .sql_query(
            "SELECT date, net_worth_brl, investable_brl FROM v_networth_daily ORDER BY date ASC",
            50,
        )
        .expect("query v_networth_daily");
    assert_eq!(nw_rs.row_count, 1);
    assert_eq!(nw_rs.rows[0][1], json!("1250"));

    // 3. v_allocation_daily.
    let alloc_rs = store
        .sql_query(
            "SELECT date, allocation_class_code, value_brl, freshness FROM v_allocation_daily ORDER BY date ASC",
            50,
        )
        .expect("query v_allocation_daily");
    assert_eq!(alloc_rs.row_count, 1);
    assert_eq!(alloc_rs.rows[0][1], json!("acoes_br"));
    assert_eq!(alloc_rs.rows[0][2], json!("1250"));
    assert_eq!(alloc_rs.rows[0][3], json!("fresh"));
}

// ============================================================================
// 4. CDC subscription (subscribe_cdc_bounded)
// ============================================================================

#[tokio::test]
async fn subscribe_cdc_bounded_emits_committed_events_and_skips_dry_run() {
    let store = FerrousStore::open_in_memory().expect("open");
    store.migrate().expect("migrate");

    let sub = store.subscribe_cdc_bounded(64);
    assert_eq!(sub.capacity(), 64);
    assert_eq!(sub.dropped_count(), 0);

    // 1. dry_run = true must roll back and emit ZERO CDC events.
    store
        .with_write(true, |tx| tx.insert_institution(&sample_institution()))
        .await
        .expect("dry run insert");
    assert!(
        matches!(sub.try_recv(), Err(TryRecvError::Empty)),
        "dry_run transaction must not emit CDC events"
    );

    // 2. Committed write emits Insert + Commit events on the subscribed channel.
    store
        .with_write(false, |tx| tx.insert_institution(&sample_institution()))
        .await
        .expect("committed insert");

    let mut saw_insert = false;
    let mut saw_commit = false;
    while let Ok(ev) = sub.try_recv() {
        match ev {
            CdcEvent::Insert { table, .. } if table == "institution" => saw_insert = true,
            CdcEvent::Commit { .. } => saw_commit = true,
            _ => {}
        }
    }
    assert!(saw_insert, "expected CdcEvent::Insert for institution");
    assert!(saw_commit, "expected CdcEvent::Commit after transaction");
}

// ============================================================================
// 5. Full AppService Phase 1 capabilities end-to-end over encrypted FerrousStore
// ============================================================================

#[tokio::test]
async fn app_service_phase1_capabilities_end_to_end_over_encrypted_ferrous_store() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("phase1_app.ferrous");

    let store = FerrousStore::open_encrypted(&db_path, TEST_KEY).expect("open encrypted");
    store.migrate().expect("migrate");
    let store = Arc::new(store);

    // Fixed clock on Monday 2026-12-07.
    let clock = Arc::new(FixedClock::from_date(date(2026, 12, 7)));
    let service = AppService::new(store.clone(), clock);
    let actor = Actor::token("phase1-agent");

    // 1. Setup institutions, accounts (BR complete + US incomplete history), assets via call_json.
    let inst_id = service
        .call_json(
            "institution_upsert",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "name": "Corretora Global",
                "kind": "broker",
                "country": "BR"
            }),
        )
        .await
        .expect("create institution")["institution"]["id"]
        .as_i64()
        .expect("inst id");

    let acct_br_id = service
        .call_json(
            "account_upsert",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "institution_id": inst_id,
                "name": "Corretora BR",
                "kind": "brokerage",
                "tracking_mode": "ledger",
                "jurisdiction": "br",
                "currency": "BRL",
                "history_complete_since": "2026-01-01"
            }),
        )
        .await
        .expect("create BR account")["account"]["id"]
        .as_i64()
        .expect("acct_br id");

    let acct_us_id = service
        .call_json(
            "account_upsert",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "institution_id": inst_id,
                "name": "Corretora US",
                "kind": "brokerage",
                "tracking_mode": "ledger",
                "jurisdiction": "foreign",
                "currency": "USD"
            }),
        )
        .await
        .expect("create US account")["account"]["id"]
        .as_i64()
        .expect("acct_us id");

    let stock_br_id = service
        .call_json(
            "asset_upsert",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "kind": "stock_br",
                "symbol": "ALFA3",
                "name": "Alfa Participações",
                "currency": "BRL",
                "price_source": "brapi"
            }),
        )
        .await
        .expect("create BR stock")["asset"]["id"]
        .as_i64()
        .expect("stock_br id");

    let stock_us_id = service
        .call_json(
            "asset_upsert",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "kind": "stock_foreign",
                "symbol": "SYNUS",
                "name": "Synthetic US Corp",
                "currency": "USD",
                "price_source": "twelvedata"
            }),
        )
        .await
        .expect("create US stock")["asset"]["id"]
        .as_i64()
        .expect("stock_us id");

    let cdb_id = service
        .call_json(
            "asset_upsert",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "kind": "bank_bond",
                "symbol": "CDB-110CDI",
                "name": "CDB Sintético 110% CDI",
                "currency": "BRL",
                "terms": {
                    "indexer": "CDI",
                    "rate": "1.10"
                }
            }),
        )
        .await
        .expect("create CDB")["asset"]["id"]
        .as_i64()
        .expect("cdb id");

    let fii_missing_id = service
        .call_json(
            "asset_upsert",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "kind": "fii",
                "symbol": "NOCT11",
                "name": "FII Sem Cotação",
                "currency": "BRL",
                "price_source": "brapi"
            }),
        )
        .await
        .expect("create FII without price")["asset"]["id"]
        .as_i64()
        .expect("fii id");

    // 2. Record buys + an adjustment entry.
    service
        .call_json(
            "entry_record",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "entries": [
                    {
                        "account_id": acct_br_id,
                        "date": "2026-12-02",
                        "type": "buy",
                        "asset_id": stock_br_id,
                        "quantity": "100",
                        "unit_price": "20.00",
                        "gross_amount": "2000.00",
                        "net_amount": "2000.00",
                        "currency": "BRL",
                        "source": "manual"
                    },
                    {
                        "account_id": acct_us_id,
                        "date": "2026-12-02",
                        "type": "buy",
                        "asset_id": stock_us_id,
                        "quantity": "10",
                        "unit_price": "50.00",
                        "gross_amount": "500.00",
                        "net_amount": "500.00",
                        "currency": "USD",
                        "fx_rate": "5.00",
                        "source": "manual"
                    },
                    {
                        "account_id": acct_br_id,
                        "date": "2026-12-03",
                        "type": "buy",
                        "asset_id": cdb_id,
                        "quantity": "1",
                        "unit_price": "1000.00",
                        "gross_amount": "1000.00",
                        "net_amount": "1000.00",
                        "currency": "BRL",
                        "source": "manual"
                    },
                    {
                        "account_id": acct_br_id,
                        "date": "2026-12-03",
                        "type": "buy",
                        "asset_id": fii_missing_id,
                        "quantity": "5",
                        "unit_price": "100.00",
                        "gross_amount": "500.00",
                        "net_amount": "500.00",
                        "currency": "BRL",
                        "source": "manual"
                    },
                    {
                        "account_id": acct_br_id,
                        "date": "2026-12-04",
                        "type": "adjustment",
                        "net_amount": "1.00",
                        "currency": "BRL",
                        "source": "manual",
                        "notes": "Ajuste para revisão"
                    }
                ]
            }),
        )
        .await
        .expect("record entries");

    // 3. Record market prices via `price_record` capability.
    let pr_br = service
        .execute::<PriceRecord>(
            actor.clone(),
            TokenProfile::Full,
            PriceRecordInput {
                asset_id: stock_br_id,
                date: date(2026, 12, 7),
                close: d("25.00"), // 100 * 25 = 2500.00 BRL
                currency: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("price_record BR");
    assert_eq!(pr_br.price.source, "manual");

    service
        .execute::<PriceRecord>(
            actor.clone(),
            TokenProfile::Full,
            PriceRecordInput {
                asset_id: stock_us_id,
                date: date(2026, 12, 7),
                close: d("60.00"), // 10 * 60 = 600 USD * 5.50 PTAX = 3300.00 BRL
                currency: Some(Currency::usd()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("price_record US");

    // Seed PTAX (on Friday Dec 4 so Sunday Dec 6 fallback works too!), CDI (2 business days: Dec 4 & Dec 7 -> 1000 * (1+0.00044)^2 = 1000.88),
    // a suspect historical price, and historical snapshots for changes & history.
    store
        .with_write(false, move |tx| {
            tx.upsert_fx_rate(&UpsertFxRate {
                currency: Currency::usd(),
                date: date(2026, 12, 4),
                buy: d("5.4900"),
                sell: d("5.5000"),
                source: "bcb_ptax".to_string(),
                collected_at: "2026-12-04T19:00:00Z".to_string(),
            })?;
            tx.upsert_index_value(&UpsertIndexValue {
                index_code: "CDI".to_string(),
                date: date(2026, 12, 4),
                value: d("0.0004"),
                source: "bcb_sgs".to_string(),
                collected_at: "2026-12-04T19:00:00Z".to_string(),
            })?;
            tx.upsert_index_value(&UpsertIndexValue {
                index_code: "CDI".to_string(),
                date: date(2026, 12, 7),
                value: d("0.0004"),
                source: "bcb_sgs".to_string(),
                collected_at: "2026-12-07T19:00:00Z".to_string(),
            })?;
            // Historical suspect price on stock_br (triggers suspect_prices in data_quality_get).
            tx.upsert_price(&UpsertPrice {
                asset_id: stock_br_id,
                date: date(2026, 12, 5),
                close: d("500.00"),
                currency: Currency::brl(),
                source: "brapi".to_string(),
                collected_at: "2026-12-05T20:00:00Z".to_string(),
                suspect: true,
            })?;
            // Historical snapshots: 2025-12-31, 2026-11-30, 2026-12-06 (gap between Nov 30 and Dec 6).
            for (dt, nw) in [
                (date(2025, 12, 31), d("5000.00")),
                (date(2026, 11, 30), d("6000.00")),
                (date(2026, 12, 6), d("6500.00")),
            ] {
                tx.upsert_portfolio_snapshot(
                    &PortfolioSnapshot {
                        date: dt,
                        net_worth_brl: nw,
                        investable_brl: nw,
                        daily_flow_brl: d("0"),
                        oldest_data: Some(dt),
                        missing_count: 0,
                        stale_count: 0,
                        computed_at: format!("{dt}T20:15:00Z"),
                    },
                    &[],
                )?;
            }
            Ok(())
        })
        .await
        .expect("seed market & snapshots");

    // 4. `networth_get` grouped by allocation class!
    // Expected BRL: stock_br (2500.00) + stock_us (3300.00) + cdb (1000.88) = 6800.88; fii_missing is missing.
    let nw = service
        .execute::<NetworthGet>(
            actor.clone(),
            TokenProfile::Full,
            NetworthGetInput {
                as_of: Some(date(2026, 12, 7)),
                group_by: Some(GroupBy::Class),
                scope: Some(Scope::Total),
            },
        )
        .await
        .expect("networth_get");
    assert_eq!(nw.net_worth.value.amount, d("6800.88"));
    assert_eq!(nw.net_worth.quality.missing.len(), 1);
    assert_eq!(nw.groups.len(), 4); // exterior (3300), acoes_br (2500), renda_fixa (1000.88), fiis (0 + missing)
    let fiis_group = nw
        .groups
        .iter()
        .find(|g| g.id == "fiis")
        .expect("fiis group present");
    assert_eq!(fiis_group.quality.missing.len(), 1);
    let day_change = nw
        .changes
        .iter()
        .find(|c| c.period == Period::Day)
        .expect("day change");
    assert_eq!(
        day_change.amount.as_ref().map(|m| m.amount),
        Some(d("300.88"))
    );
    let month_change = nw
        .changes
        .iter()
        .find(|c| c.period == Period::Month)
        .expect("month change");
    assert_eq!(
        month_change.amount.as_ref().map(|m| m.amount),
        Some(d("800.88"))
    );
    let year_change = nw
        .changes
        .iter()
        .find(|c| c.period == Period::Year)
        .expect("year change");
    assert_eq!(
        year_change.amount.as_ref().map(|m| m.amount),
        Some(d("1800.88"))
    );

    // 5. `networth_history` (Day & Month, with gap notice).
    let hist_day = service
        .execute::<NetworthHistory>(
            actor.clone(),
            TokenProfile::Full,
            NetworthHistoryInput {
                from: Some(date(2026, 11, 30)),
                to: Some(date(2026, 12, 7)),
                granularity: Some(HistoryGranularity::Day),
                period: None,
            },
        )
        .await
        .expect("networth_history day");
    assert_eq!(hist_day.points.len(), 2);
    assert_eq!(hist_day.gaps.len(), 1);
    assert_eq!(hist_day.gaps[0].missing_days, 5);

    // 6. `data_quality_get`.
    let dq = service
        .execute::<DataQualityGet>(
            actor.clone(),
            TokenProfile::Full,
            DataQualityGetInput {
                as_of: Some(date(2026, 12, 7)),
            },
        )
        .await
        .expect("data_quality_get");
    assert_eq!(dq.missing_prices.len(), 1);
    assert_eq!(dq.incomplete_history.len(), 1);
    assert_eq!(dq.suspect_prices.len(), 1);
    assert_eq!(dq.unexplained_adjustments.len(), 1);
    assert!(dq.total_issues >= 4);

    // 7. `allocation_class_list`, `allocation_class_upsert`, and `audit_undo`.
    let before_classes = service
        .execute::<AllocationClassList>(
            actor.clone(),
            TokenProfile::Full,
            AllocationClassListInput::default(),
        )
        .await
        .expect("list classes before");
    assert_eq!(before_classes.items.len(), 9);

    let upsert_out = service
        .execute::<AllocationClassUpsert>(
            actor.clone(),
            TokenProfile::Full,
            AllocationClassUpsertInput {
                id: None,
                code: "alternativos".to_string(),
                name: "Alternativos".to_string(),
                sort_order: Some(85),
                archived: Some(false),
                default_asset_kinds: Some(vec![AssetKind::TradingBalance]),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("upsert allocation class");
    assert!(upsert_out.created);
    let audit_id = upsert_out.audit_id.expect("audit_id recorded");

    let mid_classes = service
        .execute::<AllocationClassList>(
            actor.clone(),
            TokenProfile::Full,
            AllocationClassListInput::default(),
        )
        .await
        .expect("list classes mid");
    assert_eq!(mid_classes.items.len(), 10);

    service
        .execute::<AuditUndo>(
            actor.clone(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id,
                reason: Some("teste de reversão de classe".to_string()),
                confirm: true,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("audit_undo allocation_class_upsert");

    let after_undo = service
        .execute::<AllocationClassList>(
            actor.clone(),
            TokenProfile::Full,
            AllocationClassListInput::default(),
        )
        .await
        .expect("list classes after undo");
    assert_eq!(after_undo.items.len(), 9);
    assert!(!after_undo.items.iter().any(|c| c.code == "alternativos"));

    // 8. `price_get`, `index_get`, `fx_get`.
    let pg = service
        .execute::<PriceGet>(
            actor.clone(),
            TokenProfile::Full,
            PriceGetInput {
                asset_id: stock_br_id,
                date: Some(date(2026, 12, 7)),
                from: None,
                to: None,
                limit: None,
                cursor: None,
            },
        )
        .await
        .expect("price_get");
    assert_eq!(pg.items.len(), 1);
    assert_eq!(pg.items[0].close, d("25.00"));

    let idx = service
        .execute::<IndexGet>(
            actor.clone(),
            TokenProfile::Full,
            IndexGetInput {
                index_code: "CDI".to_string(),
                from: Some(date(2026, 12, 1)),
                to: Some(date(2026, 12, 7)),
                limit: None,
                cursor: None,
            },
        )
        .await
        .expect("index_get");
    assert_eq!(idx.items.len(), 2);
    let acc = idx.accumulation.expect("CDI accumulation");
    assert_eq!(acc.observations, 2);
    assert_eq!(acc.accumulated_pct, d("0.08")); // (1.0004^2 - 1) * 100 = 0.080016 -> 0.08

    // Sunday Dec 6 falls back to Friday Dec 4 PTAX!
    let fx = service
        .execute::<FxGet>(
            actor.clone(),
            TokenProfile::Full,
            FxGetInput {
                currency: Currency::usd(),
                date: Some(date(2026, 12, 6)),
                from: None,
                to: None,
                limit: None,
                cursor: None,
            },
        )
        .await
        .expect("fx_get with weekend fallback");
    assert_eq!(fx.items.len(), 1);
    assert_eq!(fx.items[0].date, date(2026, 12, 4));
    assert_eq!(fx.items[0].sell, d("5.5000"));
}

// ============================================================================
// 6. Logical JSONL export/import round-trip with ALL 25 tables populated
// ============================================================================

#[tokio::test]
async fn logical_export_and_import_round_trip_all_25_phase0_and_phase1_tables() {
    let dir = tempdir().expect("tempdir");
    let src_path = dir.path().join("src_25.ferrous");
    let dst_path = dir.path().join("dst_25.ferrous");
    let export_dir = dir.path().join("export_25");

    let src = FerrousStore::open_encrypted(&src_path, TEST_KEY).expect("open src");
    src.migrate().expect("migrate src");

    let (asset_id, custom_class_id) = src
        .with_write(false, |tx| {
            // Phase 0 tables (12) + Phase 1 tables (13) = ALL 25 tables populated.
            let inst = tx.insert_institution(&sample_institution())?;
            let (custom_class, _) = tx.upsert_allocation_class(&UpsertAllocationClass {
                id: None,
                code: "credito_privado".to_string(),
                name: "Crédito Privado".to_string(),
                sort_order: 33,
                archived: false,
            })?;
            tx.set_asset_kind_class(AssetKind::CorporateBond, custom_class.id)?;

            let asset = tx.insert_asset(&sample_asset(
                AssetKind::BankBond,
                Some("CDB-EXP-1"),
                "CDB Export",
                Currency::brl(),
            ))?;
            tx.set_asset_allocation_class(asset.id, Some(custom_class.id))?;

            let acct =
                tx.insert_account(&sample_account(inst.id, "Conta Export", Jurisdiction::Br))?;

            let buy_entry = NewLedgerEntry {
                account_id: acct.id,
                date: date(2026, 12, 1),
                settlement_date: None,
                entry_type: EntryType::Buy,
                asset_id: Some(asset.id),
                quantity: Some(d("1")),
                unit_price: Some(d("1000.00")),
                gross_amount: Some(d("1000.00")),
                fees: None,
                tax_withheld: None,
                net_amount: d("1000.00"),
                currency: Currency::brl(),
                fx_rate: None,
                counterpart_account_id: None,
                related_entry_id: None,
                external_id: Some("exp-1".to_string()),
                source: EntrySource::Manual,
                notes: None,
            };
            let fp = compute_fingerprint(&buy_entry);
            tx.insert_entry(&InsertLedgerEntry {
                entry: buy_entry,
                sequence: 1,
                fingerprint: fp,
                created_by: "test".to_string(),
                created_at: "2026-12-01T12:00:00Z".to_string(),
            })?;

            tx.insert_valuation(&NewValuation {
                account_id: acct.id,
                asset_id: asset.id,
                date: date(2026, 12, 1),
                amount: d("1005.00"),
                currency: Currency::brl(),
                fx_rate: None,
                source: ValuationSource::Manual,
                notes: None,
                created_by: "test".to_string(),
                created_at: "2026-12-01T12:00:00Z".to_string(),
            })?;

            tx.insert_audit_entry(&NewAuditEntry {
                at: "2026-12-01T12:00:00Z".to_string(),
                actor: "test".to_string(),
                capability: "entry_record".to_string(),
                level: Level::Reversible,
                input: json!({}),
                effect: json!({}),
                reason: None,
                undoes_id: None,
                restore_point: None,
            })?;

            tx.put_idempotency_key(&IdempotencyRecord {
                key: "idem-25".to_string(),
                actor: "test".to_string(),
                capability: "entry_record".to_string(),
                result: json!({"ok": true}),
                created_at: "2026-12-01T12:00:00Z".to_string(),
            })?;

            tx.insert_api_token(&NewApiToken {
                name: "tok-25".to_string(),
                token_hash: "deadbeef25".to_string(),
                profile: TokenProfile::Full,
                created_at: "2026-12-01T12:00:00Z".to_string(),
            })?;

            tx.upsert_setting("base_currency", &json!("BRL"), "2026-12-01T12:00:00Z")?;

            // Phase 1 market, snapshot, routine_run, dashboard tables.
            tx.upsert_price(&UpsertPrice {
                asset_id: asset.id,
                date: date(2026, 12, 7),
                close: d("1010.00"),
                currency: Currency::brl(),
                source: "manual".to_string(),
                collected_at: "2026-12-07T18:00:00Z".to_string(),
                suspect: false,
            })?;
            tx.upsert_fx_rate(&UpsertFxRate {
                currency: Currency::usd(),
                date: date(2026, 12, 7),
                buy: d("5.50"),
                sell: d("5.51"),
                source: "bcb_ptax".to_string(),
                collected_at: "2026-12-07T18:00:00Z".to_string(),
            })?;
            tx.upsert_index_value(&UpsertIndexValue {
                index_code: "CDI".to_string(),
                date: date(2026, 12, 7),
                value: d("0.0004"),
                source: "bcb_sgs".to_string(),
                collected_at: "2026-12-07T18:00:00Z".to_string(),
            })?;
            tx.upsert_holiday(&UpsertHoliday {
                calendar: "BR".to_string(),
                date: date(2026, 12, 25),
                name: "Natal".to_string(),
            })?;
            tx.increment_market_usage("brapi", "2026-12", 9)?;

            tx.upsert_portfolio_snapshot(
                &PortfolioSnapshot {
                    date: date(2026, 12, 7),
                    net_worth_brl: d("1010.00"),
                    investable_brl: d("1010.00"),
                    daily_flow_brl: d("0"),
                    oldest_data: Some(date(2026, 12, 7)),
                    missing_count: 0,
                    stale_count: 0,
                    computed_at: "2026-12-07T20:15:00Z".to_string(),
                },
                &[SnapshotPosition {
                    date: date(2026, 12, 7),
                    account_id: acct.id,
                    asset_id: asset.id,
                    quantity: Quantity::new(d("1")),
                    price_used: Some(d("1010.00")),
                    price_date: Some(date(2026, 12, 7)),
                    valuation_method: ValuationMethod::Curve,
                    value_original: Some(d("1010.00")),
                    currency: Currency::brl(),
                    value_brl: Some(d("1010.00")),
                    allocation_class_id: Some(custom_class.id),
                    freshness: FreshnessStatus::Fresh,
                }],
            )?;

            tx.update_routine_schedule(
                "daily_snapshot",
                Some("2026-12-07T20:15:00Z"),
                Some("2026-12-08T20:15:00Z"),
            )?;
            let run = tx.insert_routine_run("daily_snapshot", "2026-12-07T20:15:00Z")?;
            tx.finish_routine_run(
                run.id,
                "2026-12-07T20:15:01Z",
                "ok",
                &json!({"date": "2026-12-07"}),
                None,
            )?;

            tx.insert_dashboard_session(
                "dash-sess-hash-25",
                "2026-12-07T12:00:00Z",
                "2026-12-07T20:00:00Z",
            )?;
            tx.insert_login_code(
                "dash-code-hash-25",
                "2026-12-07T12:00:00Z",
                "2026-12-07T12:01:00Z",
            )?;

            Ok((asset.id, custom_class.id))
        })
        .await
        .expect("seed all 25 tables");

    // Populate position, holding, lot via rebuild_derived.
    src.rebuild_derived().expect("rebuild derived");

    let manifest = src
        .export_logical(&export_dir, "2026-12-07T21:00:00Z")
        .expect("export logical");
    assert_eq!(manifest.schema_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(manifest.tables.len(), 43);
    let later_phase_tables = [
        "document",
        "import_batch",
        "import_entry",
        "import_declared_position",
        "allocation_policy",
        "policy_target",
        "cashflow_month",
        "report",
        "decision",
        "alert",
        "notification",
        "goal",
        "scenario",
        "tax_payment",
        "tax_carryforward",
        "tax_assessment",
        "wallet_reading",
    ];
    assert!(
        manifest
            .tables
            .iter()
            .filter(|t| !later_phase_tables.contains(&t.table.as_str()))
            .all(|t| t.row_count >= 1),
        "every single one of the 25 Phase 0/1 tables must have >= 1 exported row: {:?}",
        manifest
            .tables
            .iter()
            .filter(|t| !later_phase_tables.contains(&t.table.as_str()) && t.row_count == 0)
            .map(|t| &t.table)
            .collect::<Vec<_>>()
    );
    let schema_sql = fs::read_to_string(export_dir.join("schema.sql")).expect("read schema.sql");
    assert!(schema_sql.contains("CREATE TABLE ledger_entry"));
    assert!(schema_sql.contains("CREATE TABLE portfolio_snapshot"));

    // Import into a freshly migrated encrypted v2 database.
    let dst = FerrousStore::open_encrypted(&dst_path, TEST_KEY).expect("open dst");
    dst.migrate().expect("migrate dst");
    let report = dst.import_logical(&export_dir).expect("import logical");
    assert_eq!(report.tables_imported, 43);
    assert!(report.integrity_ok);

    // Verify all Phase 1 tables round-tripped identically.
    let (
        got_class,
        got_class_map,
        got_price,
        got_fx,
        got_idx,
        got_holidays,
        got_usage,
        got_snaps,
        got_snap_pos,
        got_runs,
        got_sess,
    ) = dst
        .with_read(move |tx| {
            Ok((
                tx.get_allocation_class(custom_class_id)?,
                tx.get_asset_allocation_class_map()?,
                tx.get_price(asset_id, date(2026, 12, 7))?,
                tx.list_all_fx_rates()?,
                tx.list_all_index_values()?,
                tx.list_holidays(None)?,
                tx.get_market_usage("brapi", "2026-12")?,
                tx.list_portfolio_snapshots(&SnapshotFilter::default())?,
                tx.list_snapshot_positions(date(2026, 12, 7))?,
                tx.list_routine_runs(Some("daily_snapshot"), 10)?,
                tx.get_dashboard_session_by_hash("dash-sess-hash-25")?,
            ))
        })
        .await
        .expect("read imported Phase 1 data");

    assert_eq!(got_class.expect("custom class").code, "credito_privado");
    assert_eq!(got_class_map.get(&asset_id), Some(&custom_class_id));
    assert_eq!(got_price.expect("price").close, d("1010.00"));
    assert_eq!(got_fx.len(), 1);
    assert_eq!(got_idx.len(), 1);
    assert_eq!(got_holidays.len(), 1);
    assert_eq!(got_usage.expect("usage").calls, 9);
    assert_eq!(got_snaps.len(), 1);
    assert_eq!(got_snap_pos.len(), 1);
    assert_eq!(got_snap_pos[0].allocation_class_id, Some(custom_class_id));
    assert_eq!(got_runs.len(), 1);
    assert_eq!(got_runs[0].status, "ok");
    assert!(got_sess.is_some());
}
