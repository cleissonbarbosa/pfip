//! Synthetic Phase 0 fixtures shared by the capability and logging tests.

use std::sync::Arc;

use jiff::civil::date;
use pfip_app::capabilities::{
    account::{AccountUpsert, AccountUpsertInput},
    asset::{AssetUpsert, AssetUpsertInput},
    institution::{InstitutionUpsert, InstitutionUpsertInput},
};
use pfip_app::{Actor, AppService, FixedClock, InMemoryStore, TokenProfile};
use pfip_domain::{
    AccountKind, AccountStatus, AssetKind, Currency, InstitutionKind, Jurisdiction, TrackingMode,
};
use rust_decimal::{Decimal, prelude::FromStr};

pub fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).expect("valid test decimal")
}

pub fn test_service() -> (AppService, Arc<InMemoryStore>) {
    let store = Arc::new(InMemoryStore::new());
    let clock = Arc::new(FixedClock::from_date(date(2026, 12, 7)));
    let service = AppService::new(store.clone(), clock);
    (service, store)
}

pub fn actor() -> Actor {
    Actor::token("claude-test")
}

pub async fn seed_broker_and_stock(service: &AppService) -> (i64, i64, i64) {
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
