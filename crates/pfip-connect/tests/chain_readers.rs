//! Chain readers against a local HTTP server with synthetic answers. No test
//! touches the real network. Addresses, contracts and the key are fictitious.

mod common;

use common::*;
// ---------------------------------------------------------------------------
// EVM
// ---------------------------------------------------------------------------

#[tokio::test]
async fn evm_native_and_tokens_across_two_networks() {
    let (base, requests) = spawn_mock(healthy_evm).await;
    let reader = HttpChainReader::new(alchemy_config(&base)).unwrap();
    let queries = vec![
        evm_query(
            Network::Ethereum,
            true,
            &[(TOKEN_A, TOKEN_AA), (TOKEN_B, TOKEN_BB)],
        ),
        evm_query(Network::Arbitrum, true, &[]),
    ];

    let outcome = reader.read(&queries, &ChainBudget::unlimited()).await;

    assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
    assert_eq!(outcome.balances.len(), 4);

    let eth = find_balance(&outcome, Network::Ethereum, ETH);
    assert_eq!(eth.quantity.to_string(), "1.500000000000000000");
    assert_eq!(eth.block_ref.as_deref(), Some("21000000"));
    assert_eq!(eth.provider, PROVIDER_ALCHEMY);
    assert_eq!(eth.account_id, 1);

    let arb = find_balance(&outcome, Network::Arbitrum, ETH);
    assert_eq!(arb.quantity.to_string(), "0.250000000000000000");
    assert_eq!(arb.block_ref.as_deref(), Some("280000000"));

    // Hand-checked: 0x2faf080 = 50 000 000 base units, 6 decimals = 50.
    let token_a = find_balance(&outcome, Network::Ethereum, TOKEN_A);
    assert_eq!(token_a.quantity.to_string(), "50.000000");
    let token_b = find_balance(&outcome, Network::Ethereum, TOKEN_B);
    assert_eq!(token_b.quantity, Decimal::ZERO);

    // Alchemy CU: Ethereum 10 + 20 + 4 × 26 = 134; Arbitrum 10 + 20 = 30.
    assert_eq!(
        outcome.usage,
        vec![ProviderUsage {
            provider: PROVIDER_ALCHEMY.to_string(),
            units: 164,
            calls: 8
        }]
    );

    let requests = requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 8);
    assert!(requests.iter().all(|r| r.http_method == Method::POST));
    let eth_paths: Vec<&Request> = requests
        .iter()
        .filter(|r| r.path == format!("/eth-mainnet/v2/{KEY}"))
        .collect();
    assert_eq!(eth_paths.len(), 6);
    assert_eq!(
        requests
            .iter()
            .filter(|r| r.path == format!("/arb-mainnet/v2/{KEY}"))
            .count(),
        2
    );

    let get_balance = eth_paths
        .iter()
        .find(|r| r.rpc_method == "eth_getBalance")
        .unwrap();
    assert_eq!(
        get_balance.params,
        json!([EVM_OWNER.to_ascii_lowercase(), "latest"])
    );
    let balance_of = eth_paths
        .iter()
        .find(|r| {
            r.rpc_method == "eth_call"
                && r.params[0]["data"]
                    .as_str()
                    .unwrap()
                    .starts_with(BALANCE_OF_SELECTOR)
        })
        .unwrap();
    assert_eq!(
        balance_of.params[0]["data"],
        json!(format!(
            "{BALANCE_OF_SELECTOR}000000000000000000000000000000000000000000000000000000000000a11c"
        ))
    );
    assert_eq!(balance_of.params[1], json!("latest"));
}

#[tokio::test]
async fn evm_out_of_range_native_fails_only_that_asset() {
    let (base, _) = spawn_mock(|request| match request.rpc_method.as_str() {
        "eth_getBalance" => rpc_ok(json!(format!("0x{}", "f".repeat(64)))),
        _ => healthy_evm(request),
    })
    .await;
    let reader = HttpChainReader::new(alchemy_config(&base)).unwrap();
    let outcome = reader
        .read(
            &[evm_query(Network::Ethereum, true, &[(TOKEN_A, TOKEN_AA)])],
            &ChainBudget::unlimited(),
        )
        .await;

    assert_eq!(
        failure_of(&outcome, Network::Ethereum, ETH),
        FailureReason::OutOfRange
    );
    assert_eq!(
        find_balance(&outcome, Network::Ethereum, TOKEN_A)
            .quantity
            .to_string(),
        "50.000000"
    );
}

#[tokio::test]
async fn evm_reverted_call_fails_only_that_token() {
    let unknown = "0x00000000000000000000000000000000000000cc";
    let (base, _) = spawn_mock(healthy_evm).await;
    let reader = HttpChainReader::new(alchemy_config(&base)).unwrap();
    let outcome = reader
        .read(
            &[evm_query(
                Network::Base,
                true,
                &[(TOKEN_C, unknown), (TOKEN_A, TOKEN_AA)],
            )],
            &ChainBudget::unlimited(),
        )
        .await;
    assert_eq!(
        failure_of(&outcome, Network::Base, TOKEN_C),
        FailureReason::Malformed
    );
    find_balance(&outcome, Network::Base, ETH);
    find_balance(&outcome, Network::Base, TOKEN_A);
}

#[tokio::test]
async fn evm_json_rpc_rate_limit_error_fails_the_network() {
    let (base, _) = spawn_mock(|request| match request.rpc_method.as_str() {
        "eth_call" => rpc_error(429, "compute units per second capacity exceeded"),
        _ => healthy_evm(request),
    })
    .await;
    let reader = HttpChainReader::new(alchemy_config(&base)).unwrap();
    let outcome = reader
        .read(
            &[evm_query(
                Network::Polygon,
                true,
                &[(TOKEN_A, TOKEN_AA), (TOKEN_B, TOKEN_BB)],
            )],
            &ChainBudget::unlimited(),
        )
        .await;
    // The native balance was read before the limit hit; the tokens were not.
    find_balance(&outcome, Network::Polygon, ETH);
    assert_eq!(
        failure_of(&outcome, Network::Polygon, TOKEN_A),
        FailureReason::RateLimited
    );
    assert_eq!(
        failure_of(&outcome, Network::Polygon, TOKEN_B),
        FailureReason::RateLimited
    );
}

#[tokio::test]
async fn invalid_address_or_contract_is_never_sent() {
    let (base, requests) = spawn_mock(healthy_evm).await;
    let reader = HttpChainReader::new(alchemy_config(&base)).unwrap();
    let mut bad_address = evm_query(Network::Ethereum, true, &[(TOKEN_A, TOKEN_AA)]);
    bad_address.address = "0xnot-a-wallet".to_string();
    let bad_contract = evm_query(Network::Optimism, false, &[(TOKEN_C, "0x1234")]);

    let outcome = reader
        .read(&[bad_address, bad_contract], &ChainBudget::unlimited())
        .await;

    assert_eq!(
        failure_of(&outcome, Network::Ethereum, ETH),
        FailureReason::Malformed
    );
    assert_eq!(
        failure_of(&outcome, Network::Ethereum, TOKEN_A),
        FailureReason::Malformed
    );
    assert_eq!(
        failure_of(&outcome, Network::Optimism, TOKEN_C),
        FailureReason::Malformed
    );
    let requests = requests.lock().unwrap();
    assert!(
        requests.iter().all(|r| !r.path.starts_with("/eth-mainnet")),
        "an invalid address must not be sent"
    );
    assert!(
        requests.iter().all(|r| r.rpc_method != "eth_call"),
        "an invalid contract must not be called"
    );
}

#[tokio::test]
async fn rpc_override_is_used_and_named_rpc() {
    let (base, requests) = spawn_mock(healthy_evm).await;
    let mut config = alchemy_config(&base);
    config
        .rpc_overrides
        .insert(Network::Bnb, format!("{base}/bnb-node"));
    let reader = HttpChainReader::new(config).unwrap();
    assert_eq!(reader.provider_for(Network::Bnb), Some(PROVIDER_RPC));

    let outcome = reader
        .read(
            &[evm_query(Network::Bnb, true, &[])],
            &ChainBudget::unlimited().with_provider(PROVIDER_ALCHEMY, 0, 0),
        )
        .await;

    let bnb = find_balance(&outcome, Network::Bnb, ETH);
    assert_eq!(bnb.provider, PROVIDER_RPC);
    assert_eq!(
        usage_of(&outcome, PROVIDER_RPC),
        Some(ProviderUsage {
            provider: PROVIDER_RPC.to_string(),
            units: 2,
            calls: 2
        })
    );
    assert_eq!(usage_of(&outcome, PROVIDER_ALCHEMY), None);
    assert!(
        requests
            .lock()
            .unwrap()
            .iter()
            .all(|r| r.path == "/bnb-node")
    );
}

// ---------------------------------------------------------------------------
// Solana
// ---------------------------------------------------------------------------

fn token_account(mint: &str, amount: &str, decimals: u64) -> Value {
    json!({
        "pubkey": solana_key(9),
        "account": {
            "lamports": 2039280,
            "owner": TOKEN_PROGRAM_ID,
            "data": {
                "program": "spl-token",
                "parsed": {
                    "type": "account",
                    "info": {
                        "isNative": false,
                        "mint": mint,
                        "owner": solana_key(1),
                        "state": "initialized",
                        "tokenAmount": {
                            "amount": amount,
                            "decimals": decimals,
                            "uiAmount": null,
                            "uiAmountString": "ignored"
                        }
                    }
                },
                "space": 165
            }
        }
    })
}

#[tokio::test]
async fn solana_sol_and_both_token_programs() {
    let mint_a = solana_key(2); // Token program, two accounts
    let mint_b = solana_key(3); // Token-2022
    let mint_c = solana_key(4); // queried, no account → zero
    let mint_d = solana_key(5); // not queried, ignored
    let (a, b, d) = (mint_a.clone(), mint_b.clone(), mint_d.clone());
    let (base, requests) = spawn_mock(move |request| match request.rpc_method.as_str() {
        "getBalance" => {
            rpc_ok(json!({ "context": { "slot": 300_000_001_u64 }, "value": 2_500_000_000_u64 }))
        }
        "getTokenAccountsByOwner" => {
            let program = request.params[1]["programId"].as_str().unwrap();
            if program == TOKEN_PROGRAM_ID {
                rpc_ok(json!({
                    "context": { "slot": 300_000_002_u64 },
                    "value": [
                        token_account(&a, "1500000", 6),
                        token_account(&a, "250000", 6),
                        token_account(&d, "999", 0)
                    ]
                }))
            } else {
                rpc_ok(json!({
                    "context": { "slot": 300_000_003_u64 },
                    "value": [ token_account(&b, "123456789", 9) ]
                }))
            }
        }
        _ => http(404, "unknown"),
    })
    .await;
    let reader = HttpChainReader::new(alchemy_config(&base)).unwrap();
    let query = ChainQuery {
        account_id: 2,
        network: Network::Solana,
        address: solana_key(1),
        native_asset_id: Some(SOL),
        tokens: vec![
            TokenQuery {
                asset_id: TOKEN_A,
                contract: mint_a,
            },
            TokenQuery {
                asset_id: TOKEN_B,
                contract: mint_b,
            },
            TokenQuery {
                asset_id: TOKEN_C,
                contract: mint_c,
            },
        ],
    };

    let outcome = reader.read(&[query], &ChainBudget::unlimited()).await;

    assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
    assert_eq!(outcome.balances.len(), 4);
    let sol = find_balance(&outcome, Network::Solana, SOL);
    assert_eq!(sol.quantity.to_string(), "2.500000000");
    assert_eq!(sol.block_ref.as_deref(), Some("300000001"));
    // Hand-checked: 1 500 000 + 250 000 = 1 750 000 base units, 6 decimals.
    assert_eq!(
        find_balance(&outcome, Network::Solana, TOKEN_A).quantity,
        dec("1.75")
    );
    assert_eq!(
        find_balance(&outcome, Network::Solana, TOKEN_B)
            .quantity
            .to_string(),
        "0.123456789"
    );
    let zero = find_balance(&outcome, Network::Solana, TOKEN_C);
    assert_eq!(zero.quantity, Decimal::ZERO);
    assert_eq!(zero.block_ref.as_deref(), Some("300000003"));

    // Alchemy CU: getBalance 10 + 2 × getTokenAccountsByOwner 10 = 30.
    assert_eq!(
        usage_of(&outcome, PROVIDER_ALCHEMY),
        Some(ProviderUsage {
            provider: PROVIDER_ALCHEMY.to_string(),
            units: 30,
            calls: 3
        })
    );

    let requests = requests.lock().unwrap().clone();
    assert!(
        requests
            .iter()
            .all(|r| r.path == format!("/solana-mainnet/v2/{KEY}"))
    );
    let get_balance = requests
        .iter()
        .find(|r| r.rpc_method == "getBalance")
        .unwrap();
    assert_eq!(
        get_balance.params,
        json!([solana_key(1), { "commitment": "finalized" }])
    );
    let programs: Vec<&str> = requests
        .iter()
        .filter(|r| r.rpc_method == "getTokenAccountsByOwner")
        .map(|r| {
            assert_eq!(r.params[2]["encoding"], json!("jsonParsed"));
            r.params[1]["programId"].as_str().unwrap()
        })
        .collect();
    assert_eq!(programs, vec![TOKEN_PROGRAM_ID, TOKEN_2022_PROGRAM_ID]);
}

#[tokio::test]
async fn solana_token_program_failure_keeps_sol() {
    let (base, _) = spawn_mock(|request| match request.rpc_method.as_str() {
        "getBalance" => rpc_ok(json!({ "context": { "slot": 1 }, "value": 1_000_000_000_u64 })),
        _ => http(503, "busy"),
    })
    .await;
    let reader = HttpChainReader::new(alchemy_config(&base)).unwrap();
    let query = ChainQuery {
        account_id: 2,
        network: Network::Solana,
        address: solana_key(1),
        native_asset_id: Some(SOL),
        tokens: vec![TokenQuery {
            asset_id: TOKEN_A,
            contract: solana_key(2),
        }],
    };
    let outcome = reader.read(&[query], &ChainBudget::unlimited()).await;
    assert_eq!(
        find_balance(&outcome, Network::Solana, SOL).quantity,
        Decimal::ONE
    );
    assert_eq!(
        failure_of(&outcome, Network::Solana, TOKEN_A),
        FailureReason::Unavailable
    );
}

// ---------------------------------------------------------------------------
// Bitcoin
// ---------------------------------------------------------------------------

#[tokio::test]
async fn bitcoin_confirmed_balance_from_mempool() {
    let (base, requests) = spawn_mock(|request| {
        assert_eq!(request.http_method, Method::GET);
        Reply {
            status: 200,
            body: json!({
                "address": BTC_ADDRESS,
                "chain_stats": { "funded_txo_count": 3, "funded_txo_sum": 250_000_000_u64,
                                 "spent_txo_count": 1, "spent_txo_sum": 100_000_000_u64, "tx_count": 4 },
                "mempool_stats": { "funded_txo_count": 1, "funded_txo_sum": 5_000_000_u64,
                                   "spent_txo_count": 0, "spent_txo_sum": 0, "tx_count": 1 }
            })
            .to_string(),
            retry_after: None,
        }
    })
    .await;
    let reader = HttpChainReader::new(alchemy_config(&base)).unwrap();
    let outcome = reader.read(&[btc_query()], &ChainBudget::unlimited()).await;

    // Hand-checked: 2.5 BTC in − 1 BTC out = 1.5 BTC; unconfirmed ignored.
    let btc = find_balance(&outcome, Network::Bitcoin, BTC);
    assert_eq!(btc.quantity.to_string(), "1.50000000");
    assert_eq!(btc.provider, PROVIDER_MEMPOOL_SPACE);
    assert_eq!(btc.block_ref, None);
    assert_eq!(
        outcome.usage,
        vec![ProviderUsage {
            provider: PROVIDER_MEMPOOL_SPACE.to_string(),
            units: 1,
            calls: 1
        }]
    );
    assert_eq!(
        requests.lock().unwrap()[0].path,
        format!("/api/address/{BTC_ADDRESS}")
    );
}

#[tokio::test]
async fn bitcoin_429_with_retry_after_is_rate_limited_without_waiting() {
    let (base, requests) = spawn_mock(|_| Reply {
        status: 429,
        body: "Too Many Requests".to_string(),
        retry_after: Some("120"),
    })
    .await;
    let reader = HttpChainReader::new(alchemy_config(&base)).unwrap();
    let started = std::time::Instant::now();
    let outcome = reader.read(&[btc_query()], &ChainBudget::unlimited()).await;
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    assert_eq!(
        outcome.failures,
        vec![ChainFailure {
            account_id: 3,
            asset_id: BTC,
            network: Network::Bitcoin,
            reason: FailureReason::RateLimited
        }]
    );
    assert_eq!(requests.lock().unwrap().len(), 1, "no retry");
    assert!(outcome.all_failed());
}

// ---------------------------------------------------------------------------
// Isolation, configuration, budget
// ---------------------------------------------------------------------------

#[tokio::test]
async fn one_network_down_does_not_stop_the_others() {
    let (base, _) = spawn_mock(|request| {
        if request.path.starts_with("/eth-mainnet/") {
            http(502, "bad gateway")
        } else if request.path.starts_with("/opt-mainnet/") {
            http(200, "{ this is not json")
        } else if request.path.starts_with("/api/address/") {
            http(
                200,
                &json!({"chain_stats": {"funded_txo_sum": 1, "spent_txo_sum": 0}}).to_string(),
            )
        } else {
            healthy_evm(request)
        }
    })
    .await;
    let reader = HttpChainReader::new(alchemy_config(&base)).unwrap();
    let queries = vec![
        evm_query(Network::Ethereum, true, &[(TOKEN_A, TOKEN_AA)]),
        evm_query(Network::Optimism, true, &[(TOKEN_B, TOKEN_BB)]),
        evm_query(Network::Arbitrum, true, &[]),
        btc_query(),
    ];
    let outcome = reader.read(&queries, &ChainBudget::unlimited()).await;

    assert_eq!(
        failure_of(&outcome, Network::Ethereum, ETH),
        FailureReason::Unavailable
    );
    assert_eq!(
        failure_of(&outcome, Network::Ethereum, TOKEN_A),
        FailureReason::Unavailable
    );
    assert_eq!(
        failure_of(&outcome, Network::Optimism, ETH),
        FailureReason::Malformed
    );
    assert_eq!(
        failure_of(&outcome, Network::Optimism, TOKEN_B),
        FailureReason::Malformed
    );
    find_balance(&outcome, Network::Arbitrum, ETH);
    assert_eq!(
        find_balance(&outcome, Network::Bitcoin, BTC)
            .quantity
            .to_string(),
        "0.00000001"
    );
    assert!(!outcome.all_failed());
    assert_eq!(outcome.balances.len() + outcome.failures.len(), 6);
}

#[tokio::test]
async fn unreachable_provider_is_unavailable() {
    // Bind and drop a listener: the port is closed when the reader connects.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let reader = HttpChainReader::new(alchemy_config(&base)).unwrap();
    let outcome = reader
        .read(
            &[evm_query(Network::Ethereum, true, &[])],
            &ChainBudget::unlimited(),
        )
        .await;
    assert_eq!(
        failure_of(&outcome, Network::Ethereum, ETH),
        FailureReason::Unavailable
    );
}

#[tokio::test]
async fn without_alchemy_key_evm_and_solana_are_not_configured() {
    let (base, requests) = spawn_mock(|_| {
        http(
            200,
            &json!({"chain_stats": {"funded_txo_sum": 0, "spent_txo_sum": 0}}).to_string(),
        )
    })
    .await;
    let config = ChainProviderConfig {
        mempool_base_url: base.clone(),
        alchemy_base_url_override: Some(base.clone()),
        ..ChainProviderConfig::default()
    };
    let reader = HttpChainReader::new(config).unwrap();
    assert_eq!(reader.provider_for(Network::Ethereum), None);
    let solana = ChainQuery {
        account_id: 2,
        network: Network::Solana,
        address: solana_key(1),
        native_asset_id: Some(SOL),
        tokens: vec![],
    };
    let outcome = reader
        .read(
            &[evm_query(Network::Ethereum, true, &[]), solana, btc_query()],
            &ChainBudget::unlimited(),
        )
        .await;
    assert_eq!(
        failure_of(&outcome, Network::Ethereum, ETH),
        FailureReason::NotConfigured
    );
    assert_eq!(
        failure_of(&outcome, Network::Solana, SOL),
        FailureReason::NotConfigured
    );
    assert_eq!(
        find_balance(&outcome, Network::Bitcoin, BTC).quantity,
        Decimal::ZERO
    );
    assert_eq!(requests.lock().unwrap().len(), 1, "only the Bitcoin call");
}

#[tokio::test]
async fn budget_cap_skips_calls_that_would_exceed_it() {
    let (base, requests) = spawn_mock(healthy_evm).await;
    let reader = HttpChainReader::new(alchemy_config(&base)).unwrap();
    // 1 000 used of 1 060: blockNumber (10) and getBalance (20) fit (1 030);
    // the first eth_call (26) would make 1 056, the second 1 082 > 1 060.
    let budget = ChainBudget::unlimited().with_provider(PROVIDER_ALCHEMY, 1_000, 1_060);
    let outcome = reader
        .read(
            &[evm_query(
                Network::Ethereum,
                true,
                &[(TOKEN_A, TOKEN_AA), (TOKEN_B, TOKEN_BB)],
            )],
            &budget,
        )
        .await;

    find_balance(&outcome, Network::Ethereum, ETH);
    assert_eq!(
        failure_of(&outcome, Network::Ethereum, TOKEN_A),
        FailureReason::BudgetExhausted
    );
    assert_eq!(
        failure_of(&outcome, Network::Ethereum, TOKEN_B),
        FailureReason::BudgetExhausted
    );
    assert_eq!(
        usage_of(&outcome, PROVIDER_ALCHEMY),
        Some(ProviderUsage {
            provider: PROVIDER_ALCHEMY.to_string(),
            units: 56,
            calls: 3
        })
    );
    assert_eq!(requests.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn exhausted_budget_sends_nothing() {
    let (base, requests) = spawn_mock(healthy_evm).await;
    let reader = HttpChainReader::new(alchemy_config(&base)).unwrap();
    let budget = ChainBudget::unlimited()
        .with_provider(PROVIDER_ALCHEMY, 7_500_000, 7_500_000)
        .with_provider(PROVIDER_MEMPOOL_SPACE, 30, 30);
    let outcome = reader
        .read(
            &[evm_query(Network::Ethereum, true, &[]), btc_query()],
            &budget,
        )
        .await;
    assert_eq!(
        failure_of(&outcome, Network::Ethereum, ETH),
        FailureReason::BudgetExhausted
    );
    assert_eq!(
        failure_of(&outcome, Network::Bitcoin, BTC),
        FailureReason::BudgetExhausted
    );
    assert!(outcome.usage.is_empty());
    assert!(requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn empty_queries_make_no_calls() {
    let (base, requests) = spawn_mock(healthy_evm).await;
    let reader = HttpChainReader::new(alchemy_config(&base)).unwrap();
    let outcome = reader
        .read(
            &[evm_query(Network::Ethereum, false, &[])],
            &ChainBudget::unlimited(),
        )
        .await;
    assert_eq!(outcome, ChainReadOutcome::default());
    assert!(requests.lock().unwrap().is_empty());
}

#[test]
fn outcome_serializes_with_snake_case_and_text_quantities() {
    let outcome = ChainReadOutcome {
        balances: vec![ChainBalance {
            account_id: 1,
            asset_id: 2,
            network: Network::Bnb,
            quantity: dec("1.250000000000000000"),
            block_ref: Some("7".into()),
            provider: PROVIDER_RPC.into(),
        }],
        failures: vec![ChainFailure {
            account_id: 1,
            asset_id: 3,
            network: Network::Solana,
            reason: FailureReason::BudgetExhausted,
        }],
        usage: vec![],
    };
    let value = serde_json::to_value(&outcome).unwrap();
    assert_eq!(value["balances"][0]["network"], json!("bnb"));
    assert_eq!(
        value["balances"][0]["quantity"],
        json!("1.250000000000000000")
    );
    assert_eq!(value["failures"][0]["reason"], json!("budget_exhausted"));
    let back: ChainReadOutcome = serde_json::from_value(value).unwrap();
    assert_eq!(back, outcome);
}
