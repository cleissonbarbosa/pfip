//! Phase 7: the refusals of the tax capabilities and the paths the main suite leaves out
//! (`docs/roadmap/especificacoes/fase-7-impostos.md`, sections 2.6, 2.10, 2.12 and 3.2).
//!
//! Fixture, today 2026-04-10, all values hand-checked:
//! - 1000 ABCD3 bought at 20.00 on 2026-01-12 and sold at 25.00 on 2026-03-10, with 1.25
//!   withheld: sales of 25,000.00 above the 20,000.00 limit, gain 5,000.00, tax 15% = 750.00,
//!   DARF 6015 of 748.75 due on 2026-04-30;
//! - 500 ABCD3 bought at 40.00 on 2026-04-01, the position the estimates sell.

use std::str::FromStr;
use std::sync::Arc;

use jiff::civil::{Date, date};
use pfip_app::capabilities::account::{AccountUpsert, AccountUpsertInput};
use pfip_app::capabilities::asset::{AssetUpsert, AssetUpsertInput};
use pfip_app::capabilities::audit::{AuditUndo, AuditUndoInput};
use pfip_app::capabilities::entry::{EntryRecord, EntryRecordInput};
use pfip_app::capabilities::institution::{InstitutionUpsert, InstitutionUpsertInput};
use pfip_app::capabilities::tax::{
    TaxCarryforwardSet, TaxCarryforwardSetInput, TaxDarfList, TaxDarfListInput, TaxEstimate,
    TaxEstimateInput, TaxMonthGet, TaxMonthGetInput, TaxPaymentRecordCap, TaxPaymentRecordInput,
    TaxRulesGet, TaxRulesGetInput, TaxYearGet, TaxYearGetInput,
};
use pfip_app::{
    Actor, AppError, AppErrorCode, AppService, FixedClock, InMemoryStore, Store, StoreExt,
    TokenProfile, UpsertHoliday,
};
use pfip_domain::{
    AccountKind, AssetKind, Currency, EntrySource, EntryType, InstitutionKind, Jurisdiction,
    NewLedgerEntry, TrackingMode, br_national_holidays,
};
use pfip_tax::{DarfStatus, TaxCategory};
use rust_decimal::Decimal;
use serde_json::json;

const TODAY: Date = date(2026, 4, 10);

fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).expect("decimal")
}

fn actor() -> Actor {
    Actor::token("claude-phase7-refusals")
}

struct Fixture {
    service: Arc<AppService>,
    account_id: i64,
    stock_id: i64,
    unheld_id: i64,
}

async fn fixture() -> Fixture {
    let store = Arc::new(InMemoryStore::new());
    store
        .with_write(false, |tx| {
            for year in 2024_i16..=2027_i16 {
                for h in br_national_holidays(year) {
                    tx.upsert_holiday(&UpsertHoliday {
                        calendar: h.calendar,
                        date: h.date,
                        name: h.name,
                    })?;
                }
            }
            Ok(())
        })
        .await
        .expect("holidays");
    let clock = Arc::new(FixedClock::new(
        format!("{TODAY}T15:00:00Z").parse().expect("timestamp"),
    ));
    let service = Arc::new(AppService::new(store as Arc<dyn Store>, clock));

    let institution_id = service
        .execute::<InstitutionUpsert>(
            actor(),
            TokenProfile::Full,
            InstitutionUpsertInput {
                id: None,
                name: "Corretora Ficticia".into(),
                kind: InstitutionKind::Broker,
                country: "BR".into(),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("institution")
        .institution
        .id;
    let account_id = service
        .execute::<AccountUpsert>(
            actor(),
            TokenProfile::Full,
            AccountUpsertInput {
                id: None,
                institution_id,
                name: "Bolsa".into(),
                kind: AccountKind::Brokerage,
                tracking_mode: TrackingMode::Ledger,
                jurisdiction: Jurisdiction::Br,
                currency: Currency::brl(),
                status: None,
                history_complete_since: Some(date(2024, 1, 1)),
                external_refs: Some(json!({})),
                notes: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("account")
        .account
        .id;
    let asset = |symbol: &'static str| AssetUpsertInput {
        id: None,
        kind: AssetKind::StockBr,
        symbol: Some(symbol.into()),
        name: format!("Empresa {symbol}"),
        currency: Currency::brl(),
        identifiers: Some(json!({})),
        terms: Some(json!({})),
        risk: None,
        reserved: Some(false),
        price_source: None,
        status: None,
        dry_run: false,
        idempotency_key: None,
    };
    let stock_id = service
        .execute::<AssetUpsert>(actor(), TokenProfile::Full, asset("ABCD3"))
        .await
        .expect("asset")
        .asset
        .id;
    let unheld_id = service
        .execute::<AssetUpsert>(actor(), TokenProfile::Full, asset("WXYZ3"))
        .await
        .expect("asset")
        .asset
        .id;

    let trade =
        |day: Date, entry_type: EntryType, qty: &str, price: &str, withheld: Option<&str>| {
            let gross = dec(qty) * dec(price);
            let withheld = withheld.map(dec);
            NewLedgerEntry {
                account_id,
                date: day,
                settlement_date: Some(day),
                entry_type,
                asset_id: Some(stock_id),
                quantity: Some(dec(qty)),
                unit_price: Some(dec(price)),
                gross_amount: Some(gross),
                fees: Some(Decimal::ZERO),
                tax_withheld: withheld,
                net_amount: gross - withheld.unwrap_or(Decimal::ZERO),
                fx_rate: None,
                currency: Currency::brl(),
                counterpart_account_id: None,
                related_entry_id: None,
                external_id: None,
                source: EntrySource::Manual,
                notes: None,
            }
        };
    service
        .execute::<EntryRecord>(
            actor(),
            TokenProfile::Full,
            EntryRecordInput {
                entries: vec![
                    trade(date(2026, 1, 12), EntryType::Buy, "1000", "20.00", None),
                    trade(
                        date(2026, 3, 10),
                        EntryType::Sell,
                        "1000",
                        "25.00",
                        Some("1.25"),
                    ),
                    trade(date(2026, 4, 1), EntryType::Buy, "500", "40.00", None),
                ],
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("entries");

    Fixture {
        service,
        account_id,
        stock_id,
        unheld_id,
    }
}

fn payment(period: &str, code: &str, amount: &str, paid_on: Date) -> TaxPaymentRecordInput {
    TaxPaymentRecordInput {
        period: period.into(),
        revenue_code: code.into(),
        amount: dec(amount),
        paid_on,
        fine: None,
        interest: None,
        document_id: None,
        notes: None,
        dry_run: false,
        idempotency_key: None,
    }
}

fn carryforward(category: TaxCategory, period: &str, loss: &str) -> TaxCarryforwardSetInput {
    TaxCarryforwardSetInput {
        category,
        period: period.into(),
        loss: dec(loss),
        notes: None,
        dry_run: false,
        idempotency_key: None,
    }
}

fn estimate(asset_id: i64) -> TaxEstimateInput {
    TaxEstimateInput {
        asset_id,
        account_id: None,
        quantity: Some(dec("100")),
        amount: None,
        unit_price: Some(dec("44.00")),
        date: None,
    }
}

fn undo(audit_id: i64) -> AuditUndoInput {
    AuditUndoInput {
        audit_id,
        confirm: true,
        reason: Some("Teste de desfazer".into()),
        dry_run: false,
        idempotency_key: None,
    }
}

async fn march_due(service: &AppService) -> Decimal {
    service
        .execute::<TaxMonthGet>(
            actor(),
            TokenProfile::ReadOnly,
            TaxMonthGetInput {
                month: "2026-03".into(),
            },
        )
        .await
        .expect("march")
        .exchange_tax_due_brl
}

fn assert_code(result: Result<impl std::fmt::Debug, AppError>, code: AppErrorCode, case: &str) {
    let err = result.expect_err(case);
    assert_eq!(err.code, code, "{case}: {}", err.message);
}

#[tokio::test]
async fn payment_dry_run_records_nothing_and_bad_inputs_are_refused() {
    let f = fixture().await;
    assert_eq!(march_due(&f.service).await, dec("748.75"));

    let mut dry = payment("2026-03", "6015", "748.75", date(2026, 4, 9));
    dry.dry_run = true;
    let simulated = f
        .service
        .execute::<TaxPaymentRecordCap>(actor(), TokenProfile::Full, dry)
        .await
        .expect("dry run");
    assert!(simulated.dry_run);
    assert_eq!(simulated.audit_id, None);
    let darfs = f
        .service
        .execute::<TaxDarfList>(actor(), TokenProfile::ReadOnly, TaxDarfListInput::default())
        .await
        .expect("darfs");
    assert_eq!(darfs.items.len(), 1);
    assert_eq!(darfs.items[0].status, DarfStatus::Due);
    assert!(
        darfs.items[0].payments.is_empty(),
        "a dry run writes no payment"
    );

    let refusals = [
        (
            payment("2026-3", "6015", "748.75", TODAY),
            AppErrorCode::ValidationFailed,
            "month format",
        ),
        (
            payment("2023-12", "6015", "748.75", TODAY),
            AppErrorCode::RulesUnavailable,
            "before 2024",
        ),
        (
            payment("2026-05", "6015", "748.75", TODAY),
            AppErrorCode::ValidationFailed,
            "future month",
        ),
        (
            TaxPaymentRecordInput {
                fine: Some(dec("-0.01")),
                ..payment("2026-03", "6015", "748.75", TODAY)
            },
            AppErrorCode::ValidationFailed,
            "negative fine",
        ),
        (
            TaxPaymentRecordInput {
                interest: Some(dec("-1")),
                ..payment("2026-03", "6015", "748.75", TODAY)
            },
            AppErrorCode::ValidationFailed,
            "negative interest",
        ),
        (
            TaxPaymentRecordInput {
                document_id: Some(999),
                ..payment("2026-03", "6015", "748.75", TODAY)
            },
            AppErrorCode::NotFound,
            "unknown document",
        ),
    ];
    for (input, code, case) in refusals {
        assert_code(
            f.service
                .execute::<TaxPaymentRecordCap>(actor(), TokenProfile::Full, input)
                .await,
            code,
            case,
        );
    }
}

#[tokio::test]
async fn a_payment_undone_twice_is_refused() {
    let f = fixture().await;
    let paid = f
        .service
        .execute::<TaxPaymentRecordCap>(
            actor(),
            TokenProfile::Full,
            payment("2026-03", "6015", "748.75", date(2026, 4, 9)),
        )
        .await
        .expect("payment");
    assert_eq!(paid.darf.expect("darf").status, DarfStatus::Paid);
    let audit_id = paid.audit_id.expect("audited");

    f.service
        .execute::<AuditUndo>(actor(), TokenProfile::Full, undo(audit_id))
        .await
        .expect("first undo");
    assert_code(
        f.service
            .execute::<AuditUndo>(actor(), TokenProfile::Full, undo(audit_id))
            .await,
        AppErrorCode::Conflict,
        "second undo",
    );
}

#[tokio::test]
async fn carryforward_refusals_by_category_period_and_loss() {
    let f = fixture().await;
    let refusals = [
        (
            carryforward(TaxCategory::Crypto, "2026-01", "100"),
            AppErrorCode::ValidationFailed,
            "crypto has no balance",
        ),
        (
            carryforward(TaxCategory::Foreign, "2025-03", "100"),
            AppErrorCode::ValidationFailed,
            "foreign takes a year",
        ),
        (
            carryforward(TaxCategory::Foreign, "2023", "100"),
            AppErrorCode::RulesUnavailable,
            "foreign before 2024",
        ),
        (
            carryforward(TaxCategory::Foreign, "2027", "100"),
            AppErrorCode::ValidationFailed,
            "future year",
        ),
        (
            carryforward(TaxCategory::ExchangeCommon, "março", "100"),
            AppErrorCode::ValidationFailed,
            "month format",
        ),
        (
            carryforward(TaxCategory::ExchangeCommon, "2023-12", "100"),
            AppErrorCode::RulesUnavailable,
            "before 2024",
        ),
        (
            carryforward(TaxCategory::ExchangeCommon, "2026-05", "100"),
            AppErrorCode::ValidationFailed,
            "future month",
        ),
        (
            carryforward(TaxCategory::ExchangeCommon, "2026-01", "-1"),
            AppErrorCode::ValidationFailed,
            "negative loss",
        ),
    ];
    for (input, code, case) in refusals {
        assert_code(
            f.service
                .execute::<TaxCarryforwardSet>(actor(), TokenProfile::Full, input)
                .await,
            code,
            case,
        );
    }

    // A foreign balance by year is accepted.
    let foreign = f
        .service
        .execute::<TaxCarryforwardSet>(
            actor(),
            TokenProfile::Full,
            carryforward(TaxCategory::Foreign, "2025", "300.00"),
        )
        .await
        .expect("foreign balance");
    assert_eq!(foreign.carryforward.period, "2025");
}

#[tokio::test]
async fn a_replaced_carryforward_cannot_be_undone_and_undoing_the_new_one_restores_it() {
    let f = fixture().await;
    let set = |loss: &'static str| {
        let service = Arc::clone(&f.service);
        async move {
            service
                .execute::<TaxCarryforwardSet>(
                    actor(),
                    TokenProfile::Full,
                    carryforward(TaxCategory::ExchangeCommon, "2026-01", loss),
                )
                .await
                .expect("carryforward")
        }
    };

    // 100.00 of loss: base 4,900.00, tax 735.00, due 733.75.
    let first = set("100.00").await;
    assert_eq!(march_due(&f.service).await, dec("733.75"));
    // 200.00 replaces it: base 4,800.00, tax 720.00, due 718.75.
    let second = set("200.00").await;
    assert_eq!(second.replaced.expect("replaced").id, first.carryforward.id);
    assert_eq!(march_due(&f.service).await, dec("718.75"));

    assert_code(
        f.service
            .execute::<AuditUndo>(
                actor(),
                TokenProfile::Full,
                undo(first.audit_id.expect("audited")),
            )
            .await,
        AppErrorCode::Conflict,
        "undo of a replaced balance",
    );

    f.service
        .execute::<AuditUndo>(
            actor(),
            TokenProfile::Full,
            undo(second.audit_id.expect("audited")),
        )
        .await
        .expect("undo the new balance");
    assert_eq!(
        march_due(&f.service).await,
        dec("733.75"),
        "the old balance is back"
    );
}

#[tokio::test]
async fn estimate_refusals_and_a_sale_by_amount() {
    let f = fixture().await;

    // 4,400.00 at 44.00 is 100 shares; gain 100 × 4.00 = 400.00, exempt: April sales stay
    // under the 20,000.00 limit.
    let by_amount = f
        .service
        .execute::<TaxEstimate>(
            actor(),
            TokenProfile::ReadOnly,
            TaxEstimateInput {
                quantity: None,
                amount: Some(dec("4400.00")),
                ..estimate(f.stock_id)
            },
        )
        .await
        .expect("estimate by amount");
    assert!(by_amount.estimate);
    assert_eq!(by_amount.price_source, "input");
    assert_eq!(by_amount.result.quantity, dec("100"));
    assert_eq!(by_amount.result.gain_brl, dec("400.00"));
    assert_eq!(by_amount.result.tax_brl, Decimal::ZERO);

    let refusals = [
        (
            TaxEstimateInput {
                date: Some(date(2026, 4, 9)),
                ..estimate(f.stock_id)
            },
            AppErrorCode::ValidationFailed,
            "date in the past",
        ),
        (
            TaxEstimateInput {
                date: Some(date(2027, 4, 12)),
                ..estimate(f.stock_id)
            },
            AppErrorCode::ValidationFailed,
            "more than a year ahead",
        ),
        (estimate(9999), AppErrorCode::NotFound, "unknown asset"),
        (
            TaxEstimateInput {
                account_id: Some(9999),
                ..estimate(f.stock_id)
            },
            AppErrorCode::NotFound,
            "unknown account",
        ),
        (
            estimate(f.unheld_id),
            AppErrorCode::InsufficientPosition,
            "no position",
        ),
        (
            TaxEstimateInput {
                unit_price: Some(Decimal::ZERO),
                ..estimate(f.stock_id)
            },
            AppErrorCode::ValidationFailed,
            "zero price",
        ),
        (
            TaxEstimateInput {
                quantity: None,
                ..estimate(f.stock_id)
            },
            AppErrorCode::ValidationFailed,
            "neither quantity nor amount",
        ),
        (
            TaxEstimateInput {
                amount: Some(dec("100")),
                ..estimate(f.stock_id)
            },
            AppErrorCode::ValidationFailed,
            "both quantity and amount",
        ),
        (
            TaxEstimateInput {
                quantity: Some(dec("-1")),
                ..estimate(f.stock_id)
            },
            AppErrorCode::ValidationFailed,
            "negative quantity",
        ),
        (
            TaxEstimateInput {
                account_id: Some(f.account_id),
                quantity: Some(dec("501")),
                ..estimate(f.stock_id)
            },
            AppErrorCode::InsufficientPosition,
            "more than the position",
        ),
    ];
    for (input, code, case) in refusals {
        assert_code(
            f.service
                .execute::<TaxEstimate>(actor(), TokenProfile::ReadOnly, input)
                .await,
            code,
            case,
        );
    }
}

#[tokio::test]
async fn rules_month_and_year_refusals() {
    let f = fixture().await;

    let rules_2025 = f
        .service
        .execute::<TaxRulesGet>(
            actor(),
            TokenProfile::ReadOnly,
            TaxRulesGetInput {
                date: Some(date(2025, 6, 1)),
            },
        )
        .await
        .expect("rules of 2025");
    assert_eq!(rules_2025.rule_set.id, "br-2024-01");
    assert!(!rules_2025.rules_not_reverified);
    let rules_2027 = f
        .service
        .execute::<TaxRulesGet>(
            actor(),
            TokenProfile::ReadOnly,
            TaxRulesGetInput {
                date: Some(date(2027, 2, 1)),
            },
        )
        .await
        .expect("rules of 2027");
    assert_eq!(rules_2027.rule_set.id, "br-2026-07");
    assert!(rules_2027.rules_not_reverified, "2027 was not verified");
    assert_code(
        f.service
            .execute::<TaxRulesGet>(
                actor(),
                TokenProfile::ReadOnly,
                TaxRulesGetInput {
                    date: Some(date(2023, 12, 31)),
                },
            )
            .await,
        AppErrorCode::RulesUnavailable,
        "rules before 2024",
    );

    assert_code(
        f.service
            .execute::<TaxMonthGet>(
                actor(),
                TokenProfile::ReadOnly,
                TaxMonthGetInput {
                    month: "2026-13".into(),
                },
            )
            .await,
        AppErrorCode::ValidationFailed,
        "month 13",
    );
    for (year, code) in [
        (2023, AppErrorCode::RulesUnavailable),
        (2027, AppErrorCode::ValidationFailed),
    ] {
        assert_code(
            f.service
                .execute::<TaxYearGet>(actor(), TokenProfile::ReadOnly, TaxYearGetInput { year })
                .await,
            code,
            "year out of range",
        );
    }
}
