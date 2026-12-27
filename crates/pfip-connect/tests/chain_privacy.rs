//! Privacy of the chain readers: no address, key, quantity or URL in logs
//! or `Debug`. Its own test binary, because `tracing` caches callsite
//! interest per process and parallel tests would race the scoped subscriber.

mod common;

use std::io::Write;

use common::*;

#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn address_key_and_quantity_never_reach_logs_or_debug() {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_env_filter("pfip_connect=trace")
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let echo = format!("error for {EVM_OWNER} with key {KEY} and {BTC_ADDRESS}");
    let echo_json =
        json!({ "jsonrpc": "2.0", "id": 1, "error": { "code": -32602, "message": echo.clone() } })
            .to_string();
    let echo_for_mock = echo.clone();
    let (base, _) = spawn_mock(move |request| {
        if request.path.starts_with("/eth-mainnet/") {
            http(500, &echo_for_mock)
        } else if request.path.starts_with("/base-mainnet/") {
            http(200, &format!("not json {echo_for_mock}"))
        } else if request.path.starts_with("/api/address/") {
            http(429, &echo_for_mock)
        } else if request.path.starts_with("/opt-mainnet/") {
            match request.rpc_method.as_str() {
                "eth_getBalance" => Reply {
                    status: 200,
                    body: echo_json.clone(),
                    retry_after: None,
                },
                _ => healthy_evm(request),
            }
        } else {
            healthy_evm(request)
        }
    })
    .await;
    let reader = HttpChainReader::new(alchemy_config(&base)).unwrap();
    let queries = vec![
        evm_query(Network::Ethereum, true, &[(TOKEN_A, TOKEN_AA)]),
        evm_query(Network::Base, true, &[]),
        evm_query(Network::Optimism, true, &[]),
        evm_query(Network::Arbitrum, true, &[(TOKEN_A, TOKEN_AA)]),
        btc_query(),
    ];
    let outcome = reader.read(&queries, &ChainBudget::unlimited()).await;

    // The healthy network still read: its quantities must not leak either.
    let arb = find_balance(&outcome, Network::Arbitrum, ETH);
    assert_eq!(arb.quantity.to_string(), "0.250000000000000000");

    let logs = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
    assert!(!logs.is_empty(), "the failures were logged");
    let debug = format!("{outcome:?} {queries:?} {reader:?}");
    for text in [&logs, &debug] {
        for secret in [
            EVM_OWNER,
            &EVM_OWNER.to_ascii_lowercase(),
            "a11c",
            KEY,
            BTC_ADDRESS,
            "0.25",
            "50.000000",
            &base,
        ] {
            assert!(
                !text.contains(secret),
                "leaked a private value into logs or Debug"
            );
        }
    }
    assert_eq!(
        failure_of(&outcome, Network::Ethereum, ETH),
        FailureReason::Unavailable
    );
    assert_eq!(
        failure_of(&outcome, Network::Base, ETH),
        FailureReason::Malformed
    );
    assert_eq!(
        failure_of(&outcome, Network::Optimism, ETH),
        FailureReason::Malformed
    );
    assert_eq!(
        failure_of(&outcome, Network::Bitcoin, BTC),
        FailureReason::RateLimited
    );

    // Serialized outcome carries data on purpose, but never the address or key.
    let serialized = serde_json::to_string(&outcome).unwrap();
    assert!(!serialized.contains(KEY));
    assert!(!serialized.to_ascii_lowercase().contains("a11c"));
}
