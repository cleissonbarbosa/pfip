//! Phase 4 integration tests for `pfip-store` backed by FerrousDB 0.1.0.
//!
//! Covers:
//! 1. Migration 0005: schema version 5, index `idx_ledger_entry_type_date`, view `v_income`
//!    (valid income entries only, class from the asset or from its kind), still 34 tables.
//! 2. `list_income_entries` (type and date filters, voided entries left out).
//! 3. `list_snapshot_positions_range` across several snapshot dates.
//! 4. `rebuild_snapshots` writing a past range from the ledger and stored prices.
//! 5. Migration 0008: the stock lending fee (`lending_fee`) is income in `v_income`.

use std::str::FromStr;

use jiff::civil::Date;
use pfip_app::snapshots::{calendar_days, rebuild_snapshots};
use pfip_app::{
    InsertLedgerEntry, NewAccount, NewAsset, NewInstitution, SchemaObjectKind, SnapshotFilter,
    StoreExt, UpsertPrice,
};
use pfip_domain::{
    AccountKind, AccountStatus, AssetKind, AssetStatus, Currency, EntrySource, EntryType,
    InstitutionKind, Jurisdiction, NewLedgerEntry, TrackingMode, compute_fingerprint,
};
use pfip_store::{CURRENT_SCHEMA_VERSION, FerrousStore};
use rust_decimal::Decimal;
use serde_json::json;

fn d(s: &str) -> Decimal {
    Decimal::from_str(s).expect("valid decimal literal")
}

fn date(y: i16, m: i8, day: i8) -> Date {
    Date::new(y, m, day).expect("valid civil date")
}

struct Row {
    asset: i64,
    on: Date,
    kind: EntryType,
    quantity: Option<&'static str>,
    gross: &'static str,
    tax: Option<&'static str>,
    net: &'static str,
}

fn entry(account_id: i64, row: &Row) -> NewLedgerEntry {
    NewLedgerEntry {
        account_id,
        date: row.on,
        settlement_date: None,
        entry_type: row.kind,
        asset_id: Some(row.asset),
        quantity: row.quantity.map(d),
        unit_price: None,
        gross_amount: Some(d(row.gross)),
        fees: None,
        tax_withheld: row.tax.map(d),
        net_amount: d(row.net),
        currency: Currency::brl(),
        fx_rate: None,
        counterpart_account_id: None,
        related_entry_id: None,
        external_id: None,
        source: EntrySource::Manual,
        notes: None,
    }
}

struct Seeded {
    account_id: i64,
    stock_id: i64,
    fii_id: i64,
    voided_id: i64,
}

async fn seeded_store() -> (FerrousStore, Seeded) {
    let store = FerrousStore::open_in_memory().expect("open in-memory");
    store.migrate().expect("migrate");
    let seeded = store
        .with_write(false, |tx| {
            let inst = tx.insert_institution(&NewInstitution {
                name: "Corretora Fictícia".to_string(),
                kind: InstitutionKind::Broker,
                country: "BR".to_string(),
                created_at: "2026-01-01T12:00:00Z".to_string(),
            })?;
            let acct = tx.insert_account(&NewAccount {
                institution_id: inst.id,
                name: "Conta Fictícia".to_string(),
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
            })?;
            let asset = |kind: AssetKind, symbol: &str| NewAsset {
                kind,
                symbol: Some(symbol.to_string()),
                name: format!("Ativo {symbol}"),
                currency: Currency::brl(),
                identifiers: json!({}),
                terms: json!({}),
                reserved: false,
                price_source: Some("brapi".to_string()),
                status: AssetStatus::Active,
                created_at: "2026-01-01T12:00:00Z".to_string(),
                updated_at: "2026-01-01T12:00:00Z".to_string(),
            };
            let stock = tx.insert_asset(&asset(AssetKind::StockBr, "FICT3"))?;
            let fii = tx.insert_asset(&asset(AssetKind::Fii, "FICT11"))?;

            let rows = [
                Row {
                    asset: stock.id,
                    on: date(2026, 11, 2),
                    kind: EntryType::Buy,
                    quantity: Some("100"),
                    gross: "1000.00",
                    tax: None,
                    net: "1000.00",
                },
                Row {
                    asset: fii.id,
                    on: date(2026, 11, 2),
                    kind: EntryType::Buy,
                    quantity: Some("10"),
                    gross: "1000.00",
                    tax: None,
                    net: "1000.00",
                },
                Row {
                    asset: stock.id,
                    on: date(2026, 11, 20),
                    kind: EntryType::Jcp,
                    quantity: None,
                    gross: "20.00",
                    tax: Some("3.00"),
                    net: "17.00",
                },
                Row {
                    asset: fii.id,
                    on: date(2026, 11, 14),
                    kind: EntryType::FundDistribution,
                    quantity: None,
                    gross: "8.40",
                    tax: None,
                    net: "8.40",
                },
                Row {
                    asset: stock.id,
                    on: date(2026, 12, 3),
                    kind: EntryType::Dividend,
                    quantity: None,
                    gross: "5.00",
                    tax: None,
                    net: "5.00",
                },
                Row {
                    asset: stock.id,
                    on: date(2026, 12, 4),
                    kind: EntryType::Dividend,
                    quantity: None,
                    gross: "99.00",
                    tax: None,
                    net: "99.00",
                },
            ];
            let mut ids = Vec::new();
            for (i, row) in rows.iter().enumerate() {
                let new_entry = entry(acct.id, row);
                let fingerprint = compute_fingerprint(&new_entry);
                let created = tx.insert_entry(&InsertLedgerEntry {
                    entry: new_entry,
                    sequence: i64::try_from(i).unwrap() + 1,
                    fingerprint,
                    created_by: "test".to_string(),
                    created_at: "2026-12-08T12:00:00Z".to_string(),
                })?;
                ids.push(created.id);
            }
            let voided = tx.void_entry(
                ids[5],
                "2026-12-08T13:00:00Z",
                "test",
                "lançamento duplicado",
            )?;

            for (asset_id, on, close) in [
                (stock.id, date(2026, 11, 2), "10.00"),
                (fii.id, date(2026, 11, 2), "100.00"),
                (stock.id, date(2026, 11, 3), "10.50"),
                (fii.id, date(2026, 11, 3), "101.00"),
            ] {
                tx.upsert_price(&UpsertPrice {
                    asset_id,
                    date: on,
                    close: d(close),
                    currency: Currency::brl(),
                    source: "b3_cotahist".to_string(),
                    collected_at: "2026-12-08T12:00:00Z".to_string(),
                    suspect: false,
                })?;
            }
            Ok(Seeded {
                account_id: acct.id,
                stock_id: stock.id,
                fii_id: fii.id,
                voided_id: voided.id,
            })
        })
        .await
        .expect("seed");
    (store, seeded)
}

#[tokio::test]
async fn migration_0005_adds_income_view_and_type_date_index() {
    let (store, seeded) = seeded_store().await;
    assert_eq!(
        store.schema_version().expect("version"),
        CURRENT_SCHEMA_VERSION
    );

    let schema = store
        .with_read(|tx| tx.schema_metadata())
        .await
        .expect("schema metadata");
    assert_eq!(
        schema
            .iter()
            .filter(|o| o.kind == SchemaObjectKind::Table)
            .count(),
        43
    );
    assert!(
        schema
            .iter()
            .any(|o| o.name == "v_income" && o.kind == SchemaObjectKind::View)
    );

    // The view keeps valid income only, with the class of the asset kind. Decimals are stored
    // normalized (`20.00` is kept as `20`).
    let rows = store
        .sql_query(
            "SELECT entry_id, date, type, asset_symbol, gross_amount, tax_withheld, net_amount, allocation_class_id \
             FROM v_income ORDER BY date ASC, entry_id ASC",
            50,
        )
        .expect("query v_income");
    assert_eq!(rows.row_count, 3, "{rows:?}");
    let types: Vec<&str> = rows.rows.iter().map(|r| r[2].as_str().unwrap()).collect();
    assert_eq!(types, vec!["fund_distribution", "jcp", "dividend"]);
    assert_eq!(rows.rows[1][3], json!("FICT3"));
    assert_eq!(rows.rows[1][4], json!("20"));
    assert_eq!(rows.rows[1][5], json!("3"));
    assert_eq!(rows.rows[1][6], json!("17"));
    assert!(rows.rows.iter().all(|r| !r[7].is_null()));
    assert!(
        rows.rows
            .iter()
            .all(|r| r[0].as_i64() != Some(seeded.voided_id))
    );
}

#[tokio::test]
async fn migration_0008_counts_the_lending_fee_as_income() {
    let (store, seeded) = seeded_store().await;
    let (account_id, stock_id) = (seeded.account_id, seeded.stock_id);
    let fee_id = store
        .with_write(false, move |tx| {
            let fee = entry(
                account_id,
                &Row {
                    asset: stock_id,
                    on: date(2026, 12, 5),
                    kind: EntryType::LendingFee,
                    quantity: None,
                    gross: "3.21",
                    tax: None,
                    net: "3.21",
                },
            );
            let fingerprint = compute_fingerprint(&fee);
            Ok(tx
                .insert_entry(&InsertLedgerEntry {
                    entry: fee,
                    sequence: 1,
                    fingerprint,
                    created_by: "test".to_string(),
                    created_at: "2026-12-08T12:00:00Z".to_string(),
                })?
                .id)
        })
        .await
        .expect("insert lending fee");

    let rows = store
        .sql_query(
            "SELECT entry_id, type, net_amount FROM v_income WHERE type = 'lending_fee'",
            10,
        )
        .expect("query v_income");
    assert_eq!(rows.row_count, 1, "{rows:?}");
    assert_eq!(rows.rows[0][0].as_i64(), Some(fee_id));
    assert_eq!(rows.rows[0][2], json!("3.21"));

    let december = store
        .with_read(|tx| tx.list_income_entries(Some(date(2026, 12, 1)), None))
        .await
        .expect("income reads");
    let types: Vec<EntryType> = december.iter().map(|e| e.entry_type).collect();
    assert_eq!(types, vec![EntryType::Dividend, EntryType::LendingFee]);
}

#[tokio::test]
async fn income_entries_and_snapshot_range_reads() {
    let (store, seeded) = seeded_store().await;

    let (all, november, december) = store
        .with_read(|tx| {
            Ok((
                tx.list_income_entries(None, None)?,
                tx.list_income_entries(Some(date(2026, 11, 1)), Some(date(2026, 11, 30)))?,
                tx.list_income_entries(Some(date(2026, 12, 1)), None)?,
            ))
        })
        .await
        .expect("income reads");
    assert_eq!(all.len(), 3);
    assert!(all.iter().all(|e| e.voided_at.is_none()));
    assert_eq!(november.len(), 2);
    assert_eq!(november[0].entry_type, EntryType::FundDistribution);
    assert_eq!(november[1].entry_type, EntryType::Jcp);
    assert_eq!(december.len(), 1);
    assert_eq!(december[0].net_amount, d("5.00"));

    // Rebuild a past range from the ledger and the stored prices.
    let rebuilt = store
        .with_write(false, |tx| {
            let days = calendar_days(date(2026, 11, 2), date(2026, 11, 4))?;
            rebuild_snapshots(tx, &days, "2026-12-08T14:00:00Z")
        })
        .await
        .expect("rebuild");
    assert_eq!(rebuilt.dates.len(), 3);

    let (snapshots, rows) = store
        .with_read(|tx| {
            Ok((
                tx.list_portfolio_snapshots(&SnapshotFilter::default())?,
                tx.list_snapshot_positions_range(date(2026, 11, 2), date(2026, 11, 3))?,
            ))
        })
        .await
        .expect("snapshot reads");
    assert_eq!(snapshots.len(), 3);
    let value_on = |on: Date, asset: i64| {
        rows.iter()
            .find(|r| r.date == on && r.asset_id == asset && r.account_id == seeded.account_id)
            .and_then(|r| r.value_brl)
    };
    assert!(rows.windows(2).all(|w| w[0].date <= w[1].date));
    assert!(rows.iter().all(|r| r.date <= date(2026, 11, 3)));
    assert_eq!(
        value_on(date(2026, 11, 2), seeded.stock_id),
        Some(d("1000.00"))
    );
    assert_eq!(
        value_on(date(2026, 11, 3), seeded.stock_id),
        Some(d("1050.00"))
    );
    assert_eq!(
        value_on(date(2026, 11, 3), seeded.fii_id),
        Some(d("1010.00"))
    );

    // Rebuilding the same range again gives the same values (derived table).
    store
        .with_write(false, |tx| {
            let days = calendar_days(date(2026, 11, 2), date(2026, 11, 3))?;
            rebuild_snapshots(tx, &days, "2026-12-08T15:00:00Z")
        })
        .await
        .expect("rebuild again");
    let again = store
        .with_read(|tx| tx.list_snapshot_positions_range(date(2026, 11, 2), date(2026, 11, 3)))
        .await
        .expect("reads again");
    assert_eq!(again, rows);
}
