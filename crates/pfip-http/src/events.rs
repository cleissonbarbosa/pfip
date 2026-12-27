//! Server-Sent Events (`GET /api/v1/events`) backed by FerrousDB Change Data Capture (CDC).

use std::collections::BTreeSet;
use std::convert::Infallible;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use axum::extract::State;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures::stream::Stream;
use pfip_app::Clock;
use pfip_store::{CdcEvent, CdcSubscription};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::wrappers::errors::BroadcastStreamRecvError;
use utoipa::ToSchema;

use crate::HttpState;

/// Default broadcast channel capacity for live dashboard SSE events.
pub const DEFAULT_EVENT_BROADCAST_CAPACITY: usize = 256;

/// SSE keep-alive interval specified in `docs/arquitetura/api-http.md` (30 seconds).
pub const SSE_KEEP_ALIVE_SECS: u64 = 30;

/// Event payload streamed as `event: changed` on `GET /api/v1/events`.
///
/// The payload tells the dashboard **which areas changed** (never financial values).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DashboardEvent {
    /// Áreas afetadas pela transação confirmada (ex.: `["entries", "positions", "networth"]`).
    pub areas: Vec<String>,
    /// Identificador do autor ou subsistema originador da mudança.
    pub actor: String,
    /// Instante UTC do evento (`AAAA-MM-DDTHH:MM:SSZ`).
    pub at: String,
    /// Quando verdadeiro, o dashboard deve recarregar a tela inteira (ex.: fila CDC cheia).
    pub reload_all: bool,
}

/// Maps a FerrousDB table name to the dashboard invalidation areas (`api-http.md`). The
/// outbound `notification` queue has no area: no screen shows it, and neither does the
/// `scenario` registry (scenario copies are reached only through MCP). A live read of
/// `wallet_balance_get` with `refresh` writes nothing, so it never emits `connections`.
pub fn map_table_to_areas(table: &str) -> &'static [&'static str] {
    match table {
        "ledger_entry" => &["entries", "positions", "networth"],
        "position" | "holding" | "lot" | "valuation" | "account" | "institution" | "asset"
        | "allocation_class" | "asset_kind_class" => &["positions", "networth"],
        "portfolio_snapshot" | "snapshot_position" => &["networth"],
        "price" | "fx_rate" | "index_value" | "holiday" | "market_usage" => &["prices", "networth"],
        "document" | "import_batch" | "import_entry" | "import_declared_position" => &["imports"],
        "allocation_policy" | "policy_target" | "cashflow_month" => &["policy"],
        "report" | "decision" => &["reports"],
        "routine" | "routine_run" => &["routines"],
        "alert" => &["alerts"],
        "goal" => &["goals"],
        "stress_scenario" => &["risk"],
        "tax_payment" | "tax_carryforward" | "tax_assessment" => &["tax"],
        // Phase 8: balances read by `wallet_sync` and `coinbase_sync`. The `coinbase_sync`
        // transaction that writes them also opens the `batch_review` alert of the batch the
        // routine created, so a connection batch reaches `connections` with that commit.
        "wallet_reading" => &["connections"],
        "audit_log" => &["audit"],
        _ => &[],
    }
}

/// Deduplicates mapped areas for a set of committed table names in canonical display order.
pub fn collect_areas_for_tables<'a, I>(tables: I) -> Vec<String>
where
    I: IntoIterator<Item = &'a str>,
{
    const CANONICAL_ORDER: [&str; 14] = [
        "entries",
        "positions",
        "networth",
        "prices",
        "imports",
        "alerts",
        "policy",
        "goals",
        "risk",
        "tax",
        "reports",
        "routines",
        "connections",
        "audit",
    ];

    let mut seen: BTreeSet<&'static str> = BTreeSet::new();
    for table in tables {
        for &area in map_table_to_areas(table) {
            seen.insert(area);
        }
    }

    let mut ordered = Vec::with_capacity(seen.len());
    for area in CANONICAL_ORDER {
        if seen.remove(area) {
            ordered.push(area.to_string());
        }
    }
    for remaining in seen {
        ordered.push(remaining.to_string());
    }
    ordered
}

/// Guard handle returned by [`CdcEventBroadcaster::spawn_cdc_bridge`].
/// Dropping the handle signals the background bridge thread to stop.
pub struct CdcBridgeHandle {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl CdcBridgeHandle {
    /// Signals the CDC bridge thread to stop and waits for it to terminate.
    pub fn shutdown(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for CdcBridgeHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Fan-out hub broadcasting committed database changes to connected SSE clients.
#[derive(Debug, Clone)]
pub struct CdcEventBroadcaster {
    tx: broadcast::Sender<DashboardEvent>,
}

impl Default for CdcEventBroadcaster {
    fn default() -> Self {
        Self::new(DEFAULT_EVENT_BROADCAST_CAPACITY)
    }
}

impl CdcEventBroadcaster {
    /// Creates a new broadcaster with the given bounded broadcast channel capacity.
    pub fn new(capacity: usize) -> Self {
        let (tx, _rx) = broadcast::channel(capacity.max(1));
        Self { tx }
    }

    /// Subscribes a new SSE listener to live [`DashboardEvent`] notifications.
    pub fn subscribe(&self) -> broadcast::Receiver<DashboardEvent> {
        self.tx.subscribe()
    }

    /// Publishes an event directly to all active subscribers (useful for tests with `InMemoryStore`).
    pub fn publish(&self, event: DashboardEvent) {
        let _ = self.tx.send(event);
    }

    /// Maps committed table names to deduplicated areas and publishes a single [`DashboardEvent`]
    /// if at least one dashboard area was affected (or `reload_all` is `true`).
    pub fn publish_tables(
        &self,
        tables: &[&str],
        actor: impl Into<String>,
        at: impl Into<String>,
        reload_all: bool,
    ) {
        let areas = collect_areas_for_tables(tables.iter().copied());
        if areas.is_empty() && !reload_all {
            return;
        }
        self.publish(DashboardEvent {
            areas,
            actor: actor.into(),
            at: at.into(),
            reload_all,
        });
    }

    /// Spawns a background thread bridging a FerrousDB [`CdcSubscription`] into this broadcaster.
    ///
    /// - Groups all `Insert`/`Update`/`Delete` table names until `CdcEvent::Commit`.
    /// - Emits a single deduplicated [`DashboardEvent`] per commit affecting dashboard areas.
    /// - Emits `reload_all: true` whenever `sub.dropped_count()` increases (bounded queue overflow)
    ///   or a DDL event is observed.
    pub fn spawn_cdc_bridge(&self, sub: CdcSubscription, clock: Arc<dyn Clock>) -> CdcBridgeHandle {
        let broadcaster = self.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);

        let join = thread::Builder::new()
            .name("pfip-cdc-bridge".to_string())
            .spawn(move || {
                run_cdc_bridge_loop(sub, clock, broadcaster, stop_flag);
            })
            .expect("failed to spawn pfip-cdc-bridge thread");

        CdcBridgeHandle {
            stop,
            join: Some(join),
        }
    }
}

fn run_cdc_bridge_loop(
    sub: CdcSubscription,
    clock: Arc<dyn Clock>,
    broadcaster: CdcEventBroadcaster,
    stop: Arc<AtomicBool>,
) {
    let mut pending_tables: BTreeSet<String> = BTreeSet::new();
    let mut saw_ddl = false;
    let mut last_dropped: u64 = 0;

    while !stop.load(Ordering::Relaxed) {
        let current_dropped = sub.dropped_count();
        if current_dropped > last_dropped {
            last_dropped = current_dropped;
            pending_tables.clear();
            saw_ddl = false;
            broadcaster.publish(DashboardEvent {
                areas: Vec::new(),
                actor: "system".to_string(),
                at: clock.now_utc_iso(),
                reload_all: true,
            });
        }

        match sub.recv_timeout(Duration::from_millis(25)) {
            Ok(CdcEvent::Insert { table, .. })
            | Ok(CdcEvent::Update { table, .. })
            | Ok(CdcEvent::Delete { table, .. }) => {
                pending_tables.insert(table);
            }
            Ok(CdcEvent::Ddl { .. }) => {
                saw_ddl = true;
            }
            Ok(CdcEvent::Commit { .. }) => {
                let current_dropped = sub.dropped_count();
                if current_dropped > last_dropped {
                    last_dropped = current_dropped;
                    pending_tables.clear();
                    saw_ddl = false;
                    broadcaster.publish(DashboardEvent {
                        areas: Vec::new(),
                        actor: "system".to_string(),
                        at: clock.now_utc_iso(),
                        reload_all: true,
                    });
                    continue;
                }

                let areas = collect_areas_for_tables(pending_tables.iter().map(String::as_str));
                let reload_all = saw_ddl;
                pending_tables.clear();
                saw_ddl = false;

                if !areas.is_empty() || reload_all {
                    broadcaster.publish(DashboardEvent {
                        areas,
                        actor: "pfip".to_string(),
                        at: clock.now_utc_iso(),
                        reload_all,
                    });
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

/// Handler for `GET /api/v1/events`: streams live `event: changed` notifications over SSE
/// with a 30-second keep-alive comment.
pub async fn events_handler(
    State(state): State<HttpState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = state.events.subscribe();
    let clock = Arc::clone(state.service.clock());

    let stream = BroadcastStream::new(rx).filter_map(move |item| {
        let event = match item {
            Ok(dashboard_event) => dashboard_event,
            Err(BroadcastStreamRecvError::Lagged(_)) => DashboardEvent {
                areas: Vec::new(),
                actor: "system".to_string(),
                at: clock.now_utc_iso(),
                reload_all: true,
            },
        };
        let Ok(payload) = serde_json::to_string(&event) else {
            return None;
        };
        Some(Ok(Event::default().event("changed").data(payload)))
    });

    let stream = futures::StreamExt::take_until(stream, async move {
        if let Some(mut shutdown) = state.shutdown {
            let _ = shutdown.wait_for(|stopping| *stopping).await;
        } else {
            std::future::pending().await
        }
    });

    Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(SSE_KEEP_ALIVE_SECS))
            .text("keep-alive"),
    )
}
