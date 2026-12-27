use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use jiff::civil::date;
use pfip_domain::Currency;
use pfip_market::clients::{
    BcbClient, BrapiClient, BrasilApiHolidaysClient, CoinGeckoClient, CvmClient, TesouroClient,
    TwelveDataClient,
};
use pfip_market::error::MarketError;
use pfip_market::parsers::{
    normalize_cnpj, parse_bcb_ptax, parse_bcb_sgs, parse_br_date, parse_br_decimal,
    parse_brapi_quote, parse_brasilapi_holidays, parse_coingecko_market_chart,
    parse_coingecko_simple_price, parse_cvm_csv, parse_cvm_zip, parse_tesouro_csv,
    parse_tesouro_prices, parse_twelvedata_timeseries,
};
use pfip_market::provider::{
    BudgetTracker, InMemorySecrets, MarketClient, MarketDataPort, MarketProviderConfig,
    RefreshBatchRequest, SECRET_BRAPI_TOKEN, SECRET_COINGECKO_API_KEY, SECRET_TWELVEDATA_API_KEY,
};
use pfip_market::types::{
    BudgetPolicy, BudgetStatus, MarketSource, QuotedFxRate, QuotedIndexValue, QuotedPrice,
    index_code_for_sgs, is_price_suspect,
};
use rust_decimal::Decimal;
use tokio::net::TcpListener;

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/market")
        .join(name)
}

fn read_fixture(name: &str) -> String {
    std::fs::read_to_string(fixture_path(name))
        .unwrap_or_else(|e| panic!("failed to read fixture {name}: {e}"))
}

fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).expect("valid decimal literal")
}

fn zip_single_file(filename: &str, content: &[u8]) -> Vec<u8> {
    let cursor = std::io::Cursor::new(Vec::new());
    let mut writer = zip::ZipWriter::new(cursor);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    writer.start_file(filename, options).expect("start zip");
    writer.write_all(content).expect("write zip");
    writer.finish().expect("finish zip").into_inner()
}

// ============================================================================
// Pure parser & helper unit tests
// ============================================================================

#[test]
fn parse_br_decimal_valid_and_invalid() {
    assert_eq!(parse_br_decimal("15.432,89").unwrap(), dec("15432.89"));
    assert_eq!(parse_br_decimal("6,12").unwrap(), dec("6.12"));
    assert_eq!(parse_br_decimal("-1.234,56").unwrap(), dec("-1234.56"));
    assert_eq!(parse_br_decimal("0,00").unwrap(), dec("0.00"));
    assert_eq!(parse_br_decimal("1.000").unwrap(), dec("1000"));
    assert_eq!(parse_br_decimal("  781,02 ").unwrap(), dec("781.02"));

    assert!(matches!(
        parse_br_decimal(""),
        Err(MarketError::Parse { .. })
    ));
    assert!(matches!(
        parse_br_decimal("abc"),
        Err(MarketError::Parse { .. })
    ));
    assert!(matches!(
        parse_br_decimal("15.43,89"),
        Err(MarketError::Parse { .. })
    ));
    assert!(matches!(
        parse_br_decimal("1,2,3"),
        Err(MarketError::Parse { .. })
    ));
}

#[test]
fn parse_br_date_valid_and_invalid() {
    assert_eq!(parse_br_date("04/12/2026").unwrap(), date(2026, 12, 4));
    assert_eq!(parse_br_date("01/01/2026").unwrap(), date(2026, 1, 1));
    assert_eq!(parse_br_date(" 15/05/2035 ").unwrap(), date(2035, 5, 15));

    assert!(matches!(
        parse_br_date("2026-12-04"),
        Err(MarketError::Parse { .. })
    ));
    assert!(matches!(
        parse_br_date("31/02/2026"),
        Err(MarketError::Parse { .. })
    ));
    assert!(matches!(
        parse_br_date("04/13/2026"),
        Err(MarketError::Parse { .. })
    ));
    assert!(matches!(
        parse_br_date("invalid"),
        Err(MarketError::Parse { .. })
    ));
}

#[test]
fn is_price_suspect_flags_large_jumps_and_non_positive_prices() {
    // Non-positive prices are always suspect, even without previous close.
    assert!(is_price_suspect(None, dec("0")));
    assert!(is_price_suspect(None, dec("-1.50")));
    assert!(!is_price_suspect(None, dec("10.00")));

    // Boundary: exact 50% move is NOT strictly > 50%.
    assert!(!is_price_suspect(Some(dec("100.00")), dec("150.00")));
    assert!(!is_price_suspect(Some(dec("100.00")), dec("50.00")));

    // Strictly > 50% move up or down IS suspect.
    assert!(is_price_suspect(Some(dec("100.00")), dec("150.01")));
    assert!(is_price_suspect(Some(dec("100.00")), dec("49.99")));

    // Normal moves are not suspect.
    assert!(!is_price_suspect(Some(dec("100.00")), dec("112.50")));
    assert!(!is_price_suspect(Some(dec("18.10")), dec("18.45")));

    // Non-positive with previous close or non-positive previous close.
    assert!(is_price_suspect(Some(dec("100.00")), dec("0")));
    assert!(is_price_suspect(Some(dec("100.00")), dec("-5")));
    assert!(is_price_suspect(Some(dec("0")), dec("10.00")));
}

#[test]
fn parse_bcb_sgs_fixture_and_invalid_rows() {
    let raw = read_fixture("bcb_sgs_cdi.json");
    let rows = parse_bcb_sgs(&raw, 12).expect("parse bcb sgs cdi");
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].index_code, "CDI");
    assert_eq!(rows[0].date, date(2026, 12, 2));
    // SGS publishes percent ("0.043739" = 0.043739% a day); the platform
    // stores the decimal fraction, which the calculations compound as 1 + value.
    assert_eq!(rows[0].value, dec("0.00043739"));
    assert_eq!(rows[0].source, MarketSource::BcbSgs);
    assert_eq!(rows[2].date, date(2026, 12, 4));
    assert_eq!(rows[2].value, dec("0.00043739"));

    // Monthly IPCA of 0,56% and the annual Selic target of 15% become fractions too.
    let ipca = parse_bcb_sgs(r#"[{"data":"01/11/2026","valor":"0.56"}]"#, 433).expect("ipca");
    assert_eq!(ipca[0].index_code, "IPCA");
    assert_eq!(ipca[0].value, dec("0.0056"));
    let meta = parse_bcb_sgs(r#"[{"data":"04/12/2026","valor":"15.00"}]"#, 432).expect("meta");
    assert_eq!(meta[0].index_code, "SELIC_META");
    assert_eq!(meta[0].value, dec("0.15"));

    // Invalid row should fail cleanly with MarketError::Parse.
    let bad = r#"[{"data":"99/99/2026","valor":"0.04"}]"#;
    assert!(matches!(
        parse_bcb_sgs(bad, 12),
        Err(MarketError::Parse { .. })
    ));

    let bad_val = r#"[{"data":"04/12/2026","valor":"not-a-number"}]"#;
    assert!(matches!(
        parse_bcb_sgs(bad_val, 12),
        Err(MarketError::Parse { .. })
    ));
}

#[test]
fn parse_bcb_ptax_fixture_and_intraday_dedup() {
    let raw = read_fixture("bcb_ptax_usd.json");
    let rows = parse_bcb_ptax(&raw, Currency::usd()).expect("parse bcb ptax");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].date, date(2026, 12, 3));
    assert_eq!(rows[0].buy, dec("5.3980"));
    assert_eq!(rows[0].sell, dec("5.3986"));
    assert_eq!(rows[1].date, date(2026, 12, 4));
    assert_eq!(rows[1].buy, dec("5.4120"));
    assert_eq!(rows[1].sell, dec("5.4126"));
    assert_eq!(rows[1].currency, Currency::usd());
    assert_eq!(rows[1].source, MarketSource::BcbPtax);

    // Same day with two timestamps: latest timestamp wins.
    let dup = r#"{
        "value": [
            {"cotacaoCompra": 5.4000, "cotacaoVenda": 5.4010, "dataHoraCotacao": "2026-12-04 10:00:00.000"},
            {"cotacaoCompra": 5.4120, "cotacaoVenda": 5.4126, "dataHoraCotacao": "2026-12-04 13:05:12.345"}
        ]
    }"#;
    let deduped = parse_bcb_ptax(dup, Currency::usd()).expect("parse dedup ptax");
    assert_eq!(deduped.len(), 1);
    assert_eq!(deduped[0].sell, dec("5.4126"));
}

#[test]
fn parse_tesouro_direto_fixture_and_filtering() {
    let raw = read_fixture("tesouro_direto.csv");
    let all = parse_tesouro_csv(&raw, None).expect("parse all tesouro");
    assert_eq!(all.len(), 7);

    let filter = vec!["Tesouro Selic 2029".to_string()];
    let filtered = parse_tesouro_csv(&raw, Some(&filter)).expect("parse filtered tesouro");
    assert_eq!(filtered.len(), 2);
    assert_eq!(filtered[1].base_date, date(2026, 12, 4));
    assert_eq!(filtered[1].maturity_date, date(2029, 3, 1));
    assert_eq!(filtered[1].pu_sell, dec("15432.89"));
    assert_eq!(filtered[1].pu_buy, dec("15436.20"));
    assert_eq!(filtered[1].rate_sell, dec("0.13"));

    let quoted = filtered[1].to_quoted_price();
    assert_eq!(quoted.symbol, "Tesouro Selic 2029");
    assert_eq!(quoted.close, dec("15432.89"));
    assert_eq!(quoted.currency, Currency::brl());
    assert_eq!(quoted.source, MarketSource::TesouroTransparente);

    // UTF-8 BOM prefix is tolerated.
    let with_bom = format!("\u{feff}{raw}");
    assert_eq!(parse_tesouro_csv(&with_bom, None).unwrap().len(), 7);

    // Invalid decimal row returns Parse error.
    let invalid = "Tipo Titulo;Data Vencimento;Data Base;Taxa Compra Manha;Taxa Venda Manha;PU Compra Manha;PU Venda Manha;PU Base Manha\nTesouro Selic;01/03/2029;04/12/2026;0,12;0,13;BAD;15.432,89;15.432,89\n";
    assert!(matches!(
        parse_tesouro_csv(invalid, None),
        Err(MarketError::Parse { .. })
    ));
}

#[test]
fn parse_cvm_v4_csv_and_zip_and_legacy_fallback() {
    assert_eq!(normalize_cnpj("11.111.111/0001-11"), "11111111000111");

    // RCVM 175 v4.0 CSV
    let v4_csv = read_fixture("cvm_inf_diario_v4.csv");
    let cnpj_filter = vec!["11111111000111".to_string()];
    let parsed_csv = parse_cvm_csv(&v4_csv, Some(&cnpj_filter)).expect("parse cvm v4 csv");
    assert_eq!(parsed_csv.len(), 2);
    assert_eq!(parsed_csv[0].date, date(2026, 12, 3));
    assert_eq!(parsed_csv[0].close, dec("14.51234560"));
    assert_eq!(parsed_csv[1].date, date(2026, 12, 4));
    assert_eq!(parsed_csv[1].close, dec("14.52839120"));
    assert_eq!(parsed_csv[1].symbol, "11.111.111/0001-11");
    assert_eq!(parsed_csv[1].source, MarketSource::Cvm);

    // Same v4 CSV packed inside ZIP archive
    let zip_bytes = zip_single_file("inf_diario_fi_202612.csv", v4_csv.as_bytes());
    let parsed_zip = parse_cvm_zip(&zip_bytes, Some(&cnpj_filter)).expect("parse cvm v4 zip");
    assert_eq!(parsed_zip, parsed_csv);

    // Legacy CVM layout with CNPJ_FUNDO column
    let legacy_csv = read_fixture("cvm_inf_diario_legacy.csv");
    let legacy_filter = vec!["33.333.333/0001-33".to_string()];
    let parsed_legacy =
        parse_cvm_csv(&legacy_csv, Some(&legacy_filter)).expect("parse cvm legacy csv");
    assert_eq!(parsed_legacy.len(), 2);
    assert_eq!(parsed_legacy[0].date, date(2023, 11, 30));
    assert_eq!(parsed_legacy[0].close, dec("2.19450000"));
    assert_eq!(parsed_legacy[1].date, date(2023, 12, 1));
    assert_eq!(parsed_legacy[1].close, dec("2.20110000"));

    let legacy_zip = zip_single_file("inf_diario_fi_202312.csv", legacy_csv.as_bytes());
    assert_eq!(
        parse_cvm_zip(&legacy_zip, Some(&legacy_filter)).unwrap(),
        parsed_legacy
    );

    // Missing CNPJ column returns Parse error
    let bad_header = "TP_FUNDO;DT_COMPTC;VL_QUOTA\nFI;2026-12-04;10.00\n";
    assert!(matches!(
        parse_cvm_csv(bad_header, None),
        Err(MarketError::Parse { .. })
    ));
}

#[test]
fn parse_brapi_quote_fixture_and_not_found() {
    let raw = read_fixture("brapi_quote.json");
    let prices = parse_brapi_quote(&raw).expect("parse brapi quote");
    assert_eq!(prices.len(), 2);
    assert_eq!(prices[0].symbol, "HRZN3");
    assert_eq!(prices[0].date, date(2026, 12, 3));
    assert_eq!(prices[0].close, dec("18.10"));
    assert_eq!(prices[0].currency, Currency::brl());
    assert_eq!(prices[0].source, MarketSource::Brapi);
    assert_eq!(prices[1].date, date(2026, 12, 4));
    assert_eq!(prices[1].close, dec("18.45"));

    let empty = r#"{"results":[]}"#;
    assert!(matches!(
        parse_brapi_quote(empty),
        Err(MarketError::NotFound { .. })
    ));
}

#[test]
fn parse_coingecko_price_and_market_chart_fixtures() {
    let raw_price = read_fixture("coingecko_price.json");
    let prices =
        parse_coingecko_simple_price(&raw_price, date(2026, 12, 6)).expect("parse coingecko");
    assert_eq!(prices.len(), 4);

    let btc_usd = prices
        .iter()
        .find(|p| p.symbol == "bitcoin" && p.currency == Currency::usd())
        .expect("btc usd");
    assert_eq!(btc_usd.close, dec("95200.50"));
    assert_eq!(btc_usd.date, date(2026, 12, 7));
    assert_eq!(btc_usd.source, MarketSource::CoinGecko);

    let btc_brl = prices
        .iter()
        .find(|p| p.symbol == "bitcoin" && p.currency == Currency::brl())
        .expect("btc brl");
    assert_eq!(btc_brl.close, dec("515200.10"));

    let raw_chart = read_fixture("coingecko_market_chart.json");
    let chart = parse_coingecko_market_chart(&raw_chart, "bitcoin", Currency::usd())
        .expect("parse coingecko market_chart");
    assert_eq!(chart.len(), 3);
    assert_eq!(chart[0].date, date(2026, 12, 4));
    assert_eq!(chart[0].close, dec("94800.25"));
    assert_eq!(chart[1].date, date(2026, 12, 5));
    assert_eq!(chart[1].close, dec("95200.50"));
    assert_eq!(chart[2].date, date(2026, 12, 6));
    assert_eq!(chart[2].close, dec("95050.00"));
}

#[test]
fn parse_twelvedata_timeseries_fixture_and_errors() {
    let raw = read_fixture("twelvedata_timeseries.json");
    let prices = parse_twelvedata_timeseries(&raw).expect("parse twelvedata");
    assert_eq!(prices.len(), 2);
    assert_eq!(prices[0].symbol, "NORD");
    assert_eq!(prices[0].currency, Currency::usd());
    assert_eq!(prices[0].date, date(2026, 12, 3));
    assert_eq!(prices[0].close, dec("141.05"));
    assert_eq!(prices[1].date, date(2026, 12, 4));
    assert_eq!(prices[1].close, dec("142.35"));
    assert_eq!(prices[1].source, MarketSource::TwelveData);

    let rate_limited =
        r#"{"code":429,"message":"You have run out of API credits","status":"error"}"#;
    assert!(matches!(
        parse_twelvedata_timeseries(rate_limited),
        Err(MarketError::RateLimited { .. })
    ));

    let not_found = r#"{"code":400,"message":"symbol not found","status":"error"}"#;
    assert!(matches!(
        parse_twelvedata_timeseries(not_found),
        Err(MarketError::NotFound { .. })
    ));
}

#[test]
fn parse_brasilapi_holidays_fixture() {
    let raw = read_fixture("brasilapi_holidays.json");
    let holidays = parse_brasilapi_holidays(&raw).expect("parse brasilapi holidays");
    assert_eq!(holidays.len(), 11);
    assert_eq!(holidays[0].calendar, "BR");
    assert_eq!(holidays[0].date, date(2026, 1, 1));
    assert_eq!(holidays[0].name, "Confraternização mundial");
    assert_eq!(holidays[0].holiday_type, "national");
    assert!(holidays.iter().any(|h| h.date == date(2026, 11, 20)));
}

#[test]
fn budget_tracker_warns_at_80_percent_and_blocks_at_limit() {
    let policy = BudgetPolicy::default().with_limit(MarketSource::Brapi, 10);
    let tracker = BudgetTracker::new(policy);

    for i in 1..=7 {
        let status = tracker
            .check_and_consume(MarketSource::Brapi, "2026-12")
            .unwrap();
        assert_eq!(
            status,
            BudgetStatus::Ok {
                used: i,
                limit: Some(10)
            }
        );
    }

    // 8th and 9th calls cross 80% threshold -> Warning.
    assert_eq!(
        tracker
            .check_and_consume(MarketSource::Brapi, "2026-12")
            .unwrap(),
        BudgetStatus::Warning { used: 8, limit: 10 }
    );
    assert_eq!(
        tracker
            .check_and_consume(MarketSource::Brapi, "2026-12")
            .unwrap(),
        BudgetStatus::Warning { used: 9, limit: 10 }
    );

    // 10th call reaches limit (10/10), still completes.
    assert_eq!(
        tracker
            .check_and_consume(MarketSource::Brapi, "2026-12")
            .unwrap(),
        BudgetStatus::Exceeded {
            used: 10,
            limit: 10
        }
    );

    // 11th call is rejected with BudgetExceeded.
    let err = tracker
        .check_and_consume(MarketSource::Brapi, "2026-12")
        .unwrap_err();
    assert!(matches!(
        err,
        MarketError::BudgetExceeded {
            used: 10,
            limit: 10,
            ..
        }
    ));
    assert_eq!(tracker.current_usage(MarketSource::Brapi, "2026-12"), 10);
}

#[test]
fn secrets_and_config_redact_api_keys_in_debug_output() {
    let secrets = InMemorySecrets::new()
        .with_secret(SECRET_BRAPI_TOKEN, "super-secret-brapi-token")
        .with_secret(SECRET_COINGECKO_API_KEY, "super-secret-cg-key")
        .with_secret(SECRET_TWELVEDATA_API_KEY, "super-secret-td-key");
    let config = MarketProviderConfig::default().with_secrets(&secrets);

    let secrets_dbg = format!("{secrets:?}");
    let config_dbg = format!("{config:?}");
    for leaked in [
        "super-secret-brapi-token",
        "super-secret-cg-key",
        "super-secret-td-key",
    ] {
        assert!(!secrets_dbg.contains(leaked));
        assert!(!config_dbg.contains(leaked));
    }
}

// ============================================================================
// Local ephemeral axum mock server tests (127.0.0.1:0, zero network)
// ============================================================================

#[derive(Debug, Clone)]
struct CapturedRequest {
    path: String,
    query: Option<String>,
    headers: BTreeMap<String, String>,
}

#[derive(Clone, Default)]
struct MockState {
    requests: Arc<Mutex<Vec<CapturedRequest>>>,
    fail_brapi_status: Option<StatusCode>,
    fail_twelvedata_status: Option<StatusCode>,
    retry_after_header: Option<String>,
}

impl MockState {
    fn record(&self, uri: &Uri, headers: &HeaderMap) {
        let mut map = BTreeMap::new();
        for (name, value) in headers {
            if let Ok(v) = value.to_str() {
                map.insert(name.as_str().to_ascii_lowercase(), v.to_string());
            }
        }
        self.requests.lock().unwrap().push(CapturedRequest {
            path: uri.path().to_string(),
            query: uri.query().map(str::to_string),
            headers: map,
        });
    }

    fn captured(&self) -> Vec<CapturedRequest> {
        self.requests.lock().unwrap().clone()
    }
}

async fn spawn_mock_server(state: MockState) -> (String, MockState) {
    let app = Router::new()
        .route(
            "/dados/serie/{series}/dados",
            get(
                |State(st): State<MockState>, uri: Uri, headers: HeaderMap| async move {
                    st.record(&uri, &headers);
                    (StatusCode::OK, read_fixture("bcb_sgs_cdi.json")).into_response()
                },
            ),
        )
        .route(
            "/olinda/servico/PTAX/versao/v1/odata/{endpoint}",
            get(
                |State(st): State<MockState>, uri: Uri, headers: HeaderMap| async move {
                    st.record(&uri, &headers);
                    (StatusCode::OK, read_fixture("bcb_ptax_usd.json")).into_response()
                },
            ),
        )
        .route(
            "/precotaxatesourodireto.csv",
            get(
                |State(st): State<MockState>, uri: Uri, headers: HeaderMap| async move {
                    st.record(&uri, &headers);
                    (StatusCode::OK, read_fixture("tesouro_direto.csv")).into_response()
                },
            ),
        )
        .route(
            "/cvm/{filename}",
            get(
                |State(st): State<MockState>, uri: Uri, headers: HeaderMap| async move {
                    st.record(&uri, &headers);
                    let csv = read_fixture("cvm_inf_diario_v4.csv");
                    let zipped = zip_single_file("inf_diario_fi_202612.csv", csv.as_bytes());
                    (StatusCode::OK, zipped).into_response()
                },
            ),
        )
        .route(
            "/api/quote/{symbol}",
            get(
                |State(st): State<MockState>, uri: Uri, headers: HeaderMap| async move {
                    st.record(&uri, &headers);
                    if let Some(status) = st.fail_brapi_status {
                        let mut resp: Response = (status, "mock error").into_response();
                        if let Some(ra) = &st.retry_after_header {
                            resp.headers_mut()
                                .insert("retry-after", ra.parse().unwrap());
                        }
                        return resp;
                    }
                    (StatusCode::OK, read_fixture("brapi_quote.json")).into_response()
                },
            ),
        )
        .route(
            "/api/v3/simple/price",
            get(
                |State(st): State<MockState>, uri: Uri, headers: HeaderMap| async move {
                    st.record(&uri, &headers);
                    (StatusCode::OK, read_fixture("coingecko_price.json")).into_response()
                },
            ),
        )
        .route(
            "/api/v3/coins/{id}/market_chart",
            get(
                |State(st): State<MockState>, uri: Uri, headers: HeaderMap| async move {
                    st.record(&uri, &headers);
                    (StatusCode::OK, read_fixture("coingecko_market_chart.json")).into_response()
                },
            ),
        )
        .route(
            "/time_series",
            get(
                |State(st): State<MockState>, uri: Uri, headers: HeaderMap| async move {
                    st.record(&uri, &headers);
                    if let Some(status) = st.fail_twelvedata_status {
                        let mut resp: Response = (status, "rate limit").into_response();
                        if let Some(ra) = &st.retry_after_header {
                            resp.headers_mut()
                                .insert("retry-after", ra.parse().unwrap());
                        }
                        return resp;
                    }
                    (StatusCode::OK, read_fixture("twelvedata_timeseries.json")).into_response()
                },
            ),
        )
        .route(
            "/api/feriados/v1/{year}",
            get(
                |State(st): State<MockState>, uri: Uri, headers: HeaderMap| async move {
                    st.record(&uri, &headers);
                    (StatusCode::OK, read_fixture("brasilapi_holidays.json")).into_response()
                },
            ),
        )
        .with_state(state.clone());

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let addr = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("serve mock");
    });
    (format!("http://{addr}"), state)
}

#[tokio::test]
async fn mock_all_seven_clients_paths_headers_and_privacy() {
    let (base, state) = spawn_mock_server(MockState::default()).await;

    // 1. BCB SGS + PTAX
    let bcb = BcbClient::with_base_urls(&base, &base).expect("bcb client");
    let sgs = bcb
        .fetch_sgs_series(12, date(2026, 12, 2), date(2026, 12, 4))
        .await
        .expect("fetch sgs");
    assert_eq!(sgs.len(), 3);

    let ptax = bcb
        .fetch_ptax_usd(date(2026, 12, 3), date(2026, 12, 4))
        .await
        .expect("fetch ptax");
    assert_eq!(ptax.len(), 2);
    assert_eq!(ptax[1].sell, dec("5.4126"));

    // 2. Tesouro Direto
    let tesouro = TesouroClient::with_base_url(&base).expect("tesouro client");
    let td_filter = vec!["Tesouro Selic 2029".to_string()];
    let td_prices = tesouro
        .fetch_prices(Some(&td_filter))
        .await
        .expect("fetch tesouro");
    assert_eq!(td_prices.len(), 2);
    assert_eq!(td_prices[1].close, dec("15432.89"));

    // 3. CVM monthly ZIP
    let cvm = CvmClient::with_base_url(format!("{base}/cvm")).expect("cvm client");
    let cnpjs = vec!["11111111000111".to_string()];
    let quotas = cvm
        .fetch_monthly_quotas(2026, 12, Some(&cnpjs))
        .await
        .expect("fetch cvm");
    assert_eq!(quotas.len(), 2);
    assert_eq!(quotas[1].close, dec("14.52839120"));

    // 4. brapi
    let brapi = BrapiClient::with_base_url(&base).expect("brapi client");
    let brapi_prices = brapi
        .fetch_quote("HRZN3", Some("brapi-test-token"))
        .await
        .expect("fetch brapi");
    assert_eq!(brapi_prices.len(), 2);
    assert_eq!(brapi_prices[1].close, dec("18.45"));

    // 5. CoinGecko (simple/price + market_chart)
    let cg = CoinGeckoClient::with_base_url(format!("{base}/api/v3")).expect("cg client");
    let ids = vec!["bitcoin".to_string(), "ethereum".to_string()];
    let cg_prices = cg
        .fetch_prices(&ids, Some("cg-test-key"), date(2026, 12, 7))
        .await
        .expect("fetch coingecko");
    assert_eq!(cg_prices.len(), 4);

    let cg_chart = cg
        .fetch_market_chart("bitcoin", Currency::usd(), 7, Some("cg-test-key"))
        .await
        .expect("fetch coingecko chart");
    assert_eq!(cg_chart.len(), 3);

    // 6. Twelve Data (missing key fails locally; valid key succeeds)
    let td = TwelveDataClient::with_base_url(&base).expect("twelvedata client");
    assert!(matches!(
        td.fetch_time_series("NORD", date(2026, 12, 3), date(2026, 12, 4), None)
            .await,
        Err(MarketError::MissingApiKey { .. })
    ));
    let td_series = td
        .fetch_time_series(
            "NORD",
            date(2026, 12, 3),
            date(2026, 12, 4),
            Some("td-test-key"),
        )
        .await
        .expect("fetch twelvedata");
    assert_eq!(td_series.len(), 2);
    assert_eq!(td_series[1].close, dec("142.35"));

    // 7. BrasilAPI holidays
    let holidays_client = BrasilApiHolidaysClient::with_base_url(&base).expect("brasilapi client");
    let holidays = holidays_client
        .fetch_holidays(2026)
        .await
        .expect("fetch holidays");
    assert_eq!(holidays.len(), 11);

    // Verify all captured HTTP requests: paths, query strings, headers, and privacy.
    let captured = state.captured();
    assert_eq!(captured.len(), 9);

    for req in &captured {
        assert_eq!(
            req.headers.get("user-agent").map(String::as_str),
            Some(concat!("pfip/", env!("CARGO_PKG_VERSION")))
        );
        // Privacy check: never send quantity or account fields in query strings.
        let q = req.query.as_deref().unwrap_or("");
        assert!(!q.contains("quantity"));
        assert!(!q.contains("account"));
    }

    // BCB SGS query check
    assert_eq!(captured[0].path, "/dados/serie/bcdata.sgs.12/dados");
    let sgs_q = captured[0].query.as_deref().unwrap();
    assert!(sgs_q.contains("formato=json"));
    assert!(
        sgs_q.contains("dataInicial=02%2F12%2F2026") || sgs_q.contains("dataInicial=02/12/2026")
    );
    assert!(sgs_q.contains("dataFinal=04%2F12%2F2026") || sgs_q.contains("dataFinal=04/12/2026"));

    // BCB PTAX query check (MM-DD-YYYY)
    assert!(captured[1].path.contains("CotacaoDolarPeriodo"));
    let ptax_q = captured[1].query.as_deref().unwrap();
    assert!(ptax_q.contains("12-03-2026"));
    assert!(ptax_q.contains("12-04-2026"));

    // Tesouro path
    assert_eq!(captured[2].path, "/precotaxatesourodireto.csv");

    // CVM path
    assert_eq!(captured[3].path, "/cvm/inf_diario_fi_202612.zip");

    // brapi path + Bearer token header (not leaked in query string)
    assert_eq!(captured[4].path, "/api/quote/HRZN3");
    assert_eq!(
        captured[4].headers.get("authorization").map(String::as_str),
        Some("Bearer brapi-test-token")
    );
    assert!(
        !captured[4]
            .query
            .as_deref()
            .unwrap_or("")
            .contains("brapi-test-token")
    );

    // CoinGecko simple/price path + header
    assert_eq!(captured[5].path, "/api/v3/simple/price");
    assert_eq!(
        captured[5]
            .headers
            .get("x-cg-demo-api-key")
            .map(String::as_str),
        Some("cg-test-key")
    );
    let cg_q = captured[5].query.as_deref().unwrap();
    assert!(cg_q.contains("bitcoin"));
    assert!(cg_q.contains("ethereum"));
    assert!(cg_q.contains("vs_currencies=usd%2Cbrl") || cg_q.contains("vs_currencies=usd,brl"));

    // CoinGecko market_chart
    assert_eq!(captured[6].path, "/api/v3/coins/bitcoin/market_chart");

    // Twelve Data path + header
    assert_eq!(captured[7].path, "/time_series");
    assert_eq!(
        captured[7].headers.get("authorization").map(String::as_str),
        Some("apikey td-test-key")
    );
    let td_q = captured[7].query.as_deref().unwrap();
    assert!(td_q.contains("symbol=NORD"));
    assert!(td_q.contains("start_date=2026-12-03"));
    assert!(td_q.contains("end_date=2026-12-04"));

    // BrasilAPI path
    assert_eq!(captured[8].path, "/api/feriados/v1/2026");
}

#[tokio::test]
async fn mock_http_429_500_404_error_mapping() {
    // 429 Too Many Requests with Retry-After
    let (base_429, _) = spawn_mock_server(MockState {
        fail_brapi_status: Some(StatusCode::TOO_MANY_REQUESTS),
        retry_after_header: Some("60".to_string()),
        ..Default::default()
    })
    .await;
    let brapi = BrapiClient::with_base_url(&base_429).unwrap();
    let err = brapi.fetch_quote("HRZN3", None).await.unwrap_err();
    assert!(matches!(
        err,
        MarketError::RateLimited {
            retry_after_secs: Some(60),
            ..
        }
    ));

    // 500 Internal Server Error
    let (base_500, _) = spawn_mock_server(MockState {
        fail_brapi_status: Some(StatusCode::INTERNAL_SERVER_ERROR),
        ..Default::default()
    })
    .await;
    let brapi = BrapiClient::with_base_url(&base_500).unwrap();
    let err = brapi.fetch_quote("HRZN3", None).await.unwrap_err();
    assert!(matches!(
        err,
        MarketError::Http {
            status: Some(500),
            ..
        }
    ));

    // 404 Not Found
    let (base_404, _) = spawn_mock_server(MockState {
        fail_brapi_status: Some(StatusCode::NOT_FOUND),
        ..Default::default()
    })
    .await;
    let brapi = BrapiClient::with_base_url(&base_404).unwrap();
    let err = brapi.fetch_quote("UNKNOWN99", None).await.unwrap_err();
    assert!(matches!(err, MarketError::NotFound { .. }));
}

#[tokio::test]
async fn mock_market_client_enforces_monthly_budget() {
    let (base, state) = spawn_mock_server(MockState::default()).await;
    let secrets = InMemorySecrets::new().with_secret(SECRET_BRAPI_TOKEN, "tok-123");
    let config = MarketProviderConfig::with_single_mock_base(&base)
        .with_budget_policy(BudgetPolicy::default().with_limit(MarketSource::Brapi, 2))
        .with_secrets(&secrets);
    let client = MarketClient::new(config).expect("build market client");

    // 2 calls succeed
    client.fetch_brapi_quote("2026-12", "HRZN3").await.unwrap();
    client.fetch_brapi_quote("2026-12", "HRZN3").await.unwrap();

    // 3rd call is blocked before hitting the server
    let err = client
        .fetch_brapi_quote("2026-12", "HRZN3")
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        MarketError::BudgetExceeded {
            used: 2,
            limit: 2,
            ..
        }
    ));
    assert_eq!(state.captured().len(), 2);
}

#[tokio::test]
async fn mock_market_client_batch_isolates_failing_sources() {
    let (base, _) = spawn_mock_server(MockState {
        fail_brapi_status: Some(StatusCode::INTERNAL_SERVER_ERROR),
        fail_twelvedata_status: Some(StatusCode::TOO_MANY_REQUESTS),
        retry_after_header: Some("30".to_string()),
        ..Default::default()
    })
    .await;

    let secrets = InMemorySecrets::new()
        .with_secret(SECRET_BRAPI_TOKEN, "tok-brapi")
        .with_secret(SECRET_COINGECKO_API_KEY, "tok-cg")
        .with_secret(SECRET_TWELVEDATA_API_KEY, "tok-td");
    let config = MarketProviderConfig::with_single_mock_base(&base).with_secrets(&secrets);
    let client = MarketClient::new(config).expect("build market client");

    let req = RefreshBatchRequest {
        sgs_series: vec![(12, date(2026, 12, 2), date(2026, 12, 4))],
        ptax_usd_range: Some((date(2026, 12, 3), date(2026, 12, 4))),
        tesouro_titles: Some(vec!["Tesouro Selic 2029".to_string()]),
        cvm_months: vec![(2026, 12, vec!["11111111000111".to_string()])],
        brapi_symbols: vec!["HRZN3".to_string()],
        coingecko_ids: vec!["bitcoin".to_string()],
        coingecko_fallback_date: date(2026, 12, 7),
        twelvedata_requests: vec![("NORD".to_string(), date(2026, 12, 3), date(2026, 12, 4))],
        holiday_years: vec![2026],
    };

    let result = client.fetch_batch("2026-12", &req).await;

    // Healthy sources all succeeded!
    assert_eq!(result.index_values.len(), 3);
    assert_eq!(result.fx_rates.len(), 2);
    assert_eq!(result.holidays.len(), 11);
    // Tesouro (2) + CVM (2) + CoinGecko (4 from fixture) = 8 prices
    assert!(
        result
            .prices
            .iter()
            .any(|p| p.source == MarketSource::TesouroTransparente)
    );
    assert!(result.prices.iter().any(|p| p.source == MarketSource::Cvm));
    assert!(
        result
            .prices
            .iter()
            .any(|p| p.source == MarketSource::CoinGecko)
    );

    // Failing sources reported cleanly without stopping healthy ones!
    assert_eq!(result.errors.len(), 2);
    assert!(result.errors.iter().any(|e| e.source == MarketSource::Brapi
        && matches!(
            e.error,
            MarketError::Http {
                status: Some(500),
                ..
            }
        )));
    assert!(
        result
            .errors
            .iter()
            .any(|e| e.source == MarketSource::TwelveData
                && matches!(
                    e.error,
                    MarketError::RateLimited {
                        retry_after_secs: Some(30),
                        ..
                    }
                ))
    );
}

#[test]
fn market_error_maps_to_app_error_and_retryability() {
    use pfip_app::{AppError, AppErrorCode};

    let budget_err = MarketError::budget_exceeded(MarketSource::Brapi, "2026-12", 900, 900);
    assert!(!budget_err.is_retryable());
    assert_eq!(AppError::from(budget_err).code, AppErrorCode::LimitExceeded);

    let rate_err = MarketError::rate_limited(MarketSource::TwelveData, Some(60));
    assert!(rate_err.is_retryable());
    assert_eq!(AppError::from(rate_err).code, AppErrorCode::LimitExceeded);

    let key_err = MarketError::missing_api_key(MarketSource::TwelveData, SECRET_TWELVEDATA_API_KEY);
    assert!(!key_err.is_retryable());
    assert_eq!(AppError::from(key_err).code, AppErrorCode::ValidationFailed);

    let nf_err = MarketError::not_found(MarketSource::Brapi, "XXXX3");
    assert!(!nf_err.is_retryable());
    assert_eq!(AppError::from(nf_err).code, AppErrorCode::NotFound);

    let http_503 = MarketError::http(MarketSource::BcbSgs, Some(503), "service unavailable");
    assert!(http_503.is_retryable());
    assert_eq!(AppError::from(http_503).code, AppErrorCode::Internal);

    let http_400 = MarketError::http(MarketSource::BcbSgs, Some(400), "bad request");
    assert!(!http_400.is_retryable());
}

#[test]
fn sgs_index_codes_and_decimal_json_string_serialization() {
    assert_eq!(index_code_for_sgs(11), "SELIC");
    assert_eq!(index_code_for_sgs(12), "CDI");
    assert_eq!(index_code_for_sgs(189), "IGPM");
    assert_eq!(index_code_for_sgs(432), "SELIC_META");
    assert_eq!(index_code_for_sgs(433), "IPCA");
    assert_eq!(index_code_for_sgs(999), "SGS_999");

    // Verify all money/rate fields serialize as JSON strings (never JSON floats).
    let price = QuotedPrice {
        symbol: "HRZN3".to_string(),
        date: date(2026, 12, 4),
        close: dec("18.45"),
        currency: Currency::brl(),
        source: MarketSource::Brapi,
        suspect: false,
    };
    let price_json = serde_json::to_value(&price).unwrap();
    assert_eq!(price_json["close"], serde_json::json!("18.45"));

    let fx = QuotedFxRate {
        currency: Currency::usd(),
        date: date(2026, 12, 4),
        buy: dec("5.4120"),
        sell: dec("5.4126"),
        source: MarketSource::BcbPtax,
    };
    let fx_json = serde_json::to_value(&fx).unwrap();
    assert_eq!(fx_json["buy"], serde_json::json!("5.4120"));
    assert_eq!(fx_json["sell"], serde_json::json!("5.4126"));

    let idx = QuotedIndexValue {
        index_code: "CDI".to_string(),
        date: date(2026, 12, 4),
        value: dec("0.043739"),
        source: MarketSource::BcbSgs,
    };
    let idx_json = serde_json::to_value(&idx).unwrap();
    assert_eq!(idx_json["value"], serde_json::json!("0.043739"));
}

#[test]
fn cvm_corrupt_zip_and_tesouro_case_insensitive_filter() {
    // Corrupt ZIP fails cleanly.
    assert!(matches!(
        parse_cvm_zip(b"not-a-zip", None),
        Err(MarketError::Parse { .. })
    ));

    // ZIP without CSV fails cleanly.
    let no_csv_zip = zip_single_file("readme.txt", b"hello");
    assert!(matches!(
        parse_cvm_zip(&no_csv_zip, None),
        Err(MarketError::Parse { .. })
    ));

    // Tesouro case-insensitive filter by base title type.
    let raw = read_fixture("tesouro_direto.csv");
    let filter = vec!["tesouro ipca+".to_string()];
    let prices = parse_tesouro_prices(&raw, Some(&filter)).unwrap();
    assert_eq!(prices.len(), 1);
    assert_eq!(prices[0].symbol, "Tesouro IPCA+ 2035");
    assert_eq!(prices[0].close, dec("2295.12"));
}

#[test]
fn budget_tracker_seed_snapshot_and_month_isolation() {
    let policy = BudgetPolicy::default().with_limit(MarketSource::Brapi, 5);
    let tracker = BudgetTracker::new(policy);

    tracker.seed_usage(MarketSource::Brapi, "2026-12", 4);
    assert_eq!(
        tracker.status(MarketSource::Brapi, "2026-12"),
        BudgetStatus::Warning { used: 4, limit: 5 }
    );
    // Next month starts fresh at 0.
    assert_eq!(tracker.current_usage(MarketSource::Brapi, "2027-01"), 0);
    assert_eq!(
        tracker
            .check_and_consume(MarketSource::Brapi, "2027-01")
            .unwrap(),
        BudgetStatus::Ok {
            used: 1,
            limit: Some(5)
        }
    );

    // Unlimited sources never hit BudgetExceeded.
    for _ in 0..3 {
        assert!(matches!(
            tracker
                .check_and_consume(MarketSource::BcbSgs, "2026-12")
                .unwrap(),
            BudgetStatus::Ok { limit: None, .. }
        ));
    }

    let snap = tracker.snapshot();
    assert_eq!(
        snap.get(&(MarketSource::Brapi, "2026-12".to_string())),
        Some(&4)
    );
    assert_eq!(
        snap.get(&(MarketSource::Brapi, "2027-01".to_string())),
        Some(&1)
    );
    assert_eq!(
        snap.get(&(MarketSource::BcbSgs, "2026-12".to_string())),
        Some(&3)
    );
}

#[tokio::test]
async fn mock_edge_cases_and_object_safe_market_data_port() {
    let (base, state) = spawn_mock_server(MockState::default()).await;
    let secrets = InMemorySecrets::new()
        .with_secret(SECRET_BRAPI_TOKEN, "tok-brapi")
        .with_secret(SECRET_COINGECKO_API_KEY, "tok-cg")
        .with_secret(SECRET_TWELVEDATA_API_KEY, "tok-td");
    let config = MarketProviderConfig::with_single_mock_base(&base).with_secrets(&secrets);
    let port: Arc<dyn MarketDataPort> = Arc::new(MarketClient::new(config).unwrap());

    // Empty CoinGecko IDs makes zero HTTP requests.
    let empty_cg = port
        .fetch_coingecko_prices("2026-12", &[], date(2026, 12, 7))
        .await
        .unwrap();
    assert!(empty_cg.is_empty());
    assert!(state.captured().is_empty());

    // Invalid CVM month fails locally before HTTP.
    assert!(matches!(
        port.fetch_cvm_monthly_quotas("2026-12", 2026, 13, None)
            .await,
        Err(MarketError::Parse { .. })
    ));
    assert!(state.captured().is_empty());

    // Inverted BCB date range fails locally before HTTP.
    assert!(matches!(
        port.fetch_sgs_series("2026-12", 12, date(2026, 12, 10), date(2026, 12, 1))
            .await,
        Err(MarketError::Parse { .. })
    ));
    assert!(state.captured().is_empty());

    // brapi range query works through BrapiClient.
    let brapi = BrapiClient::with_base_url(&base).unwrap();
    let ranged = brapi
        .fetch_quote_with_range("HRZN3", Some("3mo"), Some("tok-brapi"))
        .await
        .unwrap();
    assert_eq!(ranged.len(), 2);
    let captured = state.captured();
    assert_eq!(captured.len(), 1);
    let q = captured[0].query.as_deref().unwrap();
    assert!(q.contains("range=3mo"));
    assert!(q.contains("interval=1d"));

    // Object-safe port call succeeds.
    let holidays = port
        .fetch_brasilapi_holidays("2026-12", 2026)
        .await
        .unwrap();
    assert_eq!(holidays.len(), 11);
}

fn sample_asset(
    id: i64,
    kind: pfip_domain::AssetKind,
    symbol: Option<&str>,
    name: &str,
    currency: Currency,
    identifiers: serde_json::Value,
) -> pfip_domain::Asset {
    pfip_domain::Asset {
        id,
        kind,
        symbol: symbol.map(str::to_string),
        name: name.to_string(),
        currency,
        identifiers,
        terms: serde_json::json!({}),
        reserved: false,
        price_source: None,
        status: pfip_domain::AssetStatus::Active,
        created_at: "2026-01-01T00:00:00Z".to_string(),
        updated_at: "2026-01-01T00:00:00Z".to_string(),
    }
}

#[tokio::test]
async fn market_refresh_adapter_implements_port_against_mock_server() {
    use pfip_app::{MarketRefreshPort, MarketRefreshRequest, MarketUsageRecord};
    use pfip_domain::{AssetKind, Price};
    use pfip_market::MarketRefreshAdapter;

    let (base, state) = spawn_mock_server(MockState::default()).await;
    let secrets = InMemorySecrets::new()
        .with_secret(SECRET_BRAPI_TOKEN, "tok-brapi")
        .with_secret(SECRET_COINGECKO_API_KEY, "tok-cg")
        .with_secret(SECRET_TWELVEDATA_API_KEY, "tok-td");
    let config = MarketProviderConfig::with_single_mock_base(&base)
        .with_budget_policy(BudgetPolicy::default().with_limit(MarketSource::Brapi, 10))
        .with_secrets(&secrets);
    let client = Arc::new(MarketClient::new(config).expect("build market client"));
    let port: Arc<dyn MarketRefreshPort> = Arc::new(MarketRefreshAdapter::new(client));

    // Seed an artificially low previous price for HRZN3 (5.00 vs 18.10 -> >50% jump) to verify
    // `is_price_suspect` flags the jump cleanly.
    let mut latest_prices = BTreeMap::new();
    latest_prices.insert(
        1,
        Price {
            id: 100,
            asset_id: 1,
            date: date(2026, 12, 2),
            close: dec("5.00"),
            currency: Currency::brl(),
            source: "brapi".to_string(),
            collected_at: "2026-12-02T20:00:00Z".to_string(),
            suspect: false,
        },
    );

    let request = MarketRefreshRequest {
        as_of: date(2026, 12, 7),
        month: "2026-12".to_string(),
        assets: vec![
            sample_asset(
                1,
                AssetKind::StockBr,
                Some("HRZN3"),
                "Horizonte ON",
                Currency::brl(),
                serde_json::json!({}),
            ),
            sample_asset(
                2,
                AssetKind::Treasury,
                Some("TD-SELIC-2029"),
                "Tesouro Selic 2029 Demo",
                Currency::brl(),
                serde_json::json!({ "tesouro_title": "Tesouro Selic 2029" }),
            ),
            sample_asset(
                3,
                AssetKind::Fund,
                Some("FMULT"),
                "Fundo Demo",
                Currency::brl(),
                serde_json::json!({ "cnpj": "11.111.111/0001-11" }),
            ),
            sample_asset(
                4,
                AssetKind::Crypto,
                Some("BTC"),
                "Bitcoin",
                Currency::usd(),
                serde_json::json!({ "coingecko_id": "bitcoin" }),
            ),
            sample_asset(
                5,
                AssetKind::StockForeign,
                Some("NORD"),
                "Nordic Cloud",
                Currency::usd(),
                serde_json::json!({}),
            ),
        ],
        latest_prices,
        include_fx: true,
        fx_from: None,
        currencies: vec![Currency::usd()],
        include_indices: true,
        index_codes: vec!["CDI".to_string(), "IBOV".to_string()],
        index_coverage: BTreeMap::new(),
        first_snapshot_date: None,
        current_usage: vec![MarketUsageRecord {
            source: "brapi".to_string(),
            month: "2026-12".to_string(),
            calls: 7,
        }],
    };

    let batch = port.refresh(&request).await.expect("adapter refresh");

    assert!(
        batch.failures.is_empty(),
        "unexpected failures: {:?}",
        batch.failures
    );
    assert_eq!(batch.fx_rates.len(), 2);
    // 3 CDI values from SGS plus the Ibovespa levels collected from brapi as `^BVSP`.
    let ibov: Vec<_> = batch
        .index_values
        .iter()
        .filter(|v| v.index_code == "IBOV")
        .collect();
    assert_eq!(batch.index_values.len() - ibov.len(), 3);
    assert!(!ibov.is_empty());
    assert!(ibov.iter().all(|v| v.source == "brapi"));
    assert!(
        state
            .captured()
            .iter()
            .any(
                |r| (r.path == "/api/quote/^BVSP" || r.path == "/api/quote/%5EBVSP")
                    && r.query.as_deref().unwrap_or("").contains("range=3mo")
            ),
        "IBOV must be requested from brapi as ^BVSP with a 3-month range"
    );
    assert_eq!(batch.holidays.len(), 11);

    // Every requested asset received prices mapped to its asset_id & currency.
    let hrzn_prices: Vec<_> = batch.prices.iter().filter(|p| p.asset_id == 1).collect();
    assert_eq!(hrzn_prices.len(), 2);
    assert!(
        hrzn_prices[0].suspect,
        "18.10 vs prior 5.00 (>50% jump) must be flagged suspect"
    );
    assert!(
        hrzn_prices[1].suspect,
        "18.45 vs last non-suspect close 5.00 remains suspect until verified"
    );

    assert_eq!(batch.prices.iter().filter(|p| p.asset_id == 2).count(), 2);
    assert_eq!(batch.prices.iter().filter(|p| p.asset_id == 3).count(), 2);
    let btc_prices: Vec<_> = batch.prices.iter().filter(|p| p.asset_id == 4).collect();
    assert_eq!(btc_prices.len(), 1, "USD crypto must keep only USD quote");
    assert_eq!(btc_prices[0].currency, Currency::usd());
    assert_eq!(btc_prices[0].close, dec("95200.50"));
    assert!(!btc_prices[0].suspect);
    let nord_prices: Vec<_> = batch.prices.iter().filter(|p| p.asset_id == 5).collect();
    assert_eq!(nord_prices.len(), 2);
    assert!(nord_prices.iter().all(|p| !p.suspect));

    // Exact per-source usage deltas tracked (1 call each; brapi also serves the Ibovespa).
    assert_eq!(batch.usage_deltas.get("brapi"), Some(&2));
    assert_eq!(batch.usage_deltas.get("coingecko"), Some(&1));
    assert_eq!(batch.usage_deltas.get("twelvedata"), Some(&1));
    assert_eq!(batch.usage_deltas.get("bcb_ptax"), Some(&1));
    assert_eq!(batch.usage_deltas.get("bcb_sgs"), Some(&1));
    assert_eq!(batch.usage_deltas.get("tesouro_transparente"), Some(&1));
    assert_eq!(batch.usage_deltas.get("cvm"), Some(&1));
    assert_eq!(batch.usage_deltas.get("brasilapi"), Some(&1));

    // Seeded 7 + 2 = 9/10 (>= 80% threshold) triggers a budget warning, plus suspect price warning.
    assert!(
        batch.warnings.iter().any(|w| w.contains("9/10")),
        "expected brapi budget warning at 9/10, got: {:?}",
        batch.warnings
    );
    assert!(
        batch.warnings.iter().any(|w| w.contains("suspeita")),
        "expected suspect price warning, got: {:?}",
        batch.warnings
    );

    // Privacy check: zero quantities or account identifiers ever leave the process.
    for req in state.captured() {
        let q = req.query.as_deref().unwrap_or("");
        assert!(!q.contains("quantity"));
        assert!(!q.contains("account"));
    }
}

#[tokio::test]
async fn market_refresh_adapter_isolates_failures_and_warns_on_missing_identifiers() {
    use pfip_app::{MarketRefreshPort, MarketRefreshRequest};
    use pfip_domain::AssetKind;
    use pfip_market::MarketRefreshAdapter;

    let (base, _) = spawn_mock_server(MockState {
        fail_brapi_status: Some(StatusCode::INTERNAL_SERVER_ERROR),
        ..Default::default()
    })
    .await;
    let config = MarketProviderConfig::with_single_mock_base(&base);
    let adapter = MarketRefreshAdapter::new(Arc::new(MarketClient::new(config).unwrap()));

    let request = MarketRefreshRequest {
        as_of: date(2026, 12, 7),
        month: "2026-12".to_string(),
        assets: vec![
            sample_asset(
                1,
                AssetKind::StockBr,
                Some("HRZN3"),
                "Horizonte ON",
                Currency::brl(),
                serde_json::json!({}),
            ),
            sample_asset(
                2,
                AssetKind::Fund,
                Some("NO-CNPJ"),
                "Fundo Sem CNPJ",
                Currency::brl(),
                serde_json::json!({}),
            ),
            sample_asset(
                3,
                AssetKind::Crypto,
                Some("NO-CG"),
                "Cripto Sem CoinGecko",
                Currency::usd(),
                serde_json::json!({}),
            ),
        ],
        latest_prices: BTreeMap::new(),
        include_fx: true,
        fx_from: None,
        currencies: vec![Currency::usd()],
        include_indices: false,
        index_codes: Vec::new(),
        index_coverage: BTreeMap::new(),
        first_snapshot_date: None,
        current_usage: Vec::new(),
    };

    let batch = adapter.refresh(&request).await.expect("partial refresh ok");
    assert_eq!(
        batch.fx_rates.len(),
        2,
        "PTAX must still succeed despite brapi 500"
    );
    assert_eq!(batch.failures.len(), 1);
    assert_eq!(batch.failures[0].source, "brapi");
    assert_eq!(
        batch.warnings.len(),
        2,
        "missing CNPJ + missing coingecko_id warnings"
    );
}

/// The names of Renda+ and Educa+ carry the year the monthly payments start, and the Tesouro
/// Transparente file keys them by the maturity year (docs/integracoes/dados-de-mercado.md,
/// "Identificação do título").
#[tokio::test]
async fn market_refresh_adapter_finds_renda_and_educa_by_their_maturity_year() {
    use pfip_app::{MarketRefreshPort, MarketRefreshRequest};
    use pfip_domain::AssetKind;
    use pfip_market::MarketRefreshAdapter;

    let (base, _) = spawn_mock_server(MockState::default()).await;
    let config = MarketProviderConfig::with_single_mock_base(&base);
    let adapter = MarketRefreshAdapter::new(Arc::new(MarketClient::new(config).unwrap()));

    let treasury = |id: i64, symbol: &str, name: &str, identifiers: serde_json::Value| {
        sample_asset(
            id,
            AssetKind::Treasury,
            Some(symbol),
            name,
            Currency::brl(),
            identifiers,
        )
    };
    let request = MarketRefreshRequest {
        as_of: date(2026, 12, 7),
        month: "2026-12".to_string(),
        assets: vec![
            // The B3 name: payments from 2065, maturity in 2084.
            treasury(
                1,
                "TD-RENDA+-APOSENTADORIA-EXTRA-2065",
                "Tesouro Renda+ Aposentadoria Extra 2065",
                serde_json::json!({}),
            ),
            // The short name, in any case and spacing: payments from 2040, maturity in 2059.
            treasury(
                2,
                "TD-RENDA+-2040",
                "Tesouro RendA+  2040",
                serde_json::json!({}),
            ),
            // Educa+: payments from 2026, maturity in 2030.
            treasury(
                3,
                "TD-EDUCA+-2026",
                "Tesouro Educa+ 2026",
                serde_json::json!({}),
            ),
            // The identifier already holds the maturity year and is taken as it is.
            treasury(
                4,
                "RENDA-84",
                "Renda+ da carteira",
                serde_json::json!({ "tesouro_title": "Tesouro Renda+ Aposentadoria Extra 2084" }),
            ),
            // Any other title keeps the year of its name.
            treasury(
                5,
                "TD-SELIC-2029",
                "Tesouro Selic 2029",
                serde_json::json!({}),
            ),
            // A title the file does not have.
            treasury(
                6,
                "TD-PREFIXADO-2031",
                "Tesouro Prefixado 2031",
                serde_json::json!({}),
            ),
        ],
        latest_prices: BTreeMap::new(),
        include_fx: false,
        fx_from: None,
        currencies: Vec::new(),
        include_indices: false,
        index_codes: Vec::new(),
        index_coverage: BTreeMap::new(),
        first_snapshot_date: None,
        current_usage: Vec::new(),
    };

    let batch = adapter.refresh(&request).await.expect("refresh");
    assert!(batch.failures.is_empty(), "{:?}", batch.failures);

    let closes = |asset_id: i64| -> Vec<(jiff::civil::Date, Decimal)> {
        batch
            .prices
            .iter()
            .filter(|p| p.asset_id == asset_id)
            .map(|p| (p.date, p.close))
            .collect()
    };
    let day = date(2026, 12, 4);
    assert_eq!(closes(1), vec![(day, dec("171.25"))]);
    assert_eq!(closes(2), vec![(day, dec("1015.40"))]);
    assert_eq!(closes(3), vec![(day, dec("3402.15"))]);
    assert_eq!(closes(4), vec![(day, dec("171.25"))]);
    assert_eq!(closes(5).len(), 2);
    assert!(closes(6).is_empty());

    // The title missing from the file is not silent.
    assert_eq!(batch.warnings.len(), 1, "{:?}", batch.warnings);
    assert!(
        batch.warnings[0].contains("Tesouro Prefixado 2031"),
        "{}",
        batch.warnings[0]
    );
}

/// Phase 8, section 2.16: `fx_from` widens the PTAX window, in one query; a later `fx_from`
/// keeps the default 10 days before `as_of`.
#[tokio::test]
async fn market_refresh_adapter_asks_the_ptax_from_fx_from() {
    use pfip_app::{MarketRefreshPort, MarketRefreshRequest};
    use pfip_market::MarketRefreshAdapter;

    let (base, state) = spawn_mock_server(MockState::default()).await;
    let config = MarketProviderConfig::with_single_mock_base(&base);
    let adapter = MarketRefreshAdapter::new(Arc::new(MarketClient::new(config).unwrap()));
    let request = |fx_from| MarketRefreshRequest {
        as_of: date(2026, 12, 7),
        month: "2026-12".to_string(),
        assets: Vec::new(),
        latest_prices: BTreeMap::new(),
        include_fx: true,
        fx_from,
        currencies: vec![Currency::usd()],
        include_indices: false,
        index_codes: Vec::new(),
        index_coverage: BTreeMap::new(),
        first_snapshot_date: None,
        current_usage: Vec::new(),
    };

    adapter
        .refresh(&request(Some(date(2025, 3, 1))))
        .await
        .expect("refresh from fx_from");
    // 2026-12-07 − 10 days = 2026-11-27, earlier than 2026-12-05.
    adapter
        .refresh(&request(Some(date(2026, 12, 5))))
        .await
        .expect("refresh with a later fx_from");

    let ptax: Vec<String> = state
        .captured()
        .iter()
        .filter(|r| r.path.contains("CotacaoDolarPeriodo"))
        .filter_map(|r| r.query.clone())
        .collect();
    assert_eq!(ptax.len(), 2, "{ptax:?}");
    assert!(ptax[0].contains("03-01-2025"), "{}", ptax[0]);
    assert!(ptax[0].contains("12-07-2026"), "{}", ptax[0]);
    assert!(ptax[1].contains("11-27-2026"), "{}", ptax[1]);
    assert!(ptax[1].contains("12-07-2026"), "{}", ptax[1]);
}

#[tokio::test]
async fn market_refresh_adapter_backfills_sgs_from_first_snapshot_and_collects_us_equity() {
    use pfip_app::{MarketRefreshPort, MarketRefreshRequest};
    use pfip_market::MarketRefreshAdapter;

    let (base, state) = spawn_mock_server(MockState::default()).await;
    let secrets = InMemorySecrets::new().with_secret(SECRET_TWELVEDATA_API_KEY, "tok-td");
    let config = MarketProviderConfig::with_single_mock_base(&base).with_secrets(&secrets);
    let adapter = MarketRefreshAdapter::new(Arc::new(MarketClient::new(config).unwrap()));

    let mut index_coverage = BTreeMap::new();
    // IPCA already starts before the first snapshot: only the recent window is asked.
    index_coverage.insert("IPCA".to_string(), (date(2010, 1, 1), date(2026, 10, 1)));
    let request = MarketRefreshRequest {
        as_of: date(2026, 12, 7),
        month: "2026-12".to_string(),
        assets: Vec::new(),
        latest_prices: BTreeMap::new(),
        include_fx: false,
        fx_from: None,
        currencies: Vec::new(),
        include_indices: true,
        index_codes: vec![
            "CDI".to_string(),
            "IPCA".to_string(),
            "IBOV".to_string(),
            "US_EQUITY".to_string(),
        ],
        index_coverage,
        first_snapshot_date: Some(date(2012, 3, 10)),
        current_usage: Vec::new(),
    };

    let batch = adapter.refresh(&request).await.expect("refresh");
    let captured = state.captured();

    // CDI has no stored value: loaded back to the first snapshot in windows of at most 10 years.
    let cdi_starts: Vec<String> = captured
        .iter()
        .filter(|r| r.path.contains("bcdata.sgs.12"))
        .filter_map(|r| r.query.clone())
        .collect();
    assert_eq!(cdi_starts.len(), 2, "{cdi_starts:?}");
    assert!(
        cdi_starts[0].contains("dataInicial=10%2F03%2F2012")
            || cdi_starts[0].contains("dataInicial=10/03/2012")
    );
    assert!(
        cdi_starts[0].contains("dataFinal=09%2F03%2F2022")
            || cdi_starts[0].contains("dataFinal=09/03/2022")
    );
    assert!(
        cdi_starts[1].contains("dataInicial=10%2F03%2F2022")
            || cdi_starts[1].contains("dataInicial=10/03/2022")
    );

    // IPCA catches up from the day after the last stored month, in one window.
    let ipca: Vec<String> = captured
        .iter()
        .filter(|r| r.path.contains("bcdata.sgs.433"))
        .filter_map(|r| r.query.clone())
        .collect();
    assert_eq!(ipca.len(), 1, "{ipca:?}");
    // The default 180-day window already reaches back past the last stored month.
    assert!(
        ipca[0].contains("dataInicial=10%2F06%2F2026"),
        "{}",
        ipca[0]
    );

    // US equities: ETF IVV on Twelve Data, from 7 days before the first snapshot.
    let ivv: Vec<_> = captured
        .iter()
        .filter(|r| r.path == "/time_series")
        .filter_map(|r| r.query.clone())
        .collect();
    assert_eq!(ivv.len(), 1);
    assert!(ivv[0].contains("symbol=IVV"));
    assert!(ivv[0].contains("start_date=2012-03-03"));
    let us: Vec<_> = batch
        .index_values
        .iter()
        .filter(|v| v.index_code == "US_EQUITY")
        .collect();
    assert!(!us.is_empty());
    assert!(us.iter().all(|v| v.source == "twelvedata"));

    // Without a brapi token the Ibovespa is skipped with a warning, never a failure.
    assert!(captured.iter().all(|r| !r.path.starts_with("/api/quote/")));
    assert!(
        batch
            .warnings
            .iter()
            .any(|w| w.contains("IBOV") && w.contains("brapi_token")),
        "{:?}",
        batch.warnings
    );
    assert!(batch.failures.is_empty(), "{:?}", batch.failures);
}

/// Synthetic 245-position COTAHIST line (fictitious company and code).
fn cotahist_line(kind: &str, body: &[(usize, &str)]) -> String {
    let mut line = vec![b' '; 245];
    line[..2].copy_from_slice(kind.as_bytes());
    for (from, value) in body {
        line[from - 1..from - 1 + value.len()].copy_from_slice(value.as_bytes());
    }
    String::from_utf8(line).expect("ascii line")
}

#[test]
fn market_refresh_adapter_reads_cotahist_and_maps_errors_to_validation() {
    use pfip_app::{AppErrorCode, MarketRefreshPort};
    use pfip_market::MarketRefreshAdapter;
    use std::collections::BTreeSet;

    let config = MarketProviderConfig::with_single_mock_base("http://127.0.0.1:9");
    let adapter = MarketRefreshAdapter::new(Arc::new(MarketClient::new(config).unwrap()));
    let quote = |date: &str, code: &str, preult: &str| {
        cotahist_line(
            "01",
            &[
                (3, date),
                (11, "02"),
                (13, &format!("{code:<12}")),
                (25, "010"),
                (109, preult),
                (211, "0000001"),
            ],
        )
    };
    let lines = [
        cotahist_line("00", &[(3, "COTAHIST.2025")]),
        quote("20250102", "FICT3", "0000000002345"),
        quote("20250102", "OUTR3", "0000000001000"),
        cotahist_line("99", &[(3, "COTAHIST.2025"), (32, "00000000004")]),
    ];
    let content = lines.join("\r\n").into_bytes();
    let symbols: BTreeSet<String> = ["FICT3".to_string()].into_iter().collect();

    let file = adapter
        .read_price_history(&content, &symbols)
        .expect("synthetic COTAHIST");
    assert_eq!(file.year, 2025);
    assert_eq!(file.records_read, 2);
    assert_eq!(file.quotes.len(), 1);
    assert_eq!(file.quotes[0].symbol, "FICT3");
    assert_eq!(file.quotes[0].date, date(2025, 1, 2));
    assert_eq!(file.quotes[0].close, Decimal::new(2345, 2));

    let err = adapter
        .read_price_history(b"not a quotes file", &symbols)
        .expect_err("invalid file");
    assert_eq!(err.code, AppErrorCode::ValidationFailed);
    assert_eq!(err.field.as_deref(), Some("path"));
}
