//! Deterministic routine definitions (Phases 1, 5 to 8), execution hooks, retry/backoff, and
//! non-overlap guard.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::str::FromStr;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use jiff::civil::Date;
use pfip_app::alerts::{record_routine_outcome, run_alert_routine};
use pfip_app::capabilities::market::{PriceRefresh, PriceRefreshInput};
use pfip_app::capabilities::scenarios::prune_discarded_scenarios;
use pfip_app::connections::{run_coinbase_sync, run_wallet_sync};
use pfip_app::pluggy_sync::run_pluggy_sync;
use pfip_app::snapshots::rebuild_snapshots;
use pfip_app::{
    Actor, AppError, AppErrorCode, AppService, RoutineRunReport, RoutineRunnerPort, SnapshotFilter,
    StoreExt, TokenProfile,
};
use pfip_domain::{AssetKind, AssetStatus, ValuationMethod};
use pfip_store::{BackupConfig, FerrousStore};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::schedule::{RoutineSchedule, next_run_after};

/// Canonical deterministic routines (`docs/ia/rotinas.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoutineName {
    PriceRefresh,
    CryptoPriceRefresh,
    DailySnapshot,
    IntegrityCheck,
    Backup,
    StaleDataCheck,
    DriftCheck,
    MaturityCheck,
    MonthCloseReady,
    RiskCheck,
    TaxMonthAssess,
    DarfDueReminder,
    CoinbaseSync,
    WalletSync,
    PluggySync,
}

impl RoutineName {
    /// Canonical snake_case identifier matching the `routine.name` primary key.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PriceRefresh => "price_refresh",
            Self::CryptoPriceRefresh => "crypto_price_refresh",
            Self::DailySnapshot => "daily_snapshot",
            Self::IntegrityCheck => "integrity_check",
            Self::Backup => "backup",
            Self::StaleDataCheck => "stale_data_check",
            Self::DriftCheck => "drift_check",
            Self::MaturityCheck => "maturity_check",
            Self::MonthCloseReady => "month_close_ready",
            Self::RiskCheck => "risk_check",
            Self::TaxMonthAssess => "tax_month_assess",
            Self::DarfDueReminder => "darf_due_reminder",
            Self::CoinbaseSync => "coinbase_sync",
            Self::WalletSync => "wallet_sync",
            Self::PluggySync => "pluggy_sync",
        }
    }

    /// Routines that must run before this routine when both are due.
    pub const fn dependencies(self) -> &'static [RoutineName] {
        match self {
            Self::DailySnapshot => &[Self::PriceRefresh, Self::CryptoPriceRefresh],
            Self::DriftCheck | Self::RiskCheck => &[Self::DailySnapshot],
            Self::PriceRefresh
            | Self::CryptoPriceRefresh
            | Self::IntegrityCheck
            | Self::Backup
            | Self::StaleDataCheck
            | Self::MaturityCheck
            | Self::MonthCloseReady
            | Self::TaxMonthAssess
            | Self::DarfDueReminder
            | Self::CoinbaseSync
            | Self::WalletSync
            | Self::PluggySync => &[],
        }
    }

    /// All routines in topological dependency order. `pluggy_sync` comes before
    /// `daily_snapshot`, as its schedule does, so the values the institution shows enter the
    /// snapshot of the same day, also when the startup catch-up runs both.
    pub const fn all_in_dependency_order() -> &'static [RoutineName] {
        &[
            Self::PriceRefresh,
            Self::CryptoPriceRefresh,
            Self::PluggySync,
            Self::DailySnapshot,
            Self::DriftCheck,
            Self::RiskCheck,
            Self::IntegrityCheck,
            Self::Backup,
            Self::StaleDataCheck,
            Self::MaturityCheck,
            Self::MonthCloseReady,
            Self::TaxMonthAssess,
            Self::DarfDueReminder,
            Self::CoinbaseSync,
            Self::WalletSync,
        ]
    }

    /// Default schedule expression matching migrations 0002, 0006, 0007, 0009, 0010 and 0011.
    pub const fn default_schedule(self) -> &'static str {
        match self {
            Self::PriceRefresh => "weekdays 19:30",
            Self::CryptoPriceRefresh => "daily 20:00",
            Self::DailySnapshot => "daily 20:15",
            Self::IntegrityCheck => "weekly sun 21:00",
            Self::Backup => "daily 20:30",
            Self::StaleDataCheck => "weekly sun 21:15",
            Self::DriftCheck => "daily 20:20",
            Self::MaturityCheck => "weekly sun 21:30",
            Self::MonthCloseReady => "monthly 1 08:00",
            Self::RiskCheck => "daily 20:25",
            Self::TaxMonthAssess => "monthly 5 08:00",
            Self::DarfDueReminder => "daily 09:00",
            Self::CoinbaseSync => "daily 20:05",
            Self::WalletSync => "daily 20:10",
            Self::PluggySync => "daily 20:12",
        }
    }

    /// Parses a routine name from its snake_case identifier.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "price_refresh" => Some(Self::PriceRefresh),
            "crypto_price_refresh" => Some(Self::CryptoPriceRefresh),
            "daily_snapshot" => Some(Self::DailySnapshot),
            "integrity_check" => Some(Self::IntegrityCheck),
            "backup" => Some(Self::Backup),
            "stale_data_check" => Some(Self::StaleDataCheck),
            "drift_check" => Some(Self::DriftCheck),
            "maturity_check" => Some(Self::MaturityCheck),
            "month_close_ready" => Some(Self::MonthCloseReady),
            "risk_check" => Some(Self::RiskCheck),
            "tax_month_assess" => Some(Self::TaxMonthAssess),
            "darf_due_reminder" => Some(Self::DarfDueReminder),
            "coinbase_sync" => Some(Self::CoinbaseSync),
            "wallet_sync" => Some(Self::WalletSync),
            "pluggy_sync" => Some(Self::PluggySync),
            _ => None,
        }
    }
}

impl fmt::Display for RoutineName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for RoutineName {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s).ok_or_else(|| format!("Rotina desconhecida: '{s}'."))
    }
}

/// Execution outcome status of a routine trigger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoutineStatus {
    /// Routine completed successfully and updated `last_run_at`.
    Ok,
    /// Routine failed after exhausting retries and recorded `status = "error"` in `routine_run`.
    Error,
    /// Trigger was skipped because an execution of the same routine is already in flight.
    Skipped,
}

impl RoutineStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Error => "error",
            Self::Skipped => "skipped",
        }
    }
}

/// Result returned by [`RoutineExecutor::execute`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutineOutcome {
    pub routine: RoutineName,
    pub status: RoutineStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<i64>,
    pub attempts: u32,
    pub summary: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl RoutineOutcome {
    pub fn is_ok(&self) -> bool {
        self.status == RoutineStatus::Ok
    }

    pub fn is_error(&self) -> bool {
        self.status == RoutineStatus::Error
    }

    pub fn is_skipped(&self) -> bool {
        self.status == RoutineStatus::Skipped
    }

    fn skipped(routine: RoutineName, reason: &str) -> Self {
        Self {
            routine,
            status: RoutineStatus::Skipped,
            run_id: None,
            attempts: 0,
            summary: json!({ "skipped": true, "reason": reason }),
            error: None,
        }
    }
}

/// Bounded exponential-backoff retry configuration for transient routine failures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    /// Maximum number of retries after the initial attempt (e.g. `3` => up to 4 total attempts).
    pub max_retries: u32,
    /// Delay before the first retry; doubles on each subsequent retry up to `max_delay`.
    pub base_delay: Duration,
    /// Upper bound on backoff delay.
    pub max_delay: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 3,
            base_delay: Duration::from_secs(5),
            max_delay: Duration::from_secs(60),
        }
    }
}

impl RetryPolicy {
    /// Default retry count (3) with zero delay, suitable for fast deterministic tests.
    pub const fn for_tests() -> Self {
        Self {
            max_retries: 3,
            base_delay: Duration::ZERO,
            max_delay: Duration::ZERO,
        }
    }

    /// Disables retries (single attempt only).
    pub const fn no_retry() -> Self {
        Self {
            max_retries: 0,
            base_delay: Duration::ZERO,
            max_delay: Duration::ZERO,
        }
    }

    /// Computes bounded exponential backoff delay for retry index `retry_idx` (`0`, `1`, ...).
    pub fn delay_for_retry(&self, retry_idx: u32) -> Duration {
        if self.base_delay.is_zero() || self.max_delay.is_zero() {
            return Duration::ZERO;
        }
        let shift = retry_idx.min(16);
        let multiplier = 1_u32 << shift;
        self.base_delay
            .saturating_mul(multiplier)
            .min(self.max_delay)
    }
}

/// Abstraction for storage-specific integrity verification and live backups.
///
/// Allows `pfip-scheduler` to run cleanly against both `InMemoryStore` in tests and
/// `FerrousStore` in production (`pfip serve`).
#[async_trait]
pub trait IntegrityAndBackupHooks: Send + Sync {
    /// Runs physical, logical, foreign-key, and derived-table integrity verification.
    async fn check_integrity(&self) -> Result<Value, AppError>;

    /// Creates a consistent backup snapshot (with retention and optional `extra_dir`).
    async fn create_backup(&self, now_utc_iso: &str) -> Result<Value, AppError>;
}

/// No-op hook implementation for in-memory test environments.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopHooks;

#[async_trait]
impl IntegrityAndBackupHooks for NoopHooks {
    async fn check_integrity(&self) -> Result<Value, AppError> {
        Ok(json!({
            "integrity_ok": true,
            "foreign_key_violations": 0,
            "derived_consistent": true,
            "mode": "in_memory"
        }))
    }

    async fn create_backup(&self, now_utc_iso: &str) -> Result<Value, AppError> {
        Ok(json!({
            "backup_created": true,
            "created_at": now_utc_iso,
            "mode": "in_memory"
        }))
    }
}

/// Production hooks wired directly to [`FerrousStore::check_integrity`] and
/// [`FerrousStore::create_backup`].
pub struct FerrousHooks {
    store: Arc<FerrousStore>,
    backup_config: Option<BackupConfig>,
}

impl FerrousHooks {
    pub fn new(store: Arc<FerrousStore>, backup_config: Option<BackupConfig>) -> Self {
        Self {
            store,
            backup_config,
        }
    }
}

#[async_trait]
impl IntegrityAndBackupHooks for FerrousHooks {
    async fn check_integrity(&self) -> Result<Value, AppError> {
        let store = Arc::clone(&self.store);
        let report = tokio::task::spawn_blocking(move || store.check_integrity())
            .await
            .map_err(|err| {
                tracing::error!(error = %err, "integrity_check blocking task panicked");
                AppError::internal(
                    "integrity-task-join",
                    "Falha interna ao executar verificação de integridade.",
                )
            })??;

        let summary = serde_json::to_value(&report).map_err(|err| {
            AppError::internal(
                "integrity-serialize",
                format!("Falha ao serializar relatório de integridade: {err}"),
            )
        })?;

        if !report.integrity_ok || report.foreign_key_violations > 0 || !report.derived_consistent {
            return Err(AppError::internal(
                "integrity-failed",
                format!(
                    "Verificação de integridade falhou (integrity_ok={}, fk_violations={}, derived_consistent={}).",
                    report.integrity_ok, report.foreign_key_violations, report.derived_consistent
                ),
            ));
        }

        Ok(summary)
    }

    async fn create_backup(&self, now_utc_iso: &str) -> Result<Value, AppError> {
        let Some(config) = self.backup_config.clone() else {
            return Err(AppError::internal(
                "backup-unconfigured",
                "Diretório de backups não configurado para a rotina de backup.",
            ));
        };
        let store = Arc::clone(&self.store);
        let ts = now_utc_iso.to_string();
        let info = tokio::task::spawn_blocking(move || store.create_backup(&config, &ts))
            .await
            .map_err(|err| {
                tracing::error!(error = %err, "backup blocking task panicked");
                AppError::internal(
                    "backup-task-join",
                    "Falha interna ao executar tarefa de backup.",
                )
            })??;

        Ok(json!({
            "filename": info.manifest.filename,
            "sha256": info.manifest.sha256,
            "size_bytes": info.manifest.size_bytes,
            "encrypted": info.manifest.encrypted,
            "extra_copy": info.extra_copy_path.is_some(),
        }))
    }
}

/// Executes the deterministic routines with non-overlap guards, bounded retries,
/// and `routine_run` / `routine` persistence.
pub struct RoutineExecutor {
    service: Arc<AppService>,
    hooks: Arc<dyn IntegrityAndBackupHooks>,
    retry_policy: RetryPolicy,
    guards: BTreeMap<RoutineName, Arc<Mutex<()>>>,
}

impl RoutineExecutor {
    /// Creates a new executor with the default [`RetryPolicy`].
    pub fn new(service: Arc<AppService>, hooks: Arc<dyn IntegrityAndBackupHooks>) -> Self {
        Self::with_retry_policy(service, hooks, RetryPolicy::default())
    }

    /// Creates a new executor with an explicit [`RetryPolicy`].
    pub fn with_retry_policy(
        service: Arc<AppService>,
        hooks: Arc<dyn IntegrityAndBackupHooks>,
        retry_policy: RetryPolicy,
    ) -> Self {
        let mut guards = BTreeMap::new();
        for &routine in RoutineName::all_in_dependency_order() {
            guards.insert(routine, Arc::new(Mutex::new(())));
        }
        Self {
            service,
            hooks,
            retry_policy,
            guards,
        }
    }

    pub fn service(&self) -> &Arc<AppService> {
        &self.service
    }

    /// Makes this executor the one `routine_run` uses. Returns whether the binding took
    /// effect (only the first one does).
    pub fn bind_to_service(self: &Arc<Self>) -> bool {
        let weak: Weak<dyn RoutineRunnerPort> = Arc::downgrade(self) as Weak<dyn RoutineRunnerPort>;
        self.service.bind_routine_runner(weak)
    }

    pub fn retry_policy(&self) -> RetryPolicy {
        self.retry_policy
    }

    /// Executes `routine` once with non-overlap protection, retry/backoff, and `routine_run` recording.
    ///
    /// If another execution of `routine` is currently active, returns [`RoutineStatus::Skipped`]
    /// immediately without inserting a duplicate `routine_run` row.
    pub async fn execute(&self, routine: RoutineName) -> RoutineOutcome {
        let mutex = self
            .guards
            .get(&routine)
            .expect("every RoutineName has a registered mutex guard");
        let Ok(_guard) = mutex.try_lock() else {
            tracing::info!(
                routine = %routine.as_str(),
                status = %"skipped",
                "routine already running; skipping overlapping trigger"
            );
            return RoutineOutcome::skipped(routine, "Rotina já está em execução.");
        };

        let started_wall = Instant::now();
        let started_iso = self.service.clock().now_utc_iso();
        let routine_str = routine.as_str().to_string();

        // 1. Record start in `routine_run` (`status = "running"`).
        let run_id = match self
            .service
            .store()
            .with_write(false, move |tx| {
                tx.insert_routine_run(&routine_str, &started_iso)
            })
            .await
        {
            Ok(rec) => Some(rec.id),
            Err(err) => {
                tracing::error!(
                    routine = %routine.as_str(),
                    status = %"error",
                    code = %err.code.as_str(),
                    "failed to insert routine_run start record"
                );
                return RoutineOutcome {
                    routine,
                    status: RoutineStatus::Error,
                    run_id: None,
                    attempts: 0,
                    summary: json!({}),
                    error: Some(err.message),
                };
            }
        };

        // 2. Execute routine action with bounded retry/backoff on transient failures.
        let mut attempts: u32 = 0;
        let result: Result<Value, AppError> = loop {
            attempts += 1;
            match self.run_routine_action(routine).await {
                Ok(summary) => break Ok(summary),
                Err(err) => {
                    let retry_idx = attempts - 1;
                    if retry_idx < self.retry_policy.max_retries && is_transient_error(&err) {
                        let delay = self.retry_policy.delay_for_retry(retry_idx);
                        tracing::warn!(
                            routine = %routine.as_str(),
                            attempt = attempts,
                            code = %err.code.as_str(),
                            delay_ms = delay.as_millis() as u64,
                            "transient routine error; scheduling retry"
                        );
                        if !delay.is_zero() {
                            tokio::time::sleep(delay).await;
                        }
                        continue;
                    }
                    break Err(err);
                }
            }
        };

        // 3. Compute completion timestamps & next scheduled run, then persist atomically.
        let finished_ts = self.service.clock().now_utc();
        let finished_iso = self.service.clock().now_utc_iso();
        let next_run_iso = self.resolve_schedule(routine).await.map(|sched| {
            next_run_after(&sched, finished_ts)
                .strftime("%Y-%m-%dT%H:%M:%SZ")
                .to_string()
        });

        let (status, summary, error_msg) = match result {
            Ok(summary) => (RoutineStatus::Ok, summary, None),
            Err(err) => (
                RoutineStatus::Error,
                json!({ "attempts": attempts }),
                Some(err.message),
            ),
        };

        if let Some(id) = run_id {
            let status_str = status.as_str().to_string();
            let summary_for_db = summary.clone();
            let error_for_db = error_msg.clone();
            let routine_name = routine.as_str().to_string();
            let finished_for_db = finished_iso.clone();
            let last_run_for_db = (status == RoutineStatus::Ok).then_some(finished_iso);
            let next_run_for_db = next_run_iso;

            if let Err(db_err) = self
                .service
                .store()
                .with_write(false, move |tx| {
                    tx.finish_routine_run(
                        id,
                        &finished_for_db,
                        &status_str,
                        &summary_for_db,
                        error_for_db.as_deref(),
                    )?;
                    tx.update_routine_schedule(
                        &routine_name,
                        last_run_for_db.as_deref(),
                        next_run_for_db.as_deref(),
                    )?;
                    Ok(())
                })
                .await
            {
                tracing::error!(
                    routine = %routine.as_str(),
                    code = %db_err.code.as_str(),
                    "failed to persist routine_run completion"
                );
            }
        }

        // 4. Keep `routine_failed:<routine>` and `integrity:database` in step (Phase 5).
        if let Err(alert_err) =
            record_routine_outcome(&self.service, routine.as_str(), error_msg.as_deref()).await
        {
            tracing::error!(
                routine = %routine.as_str(),
                code = %alert_err.code.as_str(),
                "failed to record routine outcome alerts"
            );
        }

        let duration_ms = started_wall.elapsed().as_millis() as u64;
        // Privacy rule (AGENTS.md): log only routine name, status, attempts, and duration — never amounts.
        tracing::info!(
            routine = %routine.as_str(),
            status = %status.as_str(),
            attempts = attempts,
            duration_ms = duration_ms,
            "routine finished"
        );

        RoutineOutcome {
            routine,
            status,
            run_id,
            attempts,
            summary,
            error: error_msg,
        }
    }

    async fn resolve_schedule(&self, routine: RoutineName) -> Option<RoutineSchedule> {
        let name = routine.as_str().to_string();
        let raw_schedule = self
            .service
            .store()
            .with_read(move |r| {
                let found = r
                    .list_routines()?
                    .into_iter()
                    .find(|rec| rec.name == name)
                    .map(|rec| rec.schedule);
                Ok(found)
            })
            .await
            .ok()
            .flatten();

        let expr = raw_schedule
            .as_deref()
            .unwrap_or(routine.default_schedule());
        RoutineSchedule::parse(expr)
            .ok()
            .or_else(|| RoutineSchedule::parse(routine.default_schedule()).ok())
    }

    async fn run_routine_action(&self, routine: RoutineName) -> Result<Value, AppError> {
        match routine {
            RoutineName::PriceRefresh => self.run_price_refresh().await,
            RoutineName::CryptoPriceRefresh => self.run_crypto_price_refresh().await,
            RoutineName::DailySnapshot => self.run_daily_snapshot().await,
            RoutineName::IntegrityCheck => self.hooks.check_integrity().await,
            RoutineName::Backup => {
                let now_iso = self.service.clock().now_utc_iso();
                let mut out = self.hooks.create_backup(&now_iso).await?;
                // Phase 6: copies of scenarios discarded more than 30 days ago go with the
                // old backups.
                let removed = prune_discarded_scenarios(&self.service).await?;
                if let Value::Object(map) = &mut out {
                    map.insert("scenario_copies_removed".into(), json!(removed));
                }
                Ok(out)
            }
            RoutineName::StaleDataCheck
            | RoutineName::DriftCheck
            | RoutineName::MaturityCheck
            | RoutineName::MonthCloseReady
            | RoutineName::RiskCheck
            | RoutineName::TaxMonthAssess
            | RoutineName::DarfDueReminder => {
                run_alert_routine(&self.service, routine.as_str()).await
            }
            RoutineName::CoinbaseSync => run_coinbase_sync(&self.service).await,
            RoutineName::WalletSync => run_wallet_sync(&self.service).await,
            RoutineName::PluggySync => run_pluggy_sync(&self.service).await,
        }
    }

    /// Runs `price_refresh` capability for non-crypto assets + indices + FX using
    /// `Actor::system("price_refresh")`.
    async fn run_price_refresh(&self) -> Result<Value, AppError> {
        let non_crypto_asset_ids: Vec<i64> = self
            .service
            .store()
            .with_read(|r| {
                let assets: BTreeMap<i64, _> = r
                    .list_all_assets()?
                    .into_iter()
                    .map(|a| (a.id, a))
                    .collect();
                let active_ids: BTreeSet<i64> = r
                    .list_positions()?
                    .into_iter()
                    .filter(|p| p.quantity.is_positive())
                    .map(|p| p.asset_id)
                    .collect();
                let selected: Vec<i64> = active_ids
                    .into_iter()
                    .filter_map(|id| assets.get(&id))
                    .filter(|asset| asset.status == AssetStatus::Active)
                    .filter(|asset| {
                        !matches!(asset.kind, AssetKind::Crypto | AssetKind::Stablecoin)
                            && matches!(
                                asset.kind.valuation_method(),
                                ValuationMethod::MarketPrice | ValuationMethod::FundQuota
                            )
                    })
                    .map(|asset| asset.id)
                    .collect();
                Ok(selected)
            })
            .await?;

        let output = self
            .service
            .execute::<PriceRefresh>(
                Actor::system(RoutineName::PriceRefresh.as_str()),
                TokenProfile::Full,
                PriceRefreshInput {
                    as_of: None,
                    asset_ids: Some(non_crypto_asset_ids),
                    only_crypto: false,
                    include_fx: Some(true),
                    fx_from: None,
                    include_indices: Some(true),
                    dry_run: false,
                    idempotency_key: None,
                },
            )
            .await?;

        Ok(json!({
            "as_of": output.as_of.to_string(),
            "assets_requested": output.assets_requested,
            "prices_saved": output.prices_saved,
            "fx_rates_saved": output.fx_rates_saved,
            "index_values_saved": output.index_values_saved,
            "holidays_saved": output.holidays_saved,
            "failures_count": output.failures.len(),
            "warnings_count": output.warnings.len(),
        }))
    }

    /// Runs `price_refresh` capability restricted to crypto/stablecoin assets using
    /// `Actor::system("crypto_price_refresh")`.
    async fn run_crypto_price_refresh(&self) -> Result<Value, AppError> {
        let output = self
            .service
            .execute::<PriceRefresh>(
                Actor::system(RoutineName::CryptoPriceRefresh.as_str()),
                TokenProfile::Full,
                PriceRefreshInput {
                    as_of: None,
                    asset_ids: None,
                    only_crypto: true,
                    include_fx: Some(false),
                    fx_from: None,
                    include_indices: Some(false),
                    dry_run: false,
                    idempotency_key: None,
                },
            )
            .await?;

        Ok(json!({
            "as_of": output.as_of.to_string(),
            "assets_requested": output.assets_requested,
            "prices_saved": output.prices_saved,
            "failures_count": output.failures.len(),
            "warnings_count": output.warnings.len(),
        }))
    }

    /// Computes and persists `portfolio_snapshot` + `snapshot_position` for every missing calendar
    /// date since the last persisted snapshot up to `today_sao_paulo` (multi-day backfill when
    /// the machine was powered off).
    async fn run_daily_snapshot(&self) -> Result<Value, AppError> {
        let today = self.service.clock().today_sao_paulo();
        let computed_at = self.service.clock().now_utc_iso();

        let (dates_written, latest_missing_count, latest_stale_count) = self
            .service
            .store()
            .with_write(false, move |tx| {
                let existing_snapshots = tx.list_portfolio_snapshots(&SnapshotFilter::default())?;
                let last_snapshot_date = existing_snapshots.iter().map(|s| s.date).max();

                let dates_to_compute: Vec<Date> = match last_snapshot_date {
                    Some(last) if last < today => {
                        let mut dates = Vec::new();
                        let mut cur = last.tomorrow().map_err(|err| {
                            AppError::internal(
                                "snapshot-date-step",
                                format!("Falha ao avançar data do retrato diário: {err}"),
                            )
                        })?;
                        while cur <= today {
                            dates.push(cur);
                            cur = cur.tomorrow().map_err(|err| {
                                AppError::internal(
                                    "snapshot-date-step",
                                    format!("Falha ao avançar data do retrato diário: {err}"),
                                )
                            })?;
                        }
                        dates
                    }
                    _ => vec![today],
                };

                let rebuilt = rebuild_snapshots(tx, &dates_to_compute, &computed_at)?;
                let written_dates: Vec<String> =
                    rebuilt.dates.iter().map(ToString::to_string).collect();
                let (last_missing, last_stale) = (rebuilt.last_missing, rebuilt.last_stale);

                Ok((written_dates, last_missing, last_stale))
            })
            .await?;

        Ok(json!({
            "snapshots_written": dates_written.len(),
            "dates": dates_written,
            "latest_date": today.to_string(),
            "missing_count": latest_missing_count,
            "stale_count": latest_stale_count,
        }))
    }
}

#[async_trait]
impl RoutineRunnerPort for RoutineExecutor {
    async fn run(&self, routine: &str) -> Result<RoutineRunReport, AppError> {
        let Some(name) = RoutineName::parse(routine) else {
            return Err(AppError::not_found(
                format!("Rotina desconhecida: '{routine}'."),
                RoutineName::all_in_dependency_order()
                    .iter()
                    .map(|r| r.as_str().to_string())
                    .collect(),
            ));
        };
        let outcome = self.execute(name).await;
        Ok(RoutineRunReport {
            routine: outcome.routine.as_str().to_string(),
            status: outcome.status.as_str().to_string(),
            run_id: outcome.run_id,
            attempts: outcome.attempts,
            summary: outcome.summary,
            error: outcome.error,
        })
    }
}

fn is_transient_error(err: &AppError) -> bool {
    matches!(err.code, AppErrorCode::Internal | AppErrorCode::Conflict)
}
