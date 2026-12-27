#![deny(clippy::float_arithmetic)]
#![deny(clippy::float_cmp)]

//! Deterministic routine scheduler with missed-run catch-up (`docs/ia/rotinas.md`).
//!
//! Coordinates the deterministic routines:
//! - `price_refresh` (non-crypto assets + indices + FX)
//! - `crypto_price_refresh` (crypto and stablecoin assets)
//! - `daily_snapshot` (multi-day backfill of `portfolio_snapshot` + `snapshot_position`)
//! - `integrity_check` (database physical/logical/FK/derived consistency)
//! - `backup` (consistent backup with retention and optional `extra_dir`)
//! - `stale_data_check`, `drift_check`, `maturity_check`, `month_close_ready` (Phase 5 alerts)
//! - `risk_check` (Phase 6 risk alerts)
//!
//! and dispatches the notifications the alerts and unattended reports queue.

pub mod dispatch;
pub mod routines;
pub mod schedule;
pub mod scheduler;

pub use dispatch::{
    DispatchReport, MESSAGE_MAX_CHARS, MIN_SEND_INTERVAL, NotificationDispatcher, NotifySettings,
};
pub use routines::{
    FerrousHooks, IntegrityAndBackupHooks, NoopHooks, RetryPolicy, RoutineExecutor, RoutineName,
    RoutineOutcome, RoutineStatus,
};
pub use schedule::{
    RoutineSchedule, ScheduleError, is_overdue, last_scheduled_at_or_before, next_run_after,
    sao_paulo_tz,
};
pub use scheduler::Scheduler;
