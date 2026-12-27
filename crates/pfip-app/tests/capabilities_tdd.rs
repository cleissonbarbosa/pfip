use std::collections::BTreeSet;
use std::io::Write;
use std::sync::{Arc, Mutex};

use jiff::civil::date;
use pfip_app::capabilities::{
    account::{AccountList, AccountListInput, AccountUpsert, AccountUpsertInput},
    asset::{
        AssetGet, AssetGetInput, AssetSearch, AssetSearchInput, AssetUpsert, AssetUpsertInput,
    },
    audit::{
        AuditList, AuditListInput, AuditUndo, AuditUndoInput, RestorePointCreate,
        RestorePointCreateInput, RestorePointList, RestorePointListInput,
    },
    context::{OverviewGet, OverviewGetInput, SchemaGet, SchemaGetInput, SqlQuery, SqlQueryInput},
    entry::{
        EntryList, EntryListInput, EntryRecord, EntryRecordInput, EntryUpdate, EntryUpdateInput,
        EntryVoid, EntryVoidInput,
    },
    institution::{
        InstitutionList, InstitutionListInput, InstitutionUpsert, InstitutionUpsertInput,
    },
    portfolio::{NetworthGet, NetworthGetInput, PositionList, PositionListInput},
    valuation::{ValuationList, ValuationListInput, ValuationRecord, ValuationRecordInput},
};
use pfip_app::{
    Actor, AppError, AppErrorCode, AppService, CallOptions, CapabilityRegistry, Clock, Ctx,
    FixedClock, InMemoryStore, Level, SystemClock, TokenProfile, Toolset, token,
};
use pfip_domain::{
    AccountKind, AccountStatus, AssetKind, Currency, DomainError, DomainErrorCode, EntrySource,
    EntryType, FreshnessStatus, GroupBy, InstitutionKind, Jurisdiction, NewLedgerEntry, Quantity,
    Scope, TrackingMode, ValuationSource,
};
use rust_decimal::Decimal;
use rust_decimal::prelude::FromStr;
use serde_json::json;

fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).expect("valid test decimal")
}

fn test_service() -> (AppService, Arc<InMemoryStore>) {
    let store = Arc::new(InMemoryStore::new());
    let clock = Arc::new(FixedClock::from_date(date(2026, 12, 7)));
    let service = AppService::new(store.clone(), clock);
    (service, store)
}

fn actor() -> Actor {
    Actor::token("claude-test")
}

async fn seed_broker_and_stock(service: &AppService) -> (i64, i64, i64) {
    let inst = service
        .execute::<InstitutionUpsert>(
            actor(),
            TokenProfile::Full,
            InstitutionUpsertInput {
                id: None,
                name: "Corretora Aurora".into(),
                kind: InstitutionKind::Broker,
                country: "BR".into(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("seed institution");

    let acct = service
        .execute::<AccountUpsert>(
            actor(),
            TokenProfile::Full,
            AccountUpsertInput {
                id: None,
                institution_id: inst.institution.id,
                name: "Aurora Ações BR".into(),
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
        .expect("seed account");

    let asset = service
        .execute::<AssetUpsert>(
            actor(),
            TokenProfile::Full,
            AssetUpsertInput {
                id: None,
                kind: AssetKind::StockBr,
                symbol: Some("EXEM3".into()),
                name: "Exemplo S.A. ON".into(),
                currency: Currency::brl(),
                identifiers: None,
                terms: None,
                reserved: Some(false),
                price_source: None,
                status: None,
                risk: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("seed asset");

    (inst.institution.id, acct.account.id, asset.asset.id)
}

fn buy_entry(
    account_id: i64,
    asset_id: i64,
    d: jiff::civil::Date,
    qty: &str,
    price: &str,
    fees: &str,
) -> NewLedgerEntry {
    let q = dec(qty);
    let p = dec(price);
    let f = dec(fees);
    let gross = q * p;
    let net = gross + f;
    NewLedgerEntry {
        account_id,
        date: d,
        settlement_date: None,
        entry_type: EntryType::Buy,
        asset_id: Some(asset_id),
        quantity: Some(q),
        unit_price: Some(p),
        gross_amount: Some(gross),
        fees: Some(f),
        tax_withheld: None,
        net_amount: net,
        currency: Currency::brl(),
        fx_rate: None,
        counterpart_account_id: None,
        related_entry_id: None,
        external_id: None,
        source: EntrySource::Manual,
        notes: None,
    }
}

fn sell_entry(
    account_id: i64,
    asset_id: i64,
    d: jiff::civil::Date,
    qty: &str,
    price: &str,
    fees: &str,
) -> NewLedgerEntry {
    let q = dec(qty);
    let p = dec(price);
    let f = dec(fees);
    let gross = q * p;
    let net = gross - f;
    NewLedgerEntry {
        account_id,
        date: d,
        settlement_date: None,
        entry_type: EntryType::Sell,
        asset_id: Some(asset_id),
        quantity: Some(q),
        unit_price: Some(p),
        gross_amount: Some(gross),
        fees: Some(f),
        tax_withheld: None,
        net_amount: net,
        currency: Currency::brl(),
        fx_rate: None,
        counterpart_account_id: None,
        related_entry_id: None,
        external_id: None,
        source: EntrySource::Manual,
        notes: None,
    }
}

// ============================================================================
// 1. Registry & contract metadata tests
// ============================================================================

#[test]
fn registry_contains_all_22_phase0_capabilities_with_valid_metadata() {
    let reg = CapabilityRegistry::phase0();
    assert_eq!(reg.len(), 22, "Phase 0 must expose exactly 22 capabilities");

    let expected: Vec<(&str, Level)> = vec![
        ("overview_get", Level::Read),
        ("schema_get", Level::Read),
        ("sql_query", Level::Read),
        ("institution_list", Level::Read),
        ("institution_upsert", Level::Reversible),
        ("account_list", Level::Read),
        ("account_upsert", Level::Reversible),
        ("asset_search", Level::Read),
        ("asset_get", Level::Read),
        ("asset_upsert", Level::Reversible),
        ("entry_list", Level::Read),
        ("entry_record", Level::Reversible),
        ("entry_update", Level::Reversible),
        ("entry_void", Level::Sensitive),
        ("valuation_record", Level::Reversible),
        ("valuation_list", Level::Read),
        ("networth_get", Level::Read),
        ("position_list", Level::Read),
        ("audit_list", Level::Read),
        ("audit_undo", Level::Sensitive),
        ("restore_point_create", Level::Reversible),
        ("restore_point_list", Level::Read),
    ];

    let actual_names: Vec<&str> = reg.list().iter().map(|m| m.name).collect();
    let expected_names: Vec<&str> = expected.iter().map(|(n, _)| *n).collect();
    assert_eq!(actual_names, expected_names);

    let unique: BTreeSet<&str> = actual_names.iter().copied().collect();
    assert_eq!(unique.len(), 22);

    for (name, level) in expected {
        let meta = reg.get(name).expect("capability present in registry");
        assert_eq!(meta.level, level, "level mismatch for {name}");
        assert_eq!(meta.toolset, Toolset::Core);
        assert_eq!(meta.phase, 0);
        assert!(!meta.title.trim().is_empty(), "empty title for {name}");
        assert!(
            meta.description.trim().len() >= 20,
            "description too short for {name}"
        );
        assert_eq!(meta.annotations.read_only_hint, level == Level::Read);
        assert_eq!(meta.annotations.destructive_hint, level == Level::Sensitive);
        assert!(
            meta.input_schema.is_object(),
            "input_schema must be JSON object for {name}"
        );
        assert!(
            meta.output_schema.is_object(),
            "output_schema must be JSON object for {name}"
        );
    }
}

#[test]
fn app_error_codes_serialize_to_exact_10_contract_values() {
    let cases = [
        (AppErrorCode::ValidationFailed, "validation_failed"),
        (AppErrorCode::NotFound, "not_found"),
        (AppErrorCode::Duplicate, "duplicate"),
        (AppErrorCode::InsufficientPosition, "insufficient_position"),
        (AppErrorCode::Conflict, "conflict"),
        (AppErrorCode::ConfirmationRequired, "confirmation_required"),
        (AppErrorCode::StaleData, "stale_data"),
        (AppErrorCode::LimitExceeded, "limit_exceeded"),
        (AppErrorCode::NotSupported, "not_supported"),
        (AppErrorCode::Internal, "internal"),
    ];
    for (code, expected) in cases {
        assert_eq!(code.as_str(), expected);
        assert_eq!(serde_json::to_value(code).unwrap(), json!(expected));
    }
}

// ============================================================================
// 2. Context capabilities: overview_get, schema_get, sql_query
// ============================================================================

#[tokio::test]
async fn overview_get_returns_phase0_summary_and_quality() {
    let (service, _) = test_service();
    let out = service
        .execute::<OverviewGet>(actor(), TokenProfile::Full, OverviewGetInput {})
        .await
        .expect("overview_get succeeds on empty portfolio");

    assert_eq!(out.net_worth.amount, Decimal::ZERO);
    assert_eq!(out.investable.amount, Decimal::ZERO);
    assert_eq!(out.change_30d_pct, None);
    assert_eq!(out.policy, None);
    assert_eq!(out.pending.import_batches, 0);
    assert_eq!(out.pending.alerts_total, 0);
    assert_eq!(out.pending.darfs_due, 0);
    assert_eq!(out.quality.as_of, date(2026, 12, 7));
}

#[tokio::test]
async fn schema_get_lists_tables_views_and_approx_warning_with_filter() {
    let (service, _) = test_service();
    let all = service
        .execute::<SchemaGet>(actor(), TokenProfile::Full, SchemaGetInput::default())
        .await
        .expect("schema_get succeeds");
    assert!(all.objects.iter().any(|o| o.name == "v_entry"));
    assert!(all.objects.iter().any(|o| o.name == "v_position"));
    assert!(all.approx_warning.contains("_approx"));

    let filtered = service
        .execute::<SchemaGet>(
            actor(),
            TokenProfile::Full,
            SchemaGetInput {
                filter: Some("v_position".into()),
                ..Default::default()
            },
        )
        .await
        .expect("filtered schema_get succeeds");
    assert_eq!(filtered.objects.len(), 1);
    assert_eq!(filtered.objects[0].name, "v_position");
}

#[tokio::test]
async fn sql_query_executes_read_only_and_enforces_limits() {
    let (service, _) = test_service();
    let ok = service
        .execute::<SqlQuery>(
            actor(),
            TokenProfile::Full,
            SqlQueryInput {
                sql: "SELECT 1".into(),
                max_rows: Some(10),
            },
        )
        .await
        .expect("SELECT succeeds");
    assert_eq!(ok.row_count, 1);
    assert!(!ok.truncated);

    let too_many = service
        .execute::<SqlQuery>(
            actor(),
            TokenProfile::Full,
            SqlQueryInput {
                sql: "SELECT 1".into(),
                max_rows: Some(501),
            },
        )
        .await
        .expect_err("max_rows > 500 must fail");
    assert_eq!(too_many.code, AppErrorCode::LimitExceeded);

    let write_attempt = service
        .execute::<SqlQuery>(
            actor(),
            TokenProfile::Full,
            SqlQueryInput {
                sql: "DELETE FROM institution".into(),
                max_rows: None,
            },
        )
        .await
        .expect_err("write SQL must be rejected");
    assert_eq!(write_attempt.code, AppErrorCode::NotSupported);
}

// ============================================================================
// 3. Institution capabilities: institution_upsert, institution_list
// ============================================================================

#[tokio::test]
async fn institution_upsert_and_list_crud_validation_and_pagination() {
    let (service, _) = test_service();

    // Invalid country code (must be 2 letters)
    let bad = service
        .execute::<InstitutionUpsert>(
            actor(),
            TokenProfile::Full,
            InstitutionUpsertInput {
                id: None,
                name: "Banco Inválido".into(),
                kind: InstitutionKind::Bank,
                country: "BRA".into(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("3-letter country rejected");
    assert_eq!(bad.code, AppErrorCode::ValidationFailed);
    assert_eq!(bad.field.as_deref(), Some("country"));

    // Create 3 institutions
    let created = service
        .execute::<InstitutionUpsert>(
            actor(),
            TokenProfile::Full,
            InstitutionUpsertInput {
                id: None,
                name: "Banco Boreal".into(),
                kind: InstitutionKind::Bank,
                country: "br".into(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create institution");
    assert!(created.created);
    assert_eq!(created.institution.country, "BR");
    assert!(created.audit_id.is_some());

    // Duplicate name rejected
    let dup = service
        .execute::<InstitutionUpsert>(
            actor(),
            TokenProfile::Full,
            InstitutionUpsertInput {
                id: None,
                name: "Banco Boreal".into(),
                kind: InstitutionKind::Bank,
                country: "BR".into(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("duplicate institution name");
    assert_eq!(dup.code, AppErrorCode::Duplicate);

    // Update by id
    let updated = service
        .execute::<InstitutionUpsert>(
            actor(),
            TokenProfile::Full,
            InstitutionUpsertInput {
                id: Some(created.institution.id),
                name: "Banco Boreal S.A.".into(),
                kind: InstitutionKind::Bank,
                country: "BR".into(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("update institution");
    assert!(!updated.created);
    assert_eq!(updated.institution.name, "Banco Boreal S.A.");

    // Add second institution and test filtering + pagination
    service
        .execute::<InstitutionUpsert>(
            actor(),
            TokenProfile::Full,
            InstitutionUpsertInput {
                id: None,
                name: "Broker Norte".into(),
                kind: InstitutionKind::Broker,
                country: "US".into(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create second institution");

    let page1 = service
        .execute::<InstitutionList>(
            actor(),
            TokenProfile::Full,
            InstitutionListInput {
                kind: None,
                country: None,
                limit: Some(1),
                cursor: None,
            },
        )
        .await
        .expect("list page 1");
    assert_eq!(page1.items.len(), 1);
    assert!(page1.page.next_cursor.is_some());

    let page2 = service
        .execute::<InstitutionList>(
            actor(),
            TokenProfile::Full,
            InstitutionListInput {
                kind: None,
                country: None,
                limit: Some(1),
                cursor: page1.page.next_cursor,
            },
        )
        .await
        .expect("list page 2");
    assert_eq!(page2.items.len(), 1);
    assert_eq!(page2.page.next_cursor, None);

    let only_us = service
        .execute::<InstitutionList>(
            actor(),
            TokenProfile::Full,
            InstitutionListInput {
                kind: Some(InstitutionKind::Broker),
                country: Some("US".into()),
                limit: None,
                cursor: None,
            },
        )
        .await
        .expect("filter by kind & country");
    assert_eq!(only_us.items.len(), 1);
    assert_eq!(only_us.items[0].name, "Broker Norte");
}

// ============================================================================
// 4. Account capabilities: account_upsert (incl. synthetic asset), account_list
// ============================================================================

#[tokio::test]
async fn account_upsert_creates_synthetic_asset_for_balance_account_and_lists() {
    let (service, _) = test_service();
    let inst = service
        .execute::<InstitutionUpsert>(
            actor(),
            TokenProfile::Full,
            InstitutionUpsertInput {
                id: None,
                name: "Banco Solar".into(),
                kind: InstitutionKind::Bank,
                country: "BR".into(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create bank");

    let bal_acct = service
        .execute::<AccountUpsert>(
            actor(),
            TokenProfile::Full,
            AccountUpsertInput {
                id: None,
                institution_id: inst.institution.id,
                name: "Conta Corrente Solar".into(),
                kind: AccountKind::Bank,
                tracking_mode: TrackingMode::Balance,
                jurisdiction: Jurisdiction::Br,
                currency: Currency::brl(),
                status: None,
                history_complete_since: None,
                external_refs: None,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create balance account");
    assert!(bal_acct.created);
    let synth_id = bal_acct
        .account
        .synthetic_asset_id
        .expect("balance account must auto-create and link synthetic_asset_id");

    // Verify synthetic asset exists in catalog
    let synth_asset = service
        .execute::<AssetGet>(
            actor(),
            TokenProfile::Full,
            AssetGetInput {
                id: Some(synth_id),
                kind: None,
                symbol: None,
            },
        )
        .await
        .expect("synthetic asset readable via asset_get");
    assert_eq!(synth_asset.asset.kind, AssetKind::Cash);

    // Record a valuation and verify account_list reports last_updated_at
    service
        .execute::<ValuationRecord>(
            actor(),
            TokenProfile::Full,
            ValuationRecordInput {
                account_id: bal_acct.account.id,
                asset_id: synth_id,
                date: date(2026, 12, 5),
                amount: dec("15000.00"),
                currency: Currency::brl(),
                fx_rate: None,
                source: ValuationSource::Statement,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("record balance valuation");

    let listed = service
        .execute::<AccountList>(
            actor(),
            TokenProfile::Full,
            AccountListInput {
                tracking_mode: Some(TrackingMode::Balance),
                ..AccountListInput::default()
            },
        )
        .await
        .expect("account_list");
    assert_eq!(listed.items.len(), 1);
    assert_eq!(
        listed.items[0].last_updated_at.as_deref(),
        Some("2026-12-05")
    );
}

// ============================================================================
// 5. Asset capabilities: asset_upsert, asset_get, asset_search
// ============================================================================

#[tokio::test]
async fn asset_upsert_get_and_search() {
    let (service, _) = test_service();
    let created = service
        .execute::<AssetUpsert>(
            actor(),
            TokenProfile::Full,
            AssetUpsertInput {
                id: None,
                kind: AssetKind::Fii,
                symbol: Some("FIIX11".into()),
                name: "Fundo Imobiliário Exemplo".into(),
                currency: Currency::brl(),
                identifiers: Some(json!({"cnpj": "00.000.000/0001-00"})),
                terms: None,
                reserved: Some(false),
                price_source: None,
                status: None,
                risk: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create FII");
    assert!(created.created);

    let by_sym = service
        .execute::<AssetGet>(
            actor(),
            TokenProfile::Full,
            AssetGetInput {
                id: None,
                kind: Some(AssetKind::Fii),
                symbol: Some("FIIX11".into()),
            },
        )
        .await
        .expect("get by kind + symbol");
    assert_eq!(by_sym.asset.id, created.asset.id);

    let missing = service
        .execute::<AssetGet>(
            actor(),
            TokenProfile::Full,
            AssetGetInput {
                id: None,
                kind: Some(AssetKind::Fii),
                symbol: Some("FIIX12".into()),
            },
        )
        .await
        .expect_err("missing asset returns not_found");
    assert_eq!(missing.code, AppErrorCode::NotFound);

    let invalid = service
        .execute::<AssetGet>(actor(), TokenProfile::Full, AssetGetInput::default())
        .await
        .expect_err("missing lookup key fails validation");
    assert_eq!(invalid.code, AppErrorCode::ValidationFailed);

    let found = service
        .execute::<AssetSearch>(
            actor(),
            TokenProfile::Full,
            AssetSearchInput {
                query: Some("Exemplo".into()),
                kind: Some(AssetKind::Fii),
                ..AssetSearchInput::default()
            },
        )
        .await
        .expect("asset_search");
    assert_eq!(found.items.len(), 1);
    assert_eq!(found.items[0].symbol.as_deref(), Some("FIIX11"));
}

// ============================================================================
// 6. Entry capabilities: entry_record (atomic!), entry_list, entry_update, entry_void
// ============================================================================

#[tokio::test]
async fn entry_record_atomic_rollback_on_second_entry_failure() {
    let (service, _) = test_service();
    let (_, acct_id, asset_id) = seed_broker_and_stock(&service).await;

    // Batch with valid buy (100) followed by invalid sell (200) must roll back EVERYTHING
    let err = service
        .execute::<EntryRecord>(
            actor(),
            TokenProfile::Full,
            EntryRecordInput {
                entries: vec![
                    buy_entry(acct_id, asset_id, date(2026, 11, 1), "100", "10.00", "2.00"),
                    sell_entry(acct_id, asset_id, date(2026, 11, 2), "200", "12.00", "1.00"),
                ],
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("oversell must fail atomically");
    assert_eq!(err.code, AppErrorCode::InsufficientPosition);

    let list = service
        .execute::<EntryList>(actor(), TokenProfile::Full, EntryListInput::default())
        .await
        .expect("entry_list after rollback");
    assert!(
        list.items.is_empty(),
        "rolled back batch must persist zero entries"
    );
}

#[tokio::test]
async fn entry_record_update_and_void_reprocess_positions() {
    let (service, _) = test_service();
    let (_, acct_id, asset_id) = seed_broker_and_stock(&service).await;

    // Record buy 100 @ 10.00 + 2.00 fee => qty 100, avg_price 10.02
    let rec = service
        .execute::<EntryRecord>(
            actor(),
            TokenProfile::Full,
            EntryRecordInput {
                entries: vec![buy_entry(
                    acct_id,
                    asset_id,
                    date(2026, 11, 1),
                    "100",
                    "10.00",
                    "2.00",
                )],
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("record buy");
    assert_eq!(rec.created_ids.len(), 1);
    assert_eq!(rec.position_effects.len(), 1);
    assert_eq!(rec.position_effects[0].quantity_before, Quantity::zero());
    assert_eq!(
        rec.position_effects[0].quantity_after,
        Quantity::new(dec("100"))
    );
    assert_eq!(rec.position_effects[0].avg_price_after, Some(dec("10.02")));

    let entry_id = rec.created_ids[0];

    // Update quantity to 200 @ 10.00 + 2.00 fee (gross 2000, net 2002) => avg_price 10.01
    let upd = service
        .execute::<EntryUpdate>(
            actor(),
            TokenProfile::Full,
            EntryUpdateInput {
                id: entry_id,
                date: None,
                settlement_date: None,
                quantity: Some(dec("200")),
                unit_price: None,
                gross_amount: Some(dec("2000.00")),
                fees: None,
                tax_withheld: None,
                net_amount: Some(dec("2002.00")),
                fx_rate: None,
                notes: Some("Quantidade corrigida pela nota".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("update entry");
    assert_eq!(upd.entry.quantity, Some(dec("200")));
    assert_eq!(
        upd.position_effects[0].quantity_before,
        Quantity::new(dec("100"))
    );
    assert_eq!(
        upd.position_effects[0].quantity_after,
        Quantity::new(dec("200"))
    );
    assert_eq!(upd.position_effects[0].avg_price_after, Some(dec("10.01")));

    // Void entry (with confirm + reason) => qty returns to 0, entry still exists when include_voided=true
    let voided = service
        .execute::<EntryVoid>(
            actor(),
            TokenProfile::Full,
            EntryVoidInput {
                id: entry_id,
                confirm: true,
                reason: Some("Lançamento duplicado por engano".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("void entry");
    assert!(voided.entry.is_voided());
    assert_eq!(voided.position_effects[0].quantity_after, Quantity::zero());

    let active_entries = service
        .execute::<EntryList>(actor(), TokenProfile::Full, EntryListInput::default())
        .await
        .expect("list active entries");
    assert!(active_entries.items.is_empty());

    let all_entries = service
        .execute::<EntryList>(
            actor(),
            TokenProfile::Full,
            EntryListInput {
                include_voided: true,
                ..EntryListInput::default()
            },
        )
        .await
        .expect("list including voided");
    assert_eq!(all_entries.items.len(), 1);
    assert!(all_entries.items[0].is_voided());

    // Double void fails with conflict
    let double_void = service
        .execute::<EntryVoid>(
            actor(),
            TokenProfile::Full,
            EntryVoidInput {
                id: entry_id,
                confirm: true,
                reason: Some("Tentativa repetida".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("double void must return conflict");
    assert_eq!(double_void.code, AppErrorCode::Conflict);
}

// ============================================================================
// 7. Valuations, networth_get & position_list (incl. quality blocks)
// ============================================================================

#[tokio::test]
async fn networth_and_position_list_separate_investable_and_report_missing_quality() {
    let (service, _) = test_service();
    let (inst_id, acct_id, stock_id) = seed_broker_and_stock(&service).await;

    // Second asset: RealEstate (excluded from investable)
    let home = service
        .execute::<AssetUpsert>(
            actor(),
            TokenProfile::Full,
            AssetUpsertInput {
                id: None,
                kind: AssetKind::RealEstate,
                symbol: None,
                name: "Apartamento Residencial".into(),
                currency: Currency::brl(),
                identifiers: None,
                terms: None,
                reserved: Some(false),
                price_source: None,
                status: None,
                risk: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create real estate");

    // Third asset: Stock with position but NO valuation (must appear in quality.missing)
    let unvalued = service
        .execute::<AssetUpsert>(
            actor(),
            TokenProfile::Full,
            AssetUpsertInput {
                id: None,
                kind: AssetKind::StockBr,
                symbol: Some("SEMV3".into()),
                name: "Sem Valor S.A.".into(),
                currency: Currency::brl(),
                identifiers: None,
                terms: None,
                reserved: Some(false),
                price_source: None,
                status: None,
                risk: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create unvalued stock");

    let personal_acct = service
        .execute::<AccountUpsert>(
            actor(),
            TokenProfile::Full,
            AccountUpsertInput {
                id: None,
                institution_id: inst_id,
                name: "Bens Pessoais".into(),
                kind: AccountKind::PersonalAssets,
                tracking_mode: TrackingMode::Ledger,
                jurisdiction: Jurisdiction::Br,
                currency: Currency::brl(),
                status: None,
                history_complete_since: None,
                external_refs: None,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create personal assets account");

    // Buy 100 EXEM3 @ 10.00 (cost 1000), 50 SEMV3 @ 20.00 (cost 1000)
    service
        .execute::<EntryRecord>(
            actor(),
            TokenProfile::Full,
            EntryRecordInput {
                entries: vec![
                    buy_entry(acct_id, stock_id, date(2026, 12, 1), "100", "10.00", "0.00"),
                    buy_entry(
                        acct_id,
                        unvalued.asset.id,
                        date(2026, 12, 1),
                        "50",
                        "20.00",
                        "0.00",
                    ),
                ],
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("record buys");

    // Valuations: EXEM3 worth 1200.00, RealEstate worth 500000.00, SEMV3 has NO valuation
    service
        .execute::<ValuationRecord>(
            actor(),
            TokenProfile::Full,
            ValuationRecordInput {
                account_id: acct_id,
                asset_id: stock_id,
                date: date(2026, 12, 6),
                amount: dec("1200.00"),
                currency: Currency::brl(),
                fx_rate: None,
                source: ValuationSource::Manual,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("valuate stock");

    service
        .execute::<ValuationRecord>(
            actor(),
            TokenProfile::Full,
            ValuationRecordInput {
                account_id: personal_acct.account.id,
                asset_id: home.asset.id,
                date: date(2026, 12, 1),
                amount: dec("500000.00"),
                currency: Currency::brl(),
                fx_rate: None,
                source: ValuationSource::Appraisal,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("valuate real estate");

    // valuation_list returns both
    let vals = service
        .execute::<ValuationList>(actor(), TokenProfile::Full, ValuationListInput::default())
        .await
        .expect("valuation_list");
    assert_eq!(vals.items.len(), 2);

    // networth_get
    let nw = service
        .execute::<NetworthGet>(
            actor(),
            TokenProfile::Full,
            NetworthGetInput {
                as_of: Some(date(2026, 12, 7)),
                group_by: Some(GroupBy::Account),
                scope: Some(Scope::Total),
            },
        )
        .await
        .expect("networth_get");
    assert_eq!(nw.net_worth.value.amount, dec("501200.00"));
    assert_eq!(nw.investable.value.amount, dec("1200.00"));
    assert_eq!(nw.net_worth.quality.missing.len(), 1);
    assert_eq!(
        nw.net_worth.quality.missing[0].asset_id,
        Some(unvalued.asset.id)
    );
    assert!(
        nw.changes
            .iter()
            .all(|c| c.amount.is_none() && c.pct.is_none())
    );

    // position_list
    let pos = service
        .execute::<PositionList>(
            actor(),
            TokenProfile::Full,
            PositionListInput {
                account_id: Some(acct_id),
                ..PositionListInput::default()
            },
        )
        .await
        .expect("position_list");
    assert_eq!(pos.items.len(), 2);
    let valued_item = pos.items.iter().find(|p| p.asset_id == stock_id).unwrap();
    assert_eq!(valued_item.value_brl, Some(dec("1200.00")));
    assert_eq!(valued_item.unrealized_gain_brl, Some(dec("200.00")));
    assert_eq!(valued_item.freshness, FreshnessStatus::Fresh);

    let missing_item = pos
        .items
        .iter()
        .find(|p| p.asset_id == unvalued.asset.id)
        .unwrap();
    assert_eq!(missing_item.freshness, FreshnessStatus::Missing);
    assert_eq!(pos.quality.missing.len(), 1);
}

// ============================================================================
// 8. Cross-cutting: dry_run, idempotency_key (7-day window), audit_list, audit_undo
// ============================================================================

#[tokio::test]
async fn dry_run_simulates_without_persisting_data_or_audit() {
    let (service, _) = test_service();
    let dry = service
        .execute::<InstitutionUpsert>(
            actor(),
            TokenProfile::Full,
            InstitutionUpsertInput {
                id: None,
                name: "Simulada S.A.".into(),
                kind: InstitutionKind::Broker,
                country: "BR".into(),
                dry_run: true,
                idempotency_key: None,
            },
        )
        .await
        .expect("dry_run succeeds");
    assert!(dry.dry_run);
    assert_eq!(dry.audit_id, None);
    assert_eq!(dry.institution.name, "Simulada S.A.");

    let list = service
        .execute::<InstitutionList>(actor(), TokenProfile::Full, InstitutionListInput::default())
        .await
        .expect("institution_list");
    assert!(list.items.is_empty());

    let audits = service
        .execute::<AuditList>(actor(), TokenProfile::Full, AuditListInput::default())
        .await
        .expect("audit_list");
    assert!(audits.items.is_empty());
}

#[tokio::test]
async fn idempotency_key_deduplicates_within_7_days() {
    let (service, _) = test_service();
    let input = InstitutionUpsertInput {
        id: None,
        name: "Corretora Idempotente".into(),
        kind: InstitutionKind::Broker,
        country: "BR".into(),
        dry_run: false,
        idempotency_key: Some("req-idem-001".into()),
    };

    let first = service
        .execute::<InstitutionUpsert>(actor(), TokenProfile::Full, input.clone())
        .await
        .expect("first call succeeds");
    let second = service
        .execute::<InstitutionUpsert>(actor(), TokenProfile::Full, input)
        .await
        .expect("replayed call returns same result");

    assert_eq!(first, second);

    let list = service
        .execute::<InstitutionList>(actor(), TokenProfile::Full, InstitutionListInput::default())
        .await
        .expect("institution_list");
    assert_eq!(list.items.len(), 1);

    let audits = service
        .execute::<AuditList>(actor(), TokenProfile::Full, AuditListInput::default())
        .await
        .expect("audit_list");
    assert_eq!(audits.items.len(), 1);
}

#[tokio::test]
async fn audit_undo_reverts_writes_and_rejects_double_undo_with_conflict() {
    let (service, _) = test_service();
    let (_, acct_id, asset_id) = seed_broker_and_stock(&service).await;

    // Record a buy entry
    let rec = service
        .execute::<EntryRecord>(
            actor(),
            TokenProfile::Full,
            EntryRecordInput {
                entries: vec![buy_entry(
                    acct_id,
                    asset_id,
                    date(2026, 12, 1),
                    "50",
                    "10.00",
                    "0.00",
                )],
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("record buy");
    let rec_audit_id = rec.audit_id.expect("audit_id present");

    // Undo the buy entry
    let undone = service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: rec_audit_id,
                confirm: true,
                reason: Some("Desfazendo compra lançada na conta errada".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("audit_undo succeeds");
    assert_eq!(undone.undone_audit_id, rec_audit_id);
    assert!(undone.audit_id.is_some());

    // Position is now empty & entry is voided (not deleted!)
    let active_entries = service
        .execute::<EntryList>(actor(), TokenProfile::Full, EntryListInput::default())
        .await
        .expect("active entries");
    assert!(active_entries.items.is_empty());

    let all_entries = service
        .execute::<EntryList>(
            actor(),
            TokenProfile::Full,
            EntryListInput {
                include_voided: true,
                ..EntryListInput::default()
            },
        )
        .await
        .expect("all entries");
    assert_eq!(all_entries.items.len(), 1);
    assert!(all_entries.items[0].is_voided());

    // Double undo fails with conflict
    let double = service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: rec_audit_id,
                confirm: true,
                reason: Some("Tentando desfazer novamente".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("double undo rejected");
    assert_eq!(double.code, AppErrorCode::Conflict);
}

#[tokio::test]
async fn restore_point_create_and_list() {
    let (service, _) = test_service();
    let created = service
        .execute::<RestorePointCreate>(
            actor(),
            TokenProfile::Full,
            RestorePointCreateInput {
                name: "pre-onboarding".into(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create restore point");
    assert_eq!(created.restore_point.name, "pre-onboarding");
    assert!(created.audit_id.is_some());

    let list = service
        .execute::<RestorePointList>(actor(), TokenProfile::Full, RestorePointListInput {})
        .await
        .expect("list restore points");
    assert_eq!(list.items.len(), 1);
    assert_eq!(list.items[0].name, "pre-onboarding");
}

// ============================================================================
// 9. Security: Sensitive confirmation gate, token profiles, log privacy
// ============================================================================

#[tokio::test]
async fn sensitive_capabilities_require_confirm_and_non_empty_reason() {
    let (service, _) = test_service();
    let (_, acct_id, asset_id) = seed_broker_and_stock(&service).await;

    let rec = service
        .execute::<EntryRecord>(
            actor(),
            TokenProfile::Full,
            EntryRecordInput {
                entries: vec![buy_entry(
                    acct_id,
                    asset_id,
                    date(2026, 12, 1),
                    "10",
                    "10.00",
                    "0.00",
                )],
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("record buy");
    let entry_id = rec.created_ids[0];

    // Missing confirm => confirmation_required with preview
    let no_confirm = service
        .execute::<EntryVoid>(
            actor(),
            TokenProfile::Full,
            EntryVoidInput {
                id: entry_id,
                confirm: false,
                reason: Some("Motivo".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("must require confirm");
    assert_eq!(no_confirm.code, AppErrorCode::ConfirmationRequired);
    assert!(!no_confirm.message.trim().is_empty());

    // confirm=true but empty reason => confirmation_required
    let empty_reason = service
        .execute::<EntryVoid>(
            actor(),
            TokenProfile::Full,
            EntryVoidInput {
                id: entry_id,
                confirm: true,
                reason: Some("   ".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("must require non-empty reason");
    assert_eq!(empty_reason.code, AppErrorCode::ConfirmationRequired);
}

#[tokio::test]
async fn read_only_and_unattended_profiles_block_phase0_writes() {
    let (service, _) = test_service();

    for profile in [TokenProfile::ReadOnly, TokenProfile::Unattended] {
        let write_err = service
            .execute::<InstitutionUpsert>(
                actor(),
                profile,
                InstitutionUpsertInput {
                    id: None,
                    name: "Bloqueada".into(),
                    kind: InstitutionKind::Bank,
                    country: "BR".into(),
                    dry_run: false,
                    idempotency_key: None,
                },
            )
            .await
            .expect_err("profile must block write");
        assert_eq!(write_err.code, AppErrorCode::NotSupported);

        let sensitive_err = service
            .execute::<AuditUndo>(
                actor(),
                profile,
                AuditUndoInput {
                    audit_id: 1,
                    confirm: true,
                    reason: Some("Teste".into()),
                    dry_run: false,
                    idempotency_key: None,
                },
            )
            .await
            .expect_err("profile must block sensitive write");
        assert_eq!(sensitive_err.code, AppErrorCode::NotSupported);

        // Reads remain allowed
        service
            .execute::<InstitutionList>(actor(), profile, InstitutionListInput::default())
            .await
            .expect("reads allowed on read_only and unattended");
    }
}

#[derive(Clone, Default)]
struct LogBuffer(Arc<Mutex<Vec<u8>>>);

impl Write for LogBuffer {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn tracing_logs_never_leak_financial_values() {
    let buf = LogBuffer::default();
    let writer_buf = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer_buf.clone())
        .with_ansi(false)
        .finish();

    let (service, _) = test_service();
    let _guard = tracing::subscriber::set_default(subscriber);

    let (_, acct_id, asset_id) = seed_broker_and_stock(&service).await;
    service
        .execute::<ValuationRecord>(
            actor(),
            TokenProfile::Full,
            ValuationRecordInput {
                account_id: acct_id,
                asset_id,
                date: date(2026, 12, 7),
                amount: dec("987654.32"),
                currency: Currency::brl(),
                fx_rate: None,
                source: ValuationSource::Manual,
                notes: Some("Valor confidencial 987654.32".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("valuation_record succeeds");

    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("capability=valuation_record"));
    assert!(logs.contains("actor=claude-test"));
    assert!(logs.contains("duration_ms="));
    assert!(logs.contains("status=ok"));
    assert!(
        !logs.contains("987654"),
        "monetary values must NEVER appear in tracing logs! got:\n{logs}"
    );
}

#[tokio::test]
async fn audit_undo_reverts_every_mutable_write_capability() {
    let (service, _) = test_service();

    // 1. institution_upsert create -> undo removes institution
    let inst_c = service
        .execute::<InstitutionUpsert>(
            actor(),
            TokenProfile::Full,
            InstitutionUpsertInput {
                id: None,
                name: "Inst Temporária".into(),
                kind: InstitutionKind::Bank,
                country: "BR".into(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create institution");
    service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: inst_c.audit_id.unwrap(),
                confirm: true,
                reason: Some("Desfazendo criação de instituição".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("undo institution create");
    assert!(
        service
            .execute::<InstitutionList>(
                actor(),
                TokenProfile::Full,
                InstitutionListInput::default()
            )
            .await
            .unwrap()
            .items
            .is_empty()
    );

    // 2. institution_upsert update -> undo restores previous name
    let (inst_id, acct_id, asset_id) = seed_broker_and_stock(&service).await;
    let inst_u = service
        .execute::<InstitutionUpsert>(
            actor(),
            TokenProfile::Full,
            InstitutionUpsertInput {
                id: Some(inst_id),
                name: "Corretora Aurora Renomeada".into(),
                kind: InstitutionKind::Broker,
                country: "BR".into(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("update institution");
    service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: inst_u.audit_id.unwrap(),
                confirm: true,
                reason: Some("Revertendo renomeação".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("undo institution update");
    let insts = service
        .execute::<InstitutionList>(actor(), TokenProfile::Full, InstitutionListInput::default())
        .await
        .unwrap();
    assert_eq!(insts.items[0].name, "Corretora Aurora");

    // 3. account_upsert update -> undo restores prior notes
    let acct_u = service
        .execute::<AccountUpsert>(
            actor(),
            TokenProfile::Full,
            AccountUpsertInput {
                id: Some(acct_id),
                institution_id: inst_id,
                name: "Aurora Ações BR".into(),
                kind: AccountKind::Brokerage,
                tracking_mode: TrackingMode::Ledger,
                jurisdiction: Jurisdiction::Br,
                currency: Currency::brl(),
                status: Some(AccountStatus::Closed),
                history_complete_since: Some(date(2026, 1, 1)),
                external_refs: None,
                notes: Some("Encerrada por engano".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("update account");
    service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: acct_u.audit_id.unwrap(),
                confirm: true,
                reason: Some("Reabrindo conta".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("undo account update");
    let accts = service
        .execute::<AccountList>(actor(), TokenProfile::Full, AccountListInput::default())
        .await
        .unwrap();
    assert_eq!(accts.items[0].account.status, AccountStatus::Active);

    // 4. asset_upsert update -> undo restores previous reserved flag
    let asset_u = service
        .execute::<AssetUpsert>(
            actor(),
            TokenProfile::Full,
            AssetUpsertInput {
                id: Some(asset_id),
                kind: AssetKind::StockBr,
                symbol: Some("EXEM3".into()),
                name: "Exemplo S.A. ON".into(),
                currency: Currency::brl(),
                identifiers: None,
                terms: None,
                reserved: Some(true),
                price_source: None,
                status: None,
                risk: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("update asset");
    service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: asset_u.audit_id.unwrap(),
                confirm: true,
                reason: Some("Revertendo flag reserved".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("undo asset update");
    let got_asset = service
        .execute::<AssetGet>(
            actor(),
            TokenProfile::Full,
            AssetGetInput {
                id: Some(asset_id),
                kind: None,
                symbol: None,
            },
        )
        .await
        .unwrap();
    assert!(!got_asset.asset.reserved);

    // 5. entry_record + entry_update + entry_void -> undo each cleanly
    let rec = service
        .execute::<EntryRecord>(
            actor(),
            TokenProfile::Full,
            EntryRecordInput {
                entries: vec![buy_entry(
                    acct_id,
                    asset_id,
                    date(2026, 12, 1),
                    "100",
                    "10.00",
                    "0.00",
                )],
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .unwrap();
    let eid = rec.created_ids[0];

    let upd = service
        .execute::<EntryUpdate>(
            actor(),
            TokenProfile::Full,
            EntryUpdateInput {
                id: eid,
                date: None,
                settlement_date: None,
                quantity: Some(dec("150")),
                unit_price: None,
                gross_amount: Some(dec("1500.00")),
                fees: None,
                tax_withheld: None,
                net_amount: Some(dec("1500.00")),
                fx_rate: None,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .unwrap();
    service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: upd.audit_id.unwrap(),
                confirm: true,
                reason: Some("Revertendo edição".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("undo entry_update");

    let voided = service
        .execute::<EntryVoid>(
            actor(),
            TokenProfile::Full,
            EntryVoidInput {
                id: eid,
                confirm: true,
                reason: Some("Anulação temporária".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .unwrap();
    service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: voided.audit_id.unwrap(),
                confirm: true,
                reason: Some("Restaurando lançamento anulado".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("undo entry_void");
    let entries_after = service
        .execute::<EntryList>(actor(), TokenProfile::Full, EntryListInput::default())
        .await
        .unwrap();
    assert_eq!(entries_after.items.len(), 1);
    assert_eq!(entries_after.items[0].quantity, Some(dec("100")));

    // 6. valuation_record replacement -> undo voids replacement & restores previous
    let v1 = service
        .execute::<ValuationRecord>(
            actor(),
            TokenProfile::Full,
            ValuationRecordInput {
                account_id: acct_id,
                asset_id,
                date: date(2026, 12, 7),
                amount: dec("1100.00"),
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
    let v2 = service
        .execute::<ValuationRecord>(
            actor(),
            TokenProfile::Full,
            ValuationRecordInput {
                account_id: acct_id,
                asset_id,
                date: date(2026, 12, 7),
                amount: dec("1250.00"),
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
    service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: v2.audit_id.unwrap(),
                confirm: true,
                reason: Some("Restaurando valor declarado anterior".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("undo valuation replacement");
    let active_vals = service
        .execute::<ValuationList>(actor(), TokenProfile::Full, ValuationListInput::default())
        .await
        .unwrap();
    assert_eq!(active_vals.items.len(), 1);
    assert_eq!(active_vals.items[0].id, v1.valuation.id);
    assert_eq!(active_vals.items[0].amount, dec("1100.00"));
}

#[tokio::test]
async fn idempotency_key_expires_after_7_days() {
    let store = Arc::new(InMemoryStore::new());
    let day0 = FixedClock::from_date(date(2026, 12, 1));
    let service_day0 = AppService::new(store.clone(), Arc::new(day0.clone()));

    let first = service_day0
        .execute::<InstitutionUpsert>(
            actor(),
            TokenProfile::Full,
            InstitutionUpsertInput {
                id: None,
                name: "Banco Dia Zero".into(),
                kind: InstitutionKind::Bank,
                country: "BR".into(),
                dry_run: false,
                idempotency_key: Some("idem-expire-test".into()),
            },
        )
        .await
        .expect("day 0 write succeeds");

    // 8 days later, same idempotency_key is outside the 7-day window -> executes fresh
    let day8 = day0.advance_secs(8 * 24 * 3600);
    let service_day8 = AppService::new(store.clone(), Arc::new(day8));
    let second = service_day8
        .execute::<InstitutionUpsert>(
            actor(),
            TokenProfile::Full,
            InstitutionUpsertInput {
                id: None,
                name: "Banco Dia Oito".into(),
                kind: InstitutionKind::Bank,
                country: "BR".into(),
                dry_run: false,
                idempotency_key: Some("idem-expire-test".into()),
            },
        )
        .await
        .expect("expired key allows new execution");
    assert_ne!(first.institution.id, second.institution.id);
}

#[tokio::test]
async fn call_json_dispatches_registered_and_rejects_unknown() {
    let (service, _) = test_service();
    let unknown = service
        .call_json("nonexistent_tool", actor(), TokenProfile::Full, json!({}))
        .await
        .expect_err("unknown capability returns not_found");
    assert_eq!(unknown.code, AppErrorCode::NotFound);

    let created = service
        .call_json(
            "institution_upsert",
            actor(),
            TokenProfile::Full,
            json!({
                "name": "Banco JSON",
                "kind": "bank",
                "country": "BR"
            }),
        )
        .await
        .expect("call_json dispatches institution_upsert");
    assert_eq!(created["created"], json!(true));
    assert_eq!(created["institution"]["name"], json!("Banco JSON"));
}

#[tokio::test]
async fn entry_record_and_valuation_record_validation_rejections() {
    let (service, _) = test_service();
    let (inst_id, acct_id, asset_id) = seed_broker_and_stock(&service).await;

    // Empty entries list -> validation_failed
    let empty_err = service
        .execute::<EntryRecord>(
            actor(),
            TokenProfile::Full,
            EntryRecordInput {
                entries: vec![],
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("empty entries must fail");
    assert_eq!(empty_err.code, AppErrorCode::ValidationFailed);

    // Buy on balance account -> not_supported
    let bal = service
        .execute::<AccountUpsert>(
            actor(),
            TokenProfile::Full,
            AccountUpsertInput {
                id: None,
                institution_id: inst_id,
                name: "Conta Saldo".into(),
                kind: AccountKind::Bank,
                tracking_mode: TrackingMode::Balance,
                jurisdiction: Jurisdiction::Br,
                currency: Currency::brl(),
                status: None,
                history_complete_since: None,
                external_refs: None,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .unwrap();
    let bal_err = service
        .execute::<EntryRecord>(
            actor(),
            TokenProfile::Full,
            EntryRecordInput {
                entries: vec![buy_entry(
                    bal.account.id,
                    asset_id,
                    date(2026, 12, 1),
                    "10",
                    "10.00",
                    "0.00",
                )],
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("buy on balance account must fail with not_supported");
    assert_eq!(bal_err.code, AppErrorCode::NotSupported);

    // Negative valuation -> validation_failed
    let neg_val = service
        .execute::<ValuationRecord>(
            actor(),
            TokenProfile::Full,
            ValuationRecordInput {
                account_id: acct_id,
                asset_id,
                date: date(2026, 12, 7),
                amount: dec("-10.00"),
                currency: Currency::brl(),
                fx_rate: None,
                source: ValuationSource::Manual,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("negative valuation must fail");
    assert_eq!(neg_val.code, AppErrorCode::ValidationFailed);

    // Foreign currency valuation without fx_rate -> validation_failed
    let missing_fx = service
        .execute::<ValuationRecord>(
            actor(),
            TokenProfile::Full,
            ValuationRecordInput {
                account_id: acct_id,
                asset_id,
                date: date(2026, 12, 7),
                amount: dec("100.00"),
                currency: Currency::usd(),
                fx_rate: None,
                source: ValuationSource::Manual,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("non-BRL valuation without fx_rate must fail");
    assert_eq!(missing_fx.code, AppErrorCode::ValidationFailed);
}

#[tokio::test]
async fn entry_update_and_void_reject_downstream_negative_position_without_corruption() {
    let (service, _) = test_service();
    let (_, acct_id, asset_id) = seed_broker_and_stock(&service).await;

    let rec = service
        .execute::<EntryRecord>(
            actor(),
            TokenProfile::Full,
            EntryRecordInput {
                entries: vec![
                    buy_entry(acct_id, asset_id, date(2026, 11, 1), "100", "10.00", "0.00"),
                    sell_entry(acct_id, asset_id, date(2026, 11, 5), "80", "12.00", "0.00"),
                ],
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("record buy then sell");
    let buy_id = rec.created_ids[0];

    // Reducing buy to 50 would make the Nov 5 sell of 80 negative -> insufficient_position
    let upd_err = service
        .execute::<EntryUpdate>(
            actor(),
            TokenProfile::Full,
            EntryUpdateInput {
                id: buy_id,
                date: None,
                settlement_date: None,
                quantity: Some(dec("50")),
                unit_price: None,
                gross_amount: Some(dec("500.00")),
                fees: None,
                tax_withheld: None,
                net_amount: Some(dec("500.00")),
                fx_rate: None,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("reducing buy below downstream sell must fail");
    assert_eq!(upd_err.code, AppErrorCode::InsufficientPosition);

    // Voiding buy would also make Nov 5 sell negative -> insufficient_position
    let void_err = service
        .execute::<EntryVoid>(
            actor(),
            TokenProfile::Full,
            EntryVoidInput {
                id: buy_id,
                confirm: true,
                reason: Some("Tentativa inválida".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("voiding buy needed by sell must fail");
    assert_eq!(void_err.code, AppErrorCode::InsufficientPosition);

    // Verify original position (20 shares) remains intact after both rollbacks
    let pos = service
        .execute::<PositionList>(
            actor(),
            TokenProfile::Full,
            PositionListInput {
                account_id: Some(acct_id),
                ..PositionListInput::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(pos.items.len(), 1);
    assert_eq!(pos.items[0].quantity, Quantity::new(dec("20")));
}

#[tokio::test]
async fn audit_undo_of_balance_account_creation_removes_account_and_synthetic_asset() {
    let (service, _) = test_service();
    let inst = service
        .execute::<InstitutionUpsert>(
            actor(),
            TokenProfile::Full,
            InstitutionUpsertInput {
                id: None,
                name: "Seguradora Horizonte".into(),
                kind: InstitutionKind::Insurer,
                country: "BR".into(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .unwrap();

    let bal = service
        .execute::<AccountUpsert>(
            actor(),
            TokenProfile::Full,
            AccountUpsertInput {
                id: None,
                institution_id: inst.institution.id,
                name: "Previdência VGBL".into(),
                kind: AccountKind::Pension,
                tracking_mode: TrackingMode::Balance,
                jurisdiction: Jurisdiction::Br,
                currency: Currency::brl(),
                status: None,
                history_complete_since: None,
                external_refs: None,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .unwrap();
    let synth_id = bal
        .account
        .synthetic_asset_id
        .expect("synthetic pension asset");
    let synth = service
        .execute::<AssetGet>(
            actor(),
            TokenProfile::Full,
            AssetGetInput {
                id: Some(synth_id),
                kind: None,
                symbol: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(synth.asset.kind, AssetKind::Pension);

    // Preview confirmation for audit_undo without confirm returns confirmation_required
    let preview_err = service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: bal.audit_id.unwrap(),
                confirm: false,
                reason: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("audit_undo without confirm requires confirmation");
    assert_eq!(preview_err.code, AppErrorCode::ConfirmationRequired);
    assert!(preview_err.message.contains("account_upsert"));

    // Confirm undo -> both account and synthetic asset are removed
    service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: bal.audit_id.unwrap(),
                confirm: true,
                reason: Some("Conta criada na instituição errada".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("undo balance account creation");

    assert!(
        service
            .execute::<AccountList>(actor(), TokenProfile::Full, AccountListInput::default())
            .await
            .unwrap()
            .items
            .is_empty()
    );
    let gone = service
        .execute::<AssetGet>(
            actor(),
            TokenProfile::Full,
            AssetGetInput {
                id: Some(synth_id),
                kind: None,
                symbol: None,
            },
        )
        .await
        .expect_err("synthetic asset also removed on undo");
    assert_eq!(gone.code, AppErrorCode::NotFound);
}

#[tokio::test]
async fn restore_point_create_validates_name_supports_dry_run_and_rejects_duplicate() {
    let (service, _) = test_service();

    let bad = service
        .execute::<RestorePointCreate>(
            actor(),
            TokenProfile::Full,
            RestorePointCreateInput {
                name: "nome inválido com espaço!".into(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("invalid name rejected");
    assert_eq!(bad.code, AppErrorCode::ValidationFailed);

    let dry = service
        .execute::<RestorePointCreate>(
            actor(),
            TokenProfile::Full,
            RestorePointCreateInput {
                name: "dry-run-rp".into(),
                dry_run: true,
                idempotency_key: None,
            },
        )
        .await
        .expect("dry_run succeeds");
    assert!(dry.dry_run);
    assert_eq!(dry.audit_id, None);
    assert!(
        service
            .execute::<RestorePointList>(actor(), TokenProfile::Full, RestorePointListInput {})
            .await
            .unwrap()
            .items
            .is_empty()
    );

    service
        .execute::<RestorePointCreate>(
            actor(),
            TokenProfile::Full,
            RestorePointCreateInput {
                name: "before-batch".into(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .unwrap();

    let dup = service
        .execute::<RestorePointCreate>(
            actor(),
            TokenProfile::Full,
            RestorePointCreateInput {
                name: "before-batch".into(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("duplicate name rejected");
    assert_eq!(dup.code, AppErrorCode::Duplicate);

    let dup_dry = service
        .execute::<RestorePointCreate>(
            actor(),
            TokenProfile::Full,
            RestorePointCreateInput {
                name: "before-batch".into(),
                dry_run: true,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("dry_run duplicate name rejected");
    assert_eq!(dup_dry.code, AppErrorCode::Duplicate);

    let empty_name = service
        .execute::<RestorePointCreate>(
            actor(),
            TokenProfile::Full,
            RestorePointCreateInput {
                name: "   ".into(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("empty name rejected");
    assert_eq!(empty_name.code, AppErrorCode::ValidationFailed);
}

// ============================================================================
// 10. Coverage: portfolio (all GroupBy/Scope, position_list filters & include_zero)
// ============================================================================

#[tokio::test]
async fn networth_all_group_by_and_scopes_plus_position_list_filters_stale_and_zero() {
    let (service, _) = test_service();
    let (inst_id, acct_id, stock_id) = seed_broker_and_stock(&service).await;

    // Second institution (US) + foreign brokerage account + USD stock
    let us_inst = service
        .execute::<InstitutionUpsert>(
            actor(),
            TokenProfile::Full,
            InstitutionUpsertInput {
                id: None,
                name: "Broker Atlântico".into(),
                kind: InstitutionKind::Broker,
                country: "US".into(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .unwrap();
    let us_acct = service
        .execute::<AccountUpsert>(
            actor(),
            TokenProfile::Full,
            AccountUpsertInput {
                id: None,
                institution_id: us_inst.institution.id,
                name: "Atlântico USD".into(),
                kind: AccountKind::Brokerage,
                tracking_mode: TrackingMode::Ledger,
                jurisdiction: Jurisdiction::Foreign,
                currency: Currency::usd(),
                status: Some(AccountStatus::Active),
                history_complete_since: None,
                external_refs: None,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .unwrap();
    let us_etf = service
        .execute::<AssetUpsert>(
            actor(),
            TokenProfile::Full,
            AssetUpsertInput {
                id: None,
                kind: AssetKind::EtfForeign,
                symbol: Some("ETFX".into()),
                name: "Global Index ETF".into(),
                currency: Currency::usd(),
                identifiers: None,
                terms: None,
                reserved: Some(false),
                price_source: None,
                status: None,
                risk: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .unwrap();

    // Closed position asset (buy 10 then sell 10 => quantity 0)
    let closed_stock = service
        .execute::<AssetUpsert>(
            actor(),
            TokenProfile::Full,
            AssetUpsertInput {
                id: None,
                kind: AssetKind::Fii,
                symbol: Some("ZERA11".into()),
                name: "FII Zerado".into(),
                currency: Currency::brl(),
                identifiers: None,
                terms: None,
                reserved: Some(false),
                price_source: None,
                status: None,
                risk: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .unwrap();

    // Non-investable FGTS balance account
    let fgts_acct = service
        .execute::<AccountUpsert>(
            actor(),
            TokenProfile::Full,
            AccountUpsertInput {
                id: None,
                institution_id: inst_id,
                name: "Conta FGTS".into(),
                kind: AccountKind::Fgts,
                tracking_mode: TrackingMode::Balance,
                jurisdiction: Jurisdiction::Br,
                currency: Currency::brl(),
                status: None,
                history_complete_since: None,
                external_refs: None,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .unwrap();
    let fgts_asset_id = fgts_acct.account.synthetic_asset_id.unwrap();

    // Record entries: EXEM3 buy 100 @ 10, ETFX buy 10 @ USD 50 (fx 5.0), ZERA11 buy 10 + sell 10
    service
        .execute::<EntryRecord>(
            actor(),
            TokenProfile::Full,
            EntryRecordInput {
                entries: vec![
                    buy_entry(acct_id, stock_id, date(2026, 11, 1), "100", "10.00", "0.00"),
                    NewLedgerEntry {
                        account_id: us_acct.account.id,
                        date: date(2026, 11, 1),
                        settlement_date: None,
                        entry_type: EntryType::Buy,
                        asset_id: Some(us_etf.asset.id),
                        quantity: Some(dec("10")),
                        unit_price: Some(dec("50.00")),
                        gross_amount: Some(dec("500.00")),
                        fees: Some(dec("0.00")),
                        tax_withheld: None,
                        net_amount: dec("500.00"),
                        currency: Currency::usd(),
                        fx_rate: Some(dec("5.00")),
                        counterpart_account_id: None,
                        related_entry_id: None,
                        external_id: None,
                        source: EntrySource::Manual,
                        notes: None,
                    },
                    buy_entry(
                        acct_id,
                        closed_stock.asset.id,
                        date(2026, 11, 1),
                        "10",
                        "100.00",
                        "0.00",
                    ),
                    sell_entry(
                        acct_id,
                        closed_stock.asset.id,
                        date(2026, 11, 10),
                        "10",
                        "105.00",
                        "0.00",
                    ),
                ],
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .unwrap();

    // Valuations:
    // - EXEM3 stale (old date 2026-11-01 > stock_br staleness threshold!)
    // - ETFX fresh in USD with fx_rate 5.50 => 600 * 5.50 = 3300 BRL
    // - FGTS fresh => 10000 BRL
    service
        .execute::<ValuationRecord>(
            actor(),
            TokenProfile::Full,
            ValuationRecordInput {
                account_id: acct_id,
                asset_id: stock_id,
                date: date(2026, 11, 1),
                amount: dec("1100.00"),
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
    service
        .execute::<ValuationRecord>(
            actor(),
            TokenProfile::Full,
            ValuationRecordInput {
                account_id: us_acct.account.id,
                asset_id: us_etf.asset.id,
                date: date(2026, 12, 6),
                amount: dec("600.00"),
                currency: Currency::usd(),
                fx_rate: Some(dec("5.50")),
                source: ValuationSource::Statement,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .unwrap();
    service
        .execute::<ValuationRecord>(
            actor(),
            TokenProfile::Full,
            ValuationRecordInput {
                account_id: fgts_acct.account.id,
                asset_id: fgts_asset_id,
                date: date(2026, 12, 1),
                amount: dec("10000.00"),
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

    // Test ALL 5 GroupBy x BOTH Scopes
    for group_by in [
        GroupBy::Class,
        GroupBy::Account,
        GroupBy::Institution,
        GroupBy::Currency,
        GroupBy::Kind,
    ] {
        for scope in [Scope::Total, Scope::Investable] {
            let nw = service
                .execute::<NetworthGet>(
                    actor(),
                    TokenProfile::Full,
                    NetworthGetInput {
                        as_of: Some(date(2026, 12, 7)),
                        group_by: Some(group_by),
                        scope: Some(scope),
                    },
                )
                .await
                .expect("networth_get succeeds");
            assert_eq!(nw.net_worth.value.amount, dec("14400.00"));
            assert_eq!(nw.investable.value.amount, dec("4400.00"));
            assert!(!nw.groups.is_empty());
            assert_eq!(nw.net_worth.quality.stale.len(), 1);
        }
    }

    let investable = service
        .execute::<PositionList>(
            actor(),
            TokenProfile::Full,
            PositionListInput {
                scope: Some(Scope::Investable),
                sort_by_value: true,
                limit: Some(1),
                ..PositionListInput::default()
            },
        )
        .await
        .expect("investable ranking");
    // FGTS (R$ 10,000) is outside this scope. The ETF is R$ 3,300 of R$ 4,400.
    assert_eq!(investable.items[0].asset_id, us_etf.asset.id);
    assert_eq!(investable.items[0].share_pct, Some(dec("75.00")));
    assert_eq!(investable.quality.stale.len(), 1);
    assert!(investable.page.next_cursor.is_some());

    // position_list: include_zero = false omits ZERA11, include_zero = true includes it
    let without_zero = service
        .execute::<PositionList>(
            actor(),
            TokenProfile::Full,
            PositionListInput {
                account_id: Some(acct_id),
                include_zero: false,
                ..PositionListInput::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(without_zero.items.len(), 1);
    assert_eq!(without_zero.items[0].freshness, FreshnessStatus::Stale);
    assert_eq!(without_zero.quality.stale.len(), 1);

    let with_zero = service
        .execute::<PositionList>(
            actor(),
            TokenProfile::Full,
            PositionListInput {
                account_id: Some(acct_id),
                include_zero: true,
                ..PositionListInput::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(with_zero.items.len(), 2);
    assert!(
        with_zero
            .items
            .iter()
            .any(|p| p.asset_id == closed_stock.asset.id && p.quantity.is_zero())
    );

    // Filter by asset_id and kind + pagination
    let by_kind = service
        .execute::<PositionList>(
            actor(),
            TokenProfile::Full,
            PositionListInput {
                kind: Some(AssetKind::Fii),
                include_zero: true,
                ..PositionListInput::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(by_kind.items.len(), 1);
    assert_eq!(by_kind.items[0].asset_id, closed_stock.asset.id);

    let by_asset = service
        .execute::<PositionList>(
            actor(),
            TokenProfile::Full,
            PositionListInput {
                asset_id: Some(us_etf.asset.id),
                ..PositionListInput::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(by_asset.items.len(), 1);
    assert_eq!(by_asset.items[0].value_brl, Some(dec("3300.00")));

    // Pagination over all positions + invalid limit/cursor errors
    let p1 = service
        .execute::<PositionList>(
            actor(),
            TokenProfile::Full,
            PositionListInput {
                limit: Some(1),
                cursor: None,
                ..PositionListInput::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(p1.items.len(), 1);
    assert_eq!(p1.page.next_cursor.as_deref(), Some("1"));

    let bad_limit0 = service
        .execute::<PositionList>(
            actor(),
            TokenProfile::Full,
            PositionListInput {
                limit: Some(0),
                ..PositionListInput::default()
            },
        )
        .await
        .expect_err("limit 0 rejected");
    assert_eq!(bad_limit0.code, AppErrorCode::ValidationFailed);

    let bad_limit_hi = service
        .execute::<PositionList>(
            actor(),
            TokenProfile::Full,
            PositionListInput {
                limit: Some(201),
                ..PositionListInput::default()
            },
        )
        .await
        .expect_err("limit > 200 rejected");
    assert_eq!(bad_limit_hi.code, AppErrorCode::LimitExceeded);

    let bad_cursor = service
        .execute::<PositionList>(
            actor(),
            TokenProfile::Full,
            PositionListInput {
                cursor: Some("not-a-number".into()),
                ..PositionListInput::default()
            },
        )
        .await
        .expect_err("invalid cursor rejected");
    assert_eq!(bad_cursor.code, AppErrorCode::ValidationFailed);
}

// ============================================================================
// 11. Coverage: audit_list filters, audit_undo conflicts & edge cases
// ============================================================================

#[tokio::test]
async fn audit_list_filters_and_audit_undo_edge_cases() {
    let (service, _) = test_service();
    let (inst_id, acct_id, asset_id) = seed_broker_and_stock(&service).await;

    // Seed produced 3 audits: institution_upsert (1), account_upsert (2), asset_upsert (3)
    // Add a valuation and a restore point from a different actor
    let val = service
        .execute::<ValuationRecord>(
            Actor::dashboard(),
            TokenProfile::Full,
            ValuationRecordInput {
                account_id: acct_id,
                asset_id,
                date: date(2026, 12, 7),
                amount: dec("500.00"),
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
    let rp = service
        .execute::<RestorePointCreate>(
            Actor::cli(),
            TokenProfile::Full,
            RestorePointCreateInput {
                name: "rp-audit-test".into(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .unwrap();

    // audit_list filtered by actor, capability, from/to, and paginated
    let by_actor = service
        .execute::<AuditList>(
            actor(),
            TokenProfile::Full,
            AuditListInput {
                actor: Some("dashboard".into()),
                capability: Some("valuation_record".into()),
                from: Some("2026-12-01".into()),
                to: Some("2026-12-31".into()),
                limit: Some(10),
                cursor: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(by_actor.items.len(), 1);
    assert_eq!(by_actor.items[0].id, val.audit_id.unwrap());

    let page1 = service
        .execute::<AuditList>(
            actor(),
            TokenProfile::Full,
            AuditListInput {
                limit: Some(2),
                ..AuditListInput::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(page1.items.len(), 2);
    assert!(page1.page.next_cursor.is_some());

    // audit_undo on non-existent audit_id -> not_found (both preview and confirmed)
    let nf_preview = service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: 9999,
                confirm: false,
                reason: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("missing audit_id fails in preview");
    assert_eq!(nf_preview.code, AppErrorCode::NotFound);

    let nf_exec = service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: 9999,
                confirm: true,
                reason: Some("Não existe".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("missing audit_id fails in run_write");
    assert_eq!(nf_exec.code, AppErrorCode::NotFound);

    // audit_undo with confirm=true and empty reason -> confirmation_required (field = reason)
    let no_reason = service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: val.audit_id.unwrap(),
                confirm: true,
                reason: Some("  ".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("empty reason rejected");
    assert_eq!(no_reason.code, AppErrorCode::ConfirmationRequired);
    assert_eq!(no_reason.field.as_deref(), Some("reason"));

    // audit_undo with dry_run=true does not mutate valuation or audit_log
    let dry_undo = service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: val.audit_id.unwrap(),
                confirm: false,
                reason: None,
                dry_run: true,
                idempotency_key: None,
            },
        )
        .await
        .expect("dry_run audit_undo succeeds without confirm");
    assert!(dry_undo.dry_run);
    assert_eq!(dry_undo.audit_id, None);
    assert_eq!(
        service
            .execute::<ValuationList>(actor(), TokenProfile::Full, ValuationListInput::default())
            .await
            .unwrap()
            .items
            .len(),
        1
    );

    // audit_undo on institution/account/asset creation while dependents exist -> conflict
    let inst_conflict = service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: 1, // institution_upsert (has account)
                confirm: true,
                reason: Some("Tentando desfazer instituição com conta".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("cannot delete institution with accounts");
    assert_eq!(inst_conflict.code, AppErrorCode::Conflict);

    let acct_conflict = service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: 2, // account_upsert (has valuation)
                confirm: true,
                reason: Some("Tentando desfazer conta com valuation".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("cannot delete account with valuations");
    assert_eq!(acct_conflict.code, AppErrorCode::Conflict);

    let asset_conflict = service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: 3, // asset_upsert (has valuation)
                confirm: true,
                reason: Some("Tentando desfazer ativo com valuation".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("cannot delete asset with valuations");
    assert_eq!(asset_conflict.code, AppErrorCode::Conflict);

    // audit_undo on valuation_record (single creation, no prior replaced) -> voids it
    let undo_val = service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: val.audit_id.unwrap(),
                confirm: true,
                reason: Some("Valor declarado errado".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("undo valuation create");
    assert!(
        service
            .execute::<ValuationList>(actor(), TokenProfile::Full, ValuationListInput::default())
            .await
            .unwrap()
            .items
            .is_empty()
    );

    // Preview on already-undone audit -> conflict
    let already_undone_preview = service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: val.audit_id.unwrap(),
                confirm: false,
                reason: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("already-undone preview returns conflict");
    assert_eq!(already_undone_preview.code, AppErrorCode::Conflict);

    // audit_undo on an audit_undo record -> not_supported
    let undo_of_undo = service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: undo_val.audit_id.unwrap(),
                confirm: true,
                reason: Some("Tentando desfazer undo".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("undo of undo rejected");
    assert_eq!(undo_of_undo.code, AppErrorCode::NotSupported);

    // audit_undo on restore_point_create -> not_supported
    let undo_rp = service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: rp.audit_id.unwrap(),
                confirm: true,
                reason: Some("Tentando desfazer snapshot".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("undo of restore_point_create rejected");
    assert_eq!(undo_rp.code, AppErrorCode::NotSupported);

    // Unreferenced asset_upsert create -> audit_undo removes it cleanly
    let temp_asset = service
        .execute::<AssetUpsert>(
            actor(),
            TokenProfile::Full,
            AssetUpsertInput {
                id: None,
                kind: AssetKind::Crypto,
                symbol: Some("TEMP".into()),
                name: "Ativo Temporário".into(),
                currency: Currency::usd(),
                identifiers: None,
                terms: None,
                reserved: None,
                price_source: None,
                status: None,
                risk: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .unwrap();
    service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id: temp_asset.audit_id.unwrap(),
                confirm: true,
                reason: Some("Removendo ativo temporário".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("undo unreferenced asset create");
    assert_eq!(
        service
            .execute::<AssetGet>(
                actor(),
                TokenProfile::Full,
                AssetGetInput {
                    id: Some(temp_asset.asset.id),
                    kind: None,
                    symbol: None,
                },
            )
            .await
            .expect_err("asset removed")
            .code,
        AppErrorCode::NotFound
    );
    let _ = (inst_id, acct_id);
}

// ============================================================================
// 12. Coverage: account_upsert/list & valuation_record/list error & filter paths
// ============================================================================

#[tokio::test]
async fn account_and_valuation_filters_updates_and_error_paths() {
    let (service, _) = test_service();
    let (inst_id, acct_id, asset_id) = seed_broker_and_stock(&service).await;

    // account_upsert: unknown institution_id -> not_found (with suggestions)
    let bad_inst = service
        .execute::<AccountUpsert>(
            actor(),
            TokenProfile::Full,
            AccountUpsertInput {
                id: None,
                institution_id: 999,
                name: "Sem Instituição".into(),
                kind: AccountKind::Bank,
                tracking_mode: TrackingMode::Balance,
                jurisdiction: Jurisdiction::Br,
                currency: Currency::brl(),
                status: None,
                history_complete_since: None,
                external_refs: None,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("unknown institution");
    assert_eq!(bad_inst.code, AppErrorCode::NotFound);
    assert!(!bad_inst.suggestions.is_empty());

    // account_upsert: duplicate name -> duplicate
    let dup_acct = service
        .execute::<AccountUpsert>(
            actor(),
            TokenProfile::Full,
            AccountUpsertInput {
                id: None,
                institution_id: inst_id,
                name: "Aurora Ações BR".into(),
                kind: AccountKind::Brokerage,
                tracking_mode: TrackingMode::Ledger,
                jurisdiction: Jurisdiction::Br,
                currency: Currency::brl(),
                status: None,
                history_complete_since: None,
                external_refs: None,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("duplicate account name");
    assert_eq!(dup_acct.code, AppErrorCode::Duplicate);

    // account_upsert: update unknown id -> not_found
    let bad_acct_id = service
        .execute::<AccountUpsert>(
            actor(),
            TokenProfile::Full,
            AccountUpsertInput {
                id: Some(777),
                institution_id: inst_id,
                name: "Inexistente".into(),
                kind: AccountKind::Trading,
                tracking_mode: TrackingMode::Balance,
                jurisdiction: Jurisdiction::Br,
                currency: Currency::brl(),
                status: None,
                history_complete_since: None,
                external_refs: None,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect_err("unknown account id");
    assert_eq!(bad_acct_id.code, AppErrorCode::NotFound);

    // account_upsert: switching existing ledger account to balance auto-creates synthetic asset
    let switched = service
        .execute::<AccountUpsert>(
            actor(),
            TokenProfile::Full,
            AccountUpsertInput {
                id: Some(acct_id),
                institution_id: inst_id,
                name: "Aurora Trading".into(),
                kind: AccountKind::Trading,
                tracking_mode: TrackingMode::Balance,
                jurisdiction: Jurisdiction::Br,
                currency: Currency::brl(),
                status: Some(AccountStatus::Closed),
                history_complete_since: Some(date(2026, 2, 1)),
                external_refs: Some(json!({"alias": "AURORA"})),
                notes: Some("Encerrada após migração".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("update account to closed balance");
    assert!(!switched.created);
    assert_eq!(switched.account.status, AccountStatus::Closed);
    let synth_id = switched
        .account
        .synthetic_asset_id
        .expect("synthetic trading_balance created on switch");
    let synth = service
        .execute::<AssetGet>(
            actor(),
            TokenProfile::Full,
            AssetGetInput {
                id: Some(synth_id),
                kind: None,
                symbol: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(synth.asset.kind, AssetKind::TradingBalance);

    // Also test PersonalAssets balance synthetic asset kind
    let personal = service
        .execute::<AccountUpsert>(
            actor(),
            TokenProfile::Full,
            AccountUpsertInput {
                id: None,
                institution_id: inst_id,
                name: "Imóveis Diretos".into(),
                kind: AccountKind::PersonalAssets,
                tracking_mode: TrackingMode::Balance,
                jurisdiction: Jurisdiction::Br,
                currency: Currency::brl(),
                status: Some(AccountStatus::Active),
                history_complete_since: None,
                external_refs: None,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .unwrap();
    let personal_synth = service
        .execute::<AssetGet>(
            actor(),
            TokenProfile::Full,
            AssetGetInput {
                id: personal.account.synthetic_asset_id,
                kind: None,
                symbol: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(personal_synth.asset.kind, AssetKind::RealEstate);

    // account_list filtered by institution_id, status, jurisdiction
    let closed_list = service
        .execute::<AccountList>(
            actor(),
            TokenProfile::Full,
            AccountListInput {
                institution_id: Some(inst_id),
                status: Some(AccountStatus::Closed),
                tracking_mode: Some(TrackingMode::Balance),
                jurisdiction: Some(Jurisdiction::Br),
                limit: Some(10),
                cursor: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(closed_list.items.len(), 1);
    assert_eq!(closed_list.items[0].account.id, acct_id);

    // valuation_record error paths: unknown account, unknown asset, future date, non-positive BRL fx_rate
    assert_eq!(
        service
            .execute::<ValuationRecord>(
                actor(),
                TokenProfile::Full,
                ValuationRecordInput {
                    account_id: 999,
                    asset_id,
                    date: date(2026, 12, 1),
                    amount: dec("100.00"),
                    currency: Currency::brl(),
                    fx_rate: None,
                    source: ValuationSource::Manual,
                    notes: None,
                    dry_run: false,
                    idempotency_key: None,
                },
            )
            .await
            .unwrap_err()
            .code,
        AppErrorCode::NotFound
    );
    assert_eq!(
        service
            .execute::<ValuationRecord>(
                actor(),
                TokenProfile::Full,
                ValuationRecordInput {
                    account_id: acct_id,
                    asset_id: 999,
                    date: date(2026, 12, 1),
                    amount: dec("100.00"),
                    currency: Currency::brl(),
                    fx_rate: None,
                    source: ValuationSource::Manual,
                    notes: None,
                    dry_run: false,
                    idempotency_key: None,
                },
            )
            .await
            .unwrap_err()
            .code,
        AppErrorCode::NotFound
    );
    assert_eq!(
        service
            .execute::<ValuationRecord>(
                actor(),
                TokenProfile::Full,
                ValuationRecordInput {
                    account_id: acct_id,
                    asset_id,
                    date: date(2027, 1, 1), // future relative to 2026-12-07
                    amount: dec("100.00"),
                    currency: Currency::brl(),
                    fx_rate: None,
                    source: ValuationSource::Manual,
                    notes: None,
                    dry_run: false,
                    idempotency_key: None,
                },
            )
            .await
            .unwrap_err()
            .code,
        AppErrorCode::ValidationFailed
    );
    assert_eq!(
        service
            .execute::<ValuationRecord>(
                actor(),
                TokenProfile::Full,
                ValuationRecordInput {
                    account_id: acct_id,
                    asset_id,
                    date: date(2026, 12, 1),
                    amount: dec("100.00"),
                    currency: Currency::brl(),
                    fx_rate: Some(dec("0")),
                    source: ValuationSource::Manual,
                    notes: None,
                    dry_run: false,
                    idempotency_key: None,
                },
            )
            .await
            .unwrap_err()
            .code,
        AppErrorCode::ValidationFailed
    );

    // valuation_record replacement on same date + valuation_list filters (from/to/include_voided)
    service
        .execute::<ValuationRecord>(
            actor(),
            TokenProfile::Full,
            ValuationRecordInput {
                account_id: acct_id,
                asset_id,
                date: date(2026, 12, 1),
                amount: dec("1000.00"),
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
    service
        .execute::<ValuationRecord>(
            actor(),
            TokenProfile::Full,
            ValuationRecordInput {
                account_id: acct_id,
                asset_id,
                date: date(2026, 12, 1),
                amount: dec("1050.00"),
                currency: Currency::brl(),
                fx_rate: None,
                source: ValuationSource::Statement,
                notes: Some("Atualizado pelo extrato".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .unwrap();

    let only_active = service
        .execute::<ValuationList>(
            actor(),
            TokenProfile::Full,
            ValuationListInput {
                account_id: Some(acct_id),
                asset_id: Some(asset_id),
                from: Some(date(2026, 12, 1)),
                to: Some(date(2026, 12, 7)),
                include_voided: false,
                limit: Some(10),
                cursor: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(only_active.items.len(), 1);
    assert_eq!(only_active.items[0].amount, dec("1050.00"));

    let with_voided = service
        .execute::<ValuationList>(
            actor(),
            TokenProfile::Full,
            ValuationListInput {
                account_id: Some(acct_id),
                asset_id: Some(asset_id),
                from: Some(date(2026, 12, 1)),
                to: Some(date(2026, 12, 7)),
                include_voided: true,
                limit: Some(10),
                cursor: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(with_voided.items.len(), 2);

    // Invalid date range from > to -> validation_failed
    let bad_range = service
        .execute::<ValuationList>(
            actor(),
            TokenProfile::Full,
            ValuationListInput {
                from: Some(date(2026, 12, 10)),
                to: Some(date(2026, 12, 1)),
                ..ValuationListInput::default()
            },
        )
        .await
        .expect_err("from > to rejected");
    assert_eq!(bad_range.code, AppErrorCode::ValidationFailed);
}

// ============================================================================
// 13. Coverage: context, capability, executor, error, token, and remaining edge paths
// ============================================================================

#[tokio::test]
async fn context_capability_executor_error_and_token_unit_coverage() {
    // Actor constructors, Display, AsRef
    assert_eq!(Actor::new("custom").as_str(), "custom");
    assert_eq!(Actor::token("claude").to_string(), "claude");
    assert_eq!(Actor::dashboard().as_ref(), "dashboard");
    assert_eq!(Actor::cli().as_str(), "cli");
    assert_eq!(
        Actor::system("daily_snapshot").as_str(),
        "system:daily_snapshot"
    );

    // TokenProfile as_str & allows across all combinations
    assert_eq!(TokenProfile::Full.as_str(), "full");
    assert_eq!(TokenProfile::Unattended.as_str(), "unattended");
    assert_eq!(TokenProfile::ReadOnly.as_str(), "read_only");
    assert!(TokenProfile::Full.allows("entry_void", Level::Sensitive));
    assert!(TokenProfile::Unattended.allows("report_create", Level::Reversible));
    assert!(TokenProfile::Unattended.allows("alert_ack", Level::Reversible));
    assert!(TokenProfile::Unattended.allows("routine_run", Level::Reversible));
    assert!(!TokenProfile::Unattended.allows("entry_record", Level::Reversible));
    assert!(!TokenProfile::Unattended.allows("entry_void", Level::Sensitive));
    assert!(TokenProfile::ReadOnly.allows("overview_get", Level::Read));
    assert!(!TokenProfile::ReadOnly.allows("report_create", Level::Reversible));

    // Level helpers & CapabilityRegistry::default
    assert_eq!(Level::Read.as_str(), "read");
    assert_eq!(Level::Reversible.as_str(), "reversible");
    assert_eq!(Level::Sensitive.as_str(), "sensitive");
    assert!(!Level::Read.is_write());
    assert!(Level::Reversible.is_write());
    assert!(Level::Sensitive.is_write());
    let default_reg = CapabilityRegistry::default();
    assert!(!default_reg.is_empty());
    assert_eq!(default_reg.len(), 84);

    // Clock & Ctx Debug
    let sys_clock = SystemClock;
    let _ = sys_clock.now_utc_iso();
    let _ = sys_clock.today_sao_paulo();
    let fixed = Arc::new(FixedClock::new(sys_clock.now_utc()));
    let ctx = Ctx::new(
        Actor::dashboard(),
        TokenProfile::Full,
        fixed,
        CallOptions::default(),
    );
    assert!(format!("{ctx:?}").contains("dashboard"));

    // Token generation & hashing
    let (raw_tok, digest) = token::generate_token();
    assert!(raw_tok.starts_with(token::TOKEN_PREFIX));
    assert_eq!(digest.len(), 64);
    assert_eq!(token::hash_token(&raw_tok), digest);

    // AppError constructors & From<DomainError> for all 7 DomainErrorCode variants
    let _ = AppError::stale_data("dado antigo", "atualize");
    let _ = AppError::insufficient_position("saldo insuficiente", "verifique");
    let internal = AppError::internal("err-42", "falha interna");
    assert_eq!(internal.code, AppErrorCode::Internal);
    assert!(internal.message.contains("err-42"));

    for (dcode, acode) in [
        (
            DomainErrorCode::ValidationFailed,
            AppErrorCode::ValidationFailed,
        ),
        (DomainErrorCode::NotFound, AppErrorCode::NotFound),
        (DomainErrorCode::Duplicate, AppErrorCode::Duplicate),
        (
            DomainErrorCode::InsufficientPosition,
            AppErrorCode::InsufficientPosition,
        ),
        (DomainErrorCode::Conflict, AppErrorCode::Conflict),
        (DomainErrorCode::StaleData, AppErrorCode::StaleData),
        (DomainErrorCode::NotSupported, AppErrorCode::NotSupported),
    ] {
        let converted: AppError = DomainError::new(dcode, "mensagem").into();
        assert_eq!(converted.code, acode);
    }

    // AppService::with_system_clock, accessors, and call_json across capabilities & error paths
    let store = Arc::new(InMemoryStore::new());
    let service = AppService::with_system_clock(store);
    assert_eq!(service.registry().len(), 84);
    let _ = service.store();
    let _ = service.clock().now_utc();

    // call_json unknown with partial match produces suggestions
    let partial_unknown = service
        .call_json("institution", actor(), TokenProfile::Full, json!({}))
        .await
        .expect_err("unknown capability");
    assert_eq!(partial_unknown.code, AppErrorCode::NotFound);
    assert!(
        partial_unknown
            .suggestions
            .contains(&"institution_list".to_string())
    );

    // call_json invalid JSON input -> validation_failed
    let bad_json = service
        .call_json(
            "institution_upsert",
            actor(),
            TokenProfile::Full,
            json!({"name": 12345}),
        )
        .await
        .expect_err("invalid input schema");
    assert_eq!(bad_json.code, AppErrorCode::ValidationFailed);
    assert_eq!(bad_json.field.as_deref(), Some("input"));

    // Exercise call_json across read and write capabilities
    for (name, payload) in [
        ("overview_get", json!({})),
        ("schema_get", json!({})),
        ("sql_query", json!({"sql": "SELECT 1"})),
        ("institution_list", json!({})),
        ("account_list", json!({})),
        ("asset_search", json!({})),
        ("entry_list", json!({})),
        ("valuation_list", json!({})),
        ("networth_get", json!({})),
        ("position_list", json!({})),
        ("audit_list", json!({})),
        ("restore_point_list", json!({})),
    ] {
        service
            .call_json(name, actor(), TokenProfile::Full, payload)
            .await
            .unwrap_or_else(|e| panic!("call_json({name}) failed: {e}"));
    }

    // Exercise call_json write + read paths + dry_run sensitive preview
    let inst_json = service
        .call_json(
            "institution_upsert",
            actor(),
            TokenProfile::Full,
            json!({"name": "Corretora JSON", "kind": "broker", "country": "BR"}),
        )
        .await
        .unwrap();
    let inst_id = inst_json["institution"]["id"].as_i64().unwrap();

    let acct_json = service
        .call_json(
            "account_upsert",
            actor(),
            TokenProfile::Full,
            json!({
                "institution_id": inst_id,
                "name": "Conta JSON",
                "kind": "brokerage",
                "tracking_mode": "ledger",
                "jurisdiction": "br",
                "currency": "BRL"
            }),
        )
        .await
        .unwrap();
    let acct_id = acct_json["account"]["id"].as_i64().unwrap();

    let asset_json = service
        .call_json(
            "asset_upsert",
            actor(),
            TokenProfile::Full,
            json!({
                "kind": "stock_br",
                "symbol": "JSON3",
                "name": "JSON S.A.",
                "currency": "BRL"
            }),
        )
        .await
        .unwrap();
    let asset_id = asset_json["asset"]["id"].as_i64().unwrap();

    service
        .call_json(
            "asset_get",
            actor(),
            TokenProfile::Full,
            json!({"id": asset_id}),
        )
        .await
        .unwrap();

    let rec_json = service
        .call_json(
            "entry_record",
            actor(),
            TokenProfile::Full,
            json!({
                "entries": [{
                    "account_id": acct_id,
                    "date": "2026-01-10",
                    "type": "buy",
                    "asset_id": asset_id,
                    "quantity": "10",
                    "unit_price": "20.00",
                    "gross_amount": "200.00",
                    "fees": "0.00",
                    "net_amount": "200.00",
                    "currency": "BRL",
                    "source": "manual"
                }]
            }),
        )
        .await
        .unwrap();
    let entry_id = rec_json["created_ids"][0].as_i64().unwrap();

    service
        .call_json(
            "entry_update",
            actor(),
            TokenProfile::Full,
            json!({"id": entry_id, "notes": "via json"}),
        )
        .await
        .unwrap();

    // Sensitive dry_run via call_json skips confirmation gate
    let dry_void = service
        .call_json(
            "entry_void",
            actor(),
            TokenProfile::Full,
            json!({"id": entry_id, "dry_run": true}),
        )
        .await
        .unwrap();
    assert_eq!(dry_void["dry_run"], json!(true));

    let val_json = service
        .call_json(
            "valuation_record",
            actor(),
            TokenProfile::Full,
            json!({
                "account_id": acct_id,
                "asset_id": asset_id,
                "date": "2026-01-15",
                "amount": "220.00",
                "currency": "BRL",
                "source": "manual"
            }),
        )
        .await
        .unwrap();
    let val_audit_id = val_json["audit_id"].as_i64().unwrap();

    service
        .call_json(
            "audit_undo",
            actor(),
            TokenProfile::Full,
            json!({
                "audit_id": val_audit_id,
                "confirm": true,
                "reason": "Desfazer via JSON"
            }),
        )
        .await
        .unwrap();

    service
        .call_json(
            "restore_point_create",
            actor(),
            TokenProfile::Full,
            json!({"name": "rp-json"}),
        )
        .await
        .unwrap();

    // Additional validation edge paths: sql_query empty/0/truncation, entry_list bad range,
    // entry_void nonexistent, institution_upsert unknown id / empty name, asset_upsert unknown id
    assert_eq!(
        service
            .execute::<SqlQuery>(
                actor(),
                TokenProfile::Full,
                SqlQueryInput {
                    sql: "   ".into(),
                    max_rows: None,
                },
            )
            .await
            .unwrap_err()
            .code,
        AppErrorCode::ValidationFailed
    );
    assert_eq!(
        service
            .execute::<SqlQuery>(
                actor(),
                TokenProfile::Full,
                SqlQueryInput {
                    sql: "SELECT * FROM institution".into(),
                    max_rows: Some(0),
                },
            )
            .await
            .unwrap_err()
            .code,
        AppErrorCode::ValidationFailed
    );
    assert_eq!(
        service
            .execute::<EntryList>(
                actor(),
                TokenProfile::Full,
                EntryListInput {
                    from: Some(date(2026, 12, 10)),
                    to: Some(date(2026, 12, 1)),
                    ..EntryListInput::default()
                },
            )
            .await
            .unwrap_err()
            .code,
        AppErrorCode::ValidationFailed
    );
    assert_eq!(
        service
            .execute::<EntryVoid>(
                actor(),
                TokenProfile::Full,
                EntryVoidInput {
                    id: 9999,
                    confirm: false,
                    reason: None,
                    dry_run: false,
                    idempotency_key: None,
                },
            )
            .await
            .unwrap_err()
            .code,
        AppErrorCode::NotFound
    );
    assert_eq!(
        service
            .execute::<EntryUpdate>(
                actor(),
                TokenProfile::Full,
                EntryUpdateInput {
                    id: 9999,
                    date: None,
                    settlement_date: None,
                    quantity: None,
                    unit_price: None,
                    gross_amount: None,
                    fees: None,
                    tax_withheld: None,
                    net_amount: None,
                    fx_rate: None,
                    notes: None,
                    dry_run: false,
                    idempotency_key: None,
                },
            )
            .await
            .unwrap_err()
            .code,
        AppErrorCode::NotFound
    );
    assert_eq!(
        service
            .execute::<InstitutionUpsert>(
                actor(),
                TokenProfile::Full,
                InstitutionUpsertInput {
                    id: Some(9999),
                    name: "Nao Existe".into(),
                    kind: InstitutionKind::Bank,
                    country: "BR".into(),
                    dry_run: false,
                    idempotency_key: None,
                },
            )
            .await
            .unwrap_err()
            .code,
        AppErrorCode::NotFound
    );
    assert_eq!(
        service
            .execute::<InstitutionUpsert>(
                actor(),
                TokenProfile::Full,
                InstitutionUpsertInput {
                    id: None,
                    name: "  ".into(),
                    kind: InstitutionKind::Bank,
                    country: "BR".into(),
                    dry_run: false,
                    idempotency_key: None,
                },
            )
            .await
            .unwrap_err()
            .code,
        AppErrorCode::ValidationFailed
    );
    assert_eq!(
        service
            .execute::<AssetUpsert>(
                actor(),
                TokenProfile::Full,
                AssetUpsertInput {
                    id: Some(9999),
                    kind: AssetKind::StockBr,
                    symbol: None,
                    name: "Nao Existe".into(),
                    currency: Currency::brl(),
                    identifiers: None,
                    terms: None,
                    reserved: None,
                    price_source: None,
                    status: None,
                    risk: None,
                    dry_run: false,
                    idempotency_key: None,
                },
            )
            .await
            .unwrap_err()
            .code,
        AppErrorCode::NotFound
    );
}
