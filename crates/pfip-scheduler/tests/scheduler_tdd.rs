//! Comprehensive TDD suite for `pfip-scheduler`.
//!
//! Covers:
//! 1. Schedule parsing & `America/Sao_Paulo` next-run / overdue detection (`weekdays`, `daily`, `weekly`, cron subset).
//! 2. Startup catch-up running overdue routines in exact dependency order (`price_refresh` & `crypto_price_refresh`
//!    before `daily_snapshot`) and skipping up-to-date routines.
//! 3. `daily_snapshot` multi-day backfill when machine was powered off for 5 days (creates all 5 missing snapshots).
//! 4. Non-overlapping mutex guard skipping concurrent triggers of the same routine.
//! 5. Failed routine recording `status = "error"` in `routine_run` after bounded retries without blocking other routines,
//!    plus recovery on transient retries.
//! 6. Background `spawn_loop` executing due routines and shutting down cleanly.
//! 7. Production `FerrousHooks` integration with real `FerrousStore::check_integrity` and `FerrousStore::create_backup`.

use std::str::FromStr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex as StdMutex};

use async_trait::async_trait;
use jiff::Timestamp;
use jiff::civil::{Weekday, date};
use pfip_app::capabilities::account::{AccountUpsert, AccountUpsertInput};
use pfip_app::capabilities::asset::{AssetUpsert, AssetUpsertInput};
use pfip_app::capabilities::entry::{EntryRecord, EntryRecordInput};
use pfip_app::capabilities::institution::{InstitutionUpsert, InstitutionUpsertInput};
use pfip_app::capabilities::market::{PriceRecord, PriceRecordInput};
use pfip_app::{
    Actor, AppError, AppService, FixedClock, InMemoryStore, MarketRefreshBatch, MarketRefreshPort,
    MarketRefreshRequest, SnapshotFilter, Store, StoreExt, TokenProfile, UpsertPrice,
};
use pfip_domain::{
    AccountKind, AssetKind, Currency, EntrySource, EntryType, InstitutionKind, Jurisdiction,
    NewLedgerEntry, PortfolioSnapshot, TrackingMode,
};
use pfip_scheduler::{
    FerrousHooks, IntegrityAndBackupHooks, NoopHooks, RetryPolicy, RoutineExecutor, RoutineName,
    RoutineSchedule, RoutineStatus, ScheduleError, Scheduler, is_overdue, next_run_after,
};
use pfip_store::{BackupConfig, FerrousStore};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use tokio::sync::{Notify, watch};

fn ts(iso: &str) -> Timestamp {
    Timestamp::from_str(iso).expect("valid ISO-8601 UTC timestamp")
}

fn d(raw: &str) -> Decimal {
    Decimal::from_str(raw).expect("valid decimal literal")
}

// ============================================================================
// 1. Schedule Parsing & America/Sao_Paulo Next-Run / Overdue Detection
// ============================================================================

#[test]
fn schedule_parsing_and_sao_paulo_next_run_and_overdue() {
    // Parse human-readable schedules
    let weekdays = RoutineSchedule::parse("weekdays 19:30").expect("parse weekdays");
    assert_eq!(
        weekdays,
        RoutineSchedule::Weekdays {
            hour: 19,
            minute: 30
        }
    );
    assert_eq!(weekdays.to_string(), "weekdays 19:30");

    let daily = RoutineSchedule::parse("daily 20:15").expect("parse daily");
    assert_eq!(
        daily,
        RoutineSchedule::Daily {
            hour: 20,
            minute: 15
        }
    );
    assert_eq!(daily.to_string(), "daily 20:15");

    let weekly_sun = RoutineSchedule::parse("weekly sun 21:00").expect("parse weekly sun");
    assert_eq!(
        weekly_sun,
        RoutineSchedule::Weekly {
            weekday: Weekday::Sunday,
            hour: 21,
            minute: 0
        }
    );
    assert_eq!(weekly_sun.to_string(), "weekly sun 21:00");

    // Cron subset compatibility (used by InMemoryStore defaults)
    assert_eq!(
        RoutineSchedule::parse("0 19 * * 1-5").unwrap(),
        RoutineSchedule::Weekdays {
            hour: 19,
            minute: 0
        }
    );
    assert_eq!(
        RoutineSchedule::parse("30 21 * * *").unwrap(),
        RoutineSchedule::Daily {
            hour: 21,
            minute: 30
        }
    );
    assert_eq!(
        RoutineSchedule::parse("0 3 * * 0").unwrap(),
        RoutineSchedule::Weekly {
            weekday: Weekday::Sunday,
            hour: 3,
            minute: 0
        }
    );

    // Invalid schedule rejections
    assert_eq!(RoutineSchedule::parse(""), Err(ScheduleError::Empty));
    assert!(matches!(
        RoutineSchedule::parse("weekdays 25:00"),
        Err(ScheduleError::InvalidTime(_))
    ));
    assert!(matches!(
        RoutineSchedule::parse("weekly funday 10:00"),
        Err(ScheduleError::InvalidWeekday(_))
    ));
    assert!(matches!(
        RoutineSchedule::parse("hourly 10:00"),
        Err(ScheduleError::InvalidSyntax(_))
    ));

    // --- Weekdays skipping Sat & Sun in America/Sao_Paulo (UTC-3) ---
    // 2026-12-04 is Friday. 19:30 SP == 22:30 UTC.
    // Before 19:30 SP on Friday (22:00 UTC = 19:00 SP) -> same Friday 22:30 UTC.
    assert_eq!(
        next_run_after(&weekdays, ts("2026-12-04T22:00:00Z")),
        ts("2026-12-04T22:30:00Z")
    );
    // At exact 19:30 SP on Friday (22:30 UTC) -> strictly next occurrence is Monday 2026-12-07 22:30 UTC!
    assert_eq!(
        next_run_after(&weekdays, ts("2026-12-04T22:30:00Z")),
        ts("2026-12-07T22:30:00Z")
    );
    // On Saturday 2026-12-05 -> skips Sat & Sun, lands on Monday 2026-12-07 22:30 UTC.
    assert_eq!(
        next_run_after(&weekdays, ts("2026-12-05T15:00:00Z")),
        ts("2026-12-07T22:30:00Z")
    );

    // Weekdays overdue check across weekend:
    // Ran Friday 2026-12-04 at 22:31 UTC (19:31 SP).
    let fri_ran = Some(ts("2026-12-04T22:31:00Z"));
    // Saturday noon, Sunday night, and Monday 19:00 SP (22:00 UTC) are NOT overdue!
    assert!(!is_overdue(&weekdays, fri_ran, ts("2026-12-05T15:00:00Z")));
    assert!(!is_overdue(&weekdays, fri_ran, ts("2026-12-06T23:59:00Z")));
    assert!(!is_overdue(&weekdays, fri_ran, ts("2026-12-07T22:00:00Z")));
    // Monday 19:35 SP (22:35 UTC) IS overdue!
    assert!(is_overdue(&weekdays, fri_ran, ts("2026-12-07T22:35:00Z")));
    // Never ran (`None`) -> overdue.
    assert!(is_overdue(&weekdays, None, ts("2026-12-05T15:00:00Z")));

    // --- Daily 20:15 SP (23:15 UTC) ---
    assert_eq!(
        next_run_after(&daily, ts("2026-12-07T23:00:00Z")),
        ts("2026-12-07T23:15:00Z")
    );
    assert_eq!(
        next_run_after(&daily, ts("2026-12-07T23:15:00Z")),
        ts("2026-12-08T23:15:00Z")
    );
    // Ran Monday 23:16 UTC -> Tuesday 12:00 UTC is NOT overdue; Wednesday 12:00 UTC IS overdue (missed Tuesday 23:15 UTC).
    let mon_ran = Some(ts("2026-12-07T23:16:00Z"));
    assert!(!is_overdue(&daily, mon_ran, ts("2026-12-08T12:00:00Z")));
    assert!(is_overdue(&daily, mon_ran, ts("2026-12-09T12:00:00Z")));

    // --- Weekly Sunday 21:00 SP (Monday 00:00 UTC!) ---
    // Note timezone wrap! Sunday 2026-12-06 21:00 SP == 2026-12-07T00:00:00Z!
    assert_eq!(
        next_run_after(&weekly_sun, ts("2026-12-06T23:00:00Z")),
        ts("2026-12-07T00:00:00Z")
    );
    // On Monday 2026-12-07 12:00 UTC (09:00 SP), next Sunday 21:00 SP is 2026-12-14T00:00:00Z.
    assert_eq!(
        next_run_after(&weekly_sun, ts("2026-12-07T12:00:00Z")),
        ts("2026-12-14T00:00:00Z")
    );
    // Ran Sunday Dec 6 at 21:05 SP (Dec 7 00:05 UTC) -> NOT overdue on Dec 9.
    assert!(!is_overdue(
        &weekly_sun,
        Some(ts("2026-12-07T00:05:00Z")),
        ts("2026-12-09T15:00:00Z")
    ));
    // Last ran previous Sunday Nov 29 21:05 SP (Nov 30 00:05 UTC) -> IS overdue on Mon Dec 7 12:00 UTC!
    assert!(is_overdue(
        &weekly_sun,
        Some(ts("2026-11-30T00:05:00Z")),
        ts("2026-12-07T12:00:00Z")
    ));
}

// ============================================================================
// Test Doubles for MarketRefreshPort & IntegrityAndBackupHooks
// ============================================================================

type RecordedMarketCall = (Vec<i64>, bool, bool);

struct RecordingMarketPort {
    events: Arc<StdMutex<Vec<String>>>,
    calls: Arc<StdMutex<Vec<RecordedMarketCall>>>,
    fail_non_crypto_times: Arc<AtomicU32>,
}

impl RecordingMarketPort {
    fn new(events: Arc<StdMutex<Vec<String>>>) -> Self {
        Self {
            events,
            calls: Arc::new(StdMutex::new(Vec::new())),
            fail_non_crypto_times: Arc::new(AtomicU32::new(0)),
        }
    }

    fn with_non_crypto_failures(events: Arc<StdMutex<Vec<String>>>, fail_times: u32) -> Self {
        Self {
            events,
            calls: Arc::new(StdMutex::new(Vec::new())),
            fail_non_crypto_times: Arc::new(AtomicU32::new(fail_times)),
        }
    }
}

#[async_trait]
impl MarketRefreshPort for RecordingMarketPort {
    async fn refresh(
        &self,
        request: &MarketRefreshRequest,
    ) -> Result<MarketRefreshBatch, AppError> {
        let is_crypto_only = !request.include_fx && !request.include_indices;
        let label = if is_crypto_only {
            "crypto_price_refresh"
        } else {
            "price_refresh"
        };
        self.events.lock().unwrap().push(label.to_string());
        self.calls.lock().unwrap().push((
            request.assets.iter().map(|a| a.id).collect(),
            request.include_fx,
            request.include_indices,
        ));

        if !is_crypto_only {
            let remaining = self.fail_non_crypto_times.load(Ordering::SeqCst);
            if remaining > 0 {
                self.fail_non_crypto_times.fetch_sub(1, Ordering::SeqCst);
                return Err(AppError::internal(
                    "brapi-unavailable",
                    "Fonte externa temporariamente indisponível.",
                ));
            }
        }

        let mut prices = Vec::new();
        for asset in &request.assets {
            prices.push(UpsertPrice {
                asset_id: asset.id,
                date: request.as_of,
                close: d("25.00"),
                currency: asset.currency.clone(),
                source: if is_crypto_only {
                    "coingecko".to_string()
                } else {
                    "brapi".to_string()
                },
                collected_at: "2026-12-07T23:30:00Z".to_string(),
                suspect: false,
            });
        }

        Ok(MarketRefreshBatch {
            prices,
            ..MarketRefreshBatch::default()
        })
    }
}

struct RecordingHooks {
    events: Arc<StdMutex<Vec<String>>>,
}

#[async_trait]
impl IntegrityAndBackupHooks for RecordingHooks {
    async fn check_integrity(&self) -> Result<Value, AppError> {
        self.events
            .lock()
            .unwrap()
            .push("integrity_check".to_string());
        Ok(json!({ "integrity_ok": true }))
    }

    async fn create_backup(&self, now_utc_iso: &str) -> Result<Value, AppError> {
        self.events.lock().unwrap().push("backup".to_string());
        Ok(json!({ "backup_created": true, "created_at": now_utc_iso }))
    }
}

async fn seed_stock_and_crypto_portfolio(
    service: &AppService,
    buy_date: jiff::civil::Date,
) -> (i64, i64, i64) {
    let inst = service
        .execute::<InstitutionUpsert>(
            Actor::cli(),
            TokenProfile::Full,
            InstitutionUpsertInput {
                id: None,
                name: "Corretora Teste".to_string(),
                kind: InstitutionKind::Broker,
                country: "BR".to_string(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create institution");

    let acct = service
        .execute::<AccountUpsert>(
            Actor::cli(),
            TokenProfile::Full,
            AccountUpsertInput {
                id: None,
                institution_id: inst.institution.id,
                name: "Conta Principal".to_string(),
                kind: AccountKind::Brokerage,
                tracking_mode: TrackingMode::Ledger,
                jurisdiction: Jurisdiction::Br,
                currency: Currency::brl(),
                status: None,
                history_complete_since: Some(buy_date),
                external_refs: None,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("create account");

    let stock = service
        .execute::<AssetUpsert>(
            Actor::cli(),
            TokenProfile::Full,
            AssetUpsertInput {
                id: None,
                kind: AssetKind::StockBr,
                symbol: Some("EXMP3".to_string()),
                name: "Exemplo S.A.".to_string(),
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
        .expect("create stock");

    let crypto = service
        .execute::<AssetUpsert>(
            Actor::cli(),
            TokenProfile::Full,
            AssetUpsertInput {
                id: None,
                kind: AssetKind::Crypto,
                symbol: Some("BTC".to_string()),
                name: "Bitcoin".to_string(),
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
        .expect("create crypto");

    service
        .execute::<EntryRecord>(
            Actor::cli(),
            TokenProfile::Full,
            EntryRecordInput {
                entries: vec![
                    NewLedgerEntry {
                        account_id: acct.account.id,
                        date: buy_date,
                        settlement_date: None,
                        entry_type: EntryType::Buy,
                        asset_id: Some(stock.asset.id),
                        quantity: Some(d("100")),
                        unit_price: Some(d("10.00")),
                        gross_amount: Some(d("1000.00")),
                        fees: None,
                        tax_withheld: None,
                        net_amount: d("1000.00"),
                        currency: Currency::brl(),
                        fx_rate: None,
                        counterpart_account_id: None,
                        related_entry_id: None,
                        external_id: None,
                        source: EntrySource::Manual,
                        notes: None,
                    },
                    NewLedgerEntry {
                        account_id: acct.account.id,
                        date: buy_date,
                        settlement_date: None,
                        entry_type: EntryType::Buy,
                        asset_id: Some(crypto.asset.id),
                        quantity: Some(d("1")),
                        unit_price: Some(d("500.00")),
                        gross_amount: Some(d("500.00")),
                        fees: None,
                        tax_withheld: None,
                        net_amount: d("500.00"),
                        currency: Currency::brl(),
                        fx_rate: None,
                        counterpart_account_id: None,
                        related_entry_id: None,
                        external_id: None,
                        source: EntrySource::Manual,
                        notes: None,
                    },
                ],
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("record opening buys");

    (acct.account.id, stock.asset.id, crypto.asset.id)
}

// ============================================================================
// 2. Startup Catch-Up: Dependency Order & Skipping Up-To-Date Routines
// ============================================================================

#[tokio::test]
async fn startup_catchup_runs_overdue_in_dependency_order_and_skips_up_to_date() {
    let store = Arc::new(InMemoryStore::new());
    let dyn_store: Arc<dyn Store> = store.clone();
    // Monday 2026-12-07 23:30 UTC (20:30 America/Sao_Paulo)
    let clock = Arc::new(FixedClock::new(ts("2026-12-07T23:30:00Z")));

    let events = Arc::new(StdMutex::new(Vec::<String>::new()));
    let market = Arc::new(RecordingMarketPort::new(Arc::clone(&events)));
    let hooks = Arc::new(RecordingHooks {
        events: Arc::clone(&events),
    });

    let service = Arc::new(AppService::new(dyn_store, clock).with_market_refresh(market.clone()));
    let (_acct_id, stock_id, crypto_id) =
        seed_stock_and_crypto_portfolio(&service, date(2026, 12, 7)).await;

    // Mark `backup` as already up-to-date (ran today at 2026-12-07T23:25:00Z; InMemoryStore default schedule is `0 2 * * *` -> 05:00 UTC).
    // Mark `integrity_check` as already up-to-date (ran Sunday 2026-12-06 at 06:05 UTC; default schedule `0 3 * * 0` -> 06:00 UTC).
    store
        .with_write(false, |tx| {
            tx.update_routine_schedule("backup", Some("2026-12-07T23:25:00Z"), None)?;
            tx.update_routine_schedule("integrity_check", Some("2026-12-06T06:05:00Z"), None)?;
            Ok(())
        })
        .await
        .expect("mark backup and integrity_check up to date");

    let executor = Arc::new(RoutineExecutor::with_retry_policy(
        Arc::clone(&service),
        hooks,
        RetryPolicy::for_tests(),
    ));
    let scheduler = Scheduler::new(executor);

    let outcomes = scheduler
        .run_startup_catchup()
        .await
        .expect("startup catch-up succeeds");

    // Only the 3 overdue routines should have executed, in exact dependency order!
    let executed_names: Vec<RoutineName> = outcomes.iter().map(|o| o.routine).collect();
    assert_eq!(
        executed_names,
        vec![
            RoutineName::PriceRefresh,
            RoutineName::CryptoPriceRefresh,
            // Phase 9: nothing is connected, so it ends as skipped; before the snapshot, so the
            // values of the institution enter it.
            RoutineName::PluggySync,
            RoutineName::DailySnapshot,
            // Phase 5 routines never ran, so they are overdue too; drift_check after the snapshot.
            RoutineName::DriftCheck,
            // Phase 6: risk_check after the snapshot too.
            RoutineName::RiskCheck,
            RoutineName::StaleDataCheck,
            RoutineName::MaturityCheck,
            RoutineName::MonthCloseReady,
            RoutineName::TaxMonthAssess,
            RoutineName::DarfDueReminder,
            // Phase 8: nothing is connected, so both end as skipped (status ok).
            RoutineName::CoinbaseSync,
            RoutineName::WalletSync,
        ],
        "price_refresh & crypto_price_refresh must run BEFORE daily_snapshot; up-to-date routines must be skipped"
    );
    assert!(outcomes.iter().all(|o| o.is_ok()));

    // Verify `RoutineName::DailySnapshot.dependencies()`
    assert_eq!(
        RoutineName::DailySnapshot.dependencies(),
        &[RoutineName::PriceRefresh, RoutineName::CryptoPriceRefresh]
    );

    // Verify market calls: first call non-crypto (stock only + FX + indices), second call crypto only!
    let market_calls = market.calls.lock().unwrap().clone();
    assert_eq!(market_calls.len(), 2);
    assert_eq!(market_calls[0], (vec![stock_id], true, true));
    assert_eq!(market_calls[1], (vec![crypto_id], false, false));

    // Verify `daily_snapshot` saw the freshly collected prices (100 * 25.00 + 1 * 25.00 = 2525.00 BRL)!
    let snapshots = store
        .with_read(|r| r.list_portfolio_snapshots(&SnapshotFilter::default()))
        .await
        .expect("list snapshots");
    assert_eq!(snapshots.len(), 1);
    assert_eq!(snapshots[0].date, date(2026, 12, 7));
    assert_eq!(snapshots[0].net_worth_brl, d("2525.00"));

    // Verify `routine_run` rows recorded in exact order with `status = "ok"`
    let runs = store
        .with_read(|r| r.list_routine_runs(None, 20))
        .await
        .expect("list routine runs");
    // Phase 7: tax_month_assess and darf_due_reminder bring overdue routines to 10;
    // Phase 8: coinbase_sync and wallet_sync to 12; Phase 9: pluggy_sync to 13.
    assert_eq!(runs.len(), 13);
    assert!(
        runs.iter()
            .all(|r| r.status == "ok" && r.finished_at.is_some())
    );

    // Verify audit trail used `system:price_refresh` and `system:crypto_price_refresh`
    let audits = store
        .with_read(|r| r.list_audit_entries(&Default::default()))
        .await
        .expect("list audits");
    assert!(
        audits
            .iter()
            .any(|a| a.actor == "system:price_refresh" && a.capability == "price_refresh")
    );
    assert!(
        audits
            .iter()
            .any(|a| a.actor == "system:crypto_price_refresh" && a.capability == "price_refresh")
    );

    // Second catch-up immediately afterward finds ALL routines up-to-date -> runs 0 routines!
    let second = scheduler
        .run_startup_catchup()
        .await
        .expect("second catch-up succeeds");
    assert!(
        second.is_empty(),
        "already-caught-up routines must not re-run on second startup catch-up"
    );
}

// ============================================================================
// 3. `daily_snapshot` Multi-Day Backfill (Machine Off for 5 Days)
// ============================================================================

#[tokio::test]
async fn daily_snapshot_backfills_five_missing_days_when_machine_was_off() {
    let store = Arc::new(InMemoryStore::new());
    let dyn_store: Arc<dyn Store> = store.clone();
    // Today in America/Sao_Paulo is 2026-12-07
    let clock = Arc::new(FixedClock::from_date(date(2026, 12, 7)));
    let service = Arc::new(AppService::new(dyn_store, clock));

    // Create 100 shares of EXMP3 bought on 2026-12-01
    let inst = service
        .execute::<InstitutionUpsert>(
            Actor::cli(),
            TokenProfile::Full,
            InstitutionUpsertInput {
                id: None,
                name: "Corretora Backfill".to_string(),
                kind: InstitutionKind::Broker,
                country: "BR".to_string(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .unwrap();
    let acct = service
        .execute::<AccountUpsert>(
            Actor::cli(),
            TokenProfile::Full,
            AccountUpsertInput {
                id: None,
                institution_id: inst.institution.id,
                name: "Conta Backfill".to_string(),
                kind: AccountKind::Brokerage,
                tracking_mode: TrackingMode::Ledger,
                jurisdiction: Jurisdiction::Br,
                currency: Currency::brl(),
                status: None,
                history_complete_since: Some(date(2026, 12, 1)),
                external_refs: None,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .unwrap();
    let stock = service
        .execute::<AssetUpsert>(
            Actor::cli(),
            TokenProfile::Full,
            AssetUpsertInput {
                id: None,
                kind: AssetKind::StockBr,
                symbol: Some("BKFL3".to_string()),
                name: "Backfill S.A.".to_string(),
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

    service
        .execute::<EntryRecord>(
            Actor::cli(),
            TokenProfile::Full,
            EntryRecordInput {
                entries: vec![NewLedgerEntry {
                    account_id: acct.account.id,
                    date: date(2026, 12, 1),
                    settlement_date: None,
                    entry_type: EntryType::Buy,
                    asset_id: Some(stock.asset.id),
                    quantity: Some(d("100")),
                    unit_price: Some(d("10.00")),
                    gross_amount: Some(d("1000.00")),
                    fees: None,
                    tax_withheld: None,
                    net_amount: d("1000.00"),
                    currency: Currency::brl(),
                    fx_rate: None,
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
        .unwrap();

    // Record daily prices for 2026-12-02 .. 2026-12-07 (rising 1.00 per day; weekend carries Friday's close)
    for (day, close) in [
        (date(2026, 12, 2), d("10.00")),
        (date(2026, 12, 3), d("11.00")),
        (date(2026, 12, 4), d("12.00")),
        // 2026-12-05 (Sat) & 2026-12-06 (Sun) have no new stock close -> repeat 12.00
        (date(2026, 12, 7), d("13.00")),
    ] {
        service
            .execute::<PriceRecord>(
                Actor::cli(),
                TokenProfile::Full,
                PriceRecordInput {
                    asset_id: stock.asset.id,
                    date: day,
                    close,
                    currency: None,
                    dry_run: false,
                    idempotency_key: None,
                },
            )
            .await
            .unwrap();
    }

    // Seed last snapshot from 5 days ago (`2026-12-02`) before the machine was powered off!
    store
        .with_write(false, |tx| {
            tx.upsert_portfolio_snapshot(
                &PortfolioSnapshot {
                    date: date(2026, 12, 2),
                    net_worth_brl: d("1000.00"),
                    investable_brl: d("1000.00"),
                    daily_flow_brl: Decimal::ZERO,
                    oldest_data: Some(date(2026, 12, 2)),
                    missing_count: 0,
                    stale_count: 0,
                    computed_at: "2026-12-02T23:30:00Z".to_string(),
                },
                &[],
            )
        })
        .await
        .unwrap();

    // Run `daily_snapshot` on 2026-12-07 -> must backfill all 5 missing days (Dec 3, 4, 5, 6, 7)!
    let executor = Arc::new(RoutineExecutor::with_retry_policy(
        Arc::clone(&service),
        Arc::new(NoopHooks),
        RetryPolicy::for_tests(),
    ));
    let scheduler = Scheduler::new(executor);

    let outcome = scheduler.run_once(RoutineName::DailySnapshot).await;
    assert!(outcome.is_ok(), "daily_snapshot failed: {outcome:?}");
    assert_eq!(outcome.summary["snapshots_written"], 5);

    let all_snaps = store
        .with_read(|r| r.list_portfolio_snapshots(&SnapshotFilter::default()))
        .await
        .unwrap();
    // 1 pre-existing (Dec 2) + 5 newly backfilled (Dec 3..=Dec 7) = 6 total snapshots
    assert_eq!(all_snaps.len(), 6);

    let expected = [
        (date(2026, 12, 2), d("1000.00")),
        (date(2026, 12, 3), d("1100.00")),
        (date(2026, 12, 4), d("1200.00")),
        (date(2026, 12, 5), d("1200.00")),
        (date(2026, 12, 6), d("1200.00")),
        (date(2026, 12, 7), d("1300.00")),
    ];
    for (snap, (exp_date, exp_nw)) in all_snaps.iter().zip(expected.iter()) {
        assert_eq!(snap.date, *exp_date);
        assert_eq!(snap.net_worth_brl, *exp_nw);
        assert_eq!(snap.investable_brl, *exp_nw);
        assert_eq!(snap.missing_count, 0);
    }

    // Verify `snapshot_position` rows were persisted with resolved allocation_class_id!
    let dec7_positions = store
        .with_read(|r| r.list_snapshot_positions(date(2026, 12, 7)))
        .await
        .unwrap();
    assert_eq!(dec7_positions.len(), 1);
    assert_eq!(dec7_positions[0].asset_id, stock.asset.id);
    assert_eq!(dec7_positions[0].value_brl, Some(d("1300.00")));
    assert!(
        dec7_positions[0].allocation_class_id.is_some(),
        "snapshot_position should record resolved allocation_class_id"
    );
}

// ============================================================================
// 4. Non-Overlapping Guard Skips Concurrent Trigger of Same Routine
// ============================================================================

struct BlockingIntegrityHooks {
    entered: Arc<Notify>,
    release: Arc<Notify>,
    invocations: Arc<AtomicU32>,
}

#[async_trait]
impl IntegrityAndBackupHooks for BlockingIntegrityHooks {
    async fn check_integrity(&self) -> Result<Value, AppError> {
        self.invocations.fetch_add(1, Ordering::SeqCst);
        self.entered.notify_one();
        self.release.notified().await;
        Ok(json!({ "integrity_ok": true }))
    }

    async fn create_backup(&self, now_utc_iso: &str) -> Result<Value, AppError> {
        Ok(json!({ "created_at": now_utc_iso }))
    }
}

#[tokio::test]
async fn non_overlapping_guard_skips_concurrent_trigger_of_same_routine() {
    let store = Arc::new(InMemoryStore::new());
    let dyn_store: Arc<dyn Store> = store.clone();
    let clock = Arc::new(FixedClock::from_date(date(2026, 12, 7)));
    let service = Arc::new(AppService::new(dyn_store, clock));

    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let invocations = Arc::new(AtomicU32::new(0));
    let hooks = Arc::new(BlockingIntegrityHooks {
        entered: Arc::clone(&entered),
        release: Arc::clone(&release),
        invocations: Arc::clone(&invocations),
    });

    let executor = Arc::new(RoutineExecutor::with_retry_policy(
        service,
        hooks,
        RetryPolicy::for_tests(),
    ));
    let scheduler = Arc::new(Scheduler::new(executor));

    // Start first trigger in background; wait until it holds the per-routine guard.
    let sched_clone = Arc::clone(&scheduler);
    let first_task =
        tokio::spawn(async move { sched_clone.run_once(RoutineName::IntegrityCheck).await });
    entered.notified().await;

    // Concurrent second trigger of the SAME routine must be cleanly skipped immediately!
    let second_outcome = scheduler.run_once(RoutineName::IntegrityCheck).await;
    assert_eq!(second_outcome.status, RoutineStatus::Skipped);
    assert!(second_outcome.is_skipped());
    assert!(second_outcome.run_id.is_none());
    assert_eq!(second_outcome.attempts, 0);

    // Meanwhile, a DIFFERENT routine (`backup`) is NOT blocked by `integrity_check`!
    let backup_outcome = scheduler.run_once(RoutineName::Backup).await;
    assert!(backup_outcome.is_ok());

    // Release first trigger and confirm it completes cleanly.
    release.notify_one();
    let first_outcome = first_task.await.expect("first task joins");
    assert!(first_outcome.is_ok());
    assert_eq!(invocations.load(Ordering::SeqCst), 1);

    // Only ONE `routine_run` row exists for `integrity_check`.
    let runs = store
        .with_read(|r| r.list_routine_runs(Some("integrity_check"), 10))
        .await
        .unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].status, "ok");
}

// ============================================================================
// 5. Failed Routine Records `status = "error"` Without Blocking Others + Retry
// ============================================================================

#[tokio::test]
async fn failed_routine_records_error_after_retries_without_blocking_other_routines() {
    let store = Arc::new(InMemoryStore::new());
    let dyn_store: Arc<dyn Store> = store.clone();
    let clock = Arc::new(FixedClock::new(ts("2026-12-07T23:30:00Z")));

    let events = Arc::new(StdMutex::new(Vec::<String>::new()));
    // Always fail non-crypto `price_refresh` (more than 1 + 3 retries = 10 failures)
    let market = Arc::new(RecordingMarketPort::with_non_crypto_failures(
        Arc::clone(&events),
        10,
    ));
    let hooks = Arc::new(RecordingHooks {
        events: Arc::clone(&events),
    });

    let service = Arc::new(AppService::new(dyn_store, clock).with_market_refresh(market));
    let executor = Arc::new(RoutineExecutor::with_retry_policy(
        service,
        hooks,
        RetryPolicy::for_tests(), // max_retries = 3, delay = 0ms
    ));
    let scheduler = Scheduler::new(executor);

    let outcomes = scheduler
        .run_startup_catchup()
        .await
        .expect("catchup completes even when one routine fails");

    // Five Phase 1 routines, the four Phase 5 alert routines, `risk_check` (Phase 6),
    // the two Phase 7 tax routines, the two Phase 8 connection routines and `pluggy_sync`
    // (Phase 9).
    assert_eq!(outcomes.len(), 15);

    // `price_refresh` failed after 4 total attempts (1 initial + 3 retries)
    let pr = &outcomes[0];
    assert_eq!(pr.routine, RoutineName::PriceRefresh);
    assert_eq!(pr.status, RoutineStatus::Error);
    assert_eq!(pr.attempts, 4);
    assert!(pr.error.is_some());

    // All 8 subsequent routines STILL executed and succeeded!
    for outcome in &outcomes[1..] {
        assert!(
            outcome.is_ok(),
            "routine {:?} must not be blocked by failed price_refresh: {outcome:?}",
            outcome.routine
        );
    }

    // Verify `routine_run` recorded `status = "error"` for `price_refresh`
    let pr_runs = store
        .with_read(|r| r.list_routine_runs(Some("price_refresh"), 10))
        .await
        .unwrap();
    assert_eq!(pr_runs.len(), 1);
    assert_eq!(pr_runs[0].status, "error");
    assert!(pr_runs[0].error.is_some());
    assert!(pr_runs[0].finished_at.is_some());

    // And `routine.last_run_at` remains None on error while `next_run_at` is populated
    let routines = store.with_read(|r| r.list_routines()).await.unwrap();
    let pr_rec = routines.iter().find(|r| r.name == "price_refresh").unwrap();
    assert!(pr_rec.last_run_at.is_none());
    assert!(pr_rec.next_run_at.is_some());
}

#[tokio::test]
async fn transient_failure_recovers_within_retry_budget() {
    let store = Arc::new(InMemoryStore::new());
    let dyn_store: Arc<dyn Store> = store.clone();
    let clock = Arc::new(FixedClock::new(ts("2026-12-07T23:30:00Z")));

    let events = Arc::new(StdMutex::new(Vec::<String>::new()));
    // Fail first 2 attempts, succeed on 3rd attempt (within max_retries = 3)
    let market = Arc::new(RecordingMarketPort::with_non_crypto_failures(
        Arc::clone(&events),
        2,
    ));
    let service = Arc::new(AppService::new(dyn_store, clock).with_market_refresh(market));
    let executor = Arc::new(RoutineExecutor::with_retry_policy(
        service,
        Arc::new(NoopHooks),
        RetryPolicy::for_tests(),
    ));
    let scheduler = Scheduler::new(executor);

    let outcome = scheduler.run_once(RoutineName::PriceRefresh).await;
    assert!(outcome.is_ok());
    assert_eq!(outcome.attempts, 3);
    assert!(outcome.error.is_none());
}

// ============================================================================
// 6. Background Loop Execution & Clean Shutdown
// ============================================================================

#[tokio::test]
async fn spawn_loop_executes_due_routine_and_shuts_down_cleanly() {
    let store = Arc::new(InMemoryStore::new());
    let dyn_store: Arc<dyn Store> = store.clone();
    let clock = Arc::new(FixedClock::new(ts("2026-12-07T23:30:00Z")));

    // Schedule `backup` with `next_run_at` already due, and all other routines in the future.
    store
        .with_write(false, |tx| {
            tx.update_routine_schedule("price_refresh", None, Some("2026-12-08T22:00:00Z"))?;
            tx.update_routine_schedule("crypto_price_refresh", None, Some("2026-12-08T23:00:00Z"))?;
            tx.update_routine_schedule("daily_snapshot", None, Some("2026-12-08T23:30:00Z"))?;
            tx.update_routine_schedule("integrity_check", None, Some("2026-12-13T06:00:00Z"))?;
            tx.update_routine_schedule("backup", None, Some("2026-12-07T23:29:00Z"))?;
            Ok(())
        })
        .await
        .unwrap();

    let service = Arc::new(AppService::new(dyn_store, clock));
    let executor = Arc::new(RoutineExecutor::with_retry_policy(
        service,
        Arc::new(NoopHooks),
        RetryPolicy::for_tests(),
    ));
    let scheduler = Arc::new(Scheduler::new(executor));

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let handle = Arc::clone(&scheduler).spawn_loop(shutdown_rx);

    // Wait briefly until `backup` has recorded its run
    for _ in 0..40 {
        let runs = store
            .with_read(|r| r.list_routine_runs(Some("backup"), 5))
            .await
            .unwrap();
        if !runs.is_empty() && runs[0].status == "ok" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }

    let backup_runs = store
        .with_read(|r| r.list_routine_runs(Some("backup"), 5))
        .await
        .unwrap();
    assert_eq!(backup_runs.len(), 1);
    assert_eq!(backup_runs[0].status, "ok");

    // Signal shutdown and verify the task exits cleanly!
    shutdown_tx.send(true).expect("send shutdown");
    tokio::time::timeout(std::time::Duration::from_secs(2), handle)
        .await
        .expect("scheduler loop exits promptly on shutdown")
        .expect("scheduler task does not panic");
}

// ============================================================================
// 7. FerrousHooks Production Integration (`integrity_check` + `backup`)
// ============================================================================

#[tokio::test]
async fn ferrous_hooks_integrity_check_and_backup_with_extra_dir() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db_path = tmp.path().join("pfip.ferrous");
    let backups_dir = tmp.path().join("backups");
    let extra_dir = tmp.path().join("cloud-sync");

    let ferrous = Arc::new(FerrousStore::open_plain(&db_path).expect("open FerrousStore"));
    ferrous.migrate().expect("migrate FerrousStore");

    let backup_cfg = BackupConfig {
        backups_dir: backups_dir.clone(),
        extra_dir: Some(extra_dir.clone()),
        keep_daily: 7,
        keep_weekly: 4,
        keep_monthly: 12,
    };

    let hooks = FerrousHooks::new(Arc::clone(&ferrous), Some(backup_cfg));

    let integrity_summary = hooks
        .check_integrity()
        .await
        .expect("FerrousHooks integrity_check passes");
    assert_eq!(integrity_summary["integrity_ok"], true);
    assert_eq!(integrity_summary["foreign_key_violations"], 0);
    assert_eq!(integrity_summary["derived_consistent"], true);

    let backup_summary = hooks
        .create_backup("2026-12-07T23:30:00Z")
        .await
        .expect("FerrousHooks backup succeeds");
    assert_eq!(backup_summary["extra_copy"], true);
    assert!(backup_summary["size_bytes"].as_u64().unwrap() > 0);

    let listed = FerrousStore::list_backups(&backups_dir).expect("list backups");
    assert_eq!(listed.len(), 1);
    let extra_listed = FerrousStore::list_backups(&extra_dir).expect("list extra backups");
    assert_eq!(extra_listed.len(), 1);
}

#[tokio::test]
async fn retry_policy_backoff_caps_and_daily_snapshot_computes_daily_flow_brl() {
    use std::time::Duration;

    // 1. Exponential backoff caps cleanly at max_delay
    let policy = RetryPolicy {
        max_retries: 4,
        base_delay: Duration::from_secs(5),
        max_delay: Duration::from_secs(30),
    };
    assert_eq!(policy.delay_for_retry(0), Duration::from_secs(5));
    assert_eq!(policy.delay_for_retry(1), Duration::from_secs(10));
    assert_eq!(policy.delay_for_retry(2), Duration::from_secs(20));
    assert_eq!(policy.delay_for_retry(3), Duration::from_secs(30));
    assert_eq!(policy.delay_for_retry(10), Duration::from_secs(30));
    assert_eq!(RetryPolicy::for_tests().delay_for_retry(0), Duration::ZERO);
    assert_eq!(RetryPolicy::no_retry().max_retries, 0);

    // 2. Daily flow F = buys - sells - cash income on the snapshot date
    let store = Arc::new(InMemoryStore::new());
    let dyn_store: Arc<dyn Store> = store.clone();
    let clock = Arc::new(FixedClock::from_date(date(2026, 12, 7)));
    let service = Arc::new(AppService::new(dyn_store, clock));

    let (acct_id, stock_id, _crypto_id) =
        seed_stock_and_crypto_portfolio(&service, date(2026, 12, 7)).await;

    // Record a R$ 50.00 dividend on 2026-12-07 -> net daily_flow_brl = 1000 + 500 - 50 = 1450.00
    service
        .execute::<EntryRecord>(
            Actor::cli(),
            TokenProfile::Full,
            EntryRecordInput {
                entries: vec![NewLedgerEntry {
                    account_id: acct_id,
                    date: date(2026, 12, 7),
                    settlement_date: None,
                    entry_type: EntryType::Dividend,
                    asset_id: Some(stock_id),
                    quantity: None,
                    unit_price: None,
                    gross_amount: Some(d("50.00")),
                    fees: None,
                    tax_withheld: None,
                    net_amount: d("50.00"),
                    currency: Currency::brl(),
                    fx_rate: None,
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
        .expect("record dividend");

    let executor = Arc::new(RoutineExecutor::with_retry_policy(
        service,
        Arc::new(NoopHooks),
        RetryPolicy::for_tests(),
    ));
    let scheduler = Scheduler::new(executor);
    let outcome = scheduler.run_once(RoutineName::DailySnapshot).await;
    assert!(outcome.is_ok());

    let snaps = store
        .with_read(|r| r.list_portfolio_snapshots(&SnapshotFilter::default()))
        .await
        .unwrap();
    assert_eq!(snaps.len(), 1);
    assert_eq!(snaps[0].daily_flow_brl, d("1450.00"));
}
