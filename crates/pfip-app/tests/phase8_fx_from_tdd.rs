//! `price_refresh` with `fx_from` (`docs/roadmap/especificacoes/fase-8-conexoes-automaticas.md`,
//! section 2.16): the PTAX of an older period comes by an MCP tool, so a batch with older
//! dollar entries is no longer stuck on `missing_fx_rate`. The market port is a recorder: no
//! network.

use std::str::FromStr;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use jiff::civil::date;
use pfip_app::capabilities::market::{
    FxGet, FxGetInput, PriceRefresh, PriceRefreshInput, PriceRefreshOutput,
};
use pfip_app::{
    Actor, AppError, AppErrorCode, AppService, FixedClock, InMemoryStore, MarketRefreshBatch,
    MarketRefreshPort, MarketRefreshRequest, TokenProfile, UpsertFxRate,
};
use pfip_domain::Currency;
use rust_decimal::Decimal;

#[derive(Default)]
struct RecordingMarket {
    requests: Mutex<Vec<MarketRefreshRequest>>,
    /// When true, answers with one dollar PTAX on `fx_from` (fictitious rate).
    with_ptax: bool,
}

#[async_trait]
impl MarketRefreshPort for RecordingMarket {
    async fn refresh(
        &self,
        request: &MarketRefreshRequest,
    ) -> Result<MarketRefreshBatch, AppError> {
        self.requests.lock().unwrap().push(request.clone());
        let mut batch = MarketRefreshBatch::default();
        if let (true, Some(from)) = (self.with_ptax, request.fx_from) {
            batch.fx_rates.push(UpsertFxRate {
                currency: Currency::new("USD")?,
                date: from,
                buy: Decimal::from_str("5.1000").unwrap(),
                sell: Decimal::from_str("5.1006").unwrap(),
                source: "bcb_ptax".into(),
                collected_at: "2026-12-10T19:00:00Z".into(),
            });
        }
        Ok(batch)
    }
}

fn service_with(market: RecordingMarket) -> (AppService, Arc<RecordingMarket>) {
    let store = Arc::new(InMemoryStore::new());
    let clock = Arc::new(FixedClock::from_date(date(2026, 12, 10)));
    let market = Arc::new(market);
    let service = AppService::new(store, clock).with_market_refresh(market.clone());
    (service, market)
}

fn service() -> (AppService, Arc<RecordingMarket>) {
    service_with(RecordingMarket::default())
}

async fn refresh(service: &AppService, input: PriceRefreshInput) -> Result<(), AppError> {
    service
        .execute::<PriceRefresh>(Actor::token("claude-fx-test"), TokenProfile::Full, input)
        .await
        .map(|_| ())
}

#[tokio::test]
async fn fx_from_reaches_the_market_port_and_turns_the_ptax_on() {
    let (service, market) = service();

    // Only the PTAX, as the hint of `missing_fx_rate` asks.
    refresh(
        &service,
        PriceRefreshInput {
            fx_from: Some(date(2025, 3, 1)),
            asset_ids: Some(Vec::new()),
            include_indices: Some(false),
            ..PriceRefreshInput::default()
        },
    )
    .await
    .expect("price_refresh with fx_from");
    // With `only_crypto`, the PTAX is off by default; `fx_from` turns it on.
    refresh(
        &service,
        PriceRefreshInput {
            fx_from: Some(date(2026, 11, 2)),
            only_crypto: true,
            ..PriceRefreshInput::default()
        },
    )
    .await
    .expect("price_refresh with fx_from and only_crypto");
    // Without `fx_from`, nothing changes.
    refresh(&service, PriceRefreshInput::default())
        .await
        .expect("price_refresh without fx_from");

    let requests = market.requests.lock().unwrap();
    let seen: Vec<_> = requests
        .iter()
        .map(|r| (r.fx_from, r.include_fx, r.include_indices))
        .collect();
    assert_eq!(
        seen,
        vec![
            (Some(date(2025, 3, 1)), true, false),
            (Some(date(2026, 11, 2)), true, false),
            (None, true, true),
        ]
    );
    assert!(requests[0].currencies.iter().any(|c| c.as_str() == "USD"));
}

#[tokio::test]
async fn fx_from_after_as_of_or_without_the_ptax_is_refused() {
    let (service, market) = service();

    let after = refresh(
        &service,
        PriceRefreshInput {
            fx_from: Some(date(2026, 12, 11)),
            ..PriceRefreshInput::default()
        },
    )
    .await
    .expect_err("fx_from after as_of");
    assert_eq!(after.code, AppErrorCode::ValidationFailed);
    assert_eq!(after.field.as_deref(), Some("fx_from"));

    let without_fx = refresh(
        &service,
        PriceRefreshInput {
            fx_from: Some(date(2026, 1, 2)),
            include_fx: Some(false),
            ..PriceRefreshInput::default()
        },
    )
    .await
    .expect_err("fx_from with include_fx = false");
    assert_eq!(without_fx.code, AppErrorCode::ValidationFailed);
    assert_eq!(without_fx.field.as_deref(), Some("fx_from"));

    // `fx_from` equal to `as_of` is accepted.
    refresh(
        &service,
        PriceRefreshInput {
            fx_from: Some(date(2026, 12, 10)),
            ..PriceRefreshInput::default()
        },
    )
    .await
    .expect("fx_from on as_of");
    assert_eq!(
        market.requests.lock().unwrap().len(),
        1,
        "a refused call does not reach the market"
    );
}

async fn ptax_on(service: &AppService, day: jiff::civil::Date) -> Option<Decimal> {
    service
        .execute::<FxGet>(
            Actor::token("claude-fx-test"),
            TokenProfile::ReadOnly,
            FxGetInput {
                currency: Currency::new("USD").unwrap(),
                date: None,
                from: Some(day),
                to: Some(day),
                limit: None,
                cursor: None,
            },
        )
        .await
        .expect("fx_get")
        .items
        .first()
        .map(|rate| rate.sell)
}

async fn refresh_output(
    service: &AppService,
    profile: TokenProfile,
    dry_run: bool,
) -> Result<PriceRefreshOutput, AppError> {
    service
        .execute::<PriceRefresh>(
            Actor::token("claude-fx-test"),
            profile,
            PriceRefreshInput {
                fx_from: Some(date(2026, 3, 2)),
                asset_ids: Some(Vec::new()),
                include_indices: Some(false),
                dry_run,
                ..PriceRefreshInput::default()
            },
        )
        .await
}

#[tokio::test]
async fn fx_from_simulates_without_saving_saves_with_audit_and_respects_the_profile() {
    let (service, _market) = service_with(RecordingMarket {
        with_ptax: true,
        ..RecordingMarket::default()
    });
    let day = date(2026, 3, 2);

    // Profile: a read-only token cannot fetch and save rates.
    let refused = refresh_output(&service, TokenProfile::ReadOnly, false)
        .await
        .expect_err("read_only token");
    assert_eq!(refused.code, AppErrorCode::NotSupported);

    // Simulation: same count, nothing saved, no audit record.
    let dry = refresh_output(&service, TokenProfile::Full, true)
        .await
        .expect("dry_run");
    assert!(dry.dry_run);
    assert_eq!(dry.fx_rates_saved, 1);
    assert_eq!(dry.audit_id, None);
    assert_eq!(ptax_on(&service, day).await, None);

    // Write: the older PTAX is saved and audited.
    let saved = refresh_output(&service, TokenProfile::Full, false)
        .await
        .expect("price_refresh");
    assert_eq!(saved.fx_rates_saved, 1);
    assert!(saved.audit_id.is_some());
    assert_eq!(
        ptax_on(&service, day).await,
        Some(Decimal::from_str("5.1006").unwrap())
    );
}
