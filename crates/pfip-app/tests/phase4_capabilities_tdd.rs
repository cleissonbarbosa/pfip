//! Phase 4 capabilities: `performance_get`, `income_get`, `networth_change_get` and
//! `price_history_import`, over the in-memory store with hand-checked cases.

use std::collections::BTreeSet;
use std::sync::Arc;

use async_trait::async_trait;
use jiff::civil::{Date, date};
use pfip_app::capabilities::{
    account::{AccountUpsert, AccountUpsertInput},
    asset::{AssetUpsert, AssetUpsertInput},
    audit::{AuditUndo, AuditUndoInput},
    entry::{EntryRecord, EntryRecordInput},
    institution::{InstitutionUpsert, InstitutionUpsertInput},
    market::{PriceRecord, PriceRecordInput},
    performance::{
        CalcWarning, ChangePeriod, IncomeGet, IncomeGetInput, NetworthChangeGet,
        NetworthChangeGetInput, PerformanceGet, PerformanceGetInput, PerformanceScope,
        PerformanceScopeKind,
    },
    price_history::{PriceHistoryImport, PriceHistoryImportInput},
};
use pfip_app::snapshots::rebuild_snapshots;
use pfip_app::{
    Actor, AppError, AppErrorCode, AppService, CapabilityRegistry, FixedClock, InMemoryStore,
    Level, MarketRefreshBatch, MarketRefreshPort, MarketRefreshRequest, PriceHistoryFile,
    PriceHistoryQuote, SnapshotFilter, StoreExt, TokenProfile, Toolset, UpsertIndexValue,
};
use pfip_domain::{
    AccountKind, AccountStatus, AssetKind, Currency, EntrySource, EntryType, InstitutionKind,
    Jurisdiction, MwrStatus, NewLedgerEntry, PerformancePeriod, TrackingMode,
};
use rust_decimal::Decimal;
use rust_decimal::prelude::FromStr;

fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).expect("valid test decimal")
}

fn actor() -> Actor {
    Actor::token("claude-phase4-test")
}

fn service_on(d: Date) -> (AppService, Arc<InMemoryStore>) {
    let store = Arc::new(InMemoryStore::new());
    let service = AppService::new(store.clone(), Arc::new(FixedClock::from_date(d)));
    (service, store)
}

async fn seed_ledger_account(service: &AppService) -> i64 {
    let institution_id = service
        .execute::<InstitutionUpsert>(
            actor(),
            TokenProfile::Full,
            InstitutionUpsertInput {
                id: None,
                name: "Corretora Fictícia".into(),
                kind: InstitutionKind::Broker,
                country: "BR".into(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("seed institution")
        .institution
        .id;
    service
        .execute::<AccountUpsert>(
            actor(),
            TokenProfile::Full,
            AccountUpsertInput {
                id: None,
                institution_id,
                name: "Conta de ações".into(),
                kind: AccountKind::Brokerage,
                tracking_mode: TrackingMode::Ledger,
                jurisdiction: Jurisdiction::Br,
                currency: Currency::brl(),
                status: Some(AccountStatus::Active),
                history_complete_since: Some(date(2025, 1, 1)),
                external_refs: None,
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("seed account")
        .account
        .id
}

async fn seed_stock(service: &AppService, symbol: &str) -> i64 {
    service
        .execute::<AssetUpsert>(
            actor(),
            TokenProfile::Full,
            AssetUpsertInput {
                id: None,
                kind: AssetKind::StockBr,
                symbol: Some(symbol.into()),
                name: format!("Ação fictícia {symbol}"),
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
        .expect("seed asset")
        .asset
        .id
}

/// Ledger entry of a fictitious position: `(type, date, quantity, gross, withheld, net)`.
type EntrySpec<'a> = (EntryType, Date, Option<&'a str>, &'a str, &'a str, &'a str);

async fn record_entry(service: &AppService, account_id: i64, asset_id: i64, spec: EntrySpec<'_>) {
    let (entry_type, d, quantity, gross, tax, net) = spec;
    service
        .execute::<EntryRecord>(
            actor(),
            TokenProfile::Full,
            EntryRecordInput {
                entries: vec![NewLedgerEntry {
                    account_id,
                    asset_id: Some(asset_id),
                    entry_type,
                    date: d,
                    settlement_date: None,
                    quantity: quantity.map(dec),
                    unit_price: quantity.map(|q| dec(gross) / dec(q)),
                    gross_amount: Some(dec(gross)),
                    fees: Some(Decimal::ZERO),
                    tax_withheld: Some(dec(tax)),
                    net_amount: dec(net),
                    currency: Currency::brl(),
                    fx_rate: None,
                    external_id: None,
                    source: EntrySource::Manual,
                    notes: None,
                    counterpart_account_id: None,
                    related_entry_id: None,
                }],
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("record entry");
}

async fn record_price(service: &AppService, asset_id: i64, d: Date, close: &str) {
    service
        .execute::<PriceRecord>(
            actor(),
            TokenProfile::Full,
            PriceRecordInput {
                asset_id,
                date: d,
                close: dec(close),
                currency: Some(Currency::brl()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("record price");
}

async fn rebuild(store: &Arc<InMemoryStore>, dates: Vec<Date>) {
    store
        .with_write(false, move |tx| {
            rebuild_snapshots(tx, &dates, "2026-03-02T12:00:00Z").map(|_| ())
        })
        .await
        .expect("rebuild snapshots");
}

async fn add_index(store: &Arc<InMemoryStore>, code: &str, d: Date, value: &str) {
    let input = UpsertIndexValue {
        index_code: code.into(),
        date: d,
        value: dec(value),
        source: "test".into(),
        collected_at: "2026-03-02T12:00:00Z".into(),
    };
    store
        .with_write(false, move |tx| tx.upsert_index_value(&input).map(|_| ()))
        .await
        .expect("index value");
}

fn codes(warnings: &[CalcWarning]) -> Vec<&str> {
    warnings.iter().map(|w| w.code.as_str()).collect()
}

// ============================================================================
// Registry
// ============================================================================

#[test]
fn registry_phase4_exposes_57_capabilities_with_exact_levels_toolsets_and_http() {
    assert_eq!(CapabilityRegistry::phase3().len(), 53);
    let reg = CapabilityRegistry::phase4();
    assert_eq!(reg.len(), 57);
    assert_eq!(CapabilityRegistry::current().len(), 84);
    assert_eq!(
        reg.list().iter().filter(|m| m.http).count(),
        39,
        "Phase 4 adds 3 HTTP capabilities to the 36 of Phase 3"
    );

    let expected = [
        ("networth_change_get", Level::Read, Toolset::Core, true),
        ("performance_get", Level::Read, Toolset::Core, true),
        ("income_get", Level::Read, Toolset::Core, true),
        (
            "price_history_import",
            Level::Reversible,
            Toolset::Market,
            false,
        ),
    ];
    for (name, level, toolset, http) in expected {
        let meta = reg.get(name).unwrap_or_else(|| panic!("{name} missing"));
        assert_eq!(meta.phase, 4, "{name}");
        assert_eq!(meta.level, level, "{name}");
        assert_eq!(meta.toolset, toolset, "{name}");
        assert_eq!(meta.http, http, "{name}");
        assert!(!meta.open_world_hint, "{name} reads local data only");
        assert!(meta.input_schema.is_object() && meta.output_schema.is_object());
    }

    let names: Vec<&str> = reg.list().iter().map(|m| m.name).collect();
    let pos = |n: &str| names.iter().position(|x| *x == n).expect("registered");
    assert!(pos("networth_history") < pos("networth_change_get"));
    assert!(pos("networth_change_get") < pos("performance_get"));
    assert!(pos("performance_get") < pos("income_get"));
    assert!(pos("price_refresh") < pos("price_history_import"));
    assert!(pos("price_history_import") < pos("index_get"));
}

// ============================================================================
// performance_get and networth_change_get: hand-checked case
// ============================================================================
//
// Snapshots on D0 = 2026-01-02, D1 = 2026-02-02 and D2 = 2026-03-02 (nothing in between).
// - D0: buy 100 at 10.00 (net 1 000.00); close 10.00 → V0 = 1 000.00
// - D1: close 10.50; buy 100 at 10.50 (net 1 050.00) → V1 = 2 100.00, F1 = 1 050.00
//        r1 = (2 100 − 1 050) ÷ 1 000 − 1 = 0.05
// - D2: close 11.025 → V2 = 2 205.00, r2 = 2 205 ÷ 2 100 − 1 = 0.05
// TWR = 1.05 × 1.05 − 1 = 0.1025 → 10.25 %; result = 2 205 − 1 000 − 1 050 = 155.00.
// Ibovespa 100 000 → 102 000 → 104 000: 4.00 % in the period, difference 6.25 pp.
// MWR: 1 000·(1+i)^(59/365) + 1 050·(1+i)^(28/365) = 2 205 → i ≈ 84.9 % a.a.

const D0: Date = date(2026, 1, 2);
const D1: Date = date(2026, 2, 2);
const D2: Date = date(2026, 3, 2);

async fn seed_two_buys() -> (AppService, i64) {
    let (service, store) = service_on(D2);
    let account_id = seed_ledger_account(&service).await;
    let asset_id = seed_stock(&service, "TEST3").await;
    let buy = EntryType::Buy;
    record_entry(
        &service,
        account_id,
        asset_id,
        (buy, D0, Some("100"), "1000", "0", "1000"),
    )
    .await;
    record_entry(
        &service,
        account_id,
        asset_id,
        (buy, D1, Some("100"), "1050", "0", "1050"),
    )
    .await;
    record_price(&service, asset_id, D0, "10.00").await;
    record_price(&service, asset_id, D1, "10.50").await;
    record_price(&service, asset_id, D2, "11.025").await;
    rebuild(&store, vec![D0, D1, D2]).await;
    add_index(&store, "IBOV", D0, "100000").await;
    add_index(&store, "IBOV", D1, "102000").await;
    add_index(&store, "IBOV", D2, "104000").await;
    (service, account_id)
}

#[tokio::test]
async fn performance_get_chains_daily_snapshots_and_compares_benchmarks() {
    let (service, account_id) = seed_two_buys().await;

    let out = service
        .execute::<PerformanceGet>(
            actor(),
            TokenProfile::Full,
            PerformanceGetInput {
                period: Some(PerformancePeriod::Custom),
                from: Some(D0),
                to: Some(D2),
                benchmarks: Some(vec!["CDI".into(), "IBOV".into()]),
                ..PerformanceGetInput::default()
            },
        )
        .await
        .expect("performance_get");

    assert_eq!(out.effective_from, Some(D0));
    assert_eq!(out.start_value, dec("1000"));
    assert_eq!(out.end_value, dec("2205"));
    assert_eq!(out.net_flows, dec("1050"));
    assert_eq!(out.result, dec("155"));
    assert_eq!(out.twr_pct, Some(dec("10.25")));
    assert_eq!(out.twr_annualized_pct, None, "59 days are not annualized");

    assert_eq!(out.mwr.status, MwrStatus::Ok);
    let annual = out.mwr.annual_pct.expect("annual MWR");
    assert!(annual > dec("84") && annual < dec("86"), "MWR {annual}");

    let ibov = out
        .benchmarks
        .iter()
        .find(|b| b.code == "IBOV")
        .expect("IBOV");
    assert!(ibov.available);
    assert_eq!(ibov.return_pct, Some(dec("4.00")));
    assert_eq!(ibov.difference_pp, Some(dec("6.25")));
    let cdi = out
        .benchmarks
        .iter()
        .find(|b| b.code == "CDI")
        .expect("CDI");
    assert!(!cdi.available, "no CDI series in the store");
    assert_eq!(cdi.difference_pp, None);
    assert_eq!(out.real_return_pct, None, "no IPCA series");

    let warning_codes = codes(&out.warnings);
    assert!(warning_codes.contains(&"benchmark_unavailable"));
    assert!(warning_codes.contains(&"snapshot_gaps"));
    assert!(!warning_codes.contains(&"incomplete_history"));
    assert!(!warning_codes.contains(&"period_truncated"));

    let points: Vec<(Date, String)> = out
        .series
        .iter()
        .map(|p| (p.date, p.portfolio_pct.to_string()))
        .collect();
    assert_eq!(
        points,
        vec![
            (D0, "0.00".to_string()),
            (D1, "5.00".to_string()),
            (D2, "10.25".to_string())
        ]
    );
    assert_eq!(
        out.series[1].benchmarks.get("IBOV").map(String::as_str),
        Some("2.00")
    );
    assert_eq!(
        out.series[2].benchmarks.get("IBOV").map(String::as_str),
        Some("4.00")
    );

    assert_eq!(out.breakdown.by_account.len(), 1);
    assert_eq!(out.breakdown.by_account[0].id, account_id);
    assert_eq!(out.breakdown.by_account[0].twr_pct, Some(dec("10.25")));

    let row = |p: PerformancePeriod| {
        out.periods
            .iter()
            .find(|r| r.period == p)
            .unwrap_or_else(|| panic!("{p:?} row"))
    };
    assert_eq!(
        row(PerformancePeriod::Month).twr_pct,
        Some(dec("5.00")),
        "from D1 to D2"
    );
    assert_eq!(
        row(PerformancePeriod::Inception).twr_pct,
        Some(dec("10.25"))
    );
    assert_eq!(
        row(PerformancePeriod::Ytd).twr_pct,
        None,
        "starts before the first snapshot"
    );

    assert!(out.quality.missing.is_empty());
}

#[tokio::test]
async fn performance_get_default_period_is_truncated_to_the_first_snapshot() {
    let (service, account_id) = seed_two_buys().await;
    let out = service
        .execute::<PerformanceGet>(actor(), TokenProfile::Full, PerformanceGetInput::default())
        .await
        .expect("performance_get 12m");
    assert_eq!(out.from, Some(date(2025, 3, 2)));
    assert_eq!(out.effective_from, Some(D0));
    assert_eq!(out.twr_pct, Some(dec("10.25")));
    assert!(codes(&out.warnings).contains(&"period_truncated"));

    let by_account = service
        .execute::<PerformanceGet>(
            actor(),
            TokenProfile::Full,
            PerformanceGetInput {
                scope: Some(PerformanceScope {
                    kind: PerformanceScopeKind::Account,
                    id: Some(account_id),
                }),
                period: Some(PerformancePeriod::Inception),
                ..PerformanceGetInput::default()
            },
        )
        .await
        .expect("performance_get account");
    assert_eq!(by_account.twr_pct, Some(dec("10.25")));

    let missing_id = service
        .execute::<PerformanceGet>(
            actor(),
            TokenProfile::Full,
            PerformanceGetInput {
                scope: Some(PerformanceScope {
                    kind: PerformanceScopeKind::Class,
                    id: None,
                }),
                ..PerformanceGetInput::default()
            },
        )
        .await
        .expect_err("class scope without id");
    assert_eq!(missing_id.code, AppErrorCode::ValidationFailed);

    let unknown = service
        .execute::<PerformanceGet>(
            actor(),
            TokenProfile::Full,
            PerformanceGetInput {
                benchmarks: Some(vec!["XYZ".into()]),
                ..PerformanceGetInput::default()
            },
        )
        .await
        .expect_err("unknown benchmark");
    assert_eq!(unknown.code, AppErrorCode::ValidationFailed);
}

#[tokio::test]
async fn networth_change_get_decomposes_into_contributions_and_result() {
    let (service, _) = seed_two_buys().await;

    let whole = service
        .execute::<NetworthChangeGet>(
            actor(),
            TokenProfile::Full,
            NetworthChangeGetInput {
                period: Some(ChangePeriod::Custom),
                from: Some(D0),
                to: Some(D2),
                ..NetworthChangeGetInput::default()
            },
        )
        .await
        .expect("networth_change_get");
    assert!(whole.available);
    assert_eq!(whole.start_net_worth, Some(dec("1000")));
    assert_eq!(whole.end_net_worth, Some(dec("2205")));
    assert_eq!(whole.change, Some(dec("1205")));
    assert_eq!(whole.change_pct, Some(dec("120.50")));
    let c = whole.components.expect("components");
    assert_eq!(c.net_contributions, dec("1050"));
    assert_eq!(c.asset_result, dec("155"));
    assert_eq!(c.fx_effect, Decimal::ZERO);
    assert_eq!(c.revaluation, Decimal::ZERO);
    assert_eq!(c.cash_change, Decimal::ZERO);
    assert_eq!(
        c.net_contributions + c.asset_result + c.fx_effect + c.revaluation + c.cash_change,
        dec("1205")
    );
    assert!(codes(&whole.warnings).contains(&"snapshot_gaps"));

    // Month period: the starting snapshot (last day of February) does not exist.
    let month = service
        .execute::<NetworthChangeGet>(
            actor(),
            TokenProfile::Full,
            NetworthChangeGetInput::default(),
        )
        .await
        .expect("networth_change_get month");
    assert_eq!(month.from, date(2026, 2, 28));
    assert!(!month.available);
    assert!(month.components.is_none());
    assert!(month.reason.expect("reason").contains("28/02/2026"));
}

// ============================================================================
// income_get: hand-checked case
// ============================================================================
//
// as_of 2026-03-02, default window [2025-03-03, 2026-03-02]:
// - dividend 2026-02-15: gross 50.00, net 50.00
// - jcp 2026-02-20: gross 20.00, withheld 3.00, net 17.00
// - dividend 2025-03-01 (outside the window): net 10.00
// totals 70.00 / 67.00 / 3.00; average 67 ÷ 12 = 5.583… → 5.58; cost 1 000, value 1 100
// yield on cost 67 ÷ 1 000 = 6.70 %, on value 67 ÷ 1 100 = 6.0909… → 6.09 %.

#[tokio::test]
async fn income_get_sums_window_and_yields() {
    let (service, _store) = service_on(D2);
    let account_id = seed_ledger_account(&service).await;
    let asset_id = seed_stock(&service, "RENDA3").await;
    let specs: [EntrySpec<'_>; 4] = [
        (
            EntryType::Buy,
            date(2025, 1, 2),
            Some("100"),
            "1000",
            "0",
            "1000",
        ),
        (EntryType::Dividend, date(2025, 3, 1), None, "10", "0", "10"),
        (
            EntryType::Dividend,
            date(2026, 2, 15),
            None,
            "50",
            "0",
            "50",
        ),
        (EntryType::Jcp, date(2026, 2, 20), None, "20", "3", "17"),
    ];
    for spec in specs {
        record_entry(&service, account_id, asset_id, spec).await;
    }
    record_price(&service, asset_id, D2, "11.00").await;

    let out = service
        .execute::<IncomeGet>(actor(), TokenProfile::Full, IncomeGetInput::default())
        .await
        .expect("income_get");
    assert_eq!(out.from, date(2025, 3, 3));
    assert_eq!(out.to, D2);
    assert_eq!(out.total_gross, dec("70"));
    assert_eq!(out.total_net, dec("67"));
    assert_eq!(out.total_withheld, dec("3"));
    assert_eq!(out.income_12m, dec("67"));
    assert_eq!(out.monthly_avg_12m, dec("5.58"));
    assert!(
        !out.low_confidence_average,
        "history complete since 2025-01-01 covers the 12 months"
    );
    assert!(out.warnings.is_empty());

    // Every month of the window (2025-03 through 2026-03), zero when empty.
    assert_eq!(out.by_month.len(), 13);
    assert_eq!(out.by_month[0].month, "2025-03");
    assert_eq!(out.by_month[12].month, "2026-03");
    let feb = out
        .by_month
        .iter()
        .find(|m| m.month == "2026-02")
        .expect("february");
    assert_eq!(feb.by_type.len(), 2);
    let empty = out
        .by_month
        .iter()
        .find(|m| m.month == "2025-10")
        .expect("october");
    assert_eq!(empty.gross, dec("0.00"));
    assert!(empty.by_type.is_empty());

    assert_eq!(out.by_asset.len(), 1);
    let row = &out.by_asset[0];
    assert_eq!(row.asset_id, Some(asset_id));
    assert_eq!(row.symbol.as_deref(), Some("RENDA3"));
    assert_eq!(row.cost_brl, Some(dec("1000")));
    assert_eq!(row.value_brl, Some(dec("1100")));
    assert_eq!(row.yield_on_cost_pct, Some(dec("6.70")));
    assert_eq!(row.yield_on_value_pct, Some(dec("6.09")));

    let year_2025 = service
        .execute::<IncomeGet>(
            actor(),
            TokenProfile::Full,
            IncomeGetInput {
                from: Some(date(2025, 1, 1)),
                to: Some(date(2025, 12, 31)),
                ..IncomeGetInput::default()
            },
        )
        .await
        .expect("income_get 2025");
    assert_eq!(year_2025.total_net, dec("10"));
    assert_eq!(
        year_2025.income_12m,
        dec("67"),
        "the 12 months always end at as_of"
    );

    let unknown = service
        .execute::<IncomeGet>(
            actor(),
            TokenProfile::Full,
            IncomeGetInput {
                account_id: Some(9_999),
                ..IncomeGetInput::default()
            },
        )
        .await
        .expect_err("unknown account");
    assert_eq!(unknown.code, AppErrorCode::NotFound);
}

// ============================================================================
// price_history_import
// ============================================================================

/// Market port that returns a fixed parsed file (the parser itself is tested in pfip-market).
struct FakeHistory {
    file: PriceHistoryFile,
}

#[async_trait]
impl MarketRefreshPort for FakeHistory {
    async fn refresh(
        &self,
        _request: &MarketRefreshRequest,
    ) -> Result<MarketRefreshBatch, AppError> {
        Ok(MarketRefreshBatch::default())
    }

    fn read_price_history(
        &self,
        _content: &[u8],
        _symbols: &BTreeSet<String>,
    ) -> Result<PriceHistoryFile, AppError> {
        // Returns codes outside the catalog too, so the capability's own filter is exercised.
        Ok(self.file.clone())
    }
}

fn quote(symbol: &str, d: Date, close: &str) -> PriceHistoryQuote {
    PriceHistoryQuote {
        symbol: symbol.into(),
        date: d,
        close: dec(close),
    }
}

fn temp_file(tag: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("pfip-phase4-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("COTAHIST.A2025.TXT");
    std::fs::write(&path, b"synthetic content: the fake port does not parse it").expect("write");
    (dir, path)
}

#[tokio::test]
async fn price_history_import_saves_missing_quotes_rebuilds_snapshots_and_undoes() {
    let as_of = date(2025, 1, 10);
    let store = Arc::new(InMemoryStore::new());
    let market = Arc::new(FakeHistory {
        file: PriceHistoryFile {
            year: 2025,
            records_read: 4,
            quotes: vec![
                quote("TEST3", date(2025, 1, 2), "10.00"),
                quote("TEST3", date(2025, 1, 3), "10.50"),
                quote("TEST3", date(2025, 1, 6), "11.00"),
                quote("OUTRO3", date(2025, 1, 2), "5.00"),
            ],
        },
    });
    let service = AppService::new(store.clone(), Arc::new(FixedClock::from_date(as_of)))
        .with_market_refresh(market);
    let account_id = seed_ledger_account(&service).await;
    let asset_id = seed_stock(&service, "TEST3").await;
    record_entry(
        &service,
        account_id,
        asset_id,
        (
            EntryType::Buy,
            date(2025, 1, 2),
            Some("100"),
            "1000",
            "0",
            "1000",
        ),
    )
    .await;
    // A manual quote already on 2025-01-03 is kept.
    record_price(&service, asset_id, date(2025, 1, 3), "10.20").await;
    rebuild(&store, vec![as_of]).await;

    let (dir, path) = temp_file("import");
    let input = |dry_run: bool| PriceHistoryImportInput {
        path: path.to_string_lossy().into_owned(),
        dry_run,
        reason: Some("Histórico de cotações".into()),
        idempotency_key: None,
    };

    let preview = service
        .execute::<PriceHistoryImport>(actor(), TokenProfile::Full, input(true))
        .await
        .expect("dry run");
    assert!(preview.dry_run);
    assert_eq!(preview.audit_id, None);
    assert_eq!(preview.prices_saved, 2);
    assert_eq!(preview.snapshots_rebuilt.days, 9);
    let none_yet = store
        .with_read(move |r| r.get_price(asset_id, date(2025, 1, 2)))
        .await
        .expect("read");
    assert!(none_yet.is_none(), "dry_run writes nothing");

    let out = service
        .execute::<PriceHistoryImport>(actor(), TokenProfile::Full, input(false))
        .await
        .expect("import");
    assert_eq!(out.file_name, "COTAHIST.A2025.TXT");
    assert_eq!(out.sha256.len(), 64);
    assert_eq!(out.year, 2025);
    assert_eq!(out.records_read, 4);
    assert_eq!(out.quotes_matched, 3);
    assert_eq!(out.prices_saved, 2);
    assert_eq!(out.skipped_existing, 1);
    assert_eq!(out.assets.len(), 1);
    assert_eq!(out.assets[0].symbol, "TEST3");
    assert_eq!(out.assets[0].first_date, date(2025, 1, 2));
    assert_eq!(out.assets[0].last_date, date(2025, 1, 6));
    assert_eq!(out.assets[0].prices, 2);
    assert_eq!(out.snapshots_rebuilt.from, Some(date(2025, 1, 2)));
    assert_eq!(out.snapshots_rebuilt.to, Some(as_of));
    assert_eq!(out.snapshots_rebuilt.days, 9);
    let audit_id = out.audit_id.expect("audited");

    let (saved, manual, snapshots) = store
        .with_read(move |r| {
            Ok((
                r.get_price(asset_id, date(2025, 1, 2))?,
                r.get_price(asset_id, date(2025, 1, 3))?,
                r.list_portfolio_snapshots(&SnapshotFilter::default())?
                    .len(),
            ))
        })
        .await
        .expect("read");
    let saved = saved.expect("imported quote");
    assert_eq!(saved.source, "b3_cotahist");
    assert_eq!(saved.close, dec("10"));
    assert_eq!(manual.expect("manual").source, "manual");
    assert_eq!(snapshots, 9);

    // The imported history feeds performance: 10.00 → 10.20 (manual) → 11.00 = +10 %.
    let perf = service
        .execute::<PerformanceGet>(
            actor(),
            TokenProfile::Full,
            PerformanceGetInput {
                period: Some(PerformancePeriod::Custom),
                from: Some(date(2025, 1, 2)),
                to: Some(date(2025, 1, 6)),
                benchmarks: Some(vec!["CDI".into()]),
                ..PerformanceGetInput::default()
            },
        )
        .await
        .expect("performance over imported history");
    assert_eq!(perf.twr_pct, Some(dec("10.00")));

    // Importing the same file again saves nothing.
    let again = service
        .execute::<PriceHistoryImport>(actor(), TokenProfile::Full, input(false))
        .await
        .expect("import again");
    assert_eq!(again.prices_saved, 0);
    assert_eq!(again.skipped_existing, 3);

    service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            AuditUndoInput {
                audit_id,
                confirm: true,
                reason: Some("Desfazer importação".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("undo import");
    let (gone, kept) = store
        .with_read(move |r| {
            Ok((
                r.get_price(asset_id, date(2025, 1, 6))?,
                r.get_price(asset_id, date(2025, 1, 3))?,
            ))
        })
        .await
        .expect("read");
    assert!(gone.is_none(), "imported quote removed");
    assert_eq!(kept.expect("manual kept").close, dec("10.2"));

    let not_found = service
        .execute::<PriceHistoryImport>(
            actor(),
            TokenProfile::Full,
            PriceHistoryImportInput {
                path: dir.join("nao-existe.zip").to_string_lossy().into_owned(),
                ..PriceHistoryImportInput::default()
            },
        )
        .await
        .expect_err("missing file");
    assert_eq!(not_found.code, AppErrorCode::NotFound);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn price_history_import_is_not_supported_without_the_reader() {
    let (service, _store) = service_on(date(2025, 1, 10));
    let (dir, path) = temp_file("noop");
    let err = service
        .execute::<PriceHistoryImport>(
            actor(),
            TokenProfile::Full,
            PriceHistoryImportInput {
                path: path.to_string_lossy().into_owned(),
                ..PriceHistoryImportInput::default()
            },
        )
        .await
        .expect_err("noop port");
    assert_eq!(err.code, AppErrorCode::NotSupported);
    let _ = std::fs::remove_dir_all(&dir);
}
