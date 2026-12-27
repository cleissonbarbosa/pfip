//! Background routine scheduler with startup missed-run catch-up and clean shutdown.

use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;
use pfip_app::{AppError, RoutineRecord, StoreExt};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::dispatch::NotificationDispatcher;
use crate::routines::{RoutineExecutor, RoutineName, RoutineOutcome};
use crate::schedule::{RoutineSchedule, is_overdue, next_run_after};

/// Upper bound on a single scheduler sleep interval (1 hour) so clock adjustments or
/// schedule updates are observed promptly.
const MAX_SLEEP_INTERVAL: Duration = Duration::from_secs(3600);
/// Minimum sleep interval to avoid busy-spinning when timestamps are at sub-millisecond boundary.
const MIN_SLEEP_INTERVAL: Duration = Duration::from_millis(50);
/// Interval of the notification dispatch, when a dispatcher is set (spec, section 2.4).
const DISPATCH_INTERVAL: Duration = Duration::from_secs(60);

/// Deterministic routine scheduler running inside `pfip serve`.
pub struct Scheduler {
    executor: Arc<RoutineExecutor>,
    dispatcher: Option<Arc<NotificationDispatcher>>,
}

impl Scheduler {
    /// Creates a scheduler backed by the given [`RoutineExecutor`].
    pub fn new(executor: Arc<RoutineExecutor>) -> Self {
        Self {
            executor,
            dispatcher: None,
        }
    }

    /// Dispatches pending notifications when the loop starts and every minute.
    pub fn with_dispatcher(mut self, dispatcher: Arc<NotificationDispatcher>) -> Self {
        self.dispatcher = Some(dispatcher);
        self
    }

    /// Runs one notification dispatch pass, if a dispatcher is set. Errors are logged.
    pub async fn dispatch_pending(&self) {
        if let Some(dispatcher) = &self.dispatcher
            && let Err(err) = dispatcher.dispatch_once().await
        {
            tracing::error!(code = %err.code.as_str(), "notification dispatch failed");
        }
    }

    /// Returns the underlying [`RoutineExecutor`].
    pub fn executor(&self) -> &Arc<RoutineExecutor> {
        &self.executor
    }

    /// Manually triggers a single routine execution (used by CLI and Phase 5 `routine_run`).
    pub async fn run_once(&self, routine: RoutineName) -> RoutineOutcome {
        self.executor.execute(routine).await
    }

    /// Inspects all enabled routines in exact dependency order (`price_refresh` and
    /// `crypto_price_refresh` before `daily_snapshot`, `daily_snapshot` before `drift_check`)
    /// and executes every overdue routine ONCE each.
    ///
    /// A failure in one routine records `status = "error"` in `routine_run` without blocking
    /// subsequent routines from running.
    pub async fn run_startup_catchup(&self) -> Result<Vec<RoutineOutcome>, AppError> {
        let records = self.load_routine_map().await?;
        let now_utc = self.executor.service().clock().now_utc();
        let mut outcomes = Vec::new();

        for &routine in RoutineName::all_in_dependency_order() {
            let Some(record) = records.get(&routine) else {
                continue;
            };
            if !record.enabled {
                continue;
            }

            let schedule = parse_record_schedule(routine, record);
            let last_run_at = record
                .last_run_at
                .as_deref()
                .and_then(|s| Timestamp::from_str(s).ok());

            if is_overdue(&schedule, last_run_at, now_utc) {
                tracing::info!(
                    routine = %routine.as_str(),
                    "startup catch-up executing overdue routine"
                );
                let outcome = self.executor.execute(routine).await;
                outcomes.push(outcome);
            } else if record.next_run_at.is_none() {
                let next_iso = next_run_after(&schedule, now_utc)
                    .strftime("%Y-%m-%dT%H:%M:%SZ")
                    .to_string();
                let name = routine.as_str().to_string();
                let _ = self
                    .executor
                    .service()
                    .store()
                    .with_write(false, move |tx| {
                        tx.update_routine_schedule(&name, None, Some(&next_iso))
                    })
                    .await;
            }
        }

        Ok(outcomes)
    }

    /// Spawns the background tokio scheduling loop.
    ///
    /// The loop wakes at the earliest upcoming `next_run_at` across enabled routines, runs all
    /// due routines in dependency order, and exits cleanly as soon as `shutdown` becomes `true`
    /// (or the sender is dropped).
    pub fn spawn_loop(self: Arc<Self>, mut shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        tokio::spawn(async move {
            if *shutdown.borrow() {
                return;
            }

            loop {
                self.dispatch_pending().await;
                let now_utc = self.executor.service().clock().now_utc();
                let records = match self.load_routine_map().await {
                    Ok(map) => map,
                    Err(err) => {
                        tracing::error!(
                            code = %err.code.as_str(),
                            "scheduler failed to load routines; retrying after backoff"
                        );
                        tokio::select! {
                            _ = tokio::time::sleep(Duration::from_secs(5)) => continue,
                            changed = shutdown.changed() => {
                                if changed.is_err() || *shutdown.borrow() {
                                    break;
                                }
                                continue;
                            }
                        }
                    }
                };

                // 1. Collect due routines in dependency order and compute earliest upcoming wakeup.
                let mut due_routines = Vec::new();
                let mut earliest_next: Option<Timestamp> = None;

                for &routine in RoutineName::all_in_dependency_order() {
                    let Some(record) = records.get(&routine) else {
                        continue;
                    };
                    if !record.enabled {
                        continue;
                    }

                    let schedule = parse_record_schedule(routine, record);
                    let scheduled_next = record
                        .next_run_at
                        .as_deref()
                        .and_then(|s| Timestamp::from_str(s).ok());

                    match scheduled_next {
                        Some(next_ts) if next_ts <= now_utc => {
                            due_routines.push(routine);
                        }
                        Some(next_ts) => {
                            earliest_next = Some(match earliest_next {
                                Some(cur) => cur.min(next_ts),
                                None => next_ts,
                            });
                        }
                        None => {
                            let computed = next_run_after(&schedule, now_utc);
                            let next_iso = computed.strftime("%Y-%m-%dT%H:%M:%SZ").to_string();
                            let name = routine.as_str().to_string();
                            let _ = self
                                .executor
                                .service()
                                .store()
                                .with_write(false, move |tx| {
                                    tx.update_routine_schedule(&name, None, Some(&next_iso))
                                })
                                .await;
                            earliest_next = Some(match earliest_next {
                                Some(cur) => cur.min(computed),
                                None => computed,
                            });
                        }
                    }
                }

                // 2. Run any due routines in dependency order, checking shutdown between runs.
                if !due_routines.is_empty() {
                    for routine in due_routines {
                        if *shutdown.borrow() {
                            return;
                        }
                        let _ = self.executor.execute(routine).await;
                    }
                    continue;
                }

                // 3. Sleep until the earliest upcoming scheduled run or shutdown signal.
                let sleep_dur = match earliest_next {
                    Some(target) => {
                        let now_after = self.executor.service().clock().now_utc();
                        let diff = target.duration_since(now_after);
                        if diff.is_negative() || diff.is_zero() {
                            MIN_SLEEP_INTERVAL
                        } else {
                            let secs = diff.as_secs().unsigned_abs();
                            let subsec_nanos = diff.subsec_nanos().unsigned_abs();
                            Duration::new(secs, subsec_nanos)
                                .clamp(MIN_SLEEP_INTERVAL, MAX_SLEEP_INTERVAL)
                        }
                    }
                    None => MAX_SLEEP_INTERVAL,
                };
                let sleep_dur = if self.dispatcher.is_some() {
                    sleep_dur.min(DISPATCH_INTERVAL)
                } else {
                    sleep_dur
                };

                tokio::select! {
                    _ = tokio::time::sleep(sleep_dur) => {}
                    changed = shutdown.changed() => {
                        if changed.is_err() || *shutdown.borrow() {
                            break;
                        }
                    }
                }
            }
        })
    }

    async fn load_routine_map(&self) -> Result<BTreeMap<RoutineName, RoutineRecord>, AppError> {
        let rows = self
            .executor
            .service()
            .store()
            .with_read(|r| r.list_routines())
            .await?;
        let mut map = BTreeMap::new();
        for rec in rows {
            if let Some(name) = RoutineName::parse(&rec.name) {
                map.insert(name, rec);
            }
        }
        Ok(map)
    }
}

fn parse_record_schedule(routine: RoutineName, record: &RoutineRecord) -> RoutineSchedule {
    RoutineSchedule::parse(&record.schedule)
        .or_else(|_| RoutineSchedule::parse(routine.default_schedule()))
        .expect("built-in default routine schedule must always parse")
}
