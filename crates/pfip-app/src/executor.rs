use std::str::FromStr;
use std::sync::{Arc, OnceLock, Weak};
use std::time::Instant;

use jiff::{SignedDuration, Timestamp};
use serde_json::Value;

use crate::capability::{Capability, CapabilityRegistry, Level};
use crate::context::{Actor, Ctx, TokenProfile};
use crate::error::AppError;
use crate::ports::{
    Clock, ConnectionPort, IdempotencyRecord, ImporterPort, MarketRefreshPort, NewAuditEntry,
    NoScenarioPort, NoopConnectionPort, NoopImporterPort, NoopMarketRefreshPort, RoutineRunnerPort,
    ScenarioPort, ScenarioRecord, Store, StoreExt, SystemClock,
};

/// 7-day idempotency deduplication window defined in `docs/arquitetura/backend.md`.
const IDEMPOTENCY_WINDOW_HOURS: i64 = 7 * 24;

/// Central application executor enforcing authorization, confirmation, idempotency,
/// transactional dry-run, audit logging, and privacy-safe structured tracing.
pub struct AppService {
    store: Arc<dyn Store>,
    clock: Arc<dyn Clock>,
    market_refresh: Arc<dyn MarketRefreshPort>,
    importer: Arc<dyn ImporterPort>,
    registry: CapabilityRegistry,
    scenarios: Arc<dyn ScenarioPort>,
    connections: Arc<dyn ConnectionPort>,
    /// Bound once by the scheduler; weak, because the executor itself holds this service.
    routine_runner: OnceLock<Weak<dyn RoutineRunnerPort>>,
}

impl AppService {
    pub fn new(store: Arc<dyn Store>, clock: Arc<dyn Clock>) -> Self {
        Self {
            store,
            clock,
            market_refresh: Arc::new(NoopMarketRefreshPort),
            importer: Arc::new(NoopImporterPort),
            registry: CapabilityRegistry::current(),
            scenarios: Arc::new(NoScenarioPort),
            connections: Arc::new(NoopConnectionPort),
            routine_runner: OnceLock::new(),
        }
    }

    pub fn with_system_clock(store: Arc<dyn Store>) -> Self {
        Self::new(store, Arc::new(SystemClock))
    }

    /// Replaces the market data refresh provider used by `price_refresh`.
    pub fn with_market_refresh(mut self, market_refresh: Arc<dyn MarketRefreshPort>) -> Self {
        self.market_refresh = market_refresh;
        self
    }

    /// Replaces the deterministic document importer adapter used by `document_register` and `import_run`.
    pub fn with_importer(mut self, importer: Arc<dyn ImporterPort>) -> Self {
        self.importer = importer;
        self
    }

    /// Replaces the scenario copies used by `scenario_*` and the `scenario` parameter.
    pub fn with_scenarios(mut self, scenarios: Arc<dyn ScenarioPort>) -> Self {
        self.scenarios = scenarios;
        self
    }

    pub fn scenarios(&self) -> &Arc<dyn ScenarioPort> {
        &self.scenarios
    }

    /// Replaces the read-only connections used by `wallet_balance_get`, `connection_list`
    /// and the routines `wallet_sync` and `coinbase_sync`.
    pub fn with_connections(mut self, connections: Arc<dyn ConnectionPort>) -> Self {
        self.connections = connections;
        self
    }

    pub fn connections(&self) -> &Arc<dyn ConnectionPort> {
        &self.connections
    }

    /// Replaces the capability registry exposed by this service instance.
    pub fn with_registry(mut self, registry: CapabilityRegistry) -> Self {
        self.registry = registry;
        self
    }

    pub fn store(&self) -> &Arc<dyn Store> {
        &self.store
    }

    pub fn clock(&self) -> &Arc<dyn Clock> {
        &self.clock
    }

    pub fn market_refresh(&self) -> &Arc<dyn MarketRefreshPort> {
        &self.market_refresh
    }

    pub fn importer(&self) -> &Arc<dyn ImporterPort> {
        &self.importer
    }

    pub fn registry(&self) -> &CapabilityRegistry {
        &self.registry
    }

    /// Binds the executor that `routine_run` uses. Only the first call has effect; returns
    /// whether this one did.
    pub fn bind_routine_runner(&self, runner: Weak<dyn RoutineRunnerPort>) -> bool {
        self.routine_runner.set(runner).is_ok()
    }

    /// The bound routine executor, while it is alive.
    pub fn routine_runner(&self) -> Option<Arc<dyn RoutineRunnerPort>> {
        self.routine_runner.get().and_then(Weak::upgrade)
    }

    /// Invokes any registered capability dynamically using JSON input/output (used by `pfip-mcp`).
    pub async fn call_json(
        &self,
        capability: &str,
        actor: Actor,
        profile: TokenProfile,
        input: Value,
    ) -> Result<Value, AppError> {
        let Some(invoker) = self.registry.invoker(capability) else {
            let suggestions: Vec<String> = self
                .registry
                .list()
                .iter()
                .filter(|m| m.name.contains(capability) || capability.contains(m.name))
                .map(|m| m.name.to_string())
                .take(5)
                .collect();
            return Err(AppError::not_found(
                format!("Capacidade '{capability}' não encontrada."),
                suggestions,
            ));
        };
        invoker(self, actor, profile, input).await
    }

    /// Executes a typed capability through the complete cross-cutting pipeline.
    pub async fn execute<C: Capability>(
        &self,
        actor: Actor,
        profile: TokenProfile,
        input: C::Input,
    ) -> Result<C::Output, AppError> {
        let store = Arc::clone(&self.store);
        self.execute_logged::<C>(store, actor, profile, input).await
    }

    /// Executes a typed capability on the copy of scenario `scenario_id`
    /// (`fase-6-risco-e-projecoes.md`, section 2.10). Returns the scenario with the output.
    pub async fn execute_in_scenario<C: Capability>(
        &self,
        scenario_id: i64,
        actor: Actor,
        profile: TokenProfile,
        input: C::Input,
    ) -> Result<(ScenarioRecord, C::Output), AppError> {
        if !C::SCENARIO {
            return Err(AppError::not_supported(
                Some("scenario"),
                format!("'{}' não opera em cenários.", C::NAME),
                "Repita a chamada sem `scenario`.",
            ));
        }
        let (record, store) = self.open_scenario(scenario_id).await?;
        let output = self
            .execute_logged::<C>(store, actor, profile, input)
            .await?;
        Ok((record, output))
    }

    /// The open scenario `id` and its copy.
    pub async fn open_scenario(
        &self,
        id: i64,
    ) -> Result<(ScenarioRecord, Arc<dyn Store>), AppError> {
        let record = self
            .store
            .with_read(move |r| r.get_scenario(id))
            .await?
            .ok_or_else(|| {
                AppError::not_found(
                    format!("Cenário {id} não encontrado."),
                    vec!["Use `scenario_list` para ver os cenários abertos.".to_string()],
                )
            })?;
        if record.discarded_at.is_some() {
            return Err(AppError::conflict(
                format!(
                    "O cenário #{} ('{}') foi descartado.",
                    record.id, record.name
                ),
                "Crie outro cenário com `scenario_create`, ou desfaça o descarte com `audit_undo` em até 30 dias.",
            ));
        }
        let store = self.scenarios.open(&record.storage)?;
        Ok((record, store))
    }

    async fn execute_logged<C: Capability>(
        &self,
        store: Arc<dyn Store>,
        actor: Actor,
        profile: TokenProfile,
        input: C::Input,
    ) -> Result<C::Output, AppError> {
        let started = Instant::now();
        let actor_str = actor.as_str().to_string();
        let result = self.execute_inner::<C>(store, actor, profile, input).await;
        let duration_ms = started.elapsed().as_millis() as u64;

        // Privacy rule (docs/arquitetura/seguranca.md & AGENTS.md):
        // ONLY capability, actor, duration_ms, and status code are logged — NEVER amounts,
        // quantities, asset names, document contents, or tokens!
        match &result {
            Ok(_) => {
                tracing::info!(
                    capability = %C::NAME,
                    actor = %actor_str,
                    duration_ms = duration_ms,
                    status = %"ok",
                    "capability executed"
                );
            }
            Err(err) => {
                tracing::warn!(
                    capability = %C::NAME,
                    actor = %actor_str,
                    duration_ms = duration_ms,
                    status = %err.code.as_str(),
                    "capability failed"
                );
            }
        }

        result
    }

    async fn execute_inner<C: Capability>(
        &self,
        store: Arc<dyn Store>,
        actor: Actor,
        profile: TokenProfile,
        input: C::Input,
    ) -> Result<C::Output, AppError> {
        // 1. Token profile authorization check
        if !profile.allows(C::NAME, C::LEVEL) {
            return Err(AppError::not_supported(
                None::<&str>,
                format!(
                    "O perfil de token '{}' não permite executar '{}'.",
                    profile.as_str(),
                    C::NAME
                ),
                "Use um token com perfil adequado para esta operação.",
            ));
        }

        let options = C::call_options(&input);
        let ctx = Ctx::new(actor, profile, Arc::clone(&self.clock), options.clone())
            .with_importer(Arc::clone(&self.importer))
            .with_routines(self.routine_runner())
            .with_scenarios(Arc::clone(&self.scenarios))
            .with_connections(Arc::clone(&self.connections));

        // 2. Read capabilities run on a read-only snapshot without audit or idempotency. An
        //    optional async preparation (an external read that writes nothing) runs first.
        if C::LEVEL == Level::Read {
            let prepared = C::prepare_read(&ctx, &store, &input).await?;
            return store
                .with_read(move |reader| match prepared {
                    Some(prepared) => C::run_read_with_prepared(&ctx, reader, input, prepared),
                    None => C::run_read(&ctx, reader, input),
                })
                .await;
        }

        // 3. Sensitive capability gate: requires confirm == true AND non-empty reason (unless dry_run)
        if C::LEVEL == Level::Sensitive && !options.dry_run {
            let reason_missing = options
                .reason
                .as_deref()
                .map(str::trim)
                .is_none_or(str::is_empty);
            if !options.confirm || reason_missing {
                let preview_ctx = ctx.clone();
                let preview = store
                    .with_read(move |reader| C::preview_confirmation(&preview_ctx, reader, &input))
                    .await?;
                let (field, hint) = if !options.confirm {
                    (
                        Some("confirm"),
                        "Repita a chamada com `confirm: true` e um `reason` descritivo após confirmar com o usuário.",
                    )
                } else {
                    (
                        Some("reason"),
                        "Informe um `reason` não vazio explicando o motivo da operação sensível.",
                    )
                };
                return Err(AppError::confirmation_required(field, preview, hint));
            }
        }

        // 4. Write capability: optional async preparation OUTSIDE write tx,
        //    then ONE atomic Store::with_write transaction
        let raw_input_json = serde_json::to_value(&input).map_err(|err| {
            AppError::internal(
                "serialize-audit-input",
                format!("Falha ao serializar entrada para auditoria: {err}"),
            )
        })?;
        let dry_run = options.dry_run;
        let idempotency_key = options.idempotency_key.clone();
        let reason = options.reason.clone();

        // 4a-pre. Fast-path idempotency check BEFORE running any external `prepare_write` call.
        if !dry_run && let Some(key) = idempotency_key.clone() {
            let actor_key = ctx.actor.as_str().to_string();
            let now_ts = ctx.clock.now_utc();
            if let Some(existing) = store
                .with_read(move |r| r.get_idempotency_key(&key, &actor_key, C::NAME))
                .await?
                && is_within_idempotency_window(&existing.created_at, now_ts)
            {
                let replay: C::Output = serde_json::from_value(existing.result).map_err(|err| {
                    AppError::internal(
                        "idempotency-deserialize",
                        format!("Falha ao recuperar resultado idempotente: {err}"),
                    )
                })?;
                return Ok(replay);
            }
        }

        // 4a-prepare. Run async pre-tx preparation (e.g., external HTTP market data collection)
        // strictly OUTSIDE the database write transaction.
        let prepared = C::prepare_write(&ctx, &store, &self.market_refresh, &input).await?;

        store
            .with_write(dry_run, move |tx| {
                let now_ts = ctx.clock.now_utc();
                let now_iso = ctx.clock.now_utc_iso();

                // 4a. Idempotency check within 7-day window (skipped on dry_run)
                if !dry_run
                    && let Some(key) = idempotency_key.as_deref()
                    && let Some(existing) =
                        tx.get_idempotency_key(key, ctx.actor.as_str(), C::NAME)?
                    && is_within_idempotency_window(&existing.created_at, now_ts)
                {
                    let replay: C::Output =
                        serde_json::from_value(existing.result).map_err(|err| {
                            AppError::internal(
                                "idempotency-deserialize",
                                format!("Falha ao recuperar resultado idempotente: {err}"),
                            )
                        })?;
                    return Ok(replay);
                }

                // 4b. Execute capability mutation inside transaction
                let mut outcome = C::run_write_with_prepared(&ctx, tx, input, prepared)?;

                if dry_run {
                    C::set_write_meta(&mut outcome.output, true, None);
                    return Ok(outcome.output);
                }

                // 4c. Record audit_log entry inside the SAME atomic transaction
                let effect_json = serde_json::to_value(&outcome.effect).map_err(|err| {
                    AppError::internal(
                        "serialize-audit-effect",
                        format!("Falha ao serializar efeito de auditoria: {err}"),
                    )
                })?;
                let audit_row = tx.insert_audit_entry(&NewAuditEntry {
                    at: now_iso.clone(),
                    actor: ctx.actor.as_str().to_string(),
                    capability: C::NAME.to_string(),
                    level: C::LEVEL,
                    input: raw_input_json,
                    effect: effect_json,
                    reason,
                    undoes_id: outcome.undoes_id,
                    restore_point: outcome.restore_point,
                })?;

                if let Some(target_id) = outcome.undoes_id {
                    tx.mark_audit_undone(target_id, audit_row.id)?;
                }

                C::set_write_meta(&mut outcome.output, false, Some(audit_row.id));

                // 4d. Persist idempotency key inside the SAME atomic transaction
                if let Some(key) = idempotency_key {
                    let result_json = serde_json::to_value(&outcome.output).map_err(|err| {
                        AppError::internal(
                            "serialize-idempotency-result",
                            format!("Falha ao serializar resultado idempotente: {err}"),
                        )
                    })?;
                    tx.put_idempotency_key(&IdempotencyRecord {
                        key,
                        actor: ctx.actor.as_str().to_string(),
                        capability: C::NAME.to_string(),
                        result: result_json,
                        created_at: now_iso,
                    })?;
                }

                Ok(outcome.output)
            })
            .await
    }
}

fn is_within_idempotency_window(created_at_iso: &str, now: Timestamp) -> bool {
    let Ok(created) = Timestamp::from_str(created_at_iso) else {
        return false;
    };
    let elapsed = now.duration_since(created);
    elapsed >= SignedDuration::ZERO
        && elapsed <= SignedDuration::from_hours(IDEMPOTENCY_WINDOW_HOURS)
}
