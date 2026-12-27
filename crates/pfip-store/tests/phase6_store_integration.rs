//! Phase 6 integration tests for `pfip-store` backed by FerrousDB 0.1.0.
//!
//! Covers:
//! 1. FDB-19: a FerrousDB branch cannot be opened as its own connection while
//!    `main` stays active, which is why scenarios use a database copy.
//! 2. FDB-18 with `MODIFY COLUMN`, and the recreated unique indexes of migration 0007.
//! 3. Migration 0007: schema version 7, 39 tables, `risk_check` and the five stress examples.
//! 4. Goals, stress scenarios, scenarios and asset risk overrides: insert, read and update.
//! 5. Scenario copies: a write in the copy does not reach the main database; close, reopen
//!    and delete; encrypted copies open with the same key.
//! 6. Logical export of the three new tables.

use std::sync::Arc;

use ferrous_db::{DataType, Database};
use jiff::civil::date;
use pfip_app::{
    AppErrorCode, NewAlert, NewAsset, NewGoal, NewInstitution, NewScenario, NewStressScenario,
    ScenarioPort, SchemaObjectKind, Store, StoreExt,
};
use pfip_domain::{
    AlertCondition, AlertKind, AlertSeverity, AlertSubjectKind, AssetKind, AssetStatus, Currency,
    GoalKind, GoalStatus, InstitutionKind,
};
use pfip_store::{CURRENT_SCHEMA_VERSION, FerrousScenarioPort, FerrousStore};
use rust_decimal::Decimal;
use serde_json::json;
use tempfile::tempdir;

fn names(conn: &mut ferrous_db::Connection) -> Vec<String> {
    let rs = conn
        .query("SELECT name FROM items ORDER BY id")
        .expect("select items");
    rs.rows
        .iter()
        .map(|row| match row.first() {
            Some(Some(DataType::Text(text))) => text.clone(),
            other => panic!("unexpected cell {other:?}"),
        })
        .collect()
}

/// FERROUSDB(FDB-19, https://github.com/cleissonbarbosa/ferrousDB/issues/12): the documented way to read a branch is `branch_switch`,
/// which swaps the live database file. Two connections of the same database
/// cannot look at `main` and at a branch at the same time: switching one
/// connection moves the other too. Scenarios therefore open a `save_copy` of
/// the database as their own `Database`.
///
/// When FerrousDB offers a branch connection alongside `main`, this test fails
/// and the workaround in `scenario.rs` can be revisited.
#[test]
fn fdb19_branch_switch_moves_every_connection_of_the_database() {
    let dir = tempdir().expect("tempdir");
    let path = dir.path().join("main.ferrous");
    let db = Database::open(&path).expect("open plain database");
    let mut main_conn = db.connect();
    let mut scenario_conn = db.connect();

    main_conn
        .execute("CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL)")
        .expect("create table");
    main_conn
        .execute("INSERT INTO items VALUES (1, 'real')")
        .expect("insert on main");

    scenario_conn
        .branch_create("what-if")
        .expect("branch_create");
    scenario_conn
        .branch_switch("what-if")
        .expect("branch_switch on the scenario connection");
    scenario_conn
        .execute("INSERT INTO items VALUES (2, 'hypothetical')")
        .expect("insert on the branch");

    // The connection that never switched should still see only `main`.
    // With FerrousDB 0.1.0 it sees the branch row too.
    let seen_by_main = names(&mut main_conn);
    assert_eq!(
        seen_by_main,
        vec!["real".to_string(), "hypothetical".to_string()],
        "FDB-19: the connection that stayed on main sees the branch"
    );
}

fn partial_unique_table(conn: &mut ferrous_db::Connection) {
    conn.execute(
        "CREATE TABLE a (id INTEGER PRIMARY KEY, kind TEXT NOT NULL CHECK (kind IN ('x', 'y')), g TEXT NOT NULL, status TEXT NOT NULL)",
    )
    .expect("create");
    conn.execute("CREATE UNIQUE INDEX idx_a_live ON a (g) WHERE status <> 'resolved'")
        .expect("index");
    conn.execute("INSERT INTO a VALUES (1, 'x', 'k', 'open')")
        .expect("row");
}

#[test]
fn partial_unique_index_refuses_a_second_live_row() {
    let dir = tempdir().expect("tempdir");
    let db = Database::open(dir.path().join("m.ferrous")).expect("open");
    let mut conn = db.connect();
    partial_unique_table(&mut conn);
    assert!(
        conn.execute("INSERT INTO a VALUES (4, 'x', 'k', 'open')")
            .is_err()
    );
    conn.execute("INSERT INTO a VALUES (5, 'x', 'k', 'resolved')")
        .expect("a resolved row is outside the index");
}

/// FERROUSDB(FDB-18, https://github.com/cleissonbarbosa/FerrousDB/issues/9): `ALTER TABLE ...
/// MODIFY COLUMN` clears the `unique` flag of the table's unique indexes, like `ADD COLUMN`.
/// Migration 0007 widens the `CHECK` of `alert.kind` and `alert.subject_kind` with
/// `MODIFY COLUMN` and then recreates `idx_alert_live_group`.
///
/// When FerrousDB keeps the flag, this test fails and the recreation can go.
#[test]
fn fdb18_modify_column_clears_the_unique_flag() {
    let dir = tempdir().expect("tempdir");
    let db = Database::open(dir.path().join("m.ferrous")).expect("open");
    let mut conn = db.connect();
    partial_unique_table(&mut conn);
    conn.execute("ALTER TABLE a MODIFY COLUMN kind TEXT NOT NULL CHECK (kind IN ('x', 'y', 'z'))")
        .expect("modify column");
    conn.execute("INSERT INTO a VALUES (2, 'z', 'k2', 'open')")
        .expect("the widened CHECK accepts z");
    assert!(
        conn.execute("INSERT INTO a VALUES (3, 'w', 'k3', 'open')")
            .is_err(),
        "the widened CHECK still refuses w"
    );
    let duplicate = conn.execute("INSERT INTO a VALUES (4, 'x', 'k', 'open')");
    assert!(
        duplicate.is_ok(),
        "FDB-18: after MODIFY COLUMN the unique index accepts a duplicate"
    );

    // The workaround: drop and recreate the index right after the ALTER TABLE.
    conn.execute("DELETE FROM a WHERE id = 4")
        .expect("undo duplicate");
    conn.execute("DROP INDEX idx_a_live").expect("drop index");
    conn.execute("CREATE UNIQUE INDEX idx_a_live ON a (g) WHERE status <> 'resolved'")
        .expect("recreate index");
    assert!(
        conn.execute("INSERT INTO a VALUES (6, 'x', 'k', 'open')")
            .is_err(),
        "the recreated index refuses the duplicate again"
    );
}

// ---------------------------------------------------------------------------
// Migration 0007 and repositories
// ---------------------------------------------------------------------------

fn migrated() -> FerrousStore {
    let store = FerrousStore::open_in_memory().expect("open in-memory");
    store.migrate().expect("migrate");
    store
}

fn d(text: &str) -> Decimal {
    Decimal::from_str_exact(text).expect("decimal")
}

fn risk_alert(group_key: &str, kind: AlertKind, subject_kind: AlertSubjectKind) -> NewAlert {
    NewAlert {
        condition: AlertCondition {
            kind,
            severity: AlertSeverity::Attention,
            group_key: group_key.to_string(),
            subject_kind,
            subject_ref: "banco alfa".to_string(),
            subject_label: "Banco Alfa".to_string(),
            title: "Concentração acima do teto: Banco Alfa".to_string(),
            body: "Emissor com 80% da carteira investível; o teto da política é 50%.".to_string(),
            data: json!({ "share_pct": "80.00", "magnitude": "80.00" }),
        },
        created_by: "system:risk_check".to_string(),
        created_at: "2026-12-08T23:25:00Z".to_string(),
    }
}

#[tokio::test]
async fn migration_0007_adds_risk_goal_and_scenario_tables() {
    let store = migrated();
    const { assert!(CURRENT_SCHEMA_VERSION >= 7) };
    assert_eq!(
        store.schema_version().expect("version"),
        CURRENT_SCHEMA_VERSION
    );

    let schema = store
        .with_read(|tx| tx.schema_metadata())
        .await
        .expect("schema metadata");
    let tables: Vec<&str> = schema
        .iter()
        .filter(|o| o.kind == SchemaObjectKind::Table)
        .map(|o| o.name.as_str())
        .collect();
    assert_eq!(tables.len(), 43);
    for table in ["goal", "stress_scenario", "scenario"] {
        assert!(tables.contains(&table), "{table}");
    }
    let asset = schema.iter().find(|o| o.name == "asset").expect("asset");
    assert!(asset.columns.iter().any(|c| c.name == "risk"));

    let routines = store
        .with_read(|tx| tx.list_routines())
        .await
        .expect("routines");
    let risk_check = routines
        .iter()
        .find(|r| r.name == "risk_check")
        .expect("risk_check routine");
    assert_eq!(risk_check.schedule, "daily 20:25");
    assert!(risk_check.enabled);
    assert_eq!(risk_check.config["depends_on"], json!(["daily_snapshot"]));

    let examples = store
        .with_read(|tx| tx.list_stress_scenarios(false))
        .await
        .expect("stress scenarios");
    let names: Vec<&str> = examples.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "Queda forte de bolsa",
            "Disparada do dólar",
            "Queda do dólar",
            "Alta de juros",
            "Inverno cripto",
        ]
    );
    assert!(
        examples
            .iter()
            .all(|s| s.builtin && s.active && s.shocks == json!({})),
        "Q-62: the examples carry no percentages"
    );
}

#[tokio::test]
async fn migration_0007_widens_alert_checks_and_keeps_unique_indexes() {
    let store = migrated();
    store
        .with_write(false, |tx| {
            tx.insert_alert(&risk_alert(
                "concentration_limit:issuer:banco alfa",
                AlertKind::ConcentrationLimit,
                AlertSubjectKind::Issuer,
            ))?;
            tx.insert_alert(&risk_alert(
                "reserve_shortfall",
                AlertKind::ReserveShortfall,
                AlertSubjectKind::Portfolio,
            ))?;
            tx.insert_alert(&risk_alert(
                "concentration_limit:institution:3",
                AlertKind::ConcentrationLimit,
                AlertSubjectKind::Institution,
            ))
        })
        .await
        .expect("the widened CHECKs accept the risk kinds and subjects");

    // FDB-18: the partial unique index was recreated after MODIFY COLUMN.
    let duplicate = store
        .with_write(false, |tx| {
            tx.insert_alert(&risk_alert(
                "reserve_shortfall",
                AlertKind::ReserveShortfall,
                AlertSubjectKind::Portfolio,
            ))
        })
        .await;
    assert!(duplicate.is_err(), "one live alert per group key");

    // FDB-18: the unique index (kind, symbol) of `asset` was recreated after ADD COLUMN.
    let new_asset = || NewAsset {
        kind: AssetKind::StockBr,
        symbol: Some("ABCD3".to_string()),
        name: "Empresa Fictícia ON".to_string(),
        currency: Currency::new("BRL").expect("currency"),
        identifiers: json!({}),
        terms: json!({}),
        reserved: false,
        price_source: None,
        status: AssetStatus::Active,
        created_at: "2026-12-08T12:00:00Z".to_string(),
        updated_at: "2026-12-08T12:00:00Z".to_string(),
    };
    let first = new_asset();
    store
        .with_write(false, move |tx| tx.insert_asset(&first))
        .await
        .expect("first asset");
    let second = new_asset();
    let err = store
        .with_write(false, move |tx| tx.insert_asset(&second))
        .await
        .expect_err("same kind and symbol");
    assert_eq!(err.code, AppErrorCode::Duplicate);
}

#[tokio::test]
async fn goals_stress_scenarios_scenarios_and_asset_risk_round_trip() {
    let store = migrated();

    // Goals.
    let goal = store
        .with_write(false, |tx| {
            tx.insert_goal(&NewGoal {
                name: "Casa própria".to_string(),
                kind: GoalKind::Amount,
                scope: "investable".to_string(),
                target_amount: Some(d("500000")),
                currency: Currency::new("BRL").expect("currency"),
                target_date: Some(date(2031, 12, 31)),
                priority: 1,
                params: json!({}),
                notes: None,
                status: GoalStatus::Active,
                created_by: "user".to_string(),
                created_at: "2026-12-08T12:00:00Z".to_string(),
            })
        })
        .await
        .expect("insert goal");
    let mut updated = goal.clone();
    updated.status = GoalStatus::Achieved;
    updated.notes = Some("Alcançada.".to_string());
    updated.updated_at = "2026-12-09T12:00:00Z".to_string();
    let to_write = updated.clone();
    store
        .with_write(false, move |tx| tx.update_goal(&to_write))
        .await
        .expect("update goal");
    let (all, active, read) = store
        .with_read(move |tx| {
            Ok((
                tx.list_goals(None)?,
                tx.list_goals(Some(GoalStatus::Active))?,
                tx.get_goal(goal.id)?,
            ))
        })
        .await
        .expect("read goals");
    assert_eq!(all, vec![updated.clone()]);
    assert!(active.is_empty());
    assert_eq!(read, Some(updated));

    // Stress scenarios: unique name, deactivated not deleted.
    let created = store
        .with_write(false, |tx| {
            tx.insert_stress_scenario(&NewStressScenario {
                name: "Choque próprio".to_string(),
                shocks: json!({ "equity_br": "-30", "usd_brl": "20" }),
                notes: Some("Fictício.".to_string()),
                active: true,
                created_at: "2026-12-08T12:00:00Z".to_string(),
            })
        })
        .await
        .expect("insert stress scenario");
    assert!(!created.builtin);
    let duplicate = store
        .with_write(false, |tx| {
            tx.insert_stress_scenario(&NewStressScenario {
                name: "Inverno cripto".to_string(),
                shocks: json!({}),
                notes: None,
                active: true,
                created_at: "2026-12-08T12:00:00Z".to_string(),
            })
        })
        .await
        .expect_err("names are unique");
    assert_eq!(duplicate.code, AppErrorCode::Duplicate);
    let mut inactive = created.clone();
    inactive.active = false;
    inactive.updated_at = "2026-12-09T12:00:00Z".to_string();
    let to_write = inactive.clone();
    store
        .with_write(false, move |tx| tx.update_stress_scenario(&to_write))
        .await
        .expect("update stress scenario");
    let (active, all) = store
        .with_read(|tx| {
            Ok((
                tx.list_stress_scenarios(false)?,
                tx.list_stress_scenarios(true)?,
            ))
        })
        .await
        .expect("list stress scenarios");
    assert_eq!(active.len(), 5);
    assert_eq!(all.len(), 6);
    assert_eq!(all.last(), Some(&inactive));

    // Scenarios.
    let scenario = store
        .with_write(false, |tx| {
            tx.insert_scenario(&NewScenario {
                name: "Comprar imóvel".to_string(),
                storage: "scenario-1.ferrous".to_string(),
                base_at: "2026-12-08T12:00:00Z".to_string(),
                notes: None,
                created_by: "user".to_string(),
                created_at: "2026-12-08T12:00:00Z".to_string(),
            })
        })
        .await
        .expect("insert scenario");
    let mut discarded = scenario.clone();
    discarded.discarded_at = Some("2026-12-09T12:00:00Z".to_string());
    discarded.discard_reason = Some("Teste concluído.".to_string());
    let to_write = discarded.clone();
    store
        .with_write(false, move |tx| tx.update_scenario(&to_write))
        .await
        .expect("discard scenario");
    let (open, all, read) = store
        .with_read(move |tx| {
            Ok((
                tx.list_scenarios(false)?,
                tx.list_scenarios(true)?,
                tx.get_scenario(scenario.id)?,
            ))
        })
        .await
        .expect("list scenarios");
    assert!(open.is_empty());
    assert_eq!(all, vec![discarded.clone()]);
    assert_eq!(read, Some(discarded));

    // Asset risk overrides: a separate map, cleared by an empty object.
    let asset = store
        .with_write(false, |tx| {
            tx.insert_asset(&NewAsset {
                kind: AssetKind::BankBond,
                symbol: None,
                name: "CDB Fictício".to_string(),
                currency: Currency::new("BRL").expect("currency"),
                identifiers: json!({}),
                terms: json!({ "issuer": "Banco Alfa" }),
                reserved: false,
                price_source: None,
                status: AssetStatus::Active,
                created_at: "2026-12-08T12:00:00Z".to_string(),
                updated_at: "2026-12-08T12:00:00Z".to_string(),
            })
        })
        .await
        .expect("insert asset");
    let asset_id = asset.id;
    store
        .with_write(false, move |tx| {
            tx.set_asset_risk(asset_id, &json!({ "issuer_group": "Grupo Alfa" }))
        })
        .await
        .expect("set risk");
    let map = store
        .with_read(|tx| tx.get_asset_risk_map())
        .await
        .expect("risk map");
    assert_eq!(
        map.get(&asset_id),
        Some(&json!({ "issuer_group": "Grupo Alfa" }))
    );
    store
        .with_write(false, move |tx| tx.set_asset_risk(asset_id, &json!({})))
        .await
        .expect("clear risk");
    let map = store
        .with_read(|tx| tx.get_asset_risk_map())
        .await
        .expect("risk map");
    assert!(map.is_empty());
}

// ---------------------------------------------------------------------------
// Scenario copies (FDB-19 workaround)
// ---------------------------------------------------------------------------

fn institution(name: &str) -> NewInstitution {
    NewInstitution {
        name: name.to_string(),
        kind: InstitutionKind::Bank,
        country: "BR".to_string(),
        created_at: "2026-12-08T12:00:00Z".to_string(),
    }
}

async fn institution_names(store: &dyn Store) -> Vec<String> {
    let mut names: Vec<String> = store
        .with_read(|tx| tx.list_institutions(&Default::default()))
        .await
        .expect("list institutions")
        .into_iter()
        .map(|i| i.name)
        .collect();
    names.sort();
    names
}

#[tokio::test]
async fn scenario_copy_is_isolated_from_the_main_database() {
    let dir = tempdir().expect("tempdir");
    let main = FerrousStore::open_plain(dir.path().join("pfip.ferrous")).expect("open main");
    main.migrate().expect("migrate");
    let main = Arc::new(main);
    main.with_write(false, |tx| {
        tx.insert_institution(&institution("Banco Real"))
    })
    .await
    .expect("insert on main");

    let port = FerrousScenarioPort::new(Arc::clone(&main), dir.path().join("scenarios"));
    port.create_copy("scenario-a.ferrous").expect("create copy");
    assert!(port.exists("scenario-a.ferrous"));
    assert_eq!(port.list().expect("list"), vec!["scenario-a.ferrous"]);
    assert!(
        port.create_copy("scenario-a.ferrous").is_err(),
        "a copy is never overwritten"
    );
    assert!(port.create_copy("../escape.ferrous").is_err());

    let copy = port.open("scenario-a.ferrous").expect("open copy");
    copy.with_write(false, |tx| {
        tx.insert_institution(&institution("Banco Hipotético"))
    })
    .await
    .expect("insert on the copy");

    assert_eq!(institution_names(main.as_ref()).await, vec!["Banco Real"]);
    assert_eq!(
        institution_names(copy.as_ref()).await,
        vec!["Banco Hipotético", "Banco Real"]
    );

    // The synchronous read used by `scenario_diff` sees the copy.
    let boxed = port
        .read_sync(
            "scenario-a.ferrous",
            Box::new(|tx| {
                let count = tx.list_institutions(&Default::default())?.len();
                Ok(Box::new(count) as Box<dyn std::any::Any + Send>)
            }),
        )
        .expect("read_sync");
    assert_eq!(*boxed.downcast::<usize>().expect("usize"), 2);

    // Closing and reopening keeps what was written in the copy.
    drop(copy);
    port.close("scenario-a.ferrous");
    let reopened = port.open("scenario-a.ferrous").expect("reopen copy");
    assert_eq!(institution_names(reopened.as_ref()).await.len(), 2);
    drop(reopened);

    port.delete("scenario-a.ferrous").expect("delete copy");
    assert!(!port.exists("scenario-a.ferrous"));
    assert!(port.list().expect("list").is_empty());
    let gone = port.open("scenario-a.ferrous").err().expect("deleted copy");
    assert_eq!(gone.code, AppErrorCode::NotFound);
    port.delete("scenario-a.ferrous")
        .expect("deleting twice is not an error");
}

#[tokio::test]
async fn encrypted_scenario_copy_opens_with_the_main_key() {
    let dir = tempdir().expect("tempdir");
    let key = [7u8; 32];
    let main = FerrousStore::open_encrypted(dir.path().join("pfip.ferrous"), key).expect("open");
    main.migrate().expect("migrate");
    let main = Arc::new(main);
    main.with_write(false, |tx| {
        tx.insert_institution(&institution("Banco Real"))
    })
    .await
    .expect("insert on main");

    let port = FerrousScenarioPort::new(Arc::clone(&main), dir.path().join("scenarios"));
    port.create_copy("scenario-b.ferrous").expect("create copy");
    assert!(
        FerrousStore::open_plain(dir.path().join("scenarios/scenario-b.ferrous")).is_err(),
        "the copy is encrypted"
    );
    let copy = port.open("scenario-b.ferrous").expect("open copy");
    assert_eq!(institution_names(copy.as_ref()).await, vec!["Banco Real"]);
}

#[tokio::test]
async fn logical_export_includes_the_phase6_tables() {
    let store = migrated();
    store
        .with_write(false, |tx| {
            tx.insert_goal(&NewGoal {
                name: "Independência".to_string(),
                kind: GoalKind::FinancialIndependence,
                scope: "investable".to_string(),
                target_amount: None,
                currency: Currency::new("BRL").expect("currency"),
                target_date: None,
                priority: 0,
                params: json!({}),
                notes: None,
                status: GoalStatus::Active,
                created_by: "user".to_string(),
                created_at: "2026-12-08T12:00:00Z".to_string(),
            })?;
            tx.insert_scenario(&NewScenario {
                name: "E se".to_string(),
                storage: "scenario-1.ferrous".to_string(),
                base_at: "2026-12-08T12:00:00Z".to_string(),
                notes: None,
                created_by: "user".to_string(),
                created_at: "2026-12-08T12:00:00Z".to_string(),
            })
        })
        .await
        .expect("seed");
    let dir = tempdir().expect("tempdir");
    let export_dir = dir.path().join("export");
    let manifest = store
        .export_logical(&export_dir, "2026-12-08T23:30:00Z")
        .expect("export");
    assert_eq!(manifest.tables.len(), 43);
    let count = |table: &str| {
        manifest
            .tables
            .iter()
            .find(|t| t.table == table)
            .map(|t| t.row_count)
    };
    assert_eq!(count("goal"), Some(1));
    assert_eq!(count("stress_scenario"), Some(5));
    assert_eq!(count("scenario"), Some(1));

    let dst = migrated();
    let report = dst.import_logical(&export_dir).expect("import");
    assert_eq!(report.tables_imported, 43);
    assert!(report.integrity_ok);
    let (goals, examples, scenarios) = dst
        .with_read(|tx| {
            Ok((
                tx.list_goals(None)?,
                tx.list_stress_scenarios(true)?,
                tx.list_scenarios(true)?,
            ))
        })
        .await
        .expect("read back");
    assert_eq!(goals.len(), 1);
    assert_eq!(examples.len(), 5);
    assert_eq!(scenarios.len(), 1);
}
