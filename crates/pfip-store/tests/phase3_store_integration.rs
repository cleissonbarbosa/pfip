//! Phase 3 integration tests for `pfip-store` backed by FerrousDB 0.1.0.
//!
//! Covers:
//! 1. Fresh 0 -> 4 migration and `schema_metadata` describing all 34 tables + 5 views.
//! 2. Populated encrypted v3 -> v4 upgrade preserving Phase 0-2 data and unique indexes.
//! 3. Full CRUD on `allocation_policy` (including partial unique active index enforcement &
//!    archiving), `policy_target`, `cashflow_month` (upsert + restore + delete), `report`,
//!    and `decision` (including FK conflict on deleting a referenced report), plus policy
//!    integrity invariant checking (`check_integrity`).
//! 4. `search_text` with Portuguese accents across `report` and `decision`.
//! 5. Logical JSONL export & import round-trip across ALL 34 tables (binary BLOBs + Phase 3).
//! 6. Full `AppService` Phase 3 E2E (`policy_set`, `policy_get`, `allocation_get`,
//!    `contribution_simulate`, `rebalance_simulate`, `cashflow_record`, `cashflow_get`,
//!    `decision_record`, `report_create`, `report_get`, and `audit_undo` for all 4 Phase 3
//!    write capabilities) over encrypted `FerrousStore`.

use std::str::FromStr;
use std::sync::Arc;

use ferrous_db::{DataType, Database, Output};
use jiff::civil::Date;
use pfip_app::{
    Actor, AllocationPolicyStatus, AppErrorCode, AppService, BatchValidationResult,
    CashflowMonthRecord, DecisionFilter, DocumentKind, FixedClock, IdempotencyRecord,
    ImportBatchStatus, ImportEntryStatus, InsertLedgerEntry, Level, NewAccount, NewAlert,
    NewAllocationPolicy, NewApiToken, NewAsset, NewAuditEntry, NewDecision, NewDocument, NewGoal,
    NewImportBatch, NewImportDeclaredPosition, NewImportEntry, NewInstitution, NewNotification,
    NewPolicyTarget, NewReport, NewScenario, NewValuation, ReportFilter, ReportKind,
    SchemaObjectKind, SearchQuery, StoreExt, TokenProfile, UpsertAllocationClass,
    UpsertCashflowMonth, UpsertFxRate, UpsertHoliday, UpsertIndexValue, UpsertPrice,
};
use pfip_domain::{
    AccountKind, AccountStatus, AlertCondition, AlertKind, AlertSeverity, AlertSubjectKind,
    AssetKind, AssetStatus, BandType, Currency, EntrySource, EntryType, FreshnessStatus, GoalKind,
    GoalStatus, InstitutionKind, Jurisdiction, NewLedgerEntry, PolicyRules, PortfolioSnapshot,
    Quantity, SnapshotPosition, TrackingMode, ValuationMethod, ValuationSource,
    compute_fingerprint,
};
use pfip_store::migrations::{
    MIGRATION_0001_SQL, MIGRATION_0002_SQL, MIGRATION_0003_SQL, split_sql_statements,
};
use pfip_store::{CURRENT_SCHEMA_VERSION, FerrousStore};
use rust_decimal::Decimal;
use serde_json::json;
use sha2::{Digest, Sha256};
use tempfile::tempdir;

const TEST_KEY: [u8; 32] = [0xE5; 32];

fn d(s: &str) -> Decimal {
    Decimal::from_str(s).expect("valid decimal literal")
}

fn date(y: i16, m: i8, day: i8) -> Date {
    Date::new(y, m, day).expect("valid civil date")
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn sample_institution(name: &str) -> NewInstitution {
    NewInstitution {
        name: name.to_string(),
        kind: InstitutionKind::Broker,
        country: "BR".to_string(),
        created_at: "2026-01-01T12:00:00Z".to_string(),
    }
}

fn sample_account(institution_id: i64, name: &str) -> NewAccount {
    NewAccount {
        institution_id,
        name: name.to_string(),
        kind: AccountKind::Brokerage,
        tracking_mode: TrackingMode::Ledger,
        jurisdiction: Jurisdiction::Br,
        currency: Currency::brl(),
        status: AccountStatus::Active,
        history_complete_since: Some(date(2026, 1, 1)),
        synthetic_asset_id: None,
        external_refs: json!({}),
        notes: None,
        created_at: "2026-01-01T12:00:00Z".to_string(),
        updated_at: "2026-01-01T12:00:00Z".to_string(),
    }
}

fn sample_asset(kind: AssetKind, symbol: Option<&str>, name: &str) -> NewAsset {
    NewAsset {
        kind,
        symbol: symbol.map(str::to_string),
        name: name.to_string(),
        currency: Currency::brl(),
        identifiers: json!({}),
        terms: json!({}),
        reserved: false,
        price_source: Some("brapi".to_string()),
        status: AssetStatus::Active,
        created_at: "2026-01-01T12:00:00Z".to_string(),
        updated_at: "2026-01-01T12:00:00Z".to_string(),
    }
}

fn pragma_index_unique(
    conn: &mut ferrous_db::Connection,
    table: &str,
    index_name: &str,
) -> Option<i64> {
    let sql = format!("PRAGMA index_list('{table}')");
    let out = conn.execute(&sql).expect("PRAGMA index_list");
    let Output::Rows(rs) = out else {
        panic!("PRAGMA index_list returned non-rows");
    };
    let name_col = rs.columns.iter().position(|c| c == "name").unwrap_or(1);
    let uniq_col = rs.columns.iter().position(|c| c == "unique").unwrap_or(2);
    for row in &rs.rows {
        if let Some(Some(DataType::Text(n))) = row.get(name_col)
            && n == index_name
        {
            return match row.get(uniq_col) {
                Some(Some(DataType::Integer(v))) => Some(*v),
                Some(Some(DataType::Boolean(b))) => Some(i64::from(*b)),
                _ => None,
            };
        }
    }
    None
}

// ============================================================================
// 1. Fresh 0 -> 4 migration and schema metadata describing all 34 tables
// ============================================================================

#[tokio::test]
async fn fresh_migration_0_to_4_and_schema_metadata_describe_all_34_tables() {
    let store = FerrousStore::open_in_memory().expect("open in-memory");
    assert_eq!(store.schema_version().expect("initial version"), 0);

    let report = store.migrate().expect("migrate 0 -> 4");
    assert_eq!(report.from_version, 0);
    assert_eq!(report.to_version, CURRENT_SCHEMA_VERSION);
    assert!(report.applied.contains(&4), "phase 3 migration applied");
    assert_eq!(
        report.applied,
        (1..=CURRENT_SCHEMA_VERSION).collect::<Vec<u32>>()
    );
    assert_eq!(store.schema_version().expect("v4"), CURRENT_SCHEMA_VERSION);

    let integrity = store.check_integrity().expect("integrity check");
    assert!(integrity.integrity_ok);
    assert_eq!(integrity.foreign_key_violations, 0);
    assert!(integrity.derived_consistent);
    assert!(integrity.details.is_empty());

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

    for table in [
        "allocation_policy",
        "policy_target",
        "cashflow_month",
        "report",
        "decision",
    ] {
        assert!(
            schema
                .iter()
                .any(|o| o.name == table && o.kind == SchemaObjectKind::Table),
            "missing Phase 3 table {table} in schema_metadata"
        );
    }
}

// ============================================================================
// 2. Populated encrypted v3 -> v4 upgrade preserving data & unique indexes
// ============================================================================

#[tokio::test]
async fn upgrade_populated_encrypted_v3_to_v4_preserves_data_and_unique_indexes() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("upgrade_v3_v4.ferrous");

    // Step 1: Manually initialize an encrypted v3 database with Phase 0-2 rows.
    {
        let db = Database::open_encrypted(&db_path, TEST_KEY).expect("open encrypted v3");
        let mut conn = db.connect();
        conn.begin().expect("begin v1..v3");
        for script in [MIGRATION_0001_SQL, MIGRATION_0002_SQL, MIGRATION_0003_SQL] {
            for stmt in split_sql_statements(script) {
                conn.execute(&stmt).expect("execute v1..v3 stmt");
            }
        }
        conn.execute("PRAGMA user_version = 3").expect("set v3");
        conn.commit().expect("commit v1..v3");

        conn.begin().expect("begin seed v3");
        conn.execute(
            "INSERT INTO institution (name, kind, country, created_at) \
             VALUES ('Corretora V3', 'broker', 'BR', '2026-01-01T12:00:00Z')",
        )
        .expect("insert inst");
        conn.execute(
            "INSERT INTO asset (kind, symbol, name, currency, identifiers, terms, reserved, status, created_at, updated_at) \
             VALUES ('stock_br', 'V3SA3', 'Empresa V3 SA', 'BRL', '{}', '{}', false, 'active', '2026-01-01T12:00:00Z', '2026-01-01T12:00:00Z')",
        )
        .expect("insert asset");
        conn.execute(
            "INSERT INTO account (institution_id, name, kind, tracking_mode, jurisdiction, currency, status, external_refs, created_at, updated_at) \
             VALUES (1, 'Conta V3', 'brokerage', 'ledger', 'br', 'BRL', 'active', '{}', '2026-01-01T12:00:00Z', '2026-01-01T12:00:00Z')",
        )
        .expect("insert account");
        conn.execute(
            "INSERT INTO ledger_entry (account_id, date, sequence, type, asset_id, quantity, unit_price, net_amount, currency, external_id, fingerprint, source, notes, created_by, created_at) \
             VALUES (1, '2026-06-15', 1, 'buy', 1, '10', '30.00', '300.00', 'BRL', 'ext-v3-1', 'fp-v3-1', 'manual', 'Posição preservada v3', 'test', '2026-06-15T12:00:00Z')",
        )
        .expect("insert ledger_entry");
        conn.execute(
            "INSERT INTO document (sha256, filename, mime, size_bytes, content, text, kind, account_id, registered_by, registered_at) \
             VALUES ('aabbccdd', 'extrato_v3.txt', 'text/plain', 4, X'64617461', 'extrato preservado v3', 'other', 1, 'test', '2026-06-15T12:00:00Z')",
        )
        .expect("insert document");
        conn.commit().expect("commit seed v3");
    }

    // Step 2: Rehearse v3 -> v4 (live DB stays v3).
    let store = FerrousStore::open_encrypted(&db_path, TEST_KEY).expect("open store");
    assert_eq!(store.schema_version().expect("v3 version"), 3);

    let rehearsal = store
        .rehearse_migrations()
        .expect("rehearse v3 -> v4 upgrade");
    assert_eq!(rehearsal.from_version, 3);
    assert_eq!(rehearsal.to_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(
        rehearsal.applied,
        vec![4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14]
    );
    assert!(rehearsal.integrity_ok);
    assert_eq!(rehearsal.foreign_key_violations, 0);
    assert_eq!(
        store.schema_version().expect("live still v3"),
        3,
        "rehearsal must not alter live v3 database"
    );

    // Step 3: Run real upgrade v3 -> v4.
    let report = store.migrate().expect("migrate v3 -> v4");
    assert_eq!(report.from_version, 3);
    assert_eq!(report.to_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(report.applied, vec![4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14]);
    assert_eq!(report.restore_point.as_deref(), Some("pre-migration-3"));

    // Rebuild derived so check_integrity verifies derived tables too.
    store
        .rebuild_derived()
        .expect("rebuild derived after v3 -> v4");

    let integrity = store.check_integrity().expect("integrity after v3 -> v4");
    assert!(integrity.integrity_ok, "details: {:?}", integrity.details);
    assert_eq!(integrity.foreign_key_violations, 0);
    assert!(integrity.derived_consistent);

    // Step 4: Verify Phase 0-2 rows survived and existing unique indexes still hold.
    let (asset, doc) = store
        .with_read(|tx| {
            Ok((
                tx.get_asset_by_kind_symbol(AssetKind::StockBr, "V3SA3")?,
                tx.get_document_by_sha256("aabbccdd")?,
            ))
        })
        .await
        .expect("read preserved v3 rows");
    assert_eq!(asset.expect("v3 asset").name, "Empresa V3 SA");
    assert_eq!(doc.expect("v3 document").filename, "extrato_v3.txt");

    let dup_ext = store
        .with_write(false, |tx| {
            let entry = NewLedgerEntry {
                account_id: 1,
                date: date(2026, 6, 16),
                settlement_date: None,
                entry_type: EntryType::Buy,
                asset_id: Some(1),
                quantity: Some(d("1")),
                unit_price: Some(d("30.00")),
                gross_amount: Some(d("30.00")),
                fees: None,
                tax_withheld: None,
                net_amount: d("30.00"),
                currency: Currency::brl(),
                fx_rate: None,
                counterpart_account_id: None,
                related_entry_id: None,
                external_id: Some("ext-v3-1".to_string()),
                source: EntrySource::Manual,
                notes: None,
            };
            let fp = compute_fingerprint(&entry);
            tx.insert_entry(&InsertLedgerEntry {
                entry,
                sequence: 1,
                fingerprint: fp,
                created_by: "test".to_string(),
                created_at: "2026-06-16T12:00:00Z".to_string(),
            })
        })
        .await
        .expect_err("existing unique index on ledger_entry must hold after v4");
    assert_eq!(dup_ext.code, AppErrorCode::Duplicate);

    drop(store);

    // Verify PRAGMA index_list on Phase 3 partial unique index and preserved Phase 0-2 unique indexes.
    let db = Database::open_encrypted(&db_path, TEST_KEY).expect("reopen upgraded db");
    let mut conn = db.connect();
    assert_eq!(
        pragma_index_unique(
            &mut conn,
            "allocation_policy",
            "idx_allocation_policy_active"
        ),
        Some(1)
    );
    assert_eq!(
        pragma_index_unique(&mut conn, "ledger_entry", "idx_ledger_entry_external_id"),
        Some(1)
    );
    assert_eq!(
        pragma_index_unique(&mut conn, "asset", "idx_asset_kind_symbol"),
        Some(1)
    );
}

// ============================================================================
// 3. Allocation policy CRUD, partial unique active index, and integrity check
// ============================================================================

#[tokio::test]
async fn crud_allocation_policy_partial_unique_active_index_and_integrity_check() {
    let store = FerrousStore::open_in_memory().expect("open");
    store.migrate().expect("migrate");

    let (rf_id, acoes_id, caixa_id) = store
        .with_read(|tx| {
            let rf = tx
                .get_allocation_class_by_code("renda_fixa")?
                .expect("renda_fixa");
            let acoes = tx
                .get_allocation_class_by_code("acoes_br")?
                .expect("acoes_br");
            let caixa = tx.get_allocation_class_by_code("caixa")?.expect("caixa");
            Ok((rf.id, acoes.id, caixa.id))
        })
        .await
        .expect("read seeded classes");

    // 1. Insert active policy v1 (effective 2026-01-01).
    let p1 = store
        .with_write(false, move |tx| {
            tx.insert_allocation_policy(&NewAllocationPolicy {
                version: 1,
                status: AllocationPolicyStatus::Active,
                effective_from: date(2026, 1, 1),
                rules: PolicyRules {
                    band_type: BandType::Absolute,
                    benchmark: Some("CDI".to_string()),
                    ..PolicyRules::default()
                },
                text: "Política conservadora inicial.".to_string(),
                reason: Some("Política inicial".to_string()),
                created_by: "tester".to_string(),
                created_at: "2026-01-01T12:00:00Z".to_string(),
                targets: vec![
                    // Intentionally out of allocation_class_id order to verify read sorting.
                    NewPolicyTarget {
                        allocation_class_id: acoes_id,
                        target_pct: d("30"),
                        band_pct: d("5"),
                    },
                    NewPolicyTarget {
                        allocation_class_id: rf_id,
                        target_pct: d("70"),
                        band_pct: d("5"),
                    },
                ],
            })
        })
        .await
        .expect("insert active policy v1");

    assert_eq!(p1.version, 1);
    assert_eq!(p1.status, AllocationPolicyStatus::Active);
    assert_eq!(p1.targets.len(), 2);
    // Targets must be ordered by allocation_class_id ASC, id ASC.
    assert!(p1.targets[0].allocation_class_id <= p1.targets[1].allocation_class_id);

    // Active policy with 100% sum passes check_integrity.
    let ic_ok = store.check_integrity().expect("integrity check v1");
    assert!(ic_ok.integrity_ok, "details: {:?}", ic_ok.details);

    // 2. Second active policy must be rejected by partial unique index `idx_allocation_policy_active`!
    let second_active_err = store
        .with_write(false, move |tx| {
            tx.insert_allocation_policy(&NewAllocationPolicy {
                version: 2,
                status: AllocationPolicyStatus::Active,
                effective_from: date(2026, 6, 1),
                rules: PolicyRules::default(),
                text: "Conflitante".to_string(),
                reason: None,
                created_by: "tester".to_string(),
                created_at: "2026-06-01T12:00:00Z".to_string(),
                targets: vec![NewPolicyTarget {
                    allocation_class_id: caixa_id,
                    target_pct: d("100"),
                    band_pct: d("5"),
                }],
            })
        })
        .await
        .expect_err("partial unique index must reject two active policies");
    assert_eq!(second_active_err.code, AppErrorCode::Conflict);

    // 3. Duplicate version rejected with Duplicate even when archived.
    let dup_version_err = store
        .with_write(false, move |tx| {
            tx.insert_allocation_policy(&NewAllocationPolicy {
                version: 1,
                status: AllocationPolicyStatus::Archived,
                effective_from: date(2025, 1, 1),
                rules: PolicyRules::default(),
                text: "Versão duplicada".to_string(),
                reason: None,
                created_by: "tester".to_string(),
                created_at: "2025-01-01T12:00:00Z".to_string(),
                targets: vec![],
            })
        })
        .await
        .expect_err("duplicate version must fail");
    assert_eq!(dup_version_err.code, AppErrorCode::Duplicate);

    // 4. Multiple archived policies are allowed by the partial unique index!
    let (arch1, arch2) = store
        .with_write(false, move |tx| {
            let a1 = tx.insert_allocation_policy(&NewAllocationPolicy {
                version: 2,
                status: AllocationPolicyStatus::Archived,
                effective_from: date(2026, 3, 1),
                rules: PolicyRules::default(),
                text: "Rascunho arquivado 1".to_string(),
                reason: Some("revisão intermediária".to_string()),
                created_by: "tester".to_string(),
                created_at: "2026-03-01T12:00:00Z".to_string(),
                targets: vec![NewPolicyTarget {
                    allocation_class_id: rf_id,
                    target_pct: d("100"),
                    band_pct: d("5"),
                }],
            })?;
            let a2 = tx.insert_allocation_policy(&NewAllocationPolicy {
                version: 3,
                status: AllocationPolicyStatus::Archived,
                effective_from: date(2026, 6, 1),
                rules: PolicyRules::default(),
                text: "Versão futura arquivada".to_string(),
                reason: Some("ajuste semestral".to_string()),
                created_by: "tester".to_string(),
                created_at: "2026-06-01T12:00:00Z".to_string(),
                targets: vec![
                    NewPolicyTarget {
                        allocation_class_id: rf_id,
                        target_pct: d("50"),
                        band_pct: d("5"),
                    },
                    NewPolicyTarget {
                        allocation_class_id: acoes_id,
                        target_pct: d("50"),
                        band_pct: d("5"),
                    },
                ],
            })?;
            Ok((a1, a2))
        })
        .await
        .expect("multiple archived policies must be permitted");

    // 5. Attempting to activate arch2 while p1 is still active must fail with Conflict!
    let activate_conflict = store
        .with_write(false, move |tx| {
            tx.set_allocation_policy_status(arch2.id, AllocationPolicyStatus::Active)
        })
        .await
        .expect_err("activating a second policy while p1 is active must fail");
    assert_eq!(activate_conflict.code, AppErrorCode::Conflict);

    // 6. Archive p1 and activate arch2 in one transaction.
    let activated_v3 = store
        .with_write(false, move |tx| {
            tx.set_allocation_policy_status(p1.id, AllocationPolicyStatus::Archived)?;
            tx.set_allocation_policy_status(arch2.id, AllocationPolicyStatus::Active)
        })
        .await
        .expect("archive v1 and activate v3");
    assert_eq!(activated_v3.version, 3);
    assert_eq!(activated_v3.status, AllocationPolicyStatus::Active);

    // 7. Read queries: get_active_policy, get_policy_by_id, get_policy_as_of, list_policies.
    let (active, by_id, as_of_before, as_of_feb, as_of_apr, as_of_jul, all_policies) = store
        .with_read(move |tx| {
            Ok((
                tx.get_active_policy()?,
                tx.get_policy_by_id(p1.id)?,
                tx.get_policy_as_of(date(2025, 12, 31))?,
                tx.get_policy_as_of(date(2026, 2, 15))?,
                tx.get_policy_as_of(date(2026, 4, 15))?,
                tx.get_policy_as_of(date(2026, 7, 15))?,
                tx.list_policies()?,
            ))
        })
        .await
        .expect("read policy queries");

    assert_eq!(active.expect("active").version, 3);
    assert_eq!(
        by_id.expect("by_id").status,
        AllocationPolicyStatus::Archived
    );
    assert!(as_of_before.is_none());
    assert_eq!(as_of_feb.expect("as_of_feb").version, 1);
    assert_eq!(as_of_apr.expect("as_of_apr").version, 2);
    assert_eq!(as_of_jul.expect("as_of_jul").version, 3);
    assert_eq!(
        all_policies.iter().map(|p| p.version).collect::<Vec<_>>(),
        vec![3, 2, 1]
    );
    assert!(all_policies.iter().all(|p| !p.targets.is_empty()));

    // 8. delete_allocation_policy removes child policy_target rows first, then parent row.
    store
        .with_write(false, move |tx| tx.delete_allocation_policy(arch1.id))
        .await
        .expect("delete archived policy v2");
    assert!(
        store
            .with_read(move |tx| tx.get_policy_by_id(arch1.id))
            .await
            .expect("get deleted")
            .is_none()
    );

    // 9. set_allocation_policy_status on unknown id -> NotFound.
    let nf = store
        .with_write(false, |tx| {
            tx.set_allocation_policy_status(99_999, AllocationPolicyStatus::Archived)
        })
        .await
        .expect_err("unknown policy id");
    assert_eq!(nf.code, AppErrorCode::NotFound);

    // 10. Integrity check catches active policy whose targets do not sum to 100%.
    store
        .with_write(false, move |tx| {
            tx.set_allocation_policy_status(arch2.id, AllocationPolicyStatus::Archived)?;
            tx.insert_allocation_policy(&NewAllocationPolicy {
                version: 4,
                status: AllocationPolicyStatus::Active,
                effective_from: date(2026, 12, 1),
                rules: PolicyRules::default(),
                text: "Alvos incompletos para teste de integridade".to_string(),
                reason: None,
                created_by: "tester".to_string(),
                created_at: "2026-12-01T12:00:00Z".to_string(),
                targets: vec![NewPolicyTarget {
                    allocation_class_id: caixa_id,
                    target_pct: d("80"),
                    band_pct: d("5"),
                }],
            })?;
            Ok(())
        })
        .await
        .expect("insert corrupt 80% policy");

    let ic_bad = store
        .check_integrity()
        .expect("integrity check with 80% policy");
    assert!(!ic_bad.integrity_ok);
    assert!(
        ic_bad.details.iter().any(|msg| msg.contains("100%")),
        "expected policy sum detail, got: {:?}",
        ic_bad.details
    );
}

// ============================================================================
// 4. Cashflow month, Report, and Decision CRUD + FK conflict on delete_report
// ============================================================================

#[tokio::test]
async fn crud_cashflow_month_report_and_decision_with_fk_conflict() {
    let store = FerrousStore::open_in_memory().expect("open");
    store.migrate().expect("migrate");

    // --- cashflow_month ---
    let cf_created = store
        .with_write(false, |tx| {
            tx.upsert_cashflow_month(&UpsertCashflowMonth {
                month: "2026-10".to_string(),
                income: d("15000.00"),
                expenses: d("9000.00"),
                extraordinary_income: d("0"),
                extraordinary_expenses: d("500.00"),
                notes: Some("Outubro normal".to_string()),
                actor: "user-initial".to_string(),
                now_iso: "2026-11-01T10:00:00Z".to_string(),
            })
        })
        .await
        .expect("insert cashflow_month");
    assert_eq!(cf_created.created_by, "user-initial");
    assert_eq!(cf_created.created_at, "2026-11-01T10:00:00Z");
    assert_eq!(cf_created.updated_at, "2026-11-01T10:00:00Z");

    // Upsert update preserves created_by / created_at and updates updated_at + amounts.
    let cf_updated = store
        .with_write(false, |tx| {
            tx.upsert_cashflow_month(&UpsertCashflowMonth {
                month: "2026-10".to_string(),
                income: d("16500.00"),
                expenses: d("9200.00"),
                extraordinary_income: d("1500.00"),
                extraordinary_expenses: d("500.00"),
                notes: Some("Outubro revisado com bônus".to_string()),
                actor: "user-editor".to_string(),
                now_iso: "2026-11-02T15:30:00Z".to_string(),
            })
        })
        .await
        .expect("update cashflow_month");
    assert_eq!(cf_updated.created_by, "user-initial");
    assert_eq!(cf_updated.created_at, "2026-11-01T10:00:00Z");
    assert_eq!(cf_updated.updated_at, "2026-11-02T15:30:00Z");
    assert_eq!(cf_updated.income, d("16500.00"));

    // Insert two more months to test ordering (month DESC) and from/to range filtering.
    store
        .with_write(false, |tx| {
            tx.upsert_cashflow_month(&UpsertCashflowMonth {
                month: "2026-11".to_string(),
                income: d("15000.00"),
                expenses: d("8500.00"),
                extraordinary_income: d("0"),
                extraordinary_expenses: d("0"),
                notes: None,
                actor: "tester".to_string(),
                now_iso: "2026-12-01T10:00:00Z".to_string(),
            })?;
            tx.upsert_cashflow_month(&UpsertCashflowMonth {
                month: "2026-12".to_string(),
                income: d("22000.00"),
                expenses: d("11000.00"),
                extraordinary_income: d("7000.00"),
                extraordinary_expenses: d("2000.00"),
                notes: Some("Décimo terceiro".to_string()),
                actor: "tester".to_string(),
                now_iso: "2026-12-31T18:00:00Z".to_string(),
            })?;
            Ok(())
        })
        .await
        .expect("insert additional cashflow months");

    let (all_cf, range_cf) = store
        .with_read(|tx| {
            Ok((
                tx.list_cashflow_months(None, None)?,
                tx.list_cashflow_months(Some("2026-10"), Some("2026-11"))?,
            ))
        })
        .await
        .expect("list cashflow months");
    assert_eq!(
        all_cf.iter().map(|c| c.month.as_str()).collect::<Vec<_>>(),
        vec!["2026-12", "2026-11", "2026-10"]
    );
    assert_eq!(
        range_cf
            .iter()
            .map(|c| c.month.as_str())
            .collect::<Vec<_>>(),
        vec!["2026-11", "2026-10"]
    );

    // Restore snapshot (update path), delete, then restore snapshot again (re-insert path).
    let snap_cf: CashflowMonthRecord = cf_created.clone();
    let snap_cf2 = snap_cf.clone();
    store
        .with_write(false, move |tx| {
            tx.restore_cashflow_month(&snap_cf)?;
            assert_eq!(
                tx.get_cashflow_month("2026-10")?.expect("restored update"),
                snap_cf2
            );
            tx.delete_cashflow_month("2026-10")?;
            assert!(tx.get_cashflow_month("2026-10")?.is_none());
            tx.restore_cashflow_month(&snap_cf2)?;
            assert_eq!(
                tx.get_cashflow_month("2026-10")?.expect("restored insert"),
                snap_cf2
            );
            Ok(())
        })
        .await
        .expect("restore and delete cashflow_month");

    // --- report & decision ---
    let (r1, r2, d1, d2) = store
        .with_write(false, |tx| {
            let r1 = tx.insert_report(&NewReport {
                kind: ReportKind::MonthlyClose,
                title: "Fechamento de Novembro".to_string(),
                period: Some("2026-11".to_string()),
                body: "# Novembro\nCarteira dentro das bandas.".to_string(),
                data: json!({"net_worth_brl": "100000.00"}),
                created_by: "agent".to_string(),
                created_at: "2026-12-01T12:00:00Z".to_string(),
            })?;
            let r2 = tx.insert_report(&NewReport {
                kind: ReportKind::PolicyReview,
                title: "Revisão de Política Anual".to_string(),
                period: Some("2026".to_string()),
                body: "# Política\nAumentar parcela em renda fixa.".to_string(),
                data: json!({"policy_version": 2}),
                created_by: "agent".to_string(),
                created_at: "2026-12-05T12:00:00Z".to_string(),
            })?;
            let d1 = tx.insert_decision(&NewDecision {
                date: date(2026, 12, 1),
                title: "Aporte concentrado em renda fixa".to_string(),
                body: "Direcionado 100% do aporte para renda fixa pós-fixada.".to_string(),
                context: json!({"amount_brl": "5000.00"}),
                report_id: Some(r1.id),
                review_on: Some(date(2027, 3, 1)),
                created_by: "agent".to_string(),
                created_at: "2026-12-01T12:30:00Z".to_string(),
            })?;
            let d2 = tx.insert_decision(&NewDecision {
                date: date(2026, 12, 6),
                title: "Manter reserva em liquidez diária".to_string(),
                body: "Sem movimentações na reserva de emergência.".to_string(),
                context: json!({}),
                report_id: None,
                review_on: None,
                created_by: "agent".to_string(),
                created_at: "2026-12-06T09:00:00Z".to_string(),
            })?;
            Ok((r1, r2, d1, d2))
        })
        .await
        .expect("insert reports and decisions");

    // FK check: inserting a decision pointing to a non-existent report_id fails with NotFound.
    let bad_fk = store
        .with_write(false, |tx| {
            tx.insert_decision(&NewDecision {
                date: date(2026, 12, 7),
                title: "Órfã".to_string(),
                body: "Sem relatório válido".to_string(),
                context: json!({}),
                report_id: Some(99_999),
                review_on: None,
                created_by: "agent".to_string(),
                created_at: "2026-12-07T09:00:00Z".to_string(),
            })
        })
        .await
        .expect_err("decision with missing report_id must fail FK");
    assert_eq!(bad_fk.code, AppErrorCode::NotFound);

    // Filter and order verification for reports and decisions.
    let (all_reports, monthly_reports, paged_reports, all_decisions, r1_decisions, range_decisions) =
        store
            .with_read(move |tx| {
                Ok((
                    tx.list_reports(&ReportFilter::default())?,
                    tx.list_reports(&ReportFilter {
                        kind: Some(ReportKind::MonthlyClose),
                        period: Some("2026-11".to_string()),
                        limit: 0,
                        offset: 0,
                    })?,
                    tx.list_reports(&ReportFilter {
                        kind: None,
                        period: None,
                        limit: 1,
                        offset: 1,
                    })?,
                    tx.list_decisions(&DecisionFilter::default())?,
                    tx.list_decisions(&DecisionFilter {
                        report_id: Some(r1.id),
                        ..DecisionFilter::default()
                    })?,
                    tx.list_decisions(&DecisionFilter {
                        from: Some(date(2026, 12, 5)),
                        to: Some(date(2026, 12, 10)),
                        ..DecisionFilter::default()
                    })?,
                ))
            })
            .await
            .expect("list reports & decisions");

    assert_eq!(
        all_reports.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![r2.id, r1.id]
    );
    assert_eq!(monthly_reports, vec![r1.clone()]);
    assert_eq!(paged_reports, vec![r1.clone()]);

    assert_eq!(
        all_decisions.iter().map(|d| d.id).collect::<Vec<_>>(),
        vec![d2.id, d1.id]
    );
    assert_eq!(r1_decisions, vec![d1.clone()]);
    assert_eq!(range_decisions, vec![d2.clone()]);

    // FK conflict: deleting a report referenced by a decision MUST return AppErrorCode::Conflict!
    let del_conflict = store
        .with_write(false, move |tx| tx.delete_report(r1.id))
        .await
        .expect_err("deleting report referenced by decision must fail with Conflict");
    assert_eq!(del_conflict.code, AppErrorCode::Conflict);

    // After deleting the referencing decision, deleting the report succeeds.
    store
        .with_write(false, move |tx| {
            tx.delete_decision(d1.id)?;
            tx.delete_report(r1.id)?;
            Ok(())
        })
        .await
        .expect("delete decision then report");
    assert!(
        store
            .with_read(move |tx| tx.get_report(r1.id))
            .await
            .expect("read deleted report")
            .is_none()
    );
}

// ============================================================================
// 5. search_text with Portuguese accents across report & decision (+ FDB-11 check)
// ============================================================================

#[tokio::test]
async fn search_text_portuguese_accents_across_report_and_decision() {
    let store = FerrousStore::open_in_memory().expect("open");
    store.migrate().expect("migrate");

    let (rep_title, rep_body, dec_title, dec_body) = store
        .with_write(false, |tx| {
            let r1 = tx.insert_report(&NewReport {
                kind: ReportKind::PolicyReview,
                title: "Revisão de Alocação Estratégica".to_string(),
                period: Some("2026-12".to_string()),
                body: "Análise de equilíbrio entre renda fixa e bolsa brasileira.".to_string(),
                data: json!({}),
                created_by: "agent".to_string(),
                created_at: "2026-12-07T10:00:00Z".to_string(),
            })?;
            let r2 = tx.insert_report(&NewReport {
                kind: ReportKind::Custom,
                title: "Panorama Mensal".to_string(),
                period: Some("2026-12".to_string()),
                body: "Comentários gerais sobre alocação em ações brasileiras.".to_string(),
                data: json!({}),
                created_by: "agent".to_string(),
                created_at: "2026-12-07T11:00:00Z".to_string(),
            })?;
            let d1 = tx.insert_decision(&NewDecision {
                date: date(2026, 12, 7),
                title: "Alocação adicional em ações de dividendos".to_string(),
                body: "Manutenção da exposição após divulgação de resultados.".to_string(),
                context: json!({}),
                report_id: Some(r1.id),
                review_on: None,
                created_by: "agent".to_string(),
                created_at: "2026-12-07T12:00:00Z".to_string(),
            })?;
            let d2 = tx.insert_decision(&NewDecision {
                date: date(2026, 12, 8),
                title: "Revisão de liquidez".to_string(),
                body: "Mantida proteção contra inflação e variação cambial.".to_string(),
                context: json!({}),
                report_id: None,
                review_on: None,
                created_by: "agent".to_string(),
                created_at: "2026-12-08T12:00:00Z".to_string(),
            })?;
            Ok((r1, r2, d1, d2))
        })
        .await
        .expect("seed reports and decisions");

    // Unaccented query "alocacao" matches accented "Alocação" in both report and decision,
    // with title matches outranking body-only matches and tie-breaking by (entity_type, entity_id).
    let hits_all = store
        .with_read(|tx| {
            tx.search_text(&SearchQuery {
                query: "alocacao".to_string(),
                entity_types: Vec::new(),
                limit: 10,
            })
        })
        .await
        .expect("search_text alocacao");

    assert_eq!(hits_all.len(), 3);
    // dec_title (score 20+15=35, entity_type "decision") vs rep_title (score 20+15=35, entity_type "report")
    // Tie-break: "decision" < "report"!
    assert_eq!(hits_all[0].entity_type, "decision");
    assert_eq!(hits_all[0].entity_id, dec_title.id);
    assert_eq!(hits_all[0].score_rank, 35);
    assert_eq!(hits_all[1].entity_type, "report");
    assert_eq!(hits_all[1].entity_id, rep_title.id);
    assert_eq!(hits_all[1].score_rank, 35);
    // Body-only match has score 10.
    assert_eq!(hits_all[2].entity_type, "report");
    assert_eq!(hits_all[2].entity_id, rep_body.id);
    assert_eq!(hits_all[2].score_rank, 10);

    // Filter by entity_types = ["decision"] with multi-term unaccented query "inflacao variacao".
    let hits_dec = store
        .with_read(|tx| {
            tx.search_text(&SearchQuery {
                query: "inflacao variacao".to_string(),
                entity_types: vec!["decision".to_string()],
                limit: 10,
            })
        })
        .await
        .expect("search_text decision only");
    assert_eq!(hits_dec.len(), 1);
    assert_eq!(hits_dec[0].entity_type, "decision");
    assert_eq!(hits_dec[0].entity_id, dec_body.id);

    // Filter by entity_types = ["report"] with accented query "revisão estratégica".
    let hits_rep = store
        .with_read(|tx| {
            tx.search_text(&SearchQuery {
                query: "revisão estratégica".to_string(),
                entity_types: vec!["report".to_string()],
                limit: 10,
            })
        })
        .await
        .expect("search_text report only");
    assert_eq!(hits_rep.len(), 1);
    assert_eq!(hits_rep[0].entity_type, "report");
    assert_eq!(hits_rep[0].entity_id, rep_title.id);

    // FERROUSDB(FDB-11): Verify Phase 3 FULLTEXT indexes work for exact accented terms and
    // confirm accent-sensitivity in FerrousDB 0.1.0.
    let fts_rep_acc = store
        .sql_query(
            "SELECT id FROM report WHERE FTS_MATCH(title, 'Alocação')",
            10,
        )
        .expect("FTS_MATCH report accented");
    assert_eq!(fts_rep_acc.row_count, 1);
    let fts_rep_plain = store
        .sql_query(
            "SELECT id FROM report WHERE FTS_MATCH(title, 'alocacao')",
            10,
        )
        .expect("FTS_MATCH report unaccented");
    assert_eq!(
        fts_rep_plain.row_count, 0,
        "FDB-11: FerrousDB 0.1.0 FTS_MATCH on report is accent-sensitive"
    );
    let fts_dec_acc = store
        .sql_query(
            "SELECT id FROM decision WHERE FTS_MATCH(title, 'Alocação')",
            10,
        )
        .expect("FTS_MATCH decision accented");
    assert_eq!(fts_dec_acc.row_count, 1);
}

// ============================================================================
// 6. Logical export & import round-trip across ALL 34 tables
// ============================================================================

#[tokio::test]
async fn logical_export_and_import_round_trip_all_34_tables() {
    let dir = tempdir().expect("tempdir");
    let src_path = dir.path().join("src_34.ferrous");
    let dst_path = dir.path().join("dst_34.ferrous");
    let export_dir = dir.path().join("export_34");

    let src = FerrousStore::open_encrypted(&src_path, TEST_KEY).expect("open src");
    src.migrate().expect("migrate src");

    let expected_blob: Vec<u8> = vec![0x25, 0x50, 0x44, 0x46, 0x00, 0xFF, 0x10, 0x20, 0xDE, 0xAD];
    let blob_clone = expected_blob.clone();

    let (doc_id, active_policy_id, report_id, decision_id) = src
        .with_write(false, move |tx| {
            // Phase 0 + 1 + 2 tables (29)
            let inst = tx.insert_institution(&sample_institution("Corretora 34"))?;
            let (custom_class, _) = tx.upsert_allocation_class(&UpsertAllocationClass {
                id: None,
                code: "credito_34".to_string(),
                name: "Crédito 34".to_string(),
                sort_order: 34,
                archived: false,
            })?;
            let rf_class = tx
                .get_allocation_class_by_code("renda_fixa")?
                .expect("renda_fixa");
            tx.set_asset_kind_class(AssetKind::CorporateBond, custom_class.id)?;

            let asset =
                tx.insert_asset(&sample_asset(AssetKind::BankBond, Some("CDB-34"), "CDB 34"))?;
            tx.set_asset_allocation_class(asset.id, Some(custom_class.id))?;
            let acct = tx.insert_account(&sample_account(inst.id, "Conta 34"))?;

            let doc = tx.insert_document(&NewDocument {
                sha256: sha256_hex(&blob_clone),
                filename: "extrato_34.pdf".to_string(),
                mime: "application/pdf".to_string(),
                size_bytes: blob_clone.len() as i64,
                content: blob_clone,
                text: Some("extrato completo 34 tabelas".to_string()),
                kind: DocumentKind::TradeStatement,
                account_id: Some(acct.id),
                period_start: Some(date(2026, 12, 1)),
                period_end: Some(date(2026, 12, 31)),
                registered_by: "tester".to_string(),
                registered_at: "2026-12-08T10:00:00Z".to_string(),
            })?;

            let mut batch = tx.insert_import_batch(&NewImportBatch {
                document_id: doc.id,
                status: ImportBatchStatus::Draft,
                importer: Some("b3_trades".to_string()),
                created_by: "tester".to_string(),
                created_at: "2026-12-08T10:01:00Z".to_string(),
                period_start: Some(date(2026, 12, 1)),
                period_end: Some(date(2026, 12, 31)),
                new_assets: Vec::new(),
                validation: BatchValidationResult::default(),
            })?;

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
                external_id: Some("exp34-1".to_string()),
                source: EntrySource::Import,
                notes: Some("Nota 34".to_string()),
            };
            let fp = compute_fingerprint(&buy_entry);
            let le = tx.insert_entry(&InsertLedgerEntry {
                entry: buy_entry,
                sequence: 1,
                fingerprint: fp,
                created_by: "tester".to_string(),
                created_at: "2026-12-01T12:00:00Z".to_string(),
            })?;
            tx.link_ledger_entry_import(le.id, batch.id, doc.id)?;

            let mut ie = tx.insert_import_entries(&[NewImportEntry {
                batch_id: batch.id,
                line_no: 1,
                payload: json!({"account_id": acct.id, "type": "buy"}),
                source_ref: Some("linha 1".to_string()),
                status: ImportEntryStatus::Pending,
                issues: Vec::new(),
            }])?[0]
                .clone();
            ie.status = ImportEntryStatus::Committed;
            ie.ledger_entry_id = Some(le.id);
            tx.update_import_entry(&ie)?;
            tx.upsert_import_declared_positions(
                batch.id,
                &[NewImportDeclaredPosition {
                    account_id: acct.id,
                    asset_ref: "CDB-34".to_string(),
                    date: date(2026, 12, 7),
                    quantity: d("1"),
                }],
            )?;
            batch.status = ImportBatchStatus::Committed;
            batch.committed_at = Some("2026-12-08T10:02:00Z".to_string());
            batch.committed_by = Some("tester".to_string());
            tx.update_import_batch(&batch)?;

            tx.insert_valuation(&NewValuation {
                account_id: acct.id,
                asset_id: asset.id,
                date: date(2026, 12, 1),
                amount: d("1005.00"),
                currency: Currency::brl(),
                fx_rate: None,
                source: ValuationSource::Manual,
                notes: None,
                created_by: "tester".to_string(),
                created_at: "2026-12-01T12:00:00Z".to_string(),
            })?;
            tx.insert_audit_entry(&NewAuditEntry {
                at: "2026-12-01T12:00:00Z".to_string(),
                actor: "tester".to_string(),
                capability: "entry_record".to_string(),
                level: Level::Reversible,
                input: json!({}),
                effect: json!({}),
                reason: None,
                undoes_id: None,
                restore_point: None,
            })?;
            tx.put_idempotency_key(&IdempotencyRecord {
                key: "idem-34".to_string(),
                actor: "tester".to_string(),
                capability: "entry_record".to_string(),
                result: json!({"ok": true}),
                created_at: "2026-12-01T12:00:00Z".to_string(),
            })?;
            tx.insert_api_token(&NewApiToken {
                name: "tok-34".to_string(),
                token_hash: "deadbeef34".to_string(),
                profile: TokenProfile::Full,
                created_at: "2026-12-01T12:00:00Z".to_string(),
            })?;
            tx.upsert_setting("base_currency", &json!("BRL"), "2026-12-01T12:00:00Z")?;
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
            tx.increment_market_usage("brapi", "2026-12", 4)?;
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
            let run = tx.insert_routine_run("daily_snapshot", "2026-12-07T20:15:00Z")?;
            tx.finish_routine_run(
                run.id,
                "2026-12-07T20:15:01Z",
                "ok",
                &json!({"date": "2026-12-07"}),
                None,
            )?;
            tx.insert_dashboard_session(
                "dash-sess-hash-34",
                "2026-12-07T12:00:00Z",
                "2026-12-07T20:00:00Z",
            )?;
            tx.insert_login_code(
                "dash-code-hash-34",
                "2026-12-07T12:00:00Z",
                "2026-12-07T12:01:00Z",
            )?;

            // Phase 3 tables (5): allocation_policy, policy_target, cashflow_month, report, decision
            tx.insert_allocation_policy(&NewAllocationPolicy {
                version: 1,
                status: AllocationPolicyStatus::Archived,
                effective_from: date(2026, 1, 1),
                rules: PolicyRules::default(),
                text: "Política v1 arquivada".to_string(),
                reason: Some("inicial".to_string()),
                created_by: "tester".to_string(),
                created_at: "2026-01-01T12:00:00Z".to_string(),
                targets: vec![NewPolicyTarget {
                    allocation_class_id: rf_class.id,
                    target_pct: d("100"),
                    band_pct: d("5"),
                }],
            })?;
            let pol_active = tx.insert_allocation_policy(&NewAllocationPolicy {
                version: 2,
                status: AllocationPolicyStatus::Active,
                effective_from: date(2026, 6, 1),
                rules: PolicyRules {
                    benchmark: Some("IPCA+6%".to_string()),
                    ..PolicyRules::default()
                },
                text: "Política v2 ativa".to_string(),
                reason: Some("diversificação".to_string()),
                created_by: "tester".to_string(),
                created_at: "2026-06-01T12:00:00Z".to_string(),
                targets: vec![
                    NewPolicyTarget {
                        allocation_class_id: rf_class.id,
                        target_pct: d("60"),
                        band_pct: d("5"),
                    },
                    NewPolicyTarget {
                        allocation_class_id: custom_class.id,
                        target_pct: d("40"),
                        band_pct: d("5"),
                    },
                ],
            })?;
            tx.upsert_cashflow_month(&UpsertCashflowMonth {
                month: "2026-12".to_string(),
                income: d("18000.00"),
                expenses: d("10000.00"),
                extraordinary_income: d("2000.00"),
                extraordinary_expenses: d("500.00"),
                notes: Some("Fechamento dezembro".to_string()),
                actor: "tester".to_string(),
                now_iso: "2026-12-08T12:00:00Z".to_string(),
            })?;
            let rep = tx.insert_report(&NewReport {
                kind: ReportKind::MonthlyClose,
                title: "Fechamento Dezembro 2026".to_string(),
                period: Some("2026-12".to_string()),
                body: "# Resumo\nTudo conferido.".to_string(),
                data: json!({"investable_brl": "1010.00"}),
                created_by: "tester".to_string(),
                created_at: "2026-12-08T12:05:00Z".to_string(),
            })?;
            let dec = tx.insert_decision(&NewDecision {
                date: date(2026, 12, 8),
                title: "Aportar em crédito privado".to_string(),
                body: "Seguindo a política v2.".to_string(),
                context: json!({"policy_version": 2}),
                report_id: Some(rep.id),
                review_on: Some(date(2027, 6, 8)),
                created_by: "tester".to_string(),
                created_at: "2026-12-08T12:10:00Z".to_string(),
            })?;

            // Phase 5 tables, so that every exported table has a row.
            let alert = tx.insert_alert(&NewAlert {
                condition: AlertCondition {
                    kind: AlertKind::MonthClose,
                    severity: AlertSeverity::Attention,
                    group_key: "month_close:2026-11".to_string(),
                    subject_kind: AlertSubjectKind::Month,
                    subject_ref: "2026-11".to_string(),
                    subject_label: "novembro de 2026".to_string(),
                    title: "Fechamento de novembro de 2026".to_string(),
                    body: "O mês terminou.".to_string(),
                    data: json!({ "month": "2026-11" }),
                },
                created_by: "system:month_close_ready".to_string(),
                created_at: "2026-12-08T12:20:00Z".to_string(),
            })?;
            tx.insert_notification(&NewNotification {
                channel: "telegram".to_string(),
                alert_id: Some(alert.id),
                report_id: None,
                severity: AlertSeverity::Attention,
                created_at: "2026-12-08T12:20:00Z".to_string(),
                next_attempt_at: "2026-12-08T12:20:00Z".to_string(),
            })?;
            tx.insert_goal(&NewGoal {
                name: "Meta fictícia".to_string(),
                kind: GoalKind::Amount,
                scope: "investable".to_string(),
                target_amount: Some(Decimal::from(100_000)),
                currency: Currency::new("BRL").expect("currency"),
                target_date: None,
                priority: 0,
                params: serde_json::json!({}),
                notes: None,
                status: GoalStatus::Active,
                created_by: "user".to_string(),
                created_at: "2026-12-08T12:20:00Z".to_string(),
            })?;
            tx.insert_scenario(&NewScenario {
                name: "Cenário fictício".to_string(),
                storage: "scenario-1.ferrous".to_string(),
                base_at: "2026-12-08T12:20:00Z".to_string(),
                notes: None,
                created_by: "user".to_string(),
                created_at: "2026-12-08T12:20:00Z".to_string(),
            })?;

            Ok((doc.id, pol_active.id, rep.id, dec.id))
        })
        .await
        .expect("seed all 39 tables");

    src.rebuild_derived().expect("rebuild derived");

    // Export all 43 tables (the Phase 7 tax tables and `wallet_reading` are covered in the
    // phase 7 and phase 8 store tests).
    let manifest = src
        .export_logical(&export_dir, "2026-12-08T13:00:00Z")
        .expect("export logical 43 tables");
    assert_eq!(manifest.schema_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(manifest.tables.len(), 43);
    let later_phase_tables = [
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
        "every single one of the 39 Phase 0-6 tables must have >= 1 exported row: {:?}",
        manifest
            .tables
            .iter()
            .filter(|t| !later_phase_tables.contains(&t.table.as_str()) && t.row_count == 0)
            .map(|t| &t.table)
            .collect::<Vec<_>>()
    );

    // Import into freshly migrated encrypted v4 database.
    let dst = FerrousStore::open_encrypted(&dst_path, TEST_KEY).expect("open dst");
    dst.migrate().expect("migrate dst");
    let report = dst.import_logical(&export_dir).expect("import logical");
    assert_eq!(report.schema_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(report.tables_imported, 43);
    assert!(report.integrity_ok);

    // Verify binary BLOB + all 5 Phase 3 tables round-tripped identically.
    let (got_doc, got_active_pol, got_all_pols, got_cf, got_rep, got_dec) = dst
        .with_read(move |tx| {
            Ok((
                tx.get_document_with_content(doc_id)?,
                tx.get_active_policy()?,
                tx.list_policies()?,
                tx.get_cashflow_month("2026-12")?,
                tx.get_report(report_id)?,
                tx.get_decision(decision_id)?,
            ))
        })
        .await
        .expect("read imported Phase 3 data");

    assert_eq!(got_doc.expect("doc").content, expected_blob);
    let active = got_active_pol.expect("active policy");
    assert_eq!(active.id, active_policy_id);
    assert_eq!(active.version, 2);
    assert_eq!(active.targets.len(), 2);
    assert_eq!(got_all_pols.len(), 2);
    assert_eq!(got_cf.expect("cashflow").income, d("18000.00"));
    assert_eq!(got_rep.expect("report").title, "Fechamento Dezembro 2026");
    let dec = got_dec.expect("decision");
    assert_eq!(dec.report_id, Some(report_id));
    assert_eq!(dec.review_on, Some(date(2027, 6, 8)));
}

// ============================================================================
// 7. Full AppService Phase 3 E2E + audit_undo over encrypted FerrousStore
// ============================================================================

#[tokio::test]
async fn app_service_phase3_e2e_and_audit_undo_over_encrypted_ferrous_store() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("phase3_e2e.ferrous");

    let store = Arc::new(FerrousStore::open_encrypted(&db_path, TEST_KEY).expect("open encrypted"));
    store.migrate().expect("migrate");

    let clock = Arc::new(FixedClock::from_date(date(2026, 12, 8)));
    let service = AppService::new(store.clone(), clock);
    let actor = Actor::token("phase3-agent");

    // Seed institution, account, 2 assets (stock_br + bank_bond), buys, dividend, and prices.
    let inst = service
        .call_json(
            "institution_upsert",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "name": "Corretora Fase 3",
                "kind": "broker",
                "country": "BR"
            }),
        )
        .await
        .expect("institution_upsert");
    let inst_id = inst["institution"]["id"].as_i64().expect("inst_id");

    let acct = service
        .call_json(
            "account_upsert",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "institution_id": inst_id,
                "name": "Conta Principal F3",
                "kind": "brokerage",
                "tracking_mode": "ledger",
                "jurisdiction": "br",
                "currency": "BRL"
            }),
        )
        .await
        .expect("account_upsert");
    let acct_id = acct["account"]["id"].as_i64().expect("acct_id");

    let stock = service
        .call_json(
            "asset_upsert",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "kind": "stock_br",
                "symbol": "FASE3",
                "name": "Ação Sintética Fase 3",
                "currency": "BRL"
            }),
        )
        .await
        .expect("stock upsert");
    let stock_id = stock["asset"]["id"].as_i64().expect("stock_id");

    let fii = service
        .call_json(
            "asset_upsert",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "kind": "fii",
                "symbol": "FIIF11",
                "name": "Fundo Imobiliário Fase 3",
                "currency": "BRL"
            }),
        )
        .await
        .expect("fii upsert");
    let fii_id = fii["asset"]["id"].as_i64().expect("fii_id");

    // Buy R$ 6,000 of stock and R$ 4,000 of FII + R$ 200 dividend in 2026-12.
    service
        .call_json(
            "entry_record",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "entries": [
                    {
                        "account_id": acct_id,
                        "date": "2026-12-02",
                        "type": "deposit",
                        "net_amount": "10000.00",
                        "currency": "BRL",
                        "source": "manual"
                    },
                    {
                        "account_id": acct_id,
                        "date": "2026-12-03",
                        "type": "buy",
                        "asset_id": stock_id,
                        "quantity": "100",
                        "unit_price": "60.00",
                        "gross_amount": "6000.00",
                        "net_amount": "6000.00",
                        "currency": "BRL",
                        "source": "manual"
                    },
                    {
                        "account_id": acct_id,
                        "date": "2026-12-03",
                        "type": "buy",
                        "asset_id": fii_id,
                        "quantity": "40",
                        "unit_price": "100.00",
                        "gross_amount": "4000.00",
                        "net_amount": "4000.00",
                        "currency": "BRL",
                        "source": "manual"
                    },
                    {
                        "account_id": acct_id,
                        "date": "2026-12-05",
                        "type": "dividend",
                        "asset_id": stock_id,
                        "gross_amount": "200.00",
                        "net_amount": "200.00",
                        "currency": "BRL",
                        "source": "manual"
                    }
                ]
            }),
        )
        .await
        .expect("entry_record batch");

    service
        .call_json(
            "price_record",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "asset_id": stock_id,
                "date": "2026-12-08",
                "close": "60.00",
                "currency": "BRL"
            }),
        )
        .await
        .expect("price stock");
    service
        .call_json(
            "price_record",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "asset_id": fii_id,
                "date": "2026-12-08",
                "close": "100.00",
                "currency": "BRL"
            }),
        )
        .await
        .expect("price fii");

    // 1. dry_run rollback check on policy_set, then real policy_set v1 & v2.
    let pol_dry = service
        .call_json(
            "policy_set",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "effective_from": "2026-01-01",
                "targets": [
                    { "class_code": "fiis", "target_pct": "50", "band_pct": "5" },
                    { "class_code": "acoes_br", "target_pct": "50", "band_pct": "5" }
                ],
                "text": "Simulação dry_run.",
                "confirm": true,
                "reason": "Simulação",
                "dry_run": true
            }),
        )
        .await
        .expect("policy_set dry_run");
    assert_eq!(pol_dry["dry_run"], json!(true));
    assert!(pol_dry["audit_id"].is_null());
    assert!(
        store
            .with_read(|tx| tx.get_active_policy())
            .await
            .expect("get_active_policy after dry_run")
            .is_none()
    );

    // policy_set v1 (50% fiis, 50% acoes_br), then policy_set v2 (60% fiis, 40% acoes_br).
    let pol1 = service
        .call_json(
            "policy_set",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "effective_from": "2026-01-01",
                "targets": [
                    { "class_code": "fiis", "target_pct": "50", "band_pct": "5" },
                    { "class_code": "acoes_br", "target_pct": "50", "band_pct": "5" }
                ],
                "text": "Política inicial equilibrada.",
                "confirm": true,
                "reason": "Definição inicial da política"
            }),
        )
        .await
        .expect("policy_set v1");
    assert_eq!(pol1["policy"]["version"], json!(1));
    assert!(pol1["archived_version"].is_null());

    let pol2 = service
        .call_json(
            "policy_set",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "effective_from": "2026-12-01",
                "targets": [
                    { "class_code": "fiis", "target_pct": "60", "band_pct": "5" },
                    { "class_code": "acoes_br", "target_pct": "40", "band_pct": "5" }
                ],
                "text": "Aumento de FIIs para 60%.",
                "confirm": true,
                "reason": "Ajuste conservador"
            }),
        )
        .await
        .expect("policy_set v2");
    assert_eq!(pol2["policy"]["version"], json!(2));
    assert_eq!(pol2["archived_version"], json!(1));
    let pol2_audit_id = pol2["audit_id"].as_i64().expect("pol2 audit_id");

    // 2. policy_get (active + historical as_of)
    let pol_active = service
        .call_json(
            "policy_get",
            actor.clone(),
            TokenProfile::ReadOnly,
            json!({}),
        )
        .await
        .expect("policy_get active");
    assert_eq!(pol_active["policy"]["version"], json!(2));
    assert_eq!(pol_active["history"].as_array().expect("history").len(), 2);

    let pol_hist = service
        .call_json(
            "policy_get",
            actor.clone(),
            TokenProfile::ReadOnly,
            json!({ "as_of": "2026-06-01" }),
        )
        .await
        .expect("policy_get as_of");
    assert_eq!(pol_hist["policy"]["version"], json!(1));

    // 3. allocation_get (current: 60% acoes_br = 6000, 40% fii = 4000 vs target 40%/60% -> both out of band!)
    let alloc = service
        .call_json(
            "allocation_get",
            actor.clone(),
            TokenProfile::ReadOnly,
            json!({ "as_of": "2026-12-08" }),
        )
        .await
        .expect("allocation_get");
    assert_eq!(alloc["policy_version"], json!(2));
    assert_eq!(alloc["classes_out_of_band"], json!(2));

    // 4. contribution_simulate (R$ 2,000 -> directed 100% to underweight fii)
    let contrib = service
        .call_json(
            "contribution_simulate",
            actor.clone(),
            TokenProfile::ReadOnly,
            json!({
                "amount": "2000.00",
                "as_of": "2026-12-08"
            }),
        )
        .await
        .expect("contribution_simulate");
    assert_eq!(contrib["policy_version"], json!(2));
    let contrib_classes = contrib["classes"].as_array().expect("contrib classes");
    let fii_contrib = contrib_classes
        .iter()
        .find(|c| c["class_code"] == "fiis")
        .expect("fiis row");
    assert_eq!(
        d(fii_contrib["allocated_amount_brl"]
            .as_str()
            .expect("allocated_amount_brl")),
        d("2000")
    );

    // 5. rebalance_simulate (sell 2000 acoes_br, buy 2000 fii)
    let rebal = service
        .call_json(
            "rebalance_simulate",
            actor.clone(),
            TokenProfile::ReadOnly,
            json!({
                "mode": "to_target",
                "as_of": "2026-12-08"
            }),
        )
        .await
        .expect("rebalance_simulate");
    assert_eq!(
        d(rebal["total_sell_brl"].as_str().expect("total_sell_brl")),
        d("2000")
    );
    assert_eq!(
        d(rebal["total_buy_brl"].as_str().expect("total_buy_brl")),
        d("2000")
    );

    // 6. cashflow_record (create + update) & cashflow_get
    let cf1 = service
        .call_json(
            "cashflow_record",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "month": "2026-12",
                "income": "15000.00",
                "expenses": "8000.00",
                "notes": "Primeiro lançamento"
            }),
        )
        .await
        .expect("cashflow_record create");
    assert_eq!(cf1["created"], json!(true));
    assert_eq!(
        d(cf1["month"]["savings"].as_str().expect("savings")),
        d("7000")
    );
    assert_eq!(
        d(cf1["month"]["passive_income"]
            .as_str()
            .expect("passive_income")),
        d("200")
    );
    let cf1_audit_id = cf1["audit_id"].as_i64().expect("cf1 audit_id");

    let cf2 = service
        .call_json(
            "cashflow_record",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "month": "2026-12",
                "income": "16000.00",
                "expenses": "8500.00",
                "notes": "Revisado"
            }),
        )
        .await
        .expect("cashflow_record update");
    assert_eq!(cf2["created"], json!(false));
    assert_eq!(
        d(cf2["month"]["savings"].as_str().expect("savings")),
        d("7500")
    );
    let cf2_audit_id = cf2["audit_id"].as_i64().expect("cf2 audit_id");

    let cf_get = service
        .call_json(
            "cashflow_get",
            actor.clone(),
            TokenProfile::ReadOnly,
            json!({ "from": "2026-01", "to": "2026-12" }),
        )
        .await
        .expect("cashflow_get");
    assert_eq!(cf_get["months"].as_array().expect("months").len(), 1);
    assert_eq!(
        d(cf_get["months"][0]["income"].as_str().expect("income")),
        d("16000")
    );

    // 7. report_create, decision_record (linked), report_get, search_text
    let rep = service
        .call_json(
            "report_create",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "kind": "monthly_close",
                "title": "Relatório de Fechamento Dezembro",
                "period": "2026-12",
                "body": "# Dezembro\nAlocação revisada para renda fixa.",
                "data": { "investable_brl": "10000.00" }
            }),
        )
        .await
        .expect("report_create");
    let rep_id = rep["report"]["id"].as_i64().expect("rep_id");
    let rep_audit_id = rep["audit_id"].as_i64().expect("rep audit_id");

    let dec = service
        .call_json(
            "decision_record",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "title": "Direcionar próximo aporte para renda fixa",
                "body": "Renda fixa está 20 pp abaixo do alvo na política v2.",
                "context": { "policy_version": 2 },
                "report_id": rep_id,
                "review_on": "2027-03-08"
            }),
        )
        .await
        .expect("decision_record");
    let dec_id = dec["decision"]["id"].as_i64().expect("dec_id");
    let dec_audit_id = dec["audit_id"].as_i64().expect("dec audit_id");

    let rep_got = service
        .call_json(
            "report_get",
            actor.clone(),
            TokenProfile::ReadOnly,
            json!({ "id": rep_id }),
        )
        .await
        .expect("report_get");
    assert_eq!(rep_got["report"]["id"], json!(rep_id));
    assert_eq!(rep_got["decisions"].as_array().expect("decisions").len(), 1);
    assert_eq!(rep_got["decisions"][0]["id"], json!(dec_id));

    let search = service
        .call_json(
            "search_text",
            actor.clone(),
            TokenProfile::ReadOnly,
            json!({
                "query": "alocacao",
                "entity_types": ["report", "decision"]
            }),
        )
        .await
        .expect("search_text via AppService");
    assert_eq!(search["items"].as_array().expect("items").len(), 1);
    assert_eq!(search["items"][0]["entity_type"], json!("report"));

    // 8. audit_undo for ALL 4 Phase 3 write capabilities!

    // 8a. Attempting to undo report_create while linked decision still exists must fail with Conflict!
    let rep_undo_conflict = service
        .call_json(
            "audit_undo",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "audit_id": rep_audit_id,
                "confirm": true,
                "reason": "tentativa antes de desfazer decisão"
            }),
        )
        .await
        .expect_err("undoing report_create while decision references it must conflict");
    assert_eq!(rep_undo_conflict.code, AppErrorCode::Conflict);

    // 8b. Undo decision_record -> decision removed.
    service
        .call_json(
            "audit_undo",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "audit_id": dec_audit_id,
                "confirm": true,
                "reason": "desfazer decisão de teste"
            }),
        )
        .await
        .expect("undo decision_record");
    assert!(
        store
            .with_read(move |tx| tx.get_decision(dec_id))
            .await
            .expect("get_decision")
            .is_none()
    );

    // 8c. Undo report_create -> report now removed cleanly!
    service
        .call_json(
            "audit_undo",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "audit_id": rep_audit_id,
                "confirm": true,
                "reason": "desfazer relatório de teste"
            }),
        )
        .await
        .expect("undo report_create");
    assert!(
        store
            .with_read(move |tx| tx.get_report(rep_id))
            .await
            .expect("get_report")
            .is_none()
    );

    // 8d. Undo cashflow_record (update -> restores 15000/8000, then create -> removes month).
    service
        .call_json(
            "audit_undo",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "audit_id": cf2_audit_id,
                "confirm": true,
                "reason": "reverter atualização de fluxo de caixa"
            }),
        )
        .await
        .expect("undo cashflow update");
    let cf_restored = store
        .with_read(|tx| tx.get_cashflow_month("2026-12"))
        .await
        .expect("read restored cashflow")
        .expect("cashflow exists");
    assert_eq!(cf_restored.income, d("15000.00"));
    assert_eq!(cf_restored.expenses, d("8000.00"));

    service
        .call_json(
            "audit_undo",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "audit_id": cf1_audit_id,
                "confirm": true,
                "reason": "remover fluxo de caixa criado"
            }),
        )
        .await
        .expect("undo cashflow create");
    assert!(
        store
            .with_read(|tx| tx.get_cashflow_month("2026-12"))
            .await
            .expect("read deleted cashflow")
            .is_none()
    );

    // 8e. Undo policy_set v2 -> deletes v2 and reactivates v1!
    service
        .call_json(
            "audit_undo",
            actor.clone(),
            TokenProfile::Full,
            json!({
                "audit_id": pol2_audit_id,
                "confirm": true,
                "reason": "voltar para política v1"
            }),
        )
        .await
        .expect("undo policy_set v2");

    let pol_after_undo = service
        .call_json("policy_get", actor, TokenProfile::ReadOnly, json!({}))
        .await
        .expect("policy_get after undo");
    assert_eq!(pol_after_undo["policy"]["version"], json!(1));
    assert_eq!(pol_after_undo["policy"]["status"], json!("active"));
    assert_eq!(
        pol_after_undo["history"].as_array().expect("history").len(),
        1
    );

    // Final integrity check on encrypted database.
    let integrity = store.check_integrity().expect("final integrity check");
    assert!(integrity.integrity_ok, "details: {:?}", integrity.details);
    assert_eq!(integrity.foreign_key_violations, 0);
    assert!(integrity.derived_consistent);
}
