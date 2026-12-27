//! Keep this test in its own process. The subscriber is thread-local, but
//! tracing caches callsite interest across all tests in the same binary.

use std::io::Write;
use std::sync::{Arc, Mutex};

use jiff::civil::date;
use pfip_app::TokenProfile;
use pfip_app::capabilities::valuation::{ValuationRecord, ValuationRecordInput};
use pfip_domain::{Currency, ValuationSource};

mod phase0_common;

use phase0_common::{actor, dec, seed_broker_and_stock, test_service};

#[derive(Clone, Default)]
struct LogBuffer(Arc<Mutex<Vec<u8>>>);

impl Write for LogBuffer {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn tracing_logs_never_leak_financial_values() {
    let buf = LogBuffer::default();
    let writer_buf = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer_buf.clone())
        .without_time()
        .with_ansi(false)
        .finish();

    let (service, _) = test_service();
    let _guard = tracing::subscriber::set_default(subscriber);

    let (_, acct_id, asset_id) = seed_broker_and_stock(&service).await;
    service
        .execute::<ValuationRecord>(
            actor(),
            TokenProfile::Full,
            ValuationRecordInput {
                account_id: acct_id,
                asset_id,
                date: date(2026, 12, 7),
                amount: dec("987654.32"),
                currency: Currency::brl(),
                fx_rate: None,
                source: ValuationSource::Manual,
                notes: Some("Valor confidencial 987654.32".into()),
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await
        .expect("valuation_record succeeds");

    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("capability=valuation_record"));
    assert!(logs.contains("actor=claude-test"));
    assert!(logs.contains("duration_ms="));
    assert!(logs.contains("status=ok"));
    assert!(
        !logs.contains("987654"),
        "monetary values must NEVER appear in tracing logs! got:\n{logs}"
    );
}
