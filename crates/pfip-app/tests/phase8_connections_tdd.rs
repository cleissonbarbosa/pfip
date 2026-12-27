//! Phase 8 tests (`docs/roadmap/especificacoes/fase-8-conexoes-automaticas.md`, section 5):
//!
//! 1. Registry: `wallet_balance_get` and `connection_list` are reads of `Toolset::Connections`,
//!    exposed over HTTP and allowed to every profile.
//! 2. `account_upsert` and `asset_upsert` validate `external_refs.wallet`,
//!    `external_refs.coinbase` and `identifiers.chains`.
//! 3. `wallet_sync`: skipped, success, partial and total failure; readings, provider usage and
//!    the `wallet_mismatch` alert (opened, kept while unreadable, resolved on match).
//! 4. `wallet_balance_get` (stored and `refresh`) and `connection_list`: no write, no address.
//!
//! Every address, contract, symbol and amount is fictitious.

mod phase8_common;

use jiff::civil::date;
use pfip_app::capabilities::account::AccountUpsert;
use pfip_app::capabilities::asset::AssetUpsert;
use pfip_app::capabilities::connections::{
    ConnectionKind, ConnectionList, ConnectionListInput, WalletBalanceGet, WalletBalanceGetInput,
};
use pfip_app::connections::run_wallet_sync;
use pfip_app::{
    AlertFilter, AppErrorCode, CapabilityRegistry, ChainReadFailure, Level, StoreExt, TokenProfile,
    Toolset,
};
use pfip_domain::chain::Network;
use pfip_domain::{
    AccountKind, AlertKind, AlertStatus, AssetKind, AssetStatus, InstitutionKind, WalletStatus,
};
use serde_json::json;

use phase8_common::*;

/// Monday 2026-12-07 23:10 UTC, 20:10 in São Paulo.
const RUN_AT: &str = "2026-12-07T23:10:00Z";

struct Wallet {
    env: Env,
    account_id: i64,
    eth: i64,
    usd: i64,
}

/// A wallet account with one address on Ethereum and Polygon, ETHD (native on Ethereum) and
/// USDD (a token on both), and 1.5 ETHD bought in the ledger.
async fn wallet() -> Wallet {
    let env = env_at(RUN_AT);
    let inst = institution(&env.service, "Carteira Própria", InstitutionKind::Wallet).await;
    let account_id = account(
        &env.service,
        inst,
        "Carteira Fria",
        AccountKind::CryptoWallet,
        wallet_refs(),
    )
    .await;
    let eth = asset(
        &env.service,
        AssetKind::Crypto,
        "ETHD",
        json!({ "chains": { "ethereum": "native" } }),
    )
    .await;
    let usd = asset(
        &env.service,
        AssetKind::Stablecoin,
        "USDD",
        json!({ "chains": { "ethereum": TOKEN_CONTRACT, "polygon": TOKEN_CONTRACT } }),
    )
    .await;
    buy(&env.service, account_id, eth, date(2026, 12, 1), "1.5").await;
    Wallet {
        env,
        account_id,
        eth,
        usd,
    }
}

async fn live_mismatch_alerts(env: &Env) -> Vec<pfip_app::AlertRecord> {
    env.store
        .with_read(|r| {
            r.list_alerts(&AlertFilter {
                kind: Some(AlertKind::WalletMismatch),
                statuses: vec![AlertStatus::Open, AlertStatus::Seen, AlertStatus::Dismissed],
                ..AlertFilter::default()
            })
        })
        .await
        .expect("alerts")
}

async fn usage_units(env: &Env, provider: &str) -> i64 {
    let provider = provider.to_string();
    env.store
        .with_read(move |r| {
            Ok(r.list_market_usage(Some("2026-12"))?
                .into_iter()
                .find(|u| u.source == provider)
                .map(|u| u.calls)
                .unwrap_or(0))
        })
        .await
        .expect("usage")
}

// ============================================================================
// 1. Registry
// ============================================================================

#[test]
fn registry_phase8_adds_the_two_connection_reads() {
    let reg = CapabilityRegistry::phase8();
    assert_eq!(reg.len(), 83);
    assert_eq!(
        CapabilityRegistry::current().len(),
        84,
        "phase 9 adds pluggy_investment_link"
    );
    assert_eq!(reg.list().iter().filter(|c| c.http).count(), 55);
    for name in ["wallet_balance_get", "connection_list"] {
        let meta = reg.get(name).expect("registered");
        assert_eq!(meta.level, Level::Read, "{name}");
        assert_eq!(meta.toolset, Toolset::Connections, "{name}");
        assert_eq!(meta.phase, 8, "{name}");
        assert!(meta.http, "{name}");
        assert!(!meta.scenario, "{name}: reads of the real world only");
        for profile in [
            TokenProfile::Full,
            TokenProfile::ReadOnly,
            TokenProfile::Unattended,
        ] {
            assert!(profile.allows(name, meta.level), "{name} / {profile:?}");
        }
    }
    let wallet = reg.get("wallet_balance_get").unwrap();
    assert!(wallet.open_world_hint, "refresh reaches the providers");
    assert!(wallet.description.contains("refresh"));
    assert!(wallet.description.contains("endereço"));
}

// ============================================================================
// 2. Registration rules
// ============================================================================

#[tokio::test]
async fn account_upsert_validates_wallet_addresses() {
    let env = env_at(RUN_AT);
    let inst = institution(&env.service, "Carteira Própria", InstitutionKind::Wallet).await;
    let upsert = |refs: serde_json::Value, kind: AccountKind| {
        let service = env.service.clone();
        async move {
            service
                .execute::<AccountUpsert>(
                    actor(),
                    TokenProfile::Full,
                    account_input(inst, "Carteira", kind, refs),
                )
                .await
        }
    };

    // Only on `crypto_wallet`.
    let err = upsert(wallet_refs(), AccountKind::CryptoExchange)
        .await
        .unwrap_err();
    assert_eq!(err.code, AppErrorCode::NotSupported);
    assert_eq!(err.field.as_deref(), Some("external_refs.wallet"));

    // Closed list of networks.
    let err = upsert(
        json!({ "wallet": { "addresses": [ { "network": "dogechain", "address": WALLET_ADDRESS } ] } }),
        AccountKind::CryptoWallet,
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, AppErrorCode::ValidationFailed);
    assert_eq!(
        err.field.as_deref(),
        Some("external_refs.wallet.addresses[0].network")
    );
    assert!(
        err.message.contains("ethereum"),
        "lists the accepted networks"
    );

    // Address checked per network, and never echoed.
    let bad = "0x00000000000000000000000000000000000000zz";
    let err = upsert(
        json!({ "wallet": { "addresses": [ { "network": "ethereum", "address": bad } ] } }),
        AccountKind::CryptoWallet,
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, AppErrorCode::ValidationFailed);
    assert_eq!(
        err.field.as_deref(),
        Some("external_refs.wallet.addresses[0].address")
    );
    assert!(!err.message.contains(bad));

    // The same address twice on one network (case does not matter on EVM).
    let err = upsert(
        json!({ "wallet": { "addresses": [
            { "network": "ethereum", "address": WALLET_ADDRESS },
            { "network": "ethereum", "address": WALLET_ADDRESS.to_ascii_uppercase().replace("0X", "0x") }
        ] } }),
        AccountKind::CryptoWallet,
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, AppErrorCode::ValidationFailed);
    assert_eq!(
        err.field.as_deref(),
        Some("external_refs.wallet.addresses[1].address")
    );
    assert_no_address(&err.message);

    // Missing list.
    let err = upsert(json!({ "wallet": {} }), AccountKind::CryptoWallet)
        .await
        .unwrap_err();
    assert_eq!(err.code, AppErrorCode::ValidationFailed);

    // The same EVM address on two networks is two items: accepted. Other keys stay free.
    let mut refs = wallet_refs();
    refs["aliases"] = json!(["carteira fria"]);
    let created = upsert(refs, AccountKind::CryptoWallet)
        .await
        .expect("valid");
    assert_eq!(created.account.kind, AccountKind::CryptoWallet);
}

#[tokio::test]
async fn account_upsert_validates_bitcoin_and_solana_addresses() {
    let env = env_at(RUN_AT);
    let inst = institution(&env.service, "Carteira Fria", InstitutionKind::Wallet).await;
    let upsert = |name: &'static str, network: &'static str, address: &'static str| {
        let service = env.service.clone();
        async move {
            service
                .execute::<AccountUpsert>(
                    actor(),
                    TokenProfile::Full,
                    account_input(
                        inst,
                        name,
                        AccountKind::CryptoWallet,
                        json!({ "wallet": { "addresses": [ { "network": network, "address": address } ] } }),
                    ),
                )
                .await
        }
    };

    // Public test vectors: BIP-173 (Bech32), BIP-350 (Bech32m), Base58Check P2PKH and P2SH,
    // and a Solana program id (32 bytes in Base58).
    let accepted = [
        (
            "Bech32",
            "bitcoin",
            "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4",
        ),
        (
            "Bech32m",
            "bitcoin",
            "bc1p0xlxvlhemja6c4dqv22uapctqupfhlxm9h8z3k2e72q4k9hcz7vqzk5jj0",
        ),
        ("P2PKH", "bitcoin", "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNa"),
        ("P2SH", "bitcoin", "3J98t1WpEZ73CNmQviecrnyiWrnqRhWNLy"),
        (
            "Solana",
            "solana",
            "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA",
        ),
    ];
    for (name, network, address) in accepted {
        upsert(name, network, address)
            .await
            .unwrap_or_else(|e| panic!("{name} must be accepted: {}", e.message));
    }

    let refused = [
        // Bech32 with one character changed: wrong checksum.
        ("bitcoin", "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t5"),
        // Testnet address.
        (
            "bitcoin",
            "tb1qrp33g0q5c5txsp9arysrx4k6zdkfs4nce4xj0gdcccefvpysxf3q0sl5k7",
        ),
        // Base58Check with one character changed: wrong checksum.
        ("bitcoin", "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNb"),
        // An EVM address is not a Bitcoin address.
        ("bitcoin", WALLET_ADDRESS),
        // Not Base58.
        ("solana", "0OIl"),
        // An EVM address is not a Solana address.
        ("solana", WALLET_ADDRESS),
    ];
    for (network, address) in refused {
        let err = upsert("Recusada", network, address)
            .await
            .expect_err("invalid address must be refused");
        assert_eq!(err.code, AppErrorCode::ValidationFailed, "{network}");
        assert_eq!(
            err.field.as_deref(),
            Some("external_refs.wallet.addresses[0].address"),
            "{network}"
        );
        assert!(
            !err.message.contains(address),
            "the message never echoes the address"
        );
    }
}

#[tokio::test]
async fn account_upsert_validates_the_coinbase_flag() {
    let env = env_at(RUN_AT);
    let inst = institution(&env.service, "Coinbase", InstitutionKind::CryptoExchange).await;
    let upsert = |refs: serde_json::Value, kind: AccountKind| {
        let service = env.service.clone();
        async move {
            service
                .execute::<AccountUpsert>(
                    actor(),
                    TokenProfile::Full,
                    account_input(inst, "Coinbase", kind, refs),
                )
                .await
        }
    };
    let err = upsert(
        json!({ "coinbase": { "sync": true } }),
        AccountKind::CryptoWallet,
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, AppErrorCode::NotSupported);
    assert_eq!(err.field.as_deref(), Some("external_refs.coinbase"));

    let err = upsert(
        json!({ "coinbase": { "sync": "sim" } }),
        AccountKind::CryptoExchange,
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, AppErrorCode::ValidationFailed);
    assert_eq!(err.field.as_deref(), Some("external_refs.coinbase.sync"));

    let err = upsert(json!({ "coinbase": true }), AccountKind::CryptoExchange)
        .await
        .unwrap_err();
    assert_eq!(err.code, AppErrorCode::ValidationFailed);

    upsert(
        json!({ "coinbase": { "sync": true, "auto_commit": false } }),
        AccountKind::CryptoExchange,
    )
    .await
    .expect("valid flag");
}

#[tokio::test]
async fn asset_upsert_validates_chains() {
    let env = env_at(RUN_AT);
    let upsert = |input: pfip_app::capabilities::asset::AssetUpsertInput| {
        let service = env.service.clone();
        async move {
            service
                .execute::<AssetUpsert>(actor(), TokenProfile::Full, input)
                .await
        }
    };

    // Only `crypto` and `stablecoin`.
    let err = upsert(asset_input(
        AssetKind::StockBr,
        "ACAO3",
        json!({ "chains": { "ethereum": "native" } }),
    ))
    .await
    .unwrap_err();
    assert_eq!(err.code, AppErrorCode::NotSupported);
    assert_eq!(err.field.as_deref(), Some("identifiers.chains"));

    // Closed list of networks; a valid contract per network; Bitcoin has no contracts.
    for (chains, field) in [
        (
            json!({ "dogechain": "native" }),
            "identifiers.chains.dogechain",
        ),
        (
            json!({ "ethereum": "0x1234" }),
            "identifiers.chains.ethereum",
        ),
        (
            json!({ "bitcoin": TOKEN_CONTRACT }),
            "identifiers.chains.bitcoin",
        ),
        (json!({ "ethereum": 1 }), "identifiers.chains.ethereum"),
        (json!(["ethereum"]), "identifiers.chains"),
    ] {
        let err = upsert(asset_input(
            AssetKind::Crypto,
            "XYZD",
            json!({ "chains": chains }),
        ))
        .await
        .unwrap_err();
        assert_eq!(err.code, AppErrorCode::ValidationFailed, "{chains}");
        assert_eq!(err.field.as_deref(), Some(field), "{chains}");
    }

    let eth = upsert(asset_input(
        AssetKind::Crypto,
        "ETHD",
        json!({ "chains": { "ethereum": "native", "base": "native" } }),
    ))
    .await
    .expect("native on two networks")
    .asset;
    let usd = upsert(asset_input(
        AssetKind::Stablecoin,
        "USDD",
        json!({ "chains": { "ethereum": TOKEN_CONTRACT } }),
    ))
    .await
    .expect("token")
    .asset;

    // One `native` per network among the active assets.
    let err = upsert(asset_input(
        AssetKind::Crypto,
        "ETH2D",
        json!({ "chains": { "base": "native" } }),
    ))
    .await
    .unwrap_err();
    assert_eq!(err.code, AppErrorCode::Conflict);
    assert_eq!(err.field.as_deref(), Some("identifiers.chains.base"));
    assert!(err.message.contains(&format!("id={}", eth.id)));

    // One asset per contract (case does not matter on EVM).
    let err = upsert(asset_input(
        AssetKind::Stablecoin,
        "USD2D",
        json!({ "chains": { "ethereum": TOKEN_CONTRACT.to_ascii_uppercase().replace("0X", "0x") } }),
    ))
    .await
    .unwrap_err();
    assert_eq!(err.code, AppErrorCode::Conflict);
    assert_eq!(err.field.as_deref(), Some("identifiers.chains.ethereum"));
    assert!(err.message.contains(&format!("id={}", usd.id)));

    // Updating the asset itself is not a conflict with itself.
    let mut same = asset_input(
        AssetKind::Crypto,
        "ETHD",
        json!({ "chains": { "ethereum": "native" } }),
    );
    same.id = Some(eth.id);
    upsert(same).await.expect("update keeps its own native");

    // An inactive asset may repeat a native: only active assets count.
    let mut inactive = asset_input(
        AssetKind::Crypto,
        "OLDD",
        json!({ "chains": { "ethereum": "native" } }),
    );
    inactive.status = Some(AssetStatus::Inactive);
    upsert(inactive)
        .await
        .expect("inactive asset is not compared");
}

// ============================================================================
// 3. wallet_sync
// ============================================================================

#[tokio::test]
async fn wallet_sync_is_skipped_without_wallets() {
    let env = env_at(RUN_AT);
    let summary = run_wallet_sync(&env.service).await.expect("skipped is ok");
    assert_eq!(summary["skipped"], true);
    assert!(
        summary["reason"]
            .as_str()
            .unwrap()
            .contains("crypto_wallet")
    );
    assert_eq!(env.port.chain_calls(), 0);
}

#[tokio::test]
async fn wallet_sync_records_readings_usage_and_opens_the_mismatch_alert() {
    let w = wallet().await;
    let env = &w.env;
    // 100 units already spent this month: the budget sent to the reader carries them.
    env.store
        .with_write(false, |tx| {
            tx.increment_market_usage("alchemy", "2026-12", 100)
        })
        .await
        .unwrap();
    env.port.set_balance(w.eth, Network::Ethereum, "1.5");
    env.port.set_balance(w.usd, Network::Ethereum, "10");

    let summary = run_wallet_sync(&env.service).await.expect("wallet_sync");
    assert_eq!(summary["accounts"], 1);
    assert_eq!(summary["networks_read"], 2);
    // ETHD on Ethereum, USDD on Ethereum and on Polygon.
    assert_eq!(summary["readings"], 3);
    assert_eq!(summary["partial"], false);
    assert_eq!(summary["statuses"]["match"], 1);
    assert_eq!(summary["statuses"]["not_in_ledger"], 1);
    let text = summary.to_string();
    assert_no_address(&text);
    assert!(!text.contains("1.5"), "no quantity in the summary: {text}");

    // One query per address and network; the address only goes to the port.
    let queries = env.port.queries();
    assert_eq!(queries.len(), 2);
    assert!(queries.iter().all(|q| q.address == WALLET_ADDRESS));
    let ethereum = queries
        .iter()
        .find(|q| q.network == Network::Ethereum)
        .unwrap();
    assert_eq!(ethereum.native_asset_id, Some(w.eth));
    assert_eq!(ethereum.tokens.len(), 1);
    assert_eq!(ethereum.tokens[0].contract, TOKEN_CONTRACT);
    let polygon = queries
        .iter()
        .find(|q| q.network == Network::Polygon)
        .unwrap();
    assert_eq!(polygon.native_asset_id, None);
    assert!(!format!("{ethereum:?}").contains(WALLET_ADDRESS));

    let budget = &env.port.budgets()[0];
    let alchemy = budget.iter().find(|b| b.provider == "alchemy").unwrap();
    assert_eq!((alchemy.used, alchemy.cap), (100, 7_500_000));

    // Units spent, by provider and month.
    assert_eq!(usage_units(env, "alchemy").await, 100 + 2 * 10);

    // The readings, by account, asset and network.
    let readings = env
        .store
        .with_read(|r| r.latest_wallet_readings(None))
        .await
        .unwrap();
    assert_eq!(readings.len(), 3);
    assert!(readings.iter().all(|r| r.read_at == RUN_AT));
    assert!(
        readings
            .iter()
            .any(|r| r.asset_id == w.eth && r.quantity == dec("1.5") && r.provider == "alchemy")
    );

    // USDD on the chain and not in the ledger: one alert, by the routine.
    let alerts = live_mismatch_alerts(env).await;
    assert_eq!(alerts.len(), 1);
    assert_eq!(
        alerts[0].group_key,
        format!("wallet_mismatch:{}:{}", w.account_id, w.usd)
    );
    assert_eq!(alerts[0].created_by, "system:wallet_sync");
    assert_no_address(&alerts[0].body);
    assert_no_address(&alerts[0].data.to_string());
}

#[tokio::test]
async fn wallet_sync_keeps_the_alert_while_unreadable_and_resolves_it_on_match() {
    let w = wallet().await;
    let env = &w.env;
    env.port.set_balance(w.eth, Network::Ethereum, "1.5");
    env.port.set_balance(w.usd, Network::Ethereum, "10");
    run_wallet_sync(&env.service).await.expect("first run");
    assert_eq!(live_mismatch_alerts(env).await.len(), 1);

    // Ethereum limits the USDD call: partial run, the alert stays as it was.
    env.port
        .set_failure(w.usd, Network::Ethereum, ChainReadFailure::RateLimited);
    let summary = run_wallet_sync(&env.service).await.expect("partial run");
    assert_eq!(summary["partial"], true);
    assert_eq!(
        summary["failures"],
        json!([{ "network": "ethereum", "reason": "rate_limited", "assets": 1 }])
    );
    let alerts = live_mismatch_alerts(env).await;
    assert_eq!(alerts.len(), 1, "unreadable keeps the alert");
    assert_eq!(alerts[0].status, AlertStatus::Open);

    // The person records the USDD; the next reading matches and resolves the alert.
    buy(&env.service, w.account_id, w.usd, date(2026, 12, 2), "10").await;
    env.port.set_balance(w.usd, Network::Ethereum, "10");
    let summary = run_wallet_sync(&env.service).await.expect("third run");
    assert_eq!(summary["statuses"]["match"], 2);
    assert!(live_mismatch_alerts(env).await.is_empty());
}

#[tokio::test]
async fn wallet_sync_total_failure_is_a_retryable_error_that_still_records_usage() {
    let w = wallet().await;
    let env = &w.env;
    for network in [Network::Ethereum, Network::Polygon] {
        env.port
            .set_failure(w.eth, network, ChainReadFailure::Unavailable);
        env.port
            .set_failure(w.usd, network, ChainReadFailure::Unavailable);
    }
    let err = run_wallet_sync(&env.service).await.unwrap_err();
    assert_eq!(err.code, AppErrorCode::Internal, "the scheduler retries it");
    assert!(err.message.contains("ethereum (unavailable)"));
    assert_no_address(&err.message);
    let readings = env
        .store
        .with_read(|r| r.latest_wallet_readings(None))
        .await
        .unwrap();
    assert!(readings.is_empty());
    assert_eq!(usage_units(env, "alchemy").await, 20);
}

#[tokio::test]
async fn wallet_sync_without_any_provider_is_skipped_and_calls_nobody() {
    let w = wallet().await;
    let env = &w.env;
    env.port.set_provider(Network::Ethereum, None);
    env.port.set_provider(Network::Polygon, None);
    let summary = run_wallet_sync(&env.service).await.expect("skipped is ok");
    assert_eq!(summary["skipped"], true);
    let reason = summary["reason"].as_str().unwrap();
    assert!(reason.contains("provedor"), "{reason}");
    assert!(reason.contains("pfip secret set alchemy"), "{reason}");
    assert!(reason.contains("[connections.rpc]"), "{reason}");
    assert_eq!(env.port.chain_calls(), 0);
    let readings = env
        .store
        .with_read(|r| r.latest_wallet_readings(None))
        .await
        .unwrap();
    assert!(readings.is_empty());
    assert_eq!(usage_units(env, "alchemy").await, 0);
}

#[tokio::test]
async fn wallet_sync_with_only_unconfigured_networks_to_read_is_ok_and_partial() {
    // Base has a provider but no asset to read there; Ethereum has assets and no provider.
    let env = env_at(RUN_AT);
    let inst = institution(&env.service, "Carteira Própria", InstitutionKind::Wallet).await;
    account(
        &env.service,
        inst,
        "Carteira Base",
        AccountKind::CryptoWallet,
        json!({ "wallet": { "addresses": [
            { "network": "ethereum", "address": WALLET_ADDRESS },
            { "network": "base", "address": WALLET_ADDRESS }
        ] } }),
    )
    .await;
    asset(
        &env.service,
        AssetKind::Crypto,
        "ETHD",
        json!({ "chains": { "ethereum": "native" } }),
    )
    .await;
    env.port.set_provider(Network::Ethereum, None);
    env.port.set_provider(Network::Base, Some("alchemy"));

    let summary = run_wallet_sync(&env.service).await.expect("ok, partial");
    assert_eq!(summary["partial"], true);
    assert_eq!(summary["readings"], 0);
    assert_eq!(
        summary["failures"],
        json!([{ "network": "ethereum", "reason": "not_configured", "assets": 1 }])
    );
    assert_eq!(
        env.port.chain_calls(),
        0,
        "nothing to ask the Base provider"
    );
}

#[tokio::test]
async fn wallet_sync_with_one_network_unconfigured_is_partial() {
    let w = wallet().await;
    let env = &w.env;
    env.port.set_provider(Network::Polygon, None);
    env.port.set_balance(w.eth, Network::Ethereum, "1.5");
    let summary = run_wallet_sync(&env.service).await.expect("partial");
    assert_eq!(summary["partial"], true);
    assert_eq!(
        summary["failures"],
        json!([{ "network": "polygon", "reason": "not_configured", "assets": 1 }])
    );
    // Only Ethereum went to the reader.
    assert!(
        env.port
            .queries()
            .iter()
            .all(|q| q.network == Network::Ethereum)
    );
}

// ============================================================================
// 4. wallet_balance_get and connection_list
// ============================================================================

async fn balances(
    env: &Env,
    input: WalletBalanceGetInput,
) -> pfip_app::capabilities::connections::WalletBalanceGetOutput {
    env.service
        .execute::<WalletBalanceGet>(actor(), TokenProfile::ReadOnly, input)
        .await
        .expect("wallet_balance_get")
}

#[tokio::test]
async fn wallet_balance_get_without_reading_suggests_the_routine() {
    let w = wallet().await;
    let out = balances(&w.env, WalletBalanceGetInput::default()).await;
    assert!(!out.refreshed);
    assert_eq!(out.accounts.len(), 1);
    let account = &out.accounts[0];
    assert_eq!(account.read_at, None);
    assert!(account.assets.is_empty());
    assert!(
        account
            .suggestion
            .as_deref()
            .unwrap()
            .contains("wallet_sync")
    );
}

#[tokio::test]
async fn wallet_balance_get_reports_the_stored_reading() {
    let w = wallet().await;
    let env = &w.env;
    env.port.set_balance(w.eth, Network::Ethereum, "1.25");
    env.port.set_balance(w.usd, Network::Polygon, "3.50");
    run_wallet_sync(&env.service).await.expect("wallet_sync");

    let out = balances(
        env,
        WalletBalanceGetInput {
            account_id: Some(w.account_id),
            refresh: false,
        },
    )
    .await;
    let account = &out.accounts[0];
    assert_eq!(account.read_at.as_deref(), Some(RUN_AT));
    let eth = account.assets.iter().find(|a| a.asset_id == w.eth).unwrap();
    assert_eq!(eth.status, WalletStatus::Mismatch);
    assert_eq!(eth.chain_quantity, Some(dec("1.25")));
    assert_eq!(eth.ledger_quantity, dec("1.5"));
    assert_eq!(eth.difference, Some(dec("-0.25")));
    assert_eq!(eth.networks.len(), 1);
    assert_eq!(eth.networks[0].network, "ethereum");
    assert_eq!(eth.networks[0].block_ref.as_deref(), Some("1000"));
    let usd = account.assets.iter().find(|a| a.asset_id == w.usd).unwrap();
    assert_eq!(usd.status, WalletStatus::NotInLedger);
    assert_eq!(usd.chain_quantity, Some(dec("3.50")));
    let text = serde_json::to_string(&out).unwrap();
    assert_no_address(&text);
    assert!(
        text.contains("\"chain_quantity\":\"1.25\""),
        "decimals as text"
    );
}

#[tokio::test]
async fn wallet_balance_get_refresh_reads_now_and_writes_nothing() {
    let w = wallet().await;
    let env = &w.env;
    env.port.set_balance(w.eth, Network::Ethereum, "1.5");
    run_wallet_sync(&env.service).await.expect("wallet_sync");
    let readings_before = env
        .store
        .with_read(|r| r.latest_wallet_readings(None))
        .await
        .unwrap();
    let audit_before = env
        .store
        .with_read(|r| r.list_audit_entries(&Default::default()))
        .await
        .unwrap()
        .len();
    let usage_before = usage_units(env, "alchemy").await;

    // The chain changed; Polygon lost its provider.
    env.port.set_balance(w.eth, Network::Ethereum, "2");
    env.port.set_provider(Network::Polygon, None);
    let out = balances(
        env,
        WalletBalanceGetInput {
            account_id: None,
            refresh: true,
        },
    )
    .await;
    assert!(out.refreshed);
    let account = &out.accounts[0];
    assert_eq!(account.read_at.as_deref(), Some(RUN_AT));
    let eth = account.assets.iter().find(|a| a.asset_id == w.eth).unwrap();
    assert_eq!(eth.chain_quantity, Some(dec("2")));
    assert_eq!(eth.status, WalletStatus::Mismatch);
    let polygon: Vec<_> = account
        .unreadable
        .iter()
        .filter(|u| u.network == "polygon")
        .collect();
    assert_eq!(polygon.len(), 1);
    assert_eq!(polygon[0].reason, ChainReadFailure::NotConfigured);
    assert!(polygon[0].message.contains("alchemy"));
    assert_no_address(&serde_json::to_string(&out).unwrap());

    // Nothing was written: no reading, no alert, no usage, no audit entry.
    let readings_after = env
        .store
        .with_read(|r| r.latest_wallet_readings(None))
        .await
        .unwrap();
    assert_eq!(readings_after, readings_before);
    assert!(live_mismatch_alerts(env).await.is_empty());
    assert_eq!(usage_units(env, "alchemy").await, usage_before);
    let audit_after = env
        .store
        .with_read(|r| r.list_audit_entries(&Default::default()))
        .await
        .unwrap()
        .len();
    assert_eq!(audit_after, audit_before);
}

#[tokio::test]
async fn wallet_balance_get_refuses_accounts_without_connection() {
    let w = wallet().await;
    let env = &w.env;
    let inst = institution(&env.service, "Corretora", InstitutionKind::Broker).await;
    let other = account(
        &env.service,
        inst,
        "Conta Comum",
        AccountKind::Brokerage,
        json!({}),
    )
    .await;
    let err = env
        .service
        .execute::<WalletBalanceGet>(
            actor(),
            TokenProfile::ReadOnly,
            WalletBalanceGetInput {
                account_id: Some(other),
                refresh: false,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, AppErrorCode::ValidationFailed);
    assert_eq!(err.field.as_deref(), Some("account_id"));

    let err = env
        .service
        .execute::<WalletBalanceGet>(
            actor(),
            TokenProfile::ReadOnly,
            WalletBalanceGetInput {
                account_id: Some(9_999),
                refresh: true,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, AppErrorCode::NotFound);
    assert_eq!(env.port.chain_calls(), 0);
}

#[tokio::test]
async fn connection_list_shows_presence_providers_runs_and_alerts_only() {
    let w = wallet().await;
    let env = &w.env;
    env.port.set_provider(Network::Polygon, None);
    env.port.set_balance(w.usd, Network::Ethereum, "10");
    run_wallet_sync(&env.service).await.expect("wallet_sync");
    env.store
        .with_write(false, |tx| {
            let run = tx.insert_routine_run("wallet_sync", "2026-12-07T23:10:00Z")?;
            tx.finish_routine_run(
                run.id,
                "2026-12-07T23:10:02Z",
                "ok",
                &json!({ "accounts": 1 }),
                None,
            )
        })
        .await
        .unwrap();
    // A Coinbase key is stored, but no account has `sync: true`.
    env.port.set_coinbase(Some(FakeCoinbase::read_only(
        Vec::new(),
        Default::default(),
    )));

    let out = env
        .service
        .execute::<ConnectionList>(actor(), TokenProfile::ReadOnly, ConnectionListInput {})
        .await
        .expect("connection_list");
    assert_eq!(out.connections.len(), 2);
    let wallet = &out.connections[0];
    assert_eq!(wallet.kind, ConnectionKind::Wallet);
    assert_eq!(wallet.account_id, Some(w.account_id));
    assert!(!wallet.configured, "polygon has no provider");
    let providers: Vec<(&str, Option<&str>)> = wallet
        .networks
        .iter()
        .map(|n| (n.network.as_str(), n.provider.as_deref()))
        .collect();
    assert_eq!(
        providers,
        vec![("ethereum", Some("alchemy")), ("polygon", None)]
    );
    assert_eq!(wallet.open_alerts.wallet_mismatch, 1);
    let last = wallet.last_run.as_ref().expect("last run");
    assert_eq!(last.status, "ok");

    let coinbase = &out.connections[1];
    assert_eq!(coinbase.kind, ConnectionKind::Coinbase);
    assert_eq!(coinbase.account_id, None);
    assert!(coinbase.configured);
    assert_eq!(coinbase.permissions, None, "not checked yet");

    let text = serde_json::to_string(&out).unwrap();
    assert_no_address(&text);
}

/// Section 2.16: with the Alchemy key (or a node in `[connections.rpc]`) and no wallet
/// account, the wallet shows once with `account_id: null`, like the stored Coinbase key, with
/// every accepted network and its provider. mempool.space needs no configuration and does not
/// count.
#[tokio::test]
async fn connection_list_shows_the_configured_wallet_without_account() {
    let env = env_at(RUN_AT);
    let list = || async {
        env.service
            .execute::<ConnectionList>(actor(), TokenProfile::ReadOnly, ConnectionListInput {})
            .await
            .expect("connection_list")
    };

    // The fake starts with the Alchemy key covering Ethereum and Polygon.
    let out = list().await;
    assert_eq!(out.connections.len(), 1, "{:?}", out.connections);
    let wallet = &out.connections[0];
    assert_eq!(wallet.kind, ConnectionKind::Wallet);
    assert_eq!(wallet.account_id, None);
    assert_eq!(wallet.account_name, None);
    assert!(!wallet.configured, "six networks have no provider");
    let networks: Vec<(&str, Option<&str>)> = wallet
        .networks
        .iter()
        .map(|n| (n.network.as_str(), n.provider.as_deref()))
        .collect();
    assert_eq!(
        networks,
        vec![
            ("ethereum", Some("alchemy")),
            ("arbitrum", None),
            ("optimism", None),
            ("base", None),
            ("polygon", Some("alchemy")),
            ("bnb", None),
            ("bitcoin", None),
            ("solana", None),
        ]
    );
    assert_eq!(wallet.permissions, None);
    assert_eq!(wallet.auto_commit, None);
    assert_eq!(wallet.last_run, None);
    assert_eq!(wallet.open_alerts.wallet_mismatch, 0);
    assert_eq!(wallet.open_alerts.batch_review, 0);

    // Every network with a provider: configured.
    for network in Network::ALL {
        let provider = if network == Network::Bitcoin {
            "mempool_space"
        } else {
            "alchemy"
        };
        env.port.set_provider(network, Some(provider));
    }
    assert!(list().await.connections[0].configured);

    // Only mempool.space, which needs no configuration: the wallet is not shown.
    for network in Network::ALL {
        env.port.set_provider(network, None);
    }
    env.port
        .set_provider(Network::Bitcoin, Some("mempool_space"));
    assert!(list().await.connections.is_empty());

    // A node in `[connections.rpc]` alone is configuration.
    env.port.set_provider(Network::Bnb, Some("rpc"));
    let out = list().await;
    assert_eq!(out.connections.len(), 1);
    assert_eq!(out.connections[0].account_id, None);

    // With a wallet account, the account-less entry gives way to the account.
    let inst = institution(&env.service, "Carteira Própria", InstitutionKind::Wallet).await;
    let account_id = account(
        &env.service,
        inst,
        "Carteira Fria",
        AccountKind::CryptoWallet,
        wallet_refs(),
    )
    .await;
    let out = list().await;
    assert_eq!(out.connections.len(), 1);
    assert_eq!(out.connections[0].account_id, Some(account_id));
    assert_no_address(&serde_json::to_string(&out).unwrap());
}

#[tokio::test]
async fn two_addresses_on_one_network_give_one_summed_reading() {
    let env = env_at(RUN_AT);
    let inst = institution(&env.service, "Carteira Própria", InstitutionKind::Wallet).await;
    let account_id = account(
        &env.service,
        inst,
        "Duas Carteiras",
        AccountKind::CryptoWallet,
        json!({ "wallet": { "addresses": [
            { "network": "ethereum", "address": WALLET_ADDRESS },
            { "network": "ethereum", "address": WALLET_ADDRESS_2 }
        ] } }),
    )
    .await;
    let eth = asset(
        &env.service,
        AssetKind::Crypto,
        "ETHD",
        json!({ "chains": { "ethereum": "native" } }),
    )
    .await;
    buy(&env.service, account_id, eth, date(2026, 12, 1), "1.5").await;
    // The fake answers the same balance at each address: 0.75 + 0.75.
    env.port.set_balance(eth, Network::Ethereum, "0.75");

    let summary = run_wallet_sync(&env.service).await.expect("wallet_sync");
    assert_eq!(summary["readings"], 1);
    assert_eq!(summary["statuses"]["match"], 1);
    assert_eq!(env.port.queries().len(), 2);
    let readings = env
        .store
        .with_read(|r| r.latest_wallet_readings(None))
        .await
        .unwrap();
    assert_eq!(readings.len(), 1);
    assert_eq!(readings[0].quantity, dec("1.5"));

    let out = env
        .service
        .execute::<WalletBalanceGet>(
            actor(),
            TokenProfile::ReadOnly,
            WalletBalanceGetInput::default(),
        )
        .await
        .unwrap();
    let asset = &out.accounts[0].assets[0];
    assert_eq!(asset.status, WalletStatus::Match);
    assert_eq!(asset.chain_quantity, Some(dec("1.5")));
}

/// The position compared is the one at the reading date, in São Paulo: an entry dated that day
/// counts, an entry dated the next day does not. The routine reads at 01:30 UTC on 2026-12-08,
/// still 22:30 on 2026-12-07 in São Paulo; the next-day entry is recorded later, and the stored
/// reading is looked at on 2026-12-09.
#[tokio::test]
async fn wallet_sync_compares_with_the_position_at_the_reading_date() {
    let env = env_at("2026-12-08T01:30:00Z");
    let inst = institution(&env.service, "Carteira Própria", InstitutionKind::Wallet).await;
    let account_id = account(
        &env.service,
        inst,
        "Carteira Fria",
        AccountKind::CryptoWallet,
        wallet_refs(),
    )
    .await;
    let eth = asset(
        &env.service,
        AssetKind::Crypto,
        "ETHD",
        json!({ "chains": { "ethereum": "native" } }),
    )
    .await;
    buy(&env.service, account_id, eth, date(2026, 12, 1), "1.5").await;
    // The reading date: counts.
    buy(&env.service, account_id, eth, date(2026, 12, 7), "0.5").await;
    env.port.set_balance(eth, Network::Ethereum, "2");

    let summary = run_wallet_sync(&env.service).await.expect("wallet_sync");
    assert_eq!(summary["statuses"]["match"], 1, "{summary}");
    assert!(live_mismatch_alerts(&env).await.is_empty());

    // Two days later, a buy dated the day after the reading: not part of that comparison.
    let later = service_at(&env, "2026-12-09T15:00:00Z");
    buy(&later, account_id, eth, date(2026, 12, 8), "1").await;
    let out = later
        .execute::<WalletBalanceGet>(
            actor(),
            TokenProfile::ReadOnly,
            WalletBalanceGetInput {
                account_id: Some(account_id),
                refresh: false,
            },
        )
        .await
        .expect("wallet_balance_get");
    let account = &out.accounts[0];
    assert_eq!(account.read_at.as_deref(), Some("2026-12-08T01:30:00Z"));
    let row = account
        .assets
        .iter()
        .find(|a| a.asset_id == eth)
        .expect("ETHD");
    assert_eq!(row.status, WalletStatus::Match);
    assert_eq!(row.ledger_quantity, dec("2"));
    assert_eq!(row.difference, Some(dec("0")));
}
