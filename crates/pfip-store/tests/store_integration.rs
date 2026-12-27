//! Comprehensive integration tests for `pfip-store` backed by FerrousDB 0.1.0.
//!
//! Covers migrations, rehearsal, encryption at rest, full CRUD over all Phase 0 tables,
//! `dry_run` transactional rollback, restricted `sql_query`, live backups & verification,
//! offline restores, encrypted restore-point restoration (`FDB-13`), and logical JSONL export/import.

use std::collections::BTreeMap;
use std::fs;
use std::str::FromStr;
use std::sync::Arc;

use jiff::civil::Date;
use pfip_app::{
    AccountFilter, Actor, AppError, AppErrorCode, AppService, AssetFilter, AuditFilter,
    EntryFilter, FixedClock, IdempotencyRecord, InsertLedgerEntry, InstitutionFilter, Level,
    NewAccount, NewApiToken, NewAsset, NewAuditEntry, NewInstitution, NewValuation, StoreExt,
    TokenProfile, UpdateAccount, UpdateAsset, UpdateInstitution, UpdateLedgerEntryFields,
    ValuationFilter,
};
use pfip_domain::{
    AccountKind, AccountStatus, AssetKind, AssetStatus, Currency, EntrySource, EntryType,
    InstitutionKind, Jurisdiction, NewLedgerEntry, TrackingMode, ValuationSource,
    compute_fingerprint, reprocess_ledger,
};
use pfip_store::migrations::split_sql_statements;
use pfip_store::{
    BackupConfig, CURRENT_SCHEMA_VERSION, FerrousStore, SQL_QUERY_DEFAULT_MAX_ROWS,
    SQL_QUERY_MAX_ROWS, all_migrations,
};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::tempdir;

const TEST_KEY: [u8; 32] = [0xA5; 32];
const WRONG_KEY: [u8; 32] = [0x5A; 32];

fn d(s: &str) -> Decimal {
    Decimal::from_str(s).expect("valid decimal literal")
}

fn date(y: i16, m: i8, day: i8) -> Date {
    Date::new(y, m, day).expect("valid civil date")
}

fn seed_sample_institution() -> NewInstitution {
    NewInstitution {
        name: "Corretora Exemplo".to_string(),
        kind: InstitutionKind::Broker,
        country: "BR".to_string(),
        created_at: "2026-01-01T12:00:00Z".to_string(),
    }
}

fn seed_sample_asset() -> NewAsset {
    NewAsset {
        kind: AssetKind::StockBr,
        symbol: Some("EXMP3".to_string()),
        name: "Exemplo SA".to_string(),
        currency: Currency::brl(),
        identifiers: json!({"isin": "BREXMPACNOR1"}),
        terms: json!({}),
        reserved: false,
        price_source: Some("brapi".to_string()),
        status: AssetStatus::Active,
        created_at: "2026-01-01T12:00:00Z".to_string(),
        updated_at: "2026-01-01T12:00:00Z".to_string(),
    }
}

fn seed_sample_account(institution_id: i64) -> NewAccount {
    NewAccount {
        institution_id,
        name: "Conta Corretora BR".to_string(),
        kind: AccountKind::Brokerage,
        tracking_mode: TrackingMode::Ledger,
        jurisdiction: Jurisdiction::Br,
        currency: Currency::brl(),
        status: AccountStatus::Active,
        history_complete_since: Some(date(2026, 1, 1)),
        synthetic_asset_id: None,
        external_refs: json!({"alias": "Exemplo"}),
        notes: Some("Conta sintética de teste".to_string()),
        created_at: "2026-01-01T12:00:00Z".to_string(),
        updated_at: "2026-01-01T12:00:00Z".to_string(),
    }
}

fn seed_buy_entry(
    account_id: i64,
    asset_id: i64,
    sequence: i64,
    ext_id: Option<&str>,
) -> InsertLedgerEntry {
    let entry = NewLedgerEntry {
        account_id,
        date: date(2026, 1, 10),
        settlement_date: Some(date(2026, 1, 12)),
        entry_type: EntryType::Buy,
        asset_id: Some(asset_id),
        quantity: Some(d("100")),
        unit_price: Some(d("10.00")),
        gross_amount: Some(d("1000.00")),
        fees: Some(d("2.00")),
        tax_withheld: None,
        net_amount: d("1002.00"),
        currency: Currency::brl(),
        fx_rate: None,
        counterpart_account_id: None,
        related_entry_id: None,
        external_id: ext_id.map(str::to_string),
        source: EntrySource::Manual,
        notes: Some("Compra sintética".to_string()),
    };
    let fingerprint = compute_fingerprint(&entry);
    InsertLedgerEntry {
        entry,
        sequence,
        fingerprint,
        created_by: "test-actor".to_string(),
        created_at: "2026-01-10T15:00:00Z".to_string(),
    }
}

// ============================================================================
// 1. Migrations & Rehearsal
// ============================================================================

#[test]
fn migrations_apply_cleanly_in_memory_and_are_idempotent() {
    let store = FerrousStore::open_in_memory().expect("open in-memory store");
    assert_eq!(store.schema_version().expect("initial user_version"), 0);

    let first = store.migrate().expect("apply initial migration");
    assert_eq!(first.from_version, 0);
    assert_eq!(first.to_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(
        first.applied,
        vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14]
    );
    assert_eq!(
        store.schema_version().expect("migrated user_version"),
        CURRENT_SCHEMA_VERSION
    );

    let second = store.migrate().expect("re-running migrate is idempotent");
    assert_eq!(second.from_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(second.to_version, CURRENT_SCHEMA_VERSION);
    assert!(second.applied.is_empty());

    let integrity = store.check_integrity().expect("integrity check");
    assert!(integrity.integrity_ok);
    assert_eq!(integrity.foreign_key_violations, 0);
    assert!(integrity.derived_consistent);
}

#[test]
fn migrations_apply_cleanly_on_encrypted_disk_db_and_are_idempotent() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("pfip.ferrous");

    let store = FerrousStore::open_encrypted(&db_path, TEST_KEY).expect("open encrypted store");
    assert!(store.is_encrypted());
    assert_eq!(store.db_path(), Some(db_path.as_path()));
    assert_eq!(store.schema_version().expect("initial version"), 0);

    let report = store.migrate().expect("migrate encrypted db");
    assert_eq!(report.from_version, 0);
    assert_eq!(report.to_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(
        report.applied,
        vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14]
    );
    assert!(
        report
            .restore_point
            .as_deref()
            .is_some_and(|rp| rp.starts_with("pre-migration-")),
        "file-backed migration must create a pre-migration-* restore point"
    );

    let again = store.migrate().expect("second migrate must be a no-op");
    assert!(again.applied.is_empty());
    assert!(again.restore_point.is_none());

    let integrity = store.check_integrity().expect("integrity check");
    assert!(integrity.integrity_ok);
    assert_eq!(integrity.foreign_key_violations, 0);
}

#[test]
fn rehearse_migrations_runs_cleanly_without_modifying_main_encrypted_db() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("rehearse.ferrous");

    let store = FerrousStore::open_encrypted(&db_path, TEST_KEY).expect("open encrypted store");
    assert_eq!(store.schema_version().expect("initial version"), 0);

    let rehearsal = store
        .rehearse_migrations()
        .expect("rehearse pending migrations on encrypted db");
    assert_eq!(rehearsal.from_version, 0);
    assert_eq!(rehearsal.to_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(
        rehearsal.applied,
        vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14]
    );
    assert!(rehearsal.integrity_ok);
    assert_eq!(rehearsal.foreign_key_violations, 0);

    // The live database must remain completely untouched at version 0.
    assert_eq!(
        store.schema_version().expect("live version unchanged"),
        0,
        "rehearse_migrations must not mutate the live database"
    );

    // After real migration, a subsequent rehearsal reports zero pending migrations.
    store.migrate().expect("migrate live db");
    let second = store
        .rehearse_migrations()
        .expect("rehearse already-migrated db");
    assert_eq!(second.from_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(second.to_version, CURRENT_SCHEMA_VERSION);
    assert!(second.applied.is_empty());
    assert!(second.integrity_ok);
}

// ============================================================================
// 2. Encryption at rest
// ============================================================================

#[tokio::test]
async fn encrypted_store_reopens_with_right_key_and_fails_with_wrong_key() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("vault.ferrous");

    {
        let store = FerrousStore::open_encrypted(&db_path, TEST_KEY).expect("open encrypted");
        store.migrate().expect("migrate");
        store
            .with_write(false, |tx| {
                tx.insert_institution(&seed_sample_institution())
            })
            .await
            .expect("insert institution");
    }

    assert!(
        FerrousStore::open_encrypted(&db_path, WRONG_KEY).is_err(),
        "opening encrypted DB with wrong key must fail"
    );
    assert!(
        FerrousStore::open_plain(&db_path).is_err(),
        "opening encrypted DB without key must fail"
    );

    let reopened =
        FerrousStore::open_encrypted(&db_path, TEST_KEY).expect("reopen with correct key");
    let found = reopened
        .with_read(|tx| tx.get_institution_by_name("Corretora Exemplo"))
        .await
        .expect("read institution")
        .expect("institution exists after reopen");
    assert_eq!(found.name, "Corretora Exemplo");
    assert_eq!(found.country, "BR");
}

// ============================================================================
// 3. Full CRUD & Queries across all Phase 0 tables
// ============================================================================

#[tokio::test]
async fn crud_institution_account_and_asset_tables() {
    let store = FerrousStore::open_in_memory().expect("open in-memory");
    store.migrate().expect("migrate");

    // --- Institution CRUD ---
    let inst = store
        .with_write(false, |tx| {
            tx.insert_institution(&seed_sample_institution())
        })
        .await
        .expect("insert institution");
    assert!(inst.id > 0);
    assert_eq!(inst.kind, InstitutionKind::Broker);

    // Duplicate name rejected.
    let dup_err = store
        .with_write(false, |tx| {
            tx.insert_institution(&seed_sample_institution())
        })
        .await
        .expect_err("duplicate institution name must fail");
    assert_eq!(dup_err.code, AppErrorCode::Duplicate);

    let inst_us = store
        .with_write(false, |tx| {
            tx.insert_institution(&NewInstitution {
                name: "Global Broker".to_string(),
                kind: InstitutionKind::Broker,
                country: "US".to_string(),
                created_at: "2026-01-02T12:00:00Z".to_string(),
            })
        })
        .await
        .expect("insert second institution");

    let br_only = store
        .with_read(|tx| {
            tx.list_institutions(&InstitutionFilter {
                kind: Some(InstitutionKind::Broker),
                country: Some("BR".to_string()),
                limit: 10,
                offset: 0,
            })
        })
        .await
        .expect("list filtered institutions");
    assert_eq!(br_only.len(), 1);
    assert_eq!(br_only[0].id, inst.id);

    let updated_inst = store
        .with_write(false, move |tx| {
            tx.update_institution(&UpdateInstitution {
                id: inst.id,
                name: "Corretora Exemplo Renovada".to_string(),
                kind: InstitutionKind::Bank,
                country: "BR".to_string(),
            })
        })
        .await
        .expect("update institution");
    assert_eq!(updated_inst.name, "Corretora Exemplo Renovada");
    assert_eq!(updated_inst.kind, InstitutionKind::Bank);

    let snap_inst = inst.clone();
    store
        .with_write(false, move |tx| tx.restore_institution(&snap_inst))
        .await
        .expect("restore institution snapshot");
    let restored_inst = store
        .with_read(move |tx| tx.get_institution(inst.id))
        .await
        .expect("get restored institution")
        .expect("exists");
    assert_eq!(restored_inst, inst);

    // --- Asset CRUD ---
    let stock = store
        .with_write(false, |tx| tx.insert_asset(&seed_sample_asset()))
        .await
        .expect("insert stock asset");

    // Partial unique index: duplicate (kind, symbol) rejected, two NULL symbols allowed.
    let dup_asset_err = store
        .with_write(false, |tx| tx.insert_asset(&seed_sample_asset()))
        .await
        .expect_err("duplicate (kind, symbol) must fail");
    assert_eq!(dup_asset_err.code, AppErrorCode::Duplicate);

    let (prop1, prop2) = store
        .with_write(false, |tx| {
            let a = tx.insert_asset(&NewAsset {
                kind: AssetKind::RealEstate,
                symbol: None,
                name: "Apartamento Alfa".to_string(),
                currency: Currency::brl(),
                identifiers: json!({}),
                terms: json!({}),
                reserved: false,
                price_source: None,
                status: AssetStatus::Active,
                created_at: "2026-01-01T12:00:00Z".to_string(),
                updated_at: "2026-01-01T12:00:00Z".to_string(),
            })?;
            let b = tx.insert_asset(&NewAsset {
                kind: AssetKind::RealEstate,
                symbol: None,
                name: "Sala Comercial Beta".to_string(),
                currency: Currency::brl(),
                identifiers: json!({}),
                terms: json!({}),
                reserved: true,
                price_source: None,
                status: AssetStatus::Active,
                created_at: "2026-01-01T12:00:00Z".to_string(),
                updated_at: "2026-01-01T12:00:00Z".to_string(),
            })?;
            Ok((a, b))
        })
        .await
        .expect("two assets with NULL symbol must succeed");
    assert_ne!(prop1.id, prop2.id);

    let by_sym = store
        .with_read(|tx| tx.get_asset_by_kind_symbol(AssetKind::StockBr, "EXMP3"))
        .await
        .expect("get asset by kind+symbol")
        .expect("found");
    assert_eq!(by_sym.id, stock.id);

    let searched = store
        .with_read(|tx| {
            tx.list_assets(&AssetFilter {
                query: Some("alfa".to_string()),
                kind: Some(AssetKind::RealEstate),
                status: Some(AssetStatus::Active),
                limit: 10,
                offset: 0,
            })
        })
        .await
        .expect("search assets");
    assert_eq!(searched.len(), 1);
    assert_eq!(searched[0].id, prop1.id);

    let stock_symbol = stock.symbol.clone();
    let updated_stock = store
        .with_write(false, move |tx| {
            tx.update_asset(&UpdateAsset {
                id: stock.id,
                kind: stock.kind,
                symbol: stock_symbol,
                name: "Exemplo SA Atualizada".to_string(),
                currency: Currency::brl(),
                identifiers: json!({"isin": "BREXMPACNOR2"}),
                terms: json!({}),
                reserved: true,
                price_source: Some("brapi".to_string()),
                status: AssetStatus::Active,
                updated_at: "2026-01-05T12:00:00Z".to_string(),
            })
        })
        .await
        .expect("update asset");
    assert!(updated_stock.reserved);

    let snap_stock = stock.clone();
    store
        .with_write(false, move |tx| tx.restore_asset(&snap_stock))
        .await
        .expect("restore asset snapshot");

    // --- Account CRUD ---
    let acct = store
        .with_write(false, move |tx| {
            tx.insert_account(&seed_sample_account(inst.id))
        })
        .await
        .expect("insert account");
    assert_eq!(acct.institution_id, inst.id);

    // Deleting an institution referenced by an account must fail with Conflict.
    let del_inst_err = store
        .with_write(false, move |tx| tx.delete_institution(inst.id))
        .await
        .expect_err("cannot delete institution with accounts");
    assert_eq!(del_inst_err.code, AppErrorCode::Conflict);

    // Deleting an unreferenced institution succeeds.
    store
        .with_write(false, move |tx| tx.delete_institution(inst_us.id))
        .await
        .expect("delete unreferenced institution");
    assert!(
        store
            .with_read(move |tx| tx.get_institution(inst_us.id))
            .await
            .expect("get deleted inst")
            .is_none()
    );

    let listed_accts = store
        .with_read(move |tx| {
            tx.list_accounts(&AccountFilter {
                institution_id: Some(inst.id),
                status: Some(AccountStatus::Active),
                tracking_mode: Some(TrackingMode::Ledger),
                jurisdiction: Some(Jurisdiction::Br),
                limit: 10,
                offset: 0,
            })
        })
        .await
        .expect("list filtered accounts");
    assert_eq!(listed_accts.len(), 1);
    assert_eq!(listed_accts[0].id, acct.id);

    let updated_acct = store
        .with_write(false, move |tx| {
            tx.update_account(&UpdateAccount {
                id: acct.id,
                institution_id: inst.id,
                name: "Conta Corretora BR v2".to_string(),
                kind: AccountKind::Brokerage,
                tracking_mode: TrackingMode::Ledger,
                jurisdiction: Jurisdiction::Br,
                currency: Currency::brl(),
                status: AccountStatus::Closed,
                history_complete_since: Some(date(2026, 1, 1)),
                synthetic_asset_id: None,
                external_refs: json!({}),
                notes: None,
                updated_at: "2026-01-06T12:00:00Z".to_string(),
            })
        })
        .await
        .expect("update account");
    assert_eq!(updated_acct.status, AccountStatus::Closed);

    let snap_acct = acct.clone();
    store
        .with_write(false, move |tx| tx.restore_account(&snap_acct))
        .await
        .expect("restore account");

    // Delete unreferenced asset & account works cleanly.
    store
        .with_write(false, move |tx| tx.delete_asset(prop2.id))
        .await
        .expect("delete unreferenced asset");
    store
        .with_write(false, move |tx| tx.delete_account(acct.id))
        .await
        .expect("delete unreferenced account");
}

#[tokio::test]
async fn crud_ledger_entry_valuation_and_derived_tables() {
    let store = FerrousStore::open_in_memory().expect("open in-memory");
    store.migrate().expect("migrate");

    let (inst, acct, stock, cdb) = store
        .with_write(false, |tx| {
            let inst = tx.insert_institution(&seed_sample_institution())?;
            let acct = tx.insert_account(&seed_sample_account(inst.id))?;
            let stock = tx.insert_asset(&seed_sample_asset())?;
            let cdb = tx.insert_asset(&NewAsset {
                kind: AssetKind::BankBond,
                symbol: Some("CDB-SYN-1".to_string()),
                name: "CDB Sintético 110% CDI".to_string(),
                currency: Currency::brl(),
                identifiers: json!({}),
                terms: json!({"indexer": "CDI", "rate_pct": "110"}),
                reserved: false,
                price_source: None,
                status: AssetStatus::Active,
                created_at: "2026-01-01T12:00:00Z".to_string(),
                updated_at: "2026-01-01T12:00:00Z".to_string(),
            })?;
            Ok((inst, acct, stock, cdb))
        })
        .await
        .expect("seed base entities");
    assert!(inst.id > 0);

    // No activity yet -> account_last_updated_at is None.
    assert!(
        store
            .with_read(move |tx| tx.account_last_updated_at(acct.id))
            .await
            .expect("last updated")
            .is_none()
    );

    // Insert buy (stock), deposit (NULL asset & NULL quantity), and CDB buy (creates fixed-income lot).
    let (e_buy, e_dep, e_cdb) = store
        .with_write(false, move |tx| {
            let seq1 = tx.next_entry_sequence(acct.id, date(2026, 1, 10))?;
            assert_eq!(seq1, 1);
            let buy =
                tx.insert_entry(&seed_buy_entry(acct.id, stock.id, seq1, Some("ext-buy-1")))?;

            let dep_new = NewLedgerEntry {
                account_id: acct.id,
                date: date(2026, 1, 9),
                settlement_date: None,
                entry_type: EntryType::Deposit,
                asset_id: None,
                quantity: None,
                unit_price: None,
                gross_amount: None,
                fees: None,
                tax_withheld: None,
                net_amount: d("5000.00"),
                currency: Currency::brl(),
                fx_rate: None,
                counterpart_account_id: None,
                related_entry_id: None,
                external_id: None,
                source: EntrySource::Manual,
                notes: None,
            };
            let dep_fp = compute_fingerprint(&dep_new);
            let dep = tx.insert_entry(&InsertLedgerEntry {
                entry: dep_new,
                sequence: 1,
                fingerprint: dep_fp,
                created_by: "test-actor".to_string(),
                created_at: "2026-01-09T10:00:00Z".to_string(),
            })?;

            let cdb_new = NewLedgerEntry {
                account_id: acct.id,
                date: date(2026, 1, 11),
                settlement_date: None,
                entry_type: EntryType::Buy,
                asset_id: Some(cdb.id),
                quantity: Some(d("10")),
                unit_price: Some(d("1000.00")),
                gross_amount: Some(d("10000.00")),
                fees: None,
                tax_withheld: None,
                net_amount: d("10000.00"),
                currency: Currency::brl(),
                fx_rate: None,
                counterpart_account_id: None,
                related_entry_id: None,
                external_id: Some("ext-cdb-1".to_string()),
                source: EntrySource::Manual,
                notes: None,
            };
            let cdb_fp = compute_fingerprint(&cdb_new);
            let cdb_entry = tx.insert_entry(&InsertLedgerEntry {
                entry: cdb_new,
                sequence: 1,
                fingerprint: cdb_fp,
                created_by: "test-actor".to_string(),
                created_at: "2026-01-11T10:00:00Z".to_string(),
            })?;

            Ok((buy, dep, cdb_entry))
        })
        .await
        .expect("insert ledger entries");

    assert!(e_dep.asset_id.is_none());
    assert!(e_dep.quantity.is_none());
    assert_eq!(e_cdb.net_amount, d("10000.00"));

    // Duplicate active external_id rejected.
    assert!(
        store
            .with_read(move |tx| tx.exists_active_external_id(acct.id, "ext-buy-1"))
            .await
            .expect("check external_id")
    );
    let dup_ext = store
        .with_write(false, move |tx| {
            let seq = tx.next_entry_sequence(acct.id, date(2026, 1, 10))?;
            tx.insert_entry(&seed_buy_entry(acct.id, stock.id, seq, Some("ext-buy-1")))
        })
        .await
        .expect_err("duplicate active external_id must fail");
    assert_eq!(dup_ext.code, AppErrorCode::Duplicate);

    // Update entry fields, then restore snapshot.
    let updated = store
        .with_write(false, move |tx| {
            tx.update_entry(&UpdateLedgerEntryFields {
                id: e_buy.id,
                date: e_buy.date,
                settlement_date: e_buy.settlement_date,
                quantity: Some(d("100")),
                unit_price: Some(d("10.00")),
                gross_amount: Some(d("1000.00")),
                fees: Some(d("2.00")),
                tax_withheld: None,
                net_amount: d("1002.00"),
                fx_rate: None,
                notes: Some("Nota editada".to_string()),
                fingerprint: e_buy.fingerprint.clone(),
            })
        })
        .await
        .expect("update entry");
    assert_eq!(updated.notes.as_deref(), Some("Nota editada"));

    // Void and unvoid entry.
    let voided = store
        .with_write(false, move |tx| {
            tx.void_entry(
                e_buy.id,
                "2026-01-15T12:00:00Z",
                "test-actor",
                "teste de anulação",
            )
        })
        .await
        .expect("void entry");
    assert!(voided.is_voided());
    let active_after_void = store
        .with_read(|tx| tx.list_all_active_entries())
        .await
        .expect("list active entries");
    assert_eq!(active_after_void.len(), 2);

    let unvoided = store
        .with_write(false, move |tx| tx.unvoid_entry(e_buy.id))
        .await
        .expect("unvoid entry");
    assert!(!unvoided.is_voided());

    let filtered_entries = store
        .with_read(move |tx| {
            tx.list_entries(&EntryFilter {
                account_id: Some(acct.id),
                asset_id: Some(stock.id),
                entry_type: Some(EntryType::Buy),
                from: Some(date(2026, 1, 1)),
                to: Some(date(2026, 1, 31)),
                include_voided: false,
                limit: 10,
                offset: 0,
            })
        })
        .await
        .expect("list filtered entries");
    assert_eq!(filtered_entries.len(), 1);
    assert_eq!(filtered_entries[0].id, e_buy.id);

    // Valuation CRUD.
    let val = store
        .with_write(false, move |tx| {
            tx.insert_valuation(&NewValuation {
                account_id: acct.id,
                asset_id: stock.id,
                date: date(2026, 1, 31),
                amount: d("1250.50"),
                currency: Currency::brl(),
                fx_rate: None,
                source: ValuationSource::Manual,
                notes: Some("Fechamento janeiro".to_string()),
                created_by: "test-actor".to_string(),
                created_at: "2026-01-31T18:00:00Z".to_string(),
            })
        })
        .await
        .expect("insert valuation");

    let active_val = store
        .with_read(move |tx| tx.find_active_valuation(acct.id, stock.id, date(2026, 1, 31)))
        .await
        .expect("find active valuation")
        .expect("found");
    assert_eq!(active_val.id, val.id);
    assert_eq!(active_val.amount, d("1250.50"));

    // account_last_updated_at reflects the latest date (2026-01-31 valuation > 2026-01-11 entry).
    let last_upd = store
        .with_read(move |tx| tx.account_last_updated_at(acct.id))
        .await
        .expect("last updated");
    assert_eq!(last_upd.as_deref(), Some("2026-01-31"));

    store
        .with_write(false, move |tx| {
            tx.void_valuation(val.id, "2026-02-01T10:00:00Z")
        })
        .await
        .expect("void valuation");
    assert!(
        store
            .with_read(move |tx| tx.find_active_valuation(acct.id, stock.id, date(2026, 1, 31)))
            .await
            .expect("find after void")
            .is_none()
    );
    store
        .with_write(false, move |tx| tx.unvoid_valuation(val.id))
        .await
        .expect("unvoid valuation");
    let listed_vals = store
        .with_read(move |tx| {
            tx.list_valuations(&ValuationFilter {
                account_id: Some(acct.id),
                asset_id: Some(stock.id),
                from: Some(date(2026, 1, 1)),
                to: Some(date(2026, 2, 1)),
                include_voided: false,
                limit: 10,
                offset: 0,
            })
        })
        .await
        .expect("list valuations");
    assert_eq!(listed_vals.len(), 1);

    // Derived tables: replace_derived_state + rebuild_derived.
    let expected = store
        .with_read(|tx| {
            let entries = tx.list_all_active_entries()?;
            let accounts: BTreeMap<_, _> = tx
                .list_all_accounts()?
                .into_iter()
                .map(|a| (a.id, a))
                .collect();
            let assets: BTreeMap<_, _> = tx
                .list_all_assets()?
                .into_iter()
                .map(|a| (a.id, a))
                .collect();
            reprocess_ledger(&entries, &accounts, &assets, None).map_err(Into::into)
        })
        .await
        .expect("compute expected reprocessed state");

    let expected_clone = expected.clone();
    store
        .with_write(false, move |tx| tx.replace_derived_state(&expected_clone))
        .await
        .expect("replace derived state");

    let (positions, holdings, lots) = store
        .with_read(|tx| Ok((tx.list_positions()?, tx.list_holdings()?, tx.list_lots()?)))
        .await
        .expect("read derived tables");
    assert_eq!(positions.len(), 2);
    assert_eq!(holdings.len(), 2);
    assert_eq!(lots.len(), 1, "CDB purchase must create 1 fixed-income lot");
    assert_eq!(lots[0].origin_entry_id, e_cdb.id);
    assert_eq!(lots[0].remaining_quantity.value(), d("10"));

    // rebuild_derived reproduces identical state from scratch.
    let rebuilt = store.rebuild_derived().expect("rebuild derived tables");
    assert_eq!(rebuilt.positions, expected.positions);
    assert_eq!(rebuilt.holdings, expected.holdings);
    assert_eq!(rebuilt.lots.len(), 1);
}

#[tokio::test]
async fn crud_audit_log_idempotency_api_token_setting_and_schema_metadata() {
    let store = FerrousStore::open_in_memory().expect("open in-memory");
    store.migrate().expect("migrate");

    // --- audit_log ---
    let audit1 = store
        .with_write(false, |tx| {
            tx.insert_audit_entry(&NewAuditEntry {
                at: "2026-01-10T15:00:00Z".to_string(),
                actor: "claude-code".to_string(),
                capability: "institution_upsert".to_string(),
                level: Level::Reversible,
                input: json!({"name": "Corretora Exemplo"}),
                effect: json!({"kind": "institution_upsert", "created": true}),
                reason: None,
                undoes_id: None,
                restore_point: None,
            })
        })
        .await
        .expect("insert audit 1");

    let audit2 = store
        .with_write(false, move |tx| {
            let undo = tx.insert_audit_entry(&NewAuditEntry {
                at: "2026-01-10T15:05:00Z".to_string(),
                actor: "claude-code".to_string(),
                capability: "audit_undo".to_string(),
                level: Level::Sensitive,
                input: json!({"audit_id": audit1.id}),
                effect: json!({"kind": "undo", "undone_audit_id": audit1.id, "summary": "desfeito"}),
                reason: Some("teste de undo".to_string()),
                undoes_id: Some(audit1.id),
                restore_point: None,
            })?;
            tx.mark_audit_undone(audit1.id, undo.id)?;
            Ok(undo)
        })
        .await
        .expect("insert undo audit and mark undone");

    let reloaded1 = store
        .with_read(move |tx| tx.get_audit_entry(audit1.id))
        .await
        .expect("get audit 1")
        .expect("exists");
    assert_eq!(reloaded1.undone_by_id, Some(audit2.id));

    let audit_list = store
        .with_read(|tx| {
            tx.list_audit_entries(&AuditFilter {
                actor: Some("claude-code".to_string()),
                capability: None,
                from: Some("2026-01-10T00:00:00Z".to_string()),
                to: Some("2026-01-10T23:59:59Z".to_string()),
                limit: 10,
                offset: 0,
            })
        })
        .await
        .expect("list audit entries");
    assert_eq!(audit_list.len(), 2);
    assert_eq!(
        audit_list[0].id, audit2.id,
        "audit_list must be newest-first"
    );

    // --- idempotency_key (exercises quoted "key" column, FDB-14) ---
    let idem = IdempotencyRecord {
        key: "req-uuid-001".to_string(),
        actor: "claude-code".to_string(),
        capability: "institution_upsert".to_string(),
        result: json!({"created": true, "id": 1}),
        created_at: "2026-01-10T15:00:00Z".to_string(),
    };
    let idem_clone = idem.clone();
    store
        .with_write(false, move |tx| tx.put_idempotency_key(&idem_clone))
        .await
        .expect("put idempotency key");
    let got_idem = store
        .with_read(|tx| tx.get_idempotency_key("req-uuid-001", "claude-code", "institution_upsert"))
        .await
        .expect("get idempotency key")
        .expect("found");
    assert_eq!(got_idem, idem);
    assert!(
        store
            .with_read(|tx| tx.get_idempotency_key(
                "req-uuid-001",
                "other-actor",
                "institution_upsert"
            ))
            .await
            .expect("miss on other actor")
            .is_none()
    );

    // --- api_token ---
    let tok = store
        .with_write(false, |tx| {
            tx.insert_api_token(&NewApiToken {
                name: "cli-dev".to_string(),
                token_hash: "a".repeat(64),
                profile: TokenProfile::Full,
                created_at: "2026-01-01T00:00:00Z".to_string(),
            })
        })
        .await
        .expect("insert api_token");
    assert_eq!(tok.profile, TokenProfile::Full);

    let tok_by_hash = store
        .with_read(|tx| tx.get_api_token_by_hash(&"a".repeat(64)))
        .await
        .expect("get token by hash")
        .expect("found");
    assert_eq!(tok_by_hash.id, tok.id);

    store
        .with_write(false, move |tx| {
            tx.touch_api_token_last_used(tok.id, "2026-01-10T16:00:00Z")
        })
        .await
        .expect("touch last_used_at");

    let revoked = store
        .with_write(false, |tx| {
            tx.revoke_api_token("cli-dev", "2026-01-11T09:00:00Z")
        })
        .await
        .expect("revoke token");
    assert_eq!(
        revoked.last_used_at.as_deref(),
        Some("2026-01-10T16:00:00Z")
    );
    assert_eq!(revoked.revoked_at.as_deref(), Some("2026-01-11T09:00:00Z"));
    assert_eq!(
        store
            .with_read(|tx| tx.list_api_tokens())
            .await
            .expect("list tokens")
            .len(),
        1
    );

    // --- setting (exercises quoted "key" column, FDB-14) ---
    store
        .with_write(false, |tx| {
            tx.upsert_setting("base_currency", &json!("BRL"), "2026-01-01T00:00:00Z")?;
            tx.upsert_setting("base_currency", &json!("USD"), "2026-01-02T00:00:00Z")?;
            Ok(())
        })
        .await
        .expect("upsert setting");
    let setting = store
        .with_read(|tx| tx.get_setting("base_currency"))
        .await
        .expect("get setting")
        .expect("found");
    assert_eq!(setting.value, json!("USD"));
    assert_eq!(setting.updated_at, "2026-01-02T00:00:00Z");

    // --- schema_metadata ---
    let schema = store
        .with_read(|tx| tx.schema_metadata())
        .await
        .expect("schema metadata");
    assert!(schema.iter().any(|o| o.name == "ledger_entry"));
    assert!(schema.iter().any(|o| o.name == "v_entry"));
    assert!(schema.iter().any(|o| o.name == "v_position"));
    let ledger_obj = schema
        .iter()
        .find(|o| o.name == "ledger_entry")
        .expect("ledger_entry metadata");
    assert!(
        ledger_obj
            .columns
            .iter()
            .any(|c| c.name == "net_amount_approx" && c.is_approx),
        "generated _approx columns must be flagged with is_approx = true"
    );
}

// ============================================================================
// 4. dry_run = true real FerrousDB transaction rollback
// ============================================================================

#[tokio::test]
async fn dry_run_executes_inside_real_transaction_and_rolls_back_completely() {
    let store = FerrousStore::open_in_memory().expect("open in-memory");
    store.migrate().expect("migrate");

    let simulated_id = store
        .with_write(true, |tx| {
            let inst = tx.insert_institution(&seed_sample_institution())?;
            let acct = tx.insert_account(&seed_sample_account(inst.id))?;
            let asset = tx.insert_asset(&seed_sample_asset())?;
            let _entry = tx.insert_entry(&seed_buy_entry(acct.id, asset.id, 1, Some("dry-1")))?;
            let _val = tx.insert_valuation(&NewValuation {
                account_id: acct.id,
                asset_id: asset.id,
                date: date(2026, 1, 31),
                amount: d("1100.00"),
                currency: Currency::brl(),
                fx_rate: None,
                source: ValuationSource::Manual,
                notes: None,
                created_by: "sim".to_string(),
                created_at: "2026-01-31T18:00:00Z".to_string(),
            })?;
            tx.upsert_setting("dry_key", &json!(true), "2026-01-31T18:00:00Z")?;

            // Writes MUST be visible inside the dry-run transaction itself.
            assert!(tx.get_institution(inst.id)?.is_some());
            assert_eq!(tx.list_all_active_entries()?.len(), 1);
            Ok(inst.id)
        })
        .await
        .expect("dry_run closure succeeds");
    assert!(simulated_id > 0);

    // After rollback, zero rows must remain persisted in any table.
    let (insts, accts, assets, entries, vals, setting) = store
        .with_read(|tx| {
            Ok((
                tx.list_all_institutions()?,
                tx.list_all_accounts()?,
                tx.list_all_assets()?,
                tx.list_all_active_entries()?,
                tx.list_all_active_valuations()?,
                tx.get_setting("dry_key")?,
            ))
        })
        .await
        .expect("verify post-dry-run state");
    assert!(insts.is_empty());
    assert!(accts.is_empty());
    assert!(assets.is_empty());
    assert!(entries.is_empty());
    assert!(vals.is_empty());
    assert!(setting.is_none());
}

// ============================================================================
// 5. sql_query: views, max_rows truncation, BLOB masking, engine write refusal
// ============================================================================

#[tokio::test]
async fn sql_query_views_truncation_blob_masking_and_write_refusal() {
    let store = FerrousStore::open_in_memory().expect("open in-memory");
    store.migrate().expect("migrate");

    // Seed data including 1 voided entry and 6 institutions (for max_rows truncation test).
    store
        .with_write(false, |tx| {
            let inst = tx.insert_institution(&seed_sample_institution())?;
            for i in 2..=6 {
                tx.insert_institution(&NewInstitution {
                    name: format!("Instituicao {i}"),
                    kind: InstitutionKind::Bank,
                    country: "BR".to_string(),
                    created_at: "2026-01-01T12:00:00Z".to_string(),
                })?;
            }
            let acct = tx.insert_account(&seed_sample_account(inst.id))?;
            let asset = tx.insert_asset(&seed_sample_asset())?;
            let buy = tx.insert_entry(&seed_buy_entry(acct.id, asset.id, 1, Some("q-buy")))?;
            let to_void = tx.insert_entry(&seed_buy_entry(acct.id, asset.id, 2, Some("q-void")))?;
            tx.void_entry(to_void.id, "2026-01-12T10:00:00Z", "tester", "anulado")?;

            let accounts = BTreeMap::from([(acct.id, acct)]);
            let assets = BTreeMap::from([(asset.id, asset)]);
            let state = reprocess_ledger(&[buy], &accounts, &assets, None)?;
            tx.replace_derived_state(&state)?;
            Ok(())
        })
        .await
        .expect("seed sql_query fixture");

    // 1. Valid SELECT on v_entry excludes voided entries.
    let v_entry = store
        .with_read(|tx| {
            tx.sql_query(
                "SELECT type, account_name, institution_name, asset_symbol, quantity \
                 FROM v_entry ORDER BY id ASC",
                100,
            )
        })
        .await
        .expect("query v_entry");
    assert_eq!(v_entry.row_count, 1);
    assert!(!v_entry.truncated);
    assert_eq!(v_entry.rows[0][0], json!("buy"));
    assert_eq!(v_entry.rows[0][3], json!("EXMP3"));
    assert_eq!(v_entry.rows[0][4], json!("100"));

    // 2. Valid WITH CTE on v_position.
    let v_pos = store
        .with_read(|tx| {
            tx.sql_query(
                "WITH active_pos AS (SELECT asset_symbol, quantity, avg_price_brl FROM v_position) \
                 SELECT asset_symbol, quantity, avg_price_brl FROM active_pos",
                100,
            )
        })
        .await
        .expect("query v_position via WITH");
    assert_eq!(v_pos.row_count, 1);
    assert_eq!(v_pos.rows[0][0], json!("EXMP3"));
    assert_eq!(v_pos.rows[0][1], json!("100"));
    assert_eq!(v_pos.rows[0][2], json!("10.02"));

    // 3. max_rows truncation.
    let truncated = store
        .with_read(|tx| tx.sql_query("SELECT id, name FROM institution ORDER BY id ASC", 3))
        .await
        .expect("truncated query");
    assert_eq!(truncated.row_count, 3);
    assert_eq!(truncated.rows.len(), 3);
    assert!(truncated.truncated);

    // 4. Exceeding SQL_QUERY_MAX_ROWS is capped or rejected without crashing.
    let over_cap = store
        .with_read(|tx| {
            tx.sql_query(
                "SELECT id FROM institution ORDER BY id ASC",
                SQL_QUERY_MAX_ROWS + 100,
            )
        })
        .await
        .expect("query with large max_rows succeeds capped");
    assert_eq!(over_cap.row_count, 6);

    // 5. BLOB masking as "<BLOB: N bytes>".
    let blob_res = store
        .with_read(|tx| tx.sql_query("SELECT x'DEADBEEF' AS payload, 42 AS num", 10))
        .await
        .expect("query with BLOB literal");
    assert_eq!(blob_res.row_count, 1);
    assert_eq!(blob_res.rows[0][0], Value::String("<BLOB: 4 bytes>".into()));
    assert_eq!(blob_res.rows[0][1], json!(42));

    // 6. Engine-enforced refusal of INSERT / UPDATE / DELETE / DROP with diagnostic hint.
    for forbidden_sql in [
        "INSERT INTO institution (name, kind, country, created_at) VALUES ('Hack', 'bank', 'BR', '2026-01-01T00:00:00Z')",
        "UPDATE institution SET name = 'Hack' WHERE id = 1",
        "DELETE FROM institution WHERE id = 1",
        "DROP TABLE institution",
    ] {
        let err = store
            .with_read(move |tx| tx.sql_query(forbidden_sql, 10))
            .await
            .expect_err("sql_query must refuse writes and DDL");
        assert!(
            err.hint.as_deref().is_some_and(|h| !h.is_empty()),
            "FerrousDB diagnostic hint must be preserved for `{forbidden_sql}`: {err:?}"
        );
    }

    // 7. Unknown column error preserves FerrousDB diagnostic suggestions/hint.
    let typo_err = store
        .with_read(|tx| tx.sql_query("SELECT nam FROM institution", 10))
        .await
        .expect_err("unknown column must fail");
    assert!(
        typo_err.hint.is_some() || !typo_err.suggestions.is_empty(),
        "FerrousDB diagnostic hint/suggestions must be preserved: {typo_err:?}"
    );
}

// ============================================================================
// 6. Backup, Verify, Offline Restore, Encrypted Restore Points, Logical Export/Import
// ============================================================================

#[tokio::test]
async fn backup_create_list_extra_dir_retention_and_verify() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("pfip.ferrous");
    let backups_dir = dir.path().join("backups");
    let extra_dir = dir.path().join("extra_backups");

    let store = FerrousStore::open_encrypted(&db_path, TEST_KEY).expect("open encrypted");
    store.migrate().expect("migrate");

    // Seed portfolio with known net worth = BRL 12500.00.
    store
        .with_write(false, |tx| {
            let inst = tx.insert_institution(&seed_sample_institution())?;
            let acct = tx.insert_account(&seed_sample_account(inst.id))?;
            let asset = tx.insert_asset(&seed_sample_asset())?;
            let buy = tx.insert_entry(&seed_buy_entry(acct.id, asset.id, 1, Some("bk-1")))?;
            tx.insert_valuation(&NewValuation {
                account_id: acct.id,
                asset_id: asset.id,
                date: date(2026, 12, 1),
                amount: d("12500.00"),
                currency: Currency::brl(),
                fx_rate: None,
                source: ValuationSource::Manual,
                notes: None,
                created_by: "test".to_string(),
                created_at: "2026-12-01T18:00:00Z".to_string(),
            })?;
            let accounts = BTreeMap::from([(acct.id, acct)]);
            let assets = BTreeMap::from([(asset.id, asset)]);
            let state = reprocess_ledger(&[buy], &accounts, &assets, None)?;
            tx.replace_derived_state(&state)?;
            Ok(())
        })
        .await
        .expect("seed backup db");

    let cfg = BackupConfig {
        backups_dir: backups_dir.clone(),
        extra_dir: Some(extra_dir.clone()),
        keep_daily: 2,
        keep_weekly: 0,
        keep_monthly: 0,
    };

    let _b1 = store
        .create_backup(&cfg, "2026-12-05T20:30:00Z")
        .expect("backup day 1");
    let _b2 = store
        .create_backup(&cfg, "2026-12-06T20:30:00Z")
        .expect("backup day 2");
    let b3 = store
        .create_backup(&cfg, "2026-12-07T20:30:00Z")
        .expect("backup day 3");

    assert_eq!(b3.manifest.schema_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(b3.manifest.ferrousdb_version, "0.1.0");
    assert!(b3.manifest.encrypted);
    assert!(b3.path.exists());
    assert!(b3.manifest_path.exists());
    assert!(
        b3.extra_copy_path.as_ref().is_some_and(|p| p.exists()),
        "extra_dir must contain a mirrored backup copy"
    );

    // Retention keep_daily=2 must keep only the 2 newest backups.
    let listed = FerrousStore::list_backups(&backups_dir).expect("list backups");
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].manifest.created_at, "2026-12-07T20:30:00Z");
    assert_eq!(listed[1].manifest.created_at, "2026-12-06T20:30:00Z");

    // Verify latest backup: restores to tempdir, checks integrity, rebuilds derived, compares net worth.
    let verify = store
        .verify_backup(&b3.path, date(2026, 12, 7))
        .expect("verify backup");
    assert!(verify.integrity_ok);
    assert_eq!(verify.foreign_key_violations, 0);
    assert_eq!(verify.live_net_worth_brl, d("12500.00"));
    assert_eq!(verify.restored_net_worth_brl, d("12500.00"));
    assert!(verify.net_worth_matches);
}

#[tokio::test]
async fn restore_backup_offline_creates_pre_restore_point_and_restores_state() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("pfip.ferrous");
    let backups_dir = dir.path().join("backups");

    let backup_path = {
        let store = FerrousStore::open_encrypted(&db_path, TEST_KEY).expect("open encrypted");
        store.migrate().expect("migrate");
        store
            .with_write(false, |tx| {
                tx.insert_institution(&seed_sample_institution())
            })
            .await
            .expect("insert alpha");

        let cfg = BackupConfig::new(&backups_dir);
        let info = store
            .create_backup(&cfg, "2026-12-07T10:00:00Z")
            .expect("create backup");

        // Mutate live DB after backup.
        store
            .with_write(false, |tx| {
                tx.insert_institution(&NewInstitution {
                    name: "Corretora Posterior".to_string(),
                    kind: InstitutionKind::Bank,
                    country: "BR".to_string(),
                    created_at: "2026-12-07T11:00:00Z".to_string(),
                })
            })
            .await
            .expect("insert post-backup institution");

        info.path
    };

    let report = FerrousStore::restore_backup_offline(
        &db_path,
        &backup_path,
        Some(TEST_KEY),
        "2026-12-07T18:00:00Z",
    )
    .expect("offline restore backup");
    assert!(report.pre_restore_point.starts_with("pre-restore-"));
    assert!(report.integrity.integrity_ok);
    assert_eq!(report.integrity.foreign_key_violations, 0);

    let reopened = FerrousStore::open_encrypted(&db_path, TEST_KEY).expect("reopen after restore");
    let all = reopened
        .with_read(|tx| tx.list_all_institutions())
        .await
        .expect("list institutions");
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].name, "Corretora Exemplo");
}

#[tokio::test]
async fn restore_point_create_list_and_restore_offline_on_encrypted_db() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("encrypted_rp.ferrous");

    {
        let store = FerrousStore::open_encrypted(&db_path, TEST_KEY).expect("open encrypted");
        store.migrate().expect("migrate");
        store
            .with_write(false, |tx| {
                tx.insert_institution(&seed_sample_institution())
            })
            .await
            .expect("insert before restore point");

        let rp = store
            .with_write(false, |tx| {
                tx.create_restore_point("before-batch-1", "2026-12-07T14:00:00Z")
            })
            .await
            .expect("create restore point");
        assert_eq!(rp.name, "before-batch-1");

        let list = store
            .with_read(|tx| tx.list_restore_points())
            .await
            .expect("list restore points");
        assert!(list.iter().any(|item| item.name == "before-batch-1"));

        // Mutate after restore point.
        store
            .with_write(false, |tx| {
                tx.insert_institution(&NewInstitution {
                    name: "Corretora Indesejada".to_string(),
                    kind: InstitutionKind::Bank,
                    country: "BR".to_string(),
                    created_at: "2026-12-07T14:30:00Z".to_string(),
                })
            })
            .await
            .expect("insert after restore point");
    }

    // Offline restore of encrypted restore point (FERROUSDB(FDB-13) workaround).
    let integrity =
        FerrousStore::restore_point_restore_offline(&db_path, "before-batch-1", Some(TEST_KEY))
            .expect("offline restore encrypted restore point");
    assert!(integrity.integrity_ok);
    assert_eq!(integrity.foreign_key_violations, 0);

    let reopened = FerrousStore::open_encrypted(&db_path, TEST_KEY).expect("reopen encrypted");
    let insts = reopened
        .with_read(|tx| tx.list_all_institutions())
        .await
        .expect("list institutions after rp restore");
    assert_eq!(insts.len(), 1);
    assert_eq!(insts[0].name, "Corretora Exemplo");
}

#[tokio::test]
async fn logical_export_and_import_round_trip() {
    let dir = tempdir().expect("tempdir");
    let src_path = dir.path().join("source.ferrous");
    let dst_path = dir.path().join("target.ferrous");
    let export_dir = dir.path().join("logical_export");

    let src = FerrousStore::open_encrypted(&src_path, TEST_KEY).expect("open source");
    src.migrate().expect("migrate source");

    src.with_write(false, |tx| {
        let inst = tx.insert_institution(&seed_sample_institution())?;
        let acct = tx.insert_account(&seed_sample_account(inst.id))?;
        let asset = tx.insert_asset(&seed_sample_asset())?;
        let buy = tx.insert_entry(&seed_buy_entry(acct.id, asset.id, 1, Some("exp-1")))?;
        tx.insert_valuation(&NewValuation {
            account_id: acct.id,
            asset_id: asset.id,
            date: date(2026, 12, 1),
            amount: d("1300.00"),
            currency: Currency::brl(),
            fx_rate: None,
            source: ValuationSource::Manual,
            notes: Some("Export test".to_string()),
            created_by: "test".to_string(),
            created_at: "2026-12-01T18:00:00Z".to_string(),
        })?;
        tx.insert_audit_entry(&NewAuditEntry {
            at: "2026-12-01T18:00:00Z".to_string(),
            actor: "cli".to_string(),
            capability: "entry_record".to_string(),
            level: Level::Reversible,
            input: json!({"entries": []}),
            effect: json!({"kind": "entry_record", "created_ids": [buy.id]}),
            reason: None,
            undoes_id: None,
            restore_point: None,
        })?;
        tx.put_idempotency_key(&IdempotencyRecord {
            key: "exp-idem-1".to_string(),
            actor: "cli".to_string(),
            capability: "entry_record".to_string(),
            result: json!({"ok": true}),
            created_at: "2026-12-01T18:00:00Z".to_string(),
        })?;
        tx.insert_api_token(&NewApiToken {
            name: "export-token".to_string(),
            token_hash: "b".repeat(64),
            profile: TokenProfile::ReadOnly,
            created_at: "2026-12-01T00:00:00Z".to_string(),
        })?;
        tx.upsert_setting(
            "export_flag",
            &json!({"enabled": true}),
            "2026-12-01T00:00:00Z",
        )?;

        let accounts = BTreeMap::from([(acct.id, acct)]);
        let assets = BTreeMap::from([(asset.id, asset)]);
        let state = reprocess_ledger(&[buy], &accounts, &assets, None)?;
        tx.replace_derived_state(&state)?;
        Ok(())
    })
    .await
    .expect("seed source db");

    let manifest = src
        .export_logical(&export_dir, "2026-12-07T19:00:00Z")
        .expect("export logical");
    assert_eq!(manifest.schema_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(manifest.ferrousdb_version, "0.1.0");
    assert!(export_dir.join("manifest.json").exists());
    assert!(export_dir.join("schema.sql").exists());
    assert!(!manifest.tables.is_empty());

    let dst = FerrousStore::open_encrypted(&dst_path, TEST_KEY).expect("open target");
    dst.migrate().expect("migrate target");
    let import_report = dst.import_logical(&export_dir).expect("import logical");
    assert!(import_report.integrity_ok);
    assert!(import_report.rows_imported >= 9);

    let (src_insts, src_entries, src_vals, src_pos) = src
        .with_read(|tx| {
            Ok((
                tx.list_all_institutions()?,
                tx.list_all_active_entries()?,
                tx.list_all_active_valuations()?,
                tx.list_positions()?,
            ))
        })
        .await
        .expect("read source snapshot");

    let (dst_insts, dst_entries, dst_vals, dst_pos, dst_setting, dst_tok) = dst
        .with_read(|tx| {
            Ok((
                tx.list_all_institutions()?,
                tx.list_all_active_entries()?,
                tx.list_all_active_valuations()?,
                tx.list_positions()?,
                tx.get_setting("export_flag")?,
                tx.get_api_token_by_name("export-token")?,
            ))
        })
        .await
        .expect("read target snapshot");

    assert_eq!(dst_insts, src_insts);
    assert_eq!(dst_entries, src_entries);
    assert_eq!(dst_vals, src_vals);
    assert_eq!(dst_pos, src_pos);
    assert_eq!(
        dst_setting.expect("setting imported").value,
        json!({"enabled": true})
    );
    assert_eq!(
        dst_tok.expect("token imported").profile,
        TokenProfile::ReadOnly
    );
}

#[tokio::test]
async fn write_error_rolls_back_and_dry_run_restore_point_creates_no_snapshot() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("rollback_rp.ferrous");

    let store = FerrousStore::open_encrypted(&db_path, TEST_KEY).expect("open encrypted");
    store.migrate().expect("migrate");

    // 1. Returning Err from with_write(false, ...) rolls back preceding writes.
    let err = store
        .with_write::<(), _>(false, |tx| {
            tx.insert_institution(&seed_sample_institution())?;
            Err(AppError::conflict("falha proposital", "rollback"))
        })
        .await
        .expect_err("expected error");
    assert_eq!(err.code, AppErrorCode::Conflict);
    assert!(
        store
            .with_read(|tx| tx.list_all_institutions())
            .await
            .expect("list")
            .is_empty(),
        "rollback on Err must discard preceding inserts"
    );

    // 2. dry_run = true with create_restore_point must NOT materialize a restore point file.
    let sim_rp = store
        .with_write(true, |tx| {
            tx.create_restore_point("dry-rp-should-not-exist", "2026-12-07T15:00:00Z")
        })
        .await
        .expect("dry_run create_restore_point succeeds");
    assert_eq!(sim_rp.name, "dry-rp-should-not-exist");

    let rps = store
        .with_read(|tx| tx.list_restore_points())
        .await
        .expect("list restore points");
    assert!(
        !rps.iter().any(|rp| rp.name == "dry-rp-should-not-exist"),
        "dry_run must not persist restore point on disk"
    );
}

#[tokio::test]
async fn logical_import_preserves_self_fk_audit_undo_and_detects_checksum_tamper() {
    let dir = tempdir().expect("tempdir");
    let src_path = dir.path().join("src_self_fk.ferrous");
    let dst_path = dir.path().join("dst_self_fk.ferrous");
    let bad_path = dir.path().join("bad_self_fk.ferrous");
    let export_dir = dir.path().join("export_self_fk");

    let src = FerrousStore::open_encrypted(&src_path, TEST_KEY).expect("open src");
    src.migrate().expect("migrate src");

    let (a1_id, a2_id) = src
        .with_write(false, |tx| {
            let a1 = tx.insert_audit_entry(&NewAuditEntry {
                at: "2026-12-01T10:00:00Z".to_string(),
                actor: "cli".to_string(),
                capability: "institution_upsert".to_string(),
                level: Level::Reversible,
                input: json!({"name": "Alpha"}),
                effect: json!({"kind": "institution_upsert", "created": true}),
                reason: None,
                undoes_id: None,
                restore_point: None,
            })?;
            let a2 = tx.insert_audit_entry(&NewAuditEntry {
                at: "2026-12-01T10:05:00Z".to_string(),
                actor: "cli".to_string(),
                capability: "audit_undo".to_string(),
                level: Level::Sensitive,
                input: json!({"audit_id": a1.id}),
                effect: json!({"kind": "undo", "undone_audit_id": a1.id, "summary": "desfeito"}),
                reason: Some("reversão".to_string()),
                undoes_id: Some(a1.id),
                restore_point: None,
            })?;
            tx.mark_audit_undone(a1.id, a2.id)?;
            Ok((a1.id, a2.id))
        })
        .await
        .expect("seed self-FK audit chain");

    src.export_logical(&export_dir, "2026-12-07T20:00:00Z")
        .expect("export logical");

    let dst = FerrousStore::open_encrypted(&dst_path, TEST_KEY).expect("open dst");
    dst.migrate().expect("migrate dst");
    let report = dst.import_logical(&export_dir).expect("import logical");
    assert!(report.integrity_ok);

    let (imported_a1, imported_a2) = dst
        .with_read(move |tx| Ok((tx.get_audit_entry(a1_id)?, tx.get_audit_entry(a2_id)?)))
        .await
        .expect("read imported audit entries");
    assert_eq!(imported_a1.expect("a1").undone_by_id, Some(a2_id));
    assert_eq!(imported_a2.expect("a2").undoes_id, Some(a1_id));

    // Tamper audit_log.jsonl -> SHA-256 verification must reject import with Conflict.
    let audit_file = export_dir.join("audit_log.jsonl");
    let mut tampered = fs::read_to_string(&audit_file).expect("read audit jsonl");
    tampered.push('\n');
    fs::write(&audit_file, tampered).expect("write tampered jsonl");

    let bad = FerrousStore::open_encrypted(&bad_path, TEST_KEY).expect("open bad");
    bad.migrate().expect("migrate bad");
    let err = bad
        .import_logical(&export_dir)
        .expect_err("tampered export must fail checksum verification");
    assert_eq!(err.code, AppErrorCode::Conflict);
}

#[tokio::test]
async fn app_service_end_to_end_over_encrypted_ferrous_store() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("e2e_app.ferrous");

    let store = FerrousStore::open_encrypted(&db_path, TEST_KEY).expect("open encrypted");
    store.migrate().expect("migrate");

    let clock = Arc::new(FixedClock::from_date(date(2026, 12, 7)));
    let service = AppService::new(Arc::new(store), clock);
    let actor = Actor::token("e2e-agent");

    let inst_out = service
        .call_json(
            "institution_upsert",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "name": "Corretora E2E",
                "kind": "broker",
                "country": "BR",
                "idempotency_key": "e2e-inst-1"
            }),
        )
        .await
        .expect("institution_upsert");
    let inst_id = inst_out["institution"]["id"].as_i64().expect("inst id");

    // Idempotent replay returns exact same institution without duplicating.
    let inst_replay = service
        .call_json(
            "institution_upsert",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "name": "Corretora E2E",
                "kind": "broker",
                "country": "BR",
                "idempotency_key": "e2e-inst-1"
            }),
        )
        .await
        .expect("idempotent replay");
    assert_eq!(inst_replay, inst_out);

    let acct_out = service
        .call_json(
            "account_upsert",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "institution_id": inst_id,
                "name": "Conta E2E",
                "kind": "brokerage",
                "tracking_mode": "ledger",
                "jurisdiction": "br",
                "currency": "BRL"
            }),
        )
        .await
        .expect("account_upsert");
    let acct_id = acct_out["account"]["id"].as_i64().expect("acct id");

    let asset_out = service
        .call_json(
            "asset_upsert",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "kind": "stock_br",
                "symbol": "TEST3",
                "name": "Teste SA",
                "currency": "BRL"
            }),
        )
        .await
        .expect("asset_upsert");
    let asset_id = asset_out["asset"]["id"].as_i64().expect("asset id");

    // dry_run entry_record returns simulated position_effects without persisting.
    let dry_entry = service
        .call_json(
            "entry_record",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "dry_run": true,
                "entries": [{
                    "account_id": acct_id,
                    "date": "2026-12-01",
                    "type": "buy",
                    "asset_id": asset_id,
                    "quantity": "100",
                    "unit_price": "10.00",
                    "gross_amount": "1000.00",
                    "fees": "2.00",
                    "net_amount": "1002.00",
                    "currency": "BRL",
                    "source": "ai"
                }]
            }),
        )
        .await
        .expect("dry_run entry_record");
    assert_eq!(dry_entry["dry_run"], json!(true));

    // Real entry_record + valuation_record.
    let real_entry = service
        .call_json(
            "entry_record",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "entries": [{
                    "account_id": acct_id,
                    "date": "2026-12-01",
                    "type": "buy",
                    "asset_id": asset_id,
                    "quantity": "100",
                    "unit_price": "10.00",
                    "gross_amount": "1000.00",
                    "fees": "2.00",
                    "net_amount": "1002.00",
                    "currency": "BRL",
                    "source": "ai"
                }]
            }),
        )
        .await
        .expect("real entry_record");
    let entry_audit_id = real_entry["audit_id"].as_i64().expect("audit_id");

    service
        .call_json(
            "valuation_record",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "account_id": acct_id,
                "asset_id": asset_id,
                "date": "2026-12-07",
                "amount": "1500.00",
                "currency": "BRL",
                "source": "manual"
            }),
        )
        .await
        .expect("valuation_record");

    let nw = service
        .call_json(
            "networth_get",
            actor.clone(),
            TokenProfile::ReadOnly,
            json!({}),
        )
        .await
        .expect("networth_get");
    assert_eq!(
        d(nw["net_worth"]["value"]["amount"]
            .as_str()
            .expect("amount string")),
        d("1500.00")
    );

    // Create restore point through capability and verify it appears in restore_point_list.
    service
        .call_json(
            "restore_point_create",
            actor.clone(),
            TokenProfile::Full,
            json!({ "name": "e2e-checkpoint" }),
        )
        .await
        .expect("restore_point_create");
    let rp_list = service
        .call_json(
            "restore_point_list",
            actor.clone(),
            TokenProfile::ReadOnly,
            json!({}),
        )
        .await
        .expect("restore_point_list");
    assert!(
        rp_list["items"]
            .as_array()
            .expect("items array")
            .iter()
            .any(|item| item["name"] == json!("e2e-checkpoint"))
    );

    // Undo entry_record via audit_undo -> position becomes empty.
    service
        .call_json(
            "audit_undo",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "audit_id": entry_audit_id,
                "confirm": true,
                "reason": "desfazer compra de teste"
            }),
        )
        .await
        .expect("audit_undo");

    let pos_after_undo = service
        .call_json("position_list", actor, TokenProfile::ReadOnly, json!({}))
        .await
        .expect("position_list after undo");
    assert_eq!(pos_after_undo["items"].as_array().expect("items").len(), 0);
}

// ============================================================================
// 7. Comprehensive Coverage: Export/Import (all 12 tables + error paths)
// ============================================================================

fn update_export_table_sha256(export_dir: &std::path::Path, table_name: &str, new_contents: &str) {
    let file_path = export_dir.join(format!("{table_name}.jsonl"));
    fs::write(&file_path, new_contents.as_bytes()).expect("write table jsonl");
    let new_hash = hex::encode(Sha256::digest(new_contents.as_bytes()));

    let manifest_path = export_dir.join("manifest.json");
    let mut manifest: Value =
        serde_json::from_str(&fs::read_to_string(&manifest_path).expect("read manifest"))
            .expect("parse manifest");
    for t in manifest["tables"].as_array_mut().expect("tables array") {
        if t["table"] == json!(table_name) {
            t["sha256"] = json!(new_hash);
        }
    }
    fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).expect("encode manifest"),
    )
    .expect("write updated manifest");
}

#[tokio::test]
async fn export_import_all_12_tables_with_related_entry_and_error_paths() {
    let dir = tempdir().expect("tempdir");
    let src_path = dir.path().join("full12_src.ferrous");
    let dst_path = dir.path().join("full12_dst.ferrous");
    let export_dir = dir.path().join("full12_export");

    let src = FerrousStore::open_encrypted(&src_path, TEST_KEY).expect("open src");
    src.migrate().expect("migrate src");

    // Populate ALL 12 tables including related_entry_id, lots, undone_by_id, and balance synthetic asset.
    let (transfer_out_id, transfer_in_id, a1_id, a2_id) = src
        .with_write(false, |tx| {
            let inst1 = tx.insert_institution(&seed_sample_institution())?;
            let inst2 = tx.insert_institution(&NewInstitution {
                name: "Corretora Destino".to_string(),
                kind: InstitutionKind::Bank,
                country: "BR".to_string(),
                created_at: "2026-01-01T12:00:00Z".to_string(),
            })?;

            let synth = tx.insert_asset(&NewAsset {
                kind: AssetKind::Cash,
                symbol: None,
                name: "Saldo Conta Banco".to_string(),
                currency: Currency::brl(),
                identifiers: json!({}),
                terms: json!({}),
                reserved: false,
                price_source: None,
                status: AssetStatus::Active,
                created_at: "2026-01-01T12:00:00Z".to_string(),
                updated_at: "2026-01-01T12:00:00Z".to_string(),
            })?;
            let stock = tx.insert_asset(&seed_sample_asset())?;
            let cdb = tx.insert_asset(&NewAsset {
                kind: AssetKind::BankBond,
                symbol: Some("CDB-EXP-1".to_string()),
                name: "CDB Export".to_string(),
                currency: Currency::brl(),
                identifiers: json!({}),
                terms: json!({"indexer": "CDI"}),
                reserved: false,
                price_source: None,
                status: AssetStatus::Active,
                created_at: "2026-01-01T12:00:00Z".to_string(),
                updated_at: "2026-01-01T12:00:00Z".to_string(),
            })?;

            let acct1 = tx.insert_account(&seed_sample_account(inst1.id))?;
            let acct2 = tx.insert_account(&NewAccount {
                institution_id: inst2.id,
                name: "Conta Destino BR".to_string(),
                kind: AccountKind::Brokerage,
                tracking_mode: TrackingMode::Ledger,
                jurisdiction: Jurisdiction::Br,
                currency: Currency::brl(),
                status: AccountStatus::Active,
                history_complete_since: None,
                synthetic_asset_id: None,
                external_refs: json!({}),
                notes: None,
                created_at: "2026-01-01T12:00:00Z".to_string(),
                updated_at: "2026-01-01T12:00:00Z".to_string(),
            })?;
            let _acct_bal = tx.insert_account(&NewAccount {
                institution_id: inst2.id,
                name: "Conta Saldo".to_string(),
                kind: AccountKind::Bank,
                tracking_mode: TrackingMode::Balance,
                jurisdiction: Jurisdiction::Br,
                currency: Currency::brl(),
                status: AccountStatus::Active,
                history_complete_since: None,
                synthetic_asset_id: Some(synth.id),
                external_refs: json!({"bank_code": "001"}),
                notes: Some("Saldo bancário".to_string()),
                created_at: "2026-01-01T12:00:00Z".to_string(),
                updated_at: "2026-01-01T12:00:00Z".to_string(),
            })?;

            let buy =
                tx.insert_entry(&seed_buy_entry(acct1.id, stock.id, 1, Some("ext-12-buy")))?;
            let cdb_new = NewLedgerEntry {
                account_id: acct1.id,
                date: date(2026, 1, 11),
                settlement_date: None,
                entry_type: EntryType::Buy,
                asset_id: Some(cdb.id),
                quantity: Some(d("5")),
                unit_price: Some(d("1000.00")),
                gross_amount: Some(d("5000.00")),
                fees: None,
                tax_withheld: None,
                net_amount: d("5000.00"),
                currency: Currency::brl(),
                fx_rate: None,
                counterpart_account_id: None,
                related_entry_id: None,
                external_id: Some("ext-12-cdb".to_string()),
                source: EntrySource::Import,
                notes: None,
            };
            let cdb_fp = compute_fingerprint(&cdb_new);
            let buy_cdb = tx.insert_entry(&InsertLedgerEntry {
                entry: cdb_new,
                sequence: 1,
                fingerprint: cdb_fp,
                created_by: "importer".to_string(),
                created_at: "2026-01-11T10:00:00Z".to_string(),
            })?;

            let tr_out_new = NewLedgerEntry {
                account_id: acct1.id,
                date: date(2026, 1, 15),
                settlement_date: None,
                entry_type: EntryType::TransferOut,
                asset_id: Some(stock.id),
                quantity: Some(d("40")),
                unit_price: None,
                gross_amount: None,
                fees: None,
                tax_withheld: None,
                net_amount: d("0"),
                currency: Currency::brl(),
                fx_rate: None,
                counterpart_account_id: Some(acct2.id),
                related_entry_id: None,
                external_id: None,
                source: EntrySource::Manual,
                notes: Some("Transferência saída".to_string()),
            };
            let tr_out_fp = compute_fingerprint(&tr_out_new);
            let tr_out = tx.insert_entry(&InsertLedgerEntry {
                entry: tr_out_new,
                sequence: 1,
                fingerprint: tr_out_fp,
                created_by: "cli".to_string(),
                created_at: "2026-01-15T10:00:00Z".to_string(),
            })?;

            let tr_in_new = NewLedgerEntry {
                account_id: acct2.id,
                date: date(2026, 1, 15),
                settlement_date: None,
                entry_type: EntryType::TransferIn,
                asset_id: Some(stock.id),
                quantity: Some(d("40")),
                unit_price: None,
                gross_amount: None,
                fees: None,
                tax_withheld: None,
                net_amount: d("0"),
                currency: Currency::brl(),
                fx_rate: None,
                counterpart_account_id: Some(acct1.id),
                related_entry_id: Some(tr_out.id),
                external_id: None,
                source: EntrySource::Manual,
                notes: Some("Transferência entrada".to_string()),
            };
            let tr_in_fp = compute_fingerprint(&tr_in_new);
            let tr_in = tx.insert_entry(&InsertLedgerEntry {
                entry: tr_in_new,
                sequence: 1,
                fingerprint: tr_in_fp,
                created_by: "cli".to_string(),
                created_at: "2026-01-15T10:00:00Z".to_string(),
            })?;

            tx.insert_valuation(&NewValuation {
                account_id: acct1.id,
                asset_id: stock.id,
                date: date(2026, 1, 31),
                amount: d("720.00"),
                currency: Currency::brl(),
                fx_rate: None,
                source: ValuationSource::Statement,
                notes: None,
                created_by: "cli".to_string(),
                created_at: "2026-01-31T18:00:00Z".to_string(),
            })?;

            let a1 = tx.insert_audit_entry(&NewAuditEntry {
                at: "2026-01-10T15:00:00Z".to_string(),
                actor: "cli".to_string(),
                capability: "entry_record".to_string(),
                level: Level::Reversible,
                input: json!({}),
                effect: json!({"kind": "entry_record", "created_ids": [buy.id]}),
                reason: None,
                undoes_id: None,
                restore_point: Some("rp-snap".to_string()),
            })?;
            let a2 = tx.insert_audit_entry(&NewAuditEntry {
                at: "2026-01-10T15:10:00Z".to_string(),
                actor: "cli".to_string(),
                capability: "audit_undo".to_string(),
                level: Level::Sensitive,
                input: json!({"audit_id": a1.id}),
                effect: json!({"kind": "undo", "undone_audit_id": a1.id, "summary": "ok"}),
                reason: Some("reversão".to_string()),
                undoes_id: Some(a1.id),
                restore_point: None,
            })?;
            tx.mark_audit_undone(a1.id, a2.id)?;

            tx.put_idempotency_key(&IdempotencyRecord {
                key: "full-idem".to_string(),
                actor: "cli".to_string(),
                capability: "entry_record".to_string(),
                result: json!({"ok": true}),
                created_at: "2026-01-10T15:00:00Z".to_string(),
            })?;
            let tok = tx.insert_api_token(&NewApiToken {
                name: "full-tok".to_string(),
                token_hash: "c".repeat(64),
                profile: TokenProfile::Unattended,
                created_at: "2026-01-01T00:00:00Z".to_string(),
            })?;
            tx.touch_api_token_last_used(tok.id, "2026-01-10T12:00:00Z")?;
            tx.revoke_api_token("full-tok", "2026-01-20T12:00:00Z")?;
            tx.upsert_setting("pref", &json!({"k": "v"}), "2026-01-01T00:00:00Z")?;

            let accounts: BTreeMap<_, _> = tx
                .list_all_accounts()?
                .into_iter()
                .map(|a| (a.id, a))
                .collect();
            let assets: BTreeMap<_, _> = tx
                .list_all_assets()?
                .into_iter()
                .map(|a| (a.id, a))
                .collect();
            let state = reprocess_ledger(
                &[buy, buy_cdb, tr_out.clone(), tr_in.clone()],
                &accounts,
                &assets,
                None,
            )?;
            tx.replace_derived_state(&state)?;

            Ok((tr_out.id, tr_in.id, a1.id, a2.id))
        })
        .await
        .expect("seed all 12 tables");

    let manifest = src
        .export_logical(&export_dir, "2026-12-07T21:00:00Z")
        .expect("export all tables");
    assert_eq!(manifest.tables.len(), 43);
    let phase0_tables = [
        "institution",
        "asset",
        "account",
        "ledger_entry",
        "valuation",
        "audit_log",
        "idempotency_key",
        "api_token",
        "setting",
        "position",
        "holding",
        "lot",
    ];
    for name in phase0_tables {
        let summary = manifest
            .tables
            .iter()
            .find(|t| t.table == name)
            .unwrap_or_else(|| panic!("missing table {name} in export manifest"));
        assert!(summary.row_count >= 1, "table {name} must have >= 1 row");
    }

    // Round-trip into fresh DB.
    let dst = FerrousStore::open_encrypted(&dst_path, TEST_KEY).expect("open dst");
    dst.migrate().expect("migrate dst");
    let report = dst.import_logical(&export_dir).expect("import all tables");
    assert_eq!(report.tables_imported, 43);
    assert!(report.integrity_ok);

    let (got_tr_in, got_a1, got_lots, got_tok) = dst
        .with_read(move |tx| {
            Ok((
                tx.get_entry(transfer_in_id)?,
                tx.get_audit_entry(a1_id)?,
                tx.list_lots()?,
                tx.get_api_token_by_name("full-tok")?,
            ))
        })
        .await
        .expect("read imported rows");
    assert_eq!(
        got_tr_in.expect("transfer_in").related_entry_id,
        Some(transfer_out_id)
    );
    assert_eq!(got_a1.expect("a1").undone_by_id, Some(a2_id));
    assert_eq!(got_lots.len(), 1);
    assert_eq!(
        got_tok.expect("tok").revoked_at.as_deref(),
        Some("2026-01-20T12:00:00Z")
    );

    // Error path 1: importing again into a non-empty target DB fails cleanly (duplicate PK).
    assert!(
        dst.import_logical(&export_dir).is_err(),
        "importing into non-empty DB must be rejected"
    );

    // Error path 2: export_logical into a path that is an existing file fails.
    let file_blocker = dir.path().join("not_a_dir");
    fs::write(&file_blocker, "blocker").expect("write file blocker");
    assert!(
        src.export_logical(&file_blocker, "2026-12-07T21:00:00Z")
            .is_err()
    );

    // Error path 3: missing manifest.json -> NotFound.
    let empty_dir = dir.path().join("empty_import_dir");
    fs::create_dir_all(&empty_dir).expect("mkdir");
    let err_missing = dst
        .import_logical(&empty_dir)
        .expect_err("missing manifest must fail");
    assert_eq!(err_missing.code, AppErrorCode::NotFound);

    // Error path 4: corrupt manifest.json -> ValidationFailed.
    let bad_manifest_dir = dir.path().join("bad_manifest_dir");
    fs::create_dir_all(&bad_manifest_dir).expect("mkdir");
    fs::write(bad_manifest_dir.join("manifest.json"), "{not-valid-json").expect("write");
    let err_corrupt = dst
        .import_logical(&bad_manifest_dir)
        .expect_err("corrupt manifest must fail");
    assert_eq!(err_corrupt.code, AppErrorCode::ValidationFailed);

    // Error path 5: schema_version mismatch -> Conflict.
    let future_dir = dir.path().join("future_schema_dir");
    fs::create_dir_all(&future_dir).expect("mkdir");
    let mut future_manifest = manifest.clone();
    future_manifest.schema_version = 99;
    fs::write(
        future_dir.join("manifest.json"),
        serde_json::to_string_pretty(&future_manifest).expect("encode"),
    )
    .expect("write");
    let err_schema = dst
        .import_logical(&future_dir)
        .expect_err("higher schema_version must fail");
    assert_eq!(err_schema.code, AppErrorCode::Conflict);

    // Error path 6: missing table file listed in manifest -> NotFound.
    let missing_file_dir = dir.path().join("missing_file_dir");
    fs::create_dir_all(&missing_file_dir).expect("mkdir");
    fs::write(
        missing_file_dir.join("manifest.json"),
        serde_json::to_string_pretty(&manifest).expect("encode"),
    )
    .expect("write");
    let err_missing_tbl = dst
        .import_logical(&missing_file_dir)
        .expect_err("missing jsonl must fail");
    assert_eq!(err_missing_tbl.code, AppErrorCode::NotFound);

    // Error path 7: invalid JSONL syntax (with matching SHA-256) -> ValidationFailed.
    let bad_jsonl_dir = dir.path().join("bad_jsonl_export");
    src.export_logical(&bad_jsonl_dir, "2026-12-07T21:00:00Z")
        .expect("export fresh");
    update_export_table_sha256(&bad_jsonl_dir, "setting", "{broken-json-line\n");
    let fresh1 = FerrousStore::open_in_memory().expect("open mem");
    fresh1.migrate().expect("migrate");
    let err_jsonl = fresh1
        .import_logical(&bad_jsonl_dir)
        .expect_err("invalid JSONL must fail");
    assert_eq!(err_jsonl.code, AppErrorCode::ValidationFailed);

    // Error path 8: wrong column types in JSONL (INTEGER, TEXT, BOOLEAN mismatches).
    for (table, bad_line) in [
        (
            "institution",
            r#"{"id":"not_an_int","name":"X","kind":"bank","country":"BR","created_at":"2026-01-01T00:00:00Z"}"#,
        ),
        (
            "institution",
            r#"{"id":1,"name":12345,"kind":"bank","country":"BR","created_at":"2026-01-01T00:00:00Z"}"#,
        ),
        (
            "asset",
            r#"{"id":1,"kind":"cash","symbol":null,"name":"A","currency":"BRL","identifiers":"{}","terms":"{}","reserved":"not_bool","price_source":null,"status":"active","created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:00:00Z"}"#,
        ),
    ] {
        let type_dir = dir
            .path()
            .join(format!("type_err_{table}_{}", bad_line.len()));
        src.export_logical(&type_dir, "2026-12-07T21:00:00Z")
            .expect("export");
        update_export_table_sha256(&type_dir, table, &format!("{bad_line}\n"));
        let fresh = FerrousStore::open_in_memory().expect("open mem");
        fresh.migrate().expect("migrate");
        let err = fresh
            .import_logical(&type_dir)
            .expect_err("type mismatch in JSONL must fail");
        assert_eq!(err.code, AppErrorCode::ValidationFailed);
    }
}

// ============================================================================
// 8. Comprehensive Coverage: Backup GFS retention, plain mode & error paths
// ============================================================================

#[tokio::test]
async fn backup_gfs_retention_plain_mode_and_error_paths() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("plain_gfs.ferrous");
    let backups_dir = dir.path().join("gfs_backups");

    // Empty / non-existent backups_dir returns empty list.
    assert!(
        FerrousStore::list_backups(&backups_dir)
            .expect("missing dir")
            .is_empty()
    );
    fs::create_dir_all(&backups_dir).expect("mkdir");
    fs::write(backups_dir.join("README.txt"), "ignored").expect("write non-manifest");
    assert!(
        FerrousStore::list_backups(&backups_dir)
            .expect("empty dir")
            .is_empty()
    );

    // Open plain (unencrypted) store -> exercises `None` encryption_key paths across backup & restore.
    let store = FerrousStore::open_plain(&db_path).expect("open plain");
    assert!(!store.is_encrypted());
    store.migrate().expect("migrate plain");
    store
        .with_write(false, |tx| {
            tx.insert_institution(&seed_sample_institution())
        })
        .await
        .expect("seed plain");

    // GFS retention: keep_daily = 2, keep_weekly = 2, keep_monthly = 2.
    // Create 8 backups across Sept, Oct, Nov (2 weeks), and Dec 2026.
    let gfs_cfg = BackupConfig {
        backups_dir: backups_dir.clone(),
        extra_dir: None,
        keep_daily: 2,
        keep_weekly: 2,
        keep_monthly: 2,
    };

    let timestamps = [
        "2026-09-15T20:00:00Z", // Sep (month #4 -> pruned)
        "2026-10-15T20:00:00Z", // Oct (month #3 -> pruned)
        "2026-11-05T20:00:00Z", // Nov W45 (pruned once later Nov exists)
        "2026-11-20T20:00:00Z", // Nov W47 (month #2 -> kept by monthly!)
        "2026-11-30T20:00:00Z", // Nov W49 (week #2 & newest Nov -> kept by weekly + monthly!)
        "2026-12-04T20:00:00Z", // Dec W49 (pruned: 3rd daily, same week/month as newer)
        "2026-12-06T20:00:00Z", // Dec W49 (daily #2 -> kept!)
        "2026-12-07T20:00:00Z", // Dec W50 (daily #1, week #1, month #1 -> kept!)
    ];
    let mut latest_backup_path = None;
    for ts in timestamps {
        let info = store.create_backup(&gfs_cfg, ts).expect("create backup");
        latest_backup_path = Some(info.path);
    }

    let kept = FerrousStore::list_backups(&backups_dir).expect("list after GFS");
    let kept_dates: Vec<&str> = kept
        .iter()
        .map(|b| b.manifest.created_at.as_str())
        .collect();
    assert!(
        kept_dates.contains(&"2026-12-07T20:00:00Z")
            && kept_dates.contains(&"2026-12-06T20:00:00Z")
            && kept_dates.contains(&"2026-11-30T20:00:00Z"),
        "GFS must retain newest daily + weekly + monthly backups: {kept_dates:?}"
    );
    assert!(
        !kept_dates.contains(&"2026-09-15T20:00:00Z")
            && !kept_dates.contains(&"2026-10-15T20:00:00Z"),
        "GFS must prune oldest monthly backups beyond keep_monthly=2: {kept_dates:?}"
    );

    // verify_backup on plain backup succeeds.
    let latest_path = latest_backup_path.expect("latest backup");
    let verify_ok = store
        .verify_backup(&latest_path, date(2026, 12, 7))
        .expect("verify plain backup");
    assert!(verify_ok.integrity_ok);
    assert!(verify_ok.net_worth_matches);

    // verify_backup error paths: missing file -> NotFound, corrupted file -> Err.
    let missing_file = dir.path().join("does_not_exist.ferrous");
    let err_missing = store
        .verify_backup(&missing_file, date(2026, 12, 7))
        .expect_err("missing backup must fail");
    assert_eq!(err_missing.code, AppErrorCode::NotFound);

    let corrupt_file = dir.path().join("corrupt.ferrous");
    fs::write(&corrupt_file, b"not-a-valid-ferrousdb-file-at-all").expect("write corrupt");
    assert!(
        store
            .verify_backup(&corrupt_file, date(2026, 12, 7))
            .is_err(),
        "corrupted backup must fail verify_backup"
    );

    // Create a restore point on plain DB, then drop store and test offline restore + error paths.
    store
        .with_write(false, |tx| {
            tx.create_restore_point("plain-rp", "2026-12-07T20:30:00Z")
        })
        .await
        .expect("create plain restore point");
    drop(store);

    // Offline restore onto a brand-new DB path (non-existent parent dir).
    let brand_new_db = dir.path().join("nested_new/restored.ferrous");
    let restore_new = FerrousStore::restore_backup_offline(
        &brand_new_db,
        &latest_path,
        None,
        "2026-12-07T21:00:00Z",
    )
    .expect("restore onto new path");
    assert!(restore_new.integrity.integrity_ok);

    // Missing backup in restore_backup_offline -> NotFound.
    let err_restore_missing =
        FerrousStore::restore_backup_offline(&db_path, &missing_file, None, "2026-12-07T21:00:00Z")
            .expect_err("missing backup must fail offline restore");
    assert_eq!(err_restore_missing.code, AppErrorCode::NotFound);

    // Invalid restore point name -> ValidationFailed; missing restore point -> NotFound.
    let err_bad_rp = FerrousStore::restore_point_restore_offline(&db_path, "../escape", None)
        .expect_err("invalid rp name must fail");
    assert_eq!(err_bad_rp.code, AppErrorCode::ValidationFailed);

    let err_missing_rp = FerrousStore::restore_point_restore_offline(&db_path, "nonexistent", None)
        .expect_err("missing rp must fail");
    assert_eq!(err_missing_rp.code, AppErrorCode::NotFound);

    // Create a fake stale `.wal` next to db_path and verify restore_point_restore_offline removes it.
    let mut wal_os = db_path.as_os_str().to_os_string();
    wal_os.push(".wal");
    let stale_wal = std::path::PathBuf::from(wal_os);
    fs::write(&stale_wal, b"stale-wal-bytes").expect("write stale wal");

    let rp_report = FerrousStore::restore_point_restore_offline(&db_path, "plain-rp", None)
        .expect("restore plain-rp");
    assert!(rp_report.integrity_ok);

    // Corrupted manifest in list_backups -> Err.
    let bad_list_dir = dir.path().join("bad_manifests");
    fs::create_dir_all(&bad_list_dir).expect("mkdir");
    fs::write(bad_list_dir.join("pfip-bad.manifest.json"), "{invalid").expect("write");
    assert!(FerrousStore::list_backups(&bad_list_dir).is_err());
}

// ============================================================================
// 9. Comprehensive Coverage: Repo enum variants, filters, pagination & errors
// ============================================================================

#[tokio::test]
async fn repo_all_enum_variants_filters_pagination_and_error_paths() {
    let store = FerrousStore::open_in_memory().expect("open mem");
    store.migrate().expect("migrate");

    // 1. Round-trip ALL 7 InstitutionKind variants.
    let inst_kinds = [
        InstitutionKind::Bank,
        InstitutionKind::Broker,
        InstitutionKind::CryptoExchange,
        InstitutionKind::Wallet,
        InstitutionKind::Government,
        InstitutionKind::Insurer,
        InstitutionKind::SelfOwned,
    ];
    let inst_ids = store
        .with_write(false, move |tx| {
            let mut ids = Vec::new();
            for (idx, kind) in inst_kinds.into_iter().enumerate() {
                let row = tx.insert_institution(&NewInstitution {
                    name: format!("Inst-{idx}"),
                    kind,
                    country: if idx % 2 == 0 { "BR" } else { "US" }.to_string(),
                    created_at: "2026-01-01T00:00:00Z".to_string(),
                })?;
                ids.push(row.id);
            }
            Ok(ids)
        })
        .await
        .expect("insert all institution kinds");
    assert_eq!(inst_ids.len(), 7);

    // Filter + pagination (including case-insensitive country & out-of-bounds offset).
    let page1 = store
        .with_read(|tx| {
            tx.list_institutions(&InstitutionFilter {
                kind: None,
                country: Some("br".to_string()),
                limit: 2,
                offset: 1,
            })
        })
        .await
        .expect("page institutions");
    assert_eq!(page1.len(), 2);
    let empty_page = store
        .with_read(|tx| {
            tx.list_institutions(&InstitutionFilter {
                kind: None,
                country: None,
                limit: 10,
                offset: 999,
            })
        })
        .await
        .expect("out of bounds offset");
    assert!(empty_page.is_empty());

    // 2. Round-trip ALL 8 AccountKind + both TrackingMode/Jurisdiction/AccountStatus.
    let acct_kinds = [
        AccountKind::Brokerage,
        AccountKind::Bank,
        AccountKind::CryptoExchange,
        AccountKind::CryptoWallet,
        AccountKind::Trading,
        AccountKind::Pension,
        AccountKind::Fgts,
        AccountKind::PersonalAssets,
    ];
    let first_inst = inst_ids[0];
    let acct_ids = store
        .with_write(false, move |tx| {
            let mut ids = Vec::new();
            for (idx, kind) in acct_kinds.into_iter().enumerate() {
                let row = tx.insert_account(&NewAccount {
                    institution_id: first_inst,
                    name: format!("Acct-{idx}"),
                    kind,
                    tracking_mode: if idx % 2 == 0 {
                        TrackingMode::Ledger
                    } else {
                        TrackingMode::Balance
                    },
                    jurisdiction: if idx % 2 == 0 {
                        Jurisdiction::Br
                    } else {
                        Jurisdiction::Foreign
                    },
                    currency: if idx % 2 == 0 {
                        Currency::brl()
                    } else {
                        Currency::usd()
                    },
                    status: if idx == 7 {
                        AccountStatus::Closed
                    } else {
                        AccountStatus::Active
                    },
                    history_complete_since: None,
                    synthetic_asset_id: None,
                    external_refs: json!({}),
                    notes: None,
                    created_at: "2026-01-01T00:00:00Z".to_string(),
                    updated_at: "2026-01-01T00:00:00Z".to_string(),
                })?;
                ids.push(row.id);
            }
            Ok(ids)
        })
        .await
        .expect("insert all account kinds");
    assert_eq!(acct_ids.len(), 8);

    let foreign_accts = store
        .with_read(move |tx| {
            tx.list_accounts(&AccountFilter {
                institution_id: Some(first_inst),
                status: Some(AccountStatus::Active),
                tracking_mode: Some(TrackingMode::Balance),
                jurisdiction: Some(Jurisdiction::Foreign),
                limit: 2,
                offset: 0,
            })
        })
        .await
        .expect("filter foreign balance accounts");
    assert_eq!(foreign_accts.len(), 2);

    // 3. Round-trip ALL 22 AssetKind + Active/Inactive + AssetFilter by symbol/name/identifiers.
    let asset_kinds = [
        AssetKind::Cash,
        AssetKind::Treasury,
        AssetKind::BankBond,
        AssetKind::ExemptBond,
        AssetKind::CorporateBond,
        AssetKind::Fund,
        AssetKind::StockBr,
        AssetKind::Fii,
        AssetKind::Fiagro,
        AssetKind::EtfBr,
        AssetKind::EtfFixedIncomeBr,
        AssetKind::Bdr,
        AssetKind::StockForeign,
        AssetKind::EtfForeign,
        AssetKind::Reit,
        AssetKind::Crypto,
        AssetKind::Stablecoin,
        AssetKind::Pension,
        AssetKind::Fgts,
        AssetKind::TradingBalance,
        AssetKind::RealEstate,
        AssetKind::Vehicle,
    ];
    let asset_ids = store
        .with_write(false, move |tx| {
            let mut ids = Vec::new();
            for (idx, kind) in asset_kinds.into_iter().enumerate() {
                let row = tx.insert_asset(&NewAsset {
                    kind,
                    symbol: Some(format!("SYM{idx:02}")),
                    name: format!("Asset Kind {idx}"),
                    currency: Currency::brl(),
                    identifiers: json!({"tag": format!("idtag-{idx:02}")}),
                    terms: json!({}),
                    reserved: idx % 3 == 0,
                    price_source: None,
                    status: if idx == 21 {
                        AssetStatus::Inactive
                    } else {
                        AssetStatus::Active
                    },
                    created_at: "2026-01-01T00:00:00Z".to_string(),
                    updated_at: "2026-01-01T00:00:00Z".to_string(),
                })?;
                ids.push(row.id);
            }
            Ok(ids)
        })
        .await
        .expect("insert all 22 asset kinds");
    assert_eq!(asset_ids.len(), 22);

    // Search asset by symbol, name, and JSON identifiers.
    let by_sym = store
        .with_read(|tx| {
            tx.list_assets(&AssetFilter {
                query: Some("sym06".to_string()),
                ..AssetFilter::default()
            })
        })
        .await
        .expect("search by symbol");
    assert_eq!(by_sym.len(), 1);
    let by_ident = store
        .with_read(|tx| {
            tx.list_assets(&AssetFilter {
                query: Some("idtag-15".to_string()),
                ..AssetFilter::default()
            })
        })
        .await
        .expect("search by identifiers");
    assert_eq!(by_ident.len(), 1);

    // 4. Round-trip ALL 24 EntryType + ALL 3 EntrySource + ALL 4 ValuationSource + ALL 3 Level + ALL 3 TokenProfile.
    let entry_types = [
        EntryType::OpeningPosition,
        EntryType::Buy,
        EntryType::Sell,
        EntryType::Subscription,
        EntryType::Redemption,
        EntryType::Dividend,
        EntryType::Jcp,
        EntryType::FundDistribution,
        EntryType::Interest,
        EntryType::Amortization,
        EntryType::Reward,
        EntryType::Split,
        EntryType::ReverseSplit,
        EntryType::BonusShares,
        EntryType::SymbolChange,
        EntryType::TransferOut,
        EntryType::TransferIn,
        EntryType::Deposit,
        EntryType::Withdrawal,
        EntryType::FxConversion,
        EntryType::Fee,
        EntryType::TaxWithheld,
        EntryType::ComeCotas,
        EntryType::Adjustment,
    ];
    let first_acct = acct_ids[0];
    let first_asset = asset_ids[6];
    let entry_ids = store
        .with_write(false, move |tx| {
            let mut ids = Vec::new();
            let sources = [EntrySource::Import, EntrySource::Ai, EntrySource::Manual];
            for (idx, et) in entry_types.into_iter().enumerate() {
                let ne = NewLedgerEntry {
                    account_id: first_acct,
                    date: date(2026, 2, (idx as i8) + 1),
                    settlement_date: None,
                    entry_type: et,
                    asset_id: Some(first_asset),
                    quantity: Some(d("1")),
                    unit_price: Some(d("10")),
                    gross_amount: Some(d("10")),
                    fees: None,
                    tax_withheld: None,
                    net_amount: d("10"),
                    currency: Currency::brl(),
                    fx_rate: None,
                    counterpart_account_id: None,
                    related_entry_id: None,
                    external_id: None,
                    source: sources[idx % 3],
                    notes: Some("all-types".to_string()),
                };
                let fp = compute_fingerprint(&ne);
                let row = tx.insert_entry(&InsertLedgerEntry {
                    entry: ne,
                    sequence: 1,
                    fingerprint: fp,
                    created_by: "test".to_string(),
                    created_at: "2026-02-01T00:00:00Z".to_string(),
                })?;
                ids.push(row.id);
            }

            // All 4 ValuationSource variants.
            for (idx, vs) in [
                ValuationSource::Statement,
                ValuationSource::Manual,
                ValuationSource::Appraisal,
                ValuationSource::ReferenceTable,
            ]
            .into_iter()
            .enumerate()
            {
                tx.insert_valuation(&NewValuation {
                    account_id: first_acct,
                    asset_id: first_asset,
                    date: date(2026, 3, (idx as i8) + 1),
                    amount: d("100.00"),
                    currency: Currency::brl(),
                    fx_rate: None,
                    source: vs,
                    notes: None,
                    created_by: "test".to_string(),
                    created_at: "2026-03-01T00:00:00Z".to_string(),
                })?;
            }

            // All 3 Level variants in audit_log.
            for (idx, lvl) in [Level::Read, Level::Reversible, Level::Sensitive]
                .into_iter()
                .enumerate()
            {
                tx.insert_audit_entry(&NewAuditEntry {
                    at: format!("2026-03-0{}T12:00:00Z", idx + 1),
                    actor: "actor-a".to_string(),
                    capability: format!("cap_{idx}"),
                    level: lvl,
                    input: json!({}),
                    effect: json!({}),
                    reason: None,
                    undoes_id: None,
                    restore_point: None,
                })?;
            }

            // All 3 TokenProfile variants.
            for (idx, prof) in [
                TokenProfile::Full,
                TokenProfile::Unattended,
                TokenProfile::ReadOnly,
            ]
            .into_iter()
            .enumerate()
            {
                tx.insert_api_token(&NewApiToken {
                    name: format!("tok-{idx}"),
                    token_hash: format!("{idx:0>64}"),
                    profile: prof,
                    created_at: "2026-01-01T00:00:00Z".to_string(),
                })?;
            }

            Ok(ids)
        })
        .await
        .expect("insert all enum variants");
    assert_eq!(entry_ids.len(), 24);

    // Filter tests with include_voided + AuditFilter capability filter.
    let all_entries = store
        .with_read(|tx| {
            tx.list_entries(&EntryFilter {
                include_voided: true,
                limit: 5,
                offset: 2,
                ..EntryFilter::default()
            })
        })
        .await
        .expect("paginated entries");
    assert_eq!(all_entries.len(), 5);

    let all_vals = store
        .with_read(|tx| {
            tx.list_valuations(&ValuationFilter {
                include_voided: true,
                limit: 2,
                offset: 1,
                ..ValuationFilter::default()
            })
        })
        .await
        .expect("paginated valuations");
    assert_eq!(all_vals.len(), 2);

    let audit_cap = store
        .with_read(|tx| {
            tx.list_audit_entries(&AuditFilter {
                actor: None,
                capability: Some("cap_1".to_string()),
                from: None,
                to: None,
                limit: 10,
                offset: 0,
            })
        })
        .await
        .expect("filter audit by capability");
    assert_eq!(audit_cap.len(), 1);
    assert_eq!(audit_cap[0].level, Level::Reversible);

    // 5. Error paths + restore_* INSERT paths + FerrousWriteTx StoreRead delegation.
    let last_inst_id = inst_ids[6];
    let last_acct_id = acct_ids[7];
    let last_asset_id = asset_ids[21];
    let first_entry_id = entry_ids[0];
    store
        .with_write(false, move |tx| {
            // Exercise FerrousWriteTx's StoreRead delegations.
            assert!(tx.get_institution_by_name("Inst-0")?.is_some());
            assert!(
                !tx.list_institutions(&InstitutionFilter::default())?
                    .is_empty()
            );
            assert!(!tx.list_all_institutions()?.is_empty());
            assert!(tx.get_account_by_name("Acct-0")?.is_some());
            assert!(!tx.list_accounts(&AccountFilter::default())?.is_empty());
            assert!(!tx.list_all_accounts()?.is_empty());
            assert!(tx.account_last_updated_at(first_acct)?.is_some());
            assert!(
                tx.get_asset_by_kind_symbol(AssetKind::StockBr, "SYM06")?
                    .is_some()
            );
            assert!(!tx.list_assets(&AssetFilter::default())?.is_empty());
            assert!(!tx.list_all_assets()?.is_empty());
            assert!(tx.get_entry(first_entry_id)?.is_some());
            assert!(!tx.list_entries(&EntryFilter::default())?.is_empty());
            assert!(!tx.exists_active_external_id(first_acct, "nope")?);
            assert!(tx.get_valuation(1)?.is_some());
            assert!(
                tx.find_active_valuation(first_acct, first_asset, date(2026, 3, 1))?
                    .is_some()
            );
            assert!(!tx.list_valuations(&ValuationFilter::default())?.is_empty());
            assert!(!tx.list_all_active_valuations()?.is_empty());
            let _ = tx.list_positions()?;
            let _ = tx.list_holdings()?;
            let _ = tx.list_lots()?;
            assert!(tx.get_audit_entry(1)?.is_some());
            assert!(!tx.list_audit_entries(&AuditFilter::default())?.is_empty());
            assert!(tx.get_idempotency_key("missing", "a", "c")?.is_none());
            assert!(tx.get_api_token_by_hash(&format!("{:0>64}", 0))?.is_some());
            assert!(tx.get_api_token_by_name("tok-0")?.is_some());
            assert_eq!(tx.list_api_tokens()?.len(), 3);
            assert!(tx.get_setting("missing")?.is_none());
            assert!(!tx.schema_metadata()?.is_empty());
            assert_eq!(tx.sql_query("SELECT 1 AS one", 10)?.row_count, 1);

            // NotFound error paths on update/void/unvoid/mark/revoke.
            assert_eq!(
                tx.update_institution(&UpdateInstitution {
                    id: 99999,
                    name: "Nope".to_string(),
                    kind: InstitutionKind::Bank,
                    country: "BR".to_string(),
                })
                .expect_err("missing inst")
                .code,
                AppErrorCode::NotFound
            );
            assert_eq!(
                tx.update_account(&UpdateAccount {
                    id: 99999,
                    institution_id: first_inst,
                    name: "Nope".to_string(),
                    kind: AccountKind::Bank,
                    tracking_mode: TrackingMode::Balance,
                    jurisdiction: Jurisdiction::Br,
                    currency: Currency::brl(),
                    status: AccountStatus::Active,
                    history_complete_since: None,
                    synthetic_asset_id: None,
                    external_refs: json!({}),
                    notes: None,
                    updated_at: "2026-01-01T00:00:00Z".to_string(),
                })
                .expect_err("missing acct")
                .code,
                AppErrorCode::NotFound
            );
            assert_eq!(
                tx.insert_account(&NewAccount {
                    institution_id: 99999,
                    name: "BadFK".to_string(),
                    kind: AccountKind::Bank,
                    tracking_mode: TrackingMode::Balance,
                    jurisdiction: Jurisdiction::Br,
                    currency: Currency::brl(),
                    status: AccountStatus::Active,
                    history_complete_since: None,
                    synthetic_asset_id: None,
                    external_refs: json!({}),
                    notes: None,
                    created_at: "2026-01-01T00:00:00Z".to_string(),
                    updated_at: "2026-01-01T00:00:00Z".to_string(),
                })
                .expect_err("bad fk institution")
                .code,
                AppErrorCode::NotFound
            );
            assert_eq!(
                tx.update_asset(&UpdateAsset {
                    id: 99999,
                    kind: AssetKind::Cash,
                    symbol: None,
                    name: "Nope".to_string(),
                    currency: Currency::brl(),
                    identifiers: json!({}),
                    terms: json!({}),
                    reserved: false,
                    price_source: None,
                    status: AssetStatus::Active,
                    updated_at: "2026-01-01T00:00:00Z".to_string(),
                })
                .expect_err("missing asset")
                .code,
                AppErrorCode::NotFound
            );
            assert_eq!(
                tx.update_entry(&UpdateLedgerEntryFields {
                    id: 99999,
                    date: date(2026, 1, 1),
                    settlement_date: None,
                    quantity: None,
                    unit_price: None,
                    gross_amount: None,
                    fees: None,
                    tax_withheld: None,
                    net_amount: d("1"),
                    fx_rate: None,
                    notes: None,
                    fingerprint: "fp".to_string(),
                })
                .expect_err("missing entry")
                .code,
                AppErrorCode::NotFound
            );
            assert_eq!(
                tx.void_entry(99999, "2026-01-01T00:00:00Z", "a", "r")
                    .expect_err("missing void entry")
                    .code,
                AppErrorCode::NotFound
            );
            assert_eq!(
                tx.unvoid_entry(99999)
                    .expect_err("missing unvoid entry")
                    .code,
                AppErrorCode::NotFound
            );
            assert_eq!(
                tx.void_valuation(99999, "2026-01-01T00:00:00Z")
                    .expect_err("missing void val")
                    .code,
                AppErrorCode::NotFound
            );
            assert_eq!(
                tx.unvoid_valuation(99999)
                    .expect_err("missing unvoid val")
                    .code,
                AppErrorCode::NotFound
            );
            assert_eq!(
                tx.mark_audit_undone(99999, 1)
                    .expect_err("missing audit")
                    .code,
                AppErrorCode::NotFound
            );
            assert_eq!(
                tx.revoke_api_token("nope", "2026-01-01T00:00:00Z")
                    .expect_err("missing token")
                    .code,
                AppErrorCode::NotFound
            );

            // Conflict on deleting referenced account / asset.
            assert_eq!(
                tx.delete_account(first_acct)
                    .expect_err("referenced account")
                    .code,
                AppErrorCode::Conflict
            );
            assert_eq!(
                tx.delete_asset(first_asset)
                    .expect_err("referenced asset")
                    .code,
                AppErrorCode::Conflict
            );

            // restore_* INSERT paths (delete then restore snapshot).
            let inst_snap = tx.get_institution(last_inst_id)?.expect("inst snap");
            tx.delete_institution(last_inst_id)?;
            tx.restore_institution(&inst_snap)?;
            assert_eq!(tx.get_institution(last_inst_id)?, Some(inst_snap));

            let acct_snap = tx.get_account(last_acct_id)?.expect("acct snap");
            tx.delete_account(last_acct_id)?;
            tx.restore_account(&acct_snap)?;
            assert_eq!(tx.get_account(last_acct_id)?, Some(acct_snap));

            let asset_snap = tx.get_asset(last_asset_id)?.expect("asset snap");
            tx.delete_asset(last_asset_id)?;
            tx.restore_asset(&asset_snap)?;
            assert_eq!(tx.get_asset(last_asset_id)?, Some(asset_snap));

            // restore_entry UPDATE path + INSERT path (synthetic new ID).
            let mut entry_snap = tx.get_entry(first_entry_id)?.expect("entry snap");
            tx.restore_entry(&entry_snap)?;
            entry_snap.id = 900;
            entry_snap.sequence = 99;
            tx.restore_entry(&entry_snap)?;
            assert_eq!(tx.get_entry(900)?, Some(entry_snap));

            // create_restore_point validation & duplicate check.
            assert_eq!(
                tx.create_restore_point("invalid name!", "2026-01-01T00:00:00Z")
                    .expect_err("invalid rp name")
                    .code,
                AppErrorCode::ValidationFailed
            );
            tx.create_restore_point("dup-rp", "2026-01-01T00:00:00Z")?;
            assert_eq!(
                tx.create_restore_point("dup-rp", "2026-01-01T00:00:00Z")
                    .expect_err("duplicate rp name")
                    .code,
                AppErrorCode::Duplicate
            );

            Ok(())
        })
        .await
        .expect("repo edge cases");
}

// ============================================================================
// 10. Comprehensive Coverage: Migrations splitter, integrity drift & runtime
// ============================================================================

#[tokio::test]
async fn migrations_splitter_integrity_drift_rebuild_and_runtime_concurrency() {
    // 1. split_sql_statements with `--`, `/* */`, quoted semicolons, escaped quotes, trailing stmt.
    assert!(!all_migrations().is_empty());
    let script = r#"
        -- line comment with ; semicolon
        SELECT 'a;b''c;d' AS lit;
        /* block comment with ;
           multiline ; ignored */
        SELECT "col;""name" FROM t;;;
        SELECT 42
    "#;
    let stmts = split_sql_statements(script);
    assert_eq!(stmts.len(), 3);
    assert!(stmts[0].contains("'a;b''c;d'"));
    assert!(stmts[1].contains("\"col;\"\"name\""));
    assert_eq!(stmts[2], "SELECT 42");

    // 2. Plain DB rehearse_migrations + Debug formatting.
    let dir = tempdir().expect("tempdir");
    let plain_path = dir.path().join("rehearse_plain.ferrous");
    let store = FerrousStore::open_plain(&plain_path).expect("open plain");
    assert!(format!("{store:?}").contains("FerrousStore"));
    let reh = store.rehearse_migrations().expect("rehearse plain");
    assert!(reh.integrity_ok);
    assert_eq!(
        reh.applied,
        vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14]
    );
    assert_eq!(store.schema_version().expect("still v0"), 0);

    store.migrate().expect("migrate plain");

    // 3. check_integrity detects derived mismatch (position, holding, lot) and rebuild_derived fixes it.
    store
        .with_write(false, |tx| {
            let inst = tx.insert_institution(&seed_sample_institution())?;
            let acct = tx.insert_account(&seed_sample_account(inst.id))?;
            let cdb = tx.insert_asset(&NewAsset {
                kind: AssetKind::BankBond,
                symbol: Some("CDB-DRIFT".to_string()),
                name: "CDB Drift".to_string(),
                currency: Currency::brl(),
                identifiers: json!({}),
                terms: json!({}),
                reserved: false,
                price_source: None,
                status: AssetStatus::Active,
                created_at: "2026-01-01T00:00:00Z".to_string(),
                updated_at: "2026-01-01T00:00:00Z".to_string(),
            })?;
            tx.insert_entry(&seed_buy_entry(acct.id, cdb.id, 1, Some("drift-1")))?;
            // Intentionally skip replace_derived_state so position/holding/lot are out of sync!
            Ok(())
        })
        .await
        .expect("seed drifted entry");

    let drifted = store.check_integrity().expect("check drifted integrity");
    assert!(drifted.integrity_ok);
    assert!(!drifted.derived_consistent);
    assert_eq!(
        drifted.details.len(),
        3,
        "position, holding, and lot must all report drift"
    );

    store.rebuild_derived().expect("rebuild derived");
    let fixed = store.check_integrity().expect("check fixed integrity");
    assert!(fixed.integrity_ok);
    assert!(fixed.derived_consistent);
    assert!(fixed.details.is_empty());

    // 4. runtime sql_query edge cases: empty SQL, max_rows=0 default (100), >500 cap (500),
    //    all DataTypes (NULL, INT, REAL, TEXT, BOOL, BLOB), and DDL/PRAGMA write refusal.
    let empty_err = store.sql_query("   ", 10).expect_err("empty SQL must fail");
    assert_eq!(empty_err.code, AppErrorCode::ValidationFailed);

    let all_types = store
        .sql_query(
            "SELECT NULL AS n, 7 AS i, 2.5 AS r, 'txt' AS t, true AS b, x'AABB' AS bl",
            10,
        )
        .expect("all datatypes query");
    assert_eq!(all_types.row_count, 1);
    assert_eq!(
        all_types.rows[0],
        vec![
            Value::Null,
            json!(7),
            json!(2.5),
            json!("txt"),
            json!(true),
            json!("<BLOB: 2 bytes>"),
        ]
    );

    let default_cap = store
        .sql_query(
            "WITH RECURSIVE cnt(x) AS (VALUES (1) UNION ALL SELECT x + 1 FROM cnt WHERE x < 120) \
             SELECT x FROM cnt",
            0,
        )
        .expect("default max_rows query");
    assert_eq!(default_cap.row_count, SQL_QUERY_DEFAULT_MAX_ROWS);
    assert!(default_cap.truncated);

    let hard_cap = store
        .sql_query(
            "WITH RECURSIVE cnt(x) AS (VALUES (1) UNION ALL SELECT x + 1 FROM cnt WHERE x < 520) \
             SELECT x FROM cnt",
            999,
        )
        .expect("clamped max_rows query");
    assert_eq!(hard_cap.row_count, SQL_QUERY_MAX_ROWS);
    assert!(hard_cap.truncated);

    for refused in [
        "CREATE TABLE hack (id INTEGER PRIMARY KEY)",
        "ALTER TABLE institution ADD COLUMN x TEXT",
        "PRAGMA user_version = 99",
    ] {
        let err = store
            .sql_query(refused, 10)
            .expect_err("DDL / write PRAGMA must be refused");
        assert_eq!(err.code, AppErrorCode::NotSupported);
    }

    // 5. Concurrent reads across reader pool + concurrent write.
    let store = Arc::new(store);
    let r1 = store.with_read(|tx| tx.list_all_institutions());
    let r2 = store.with_read(|tx| tx.list_all_accounts());
    let r3 = store.with_read(|tx| tx.list_all_assets());
    let r4 = store.with_read(|tx| tx.list_all_active_entries());
    let w1 = store.with_write(false, |tx| {
        tx.upsert_setting("concurrent", &json!(1), "2026-12-07T00:00:00Z")
    });
    let (res1, res2, res3, res4, res_w) = tokio::join!(r1, r2, r3, r4, w1);
    assert_eq!(res1.expect("r1").len(), 1);
    assert_eq!(res2.expect("r2").len(), 1);
    assert_eq!(res3.expect("r3").len(), 1);
    assert_eq!(res4.expect("r4").len(), 1);
    res_w.expect("w1");
}
