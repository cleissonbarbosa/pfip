//! Mock JSON-RPC/REST server and fixtures shared by the chain reader tests.
//! Addresses, contracts and the key are fictitious.

#![allow(dead_code, unused_imports)]

pub use std::str::FromStr;
pub use std::sync::{Arc, Mutex};

pub use axum::Router;
pub use axum::body::Bytes;
pub use axum::extract::State;
pub use axum::http::{HeaderValue, Method, StatusCode, Uri};
pub use axum::response::{IntoResponse, Response};
pub use pfip_connect::chain::evm::{BALANCE_OF_SELECTOR, DECIMALS_SELECTOR};
pub use pfip_connect::chain::solana::{TOKEN_2022_PROGRAM_ID, TOKEN_PROGRAM_ID};
pub use pfip_connect::{
    ChainBalance, ChainBudget, ChainFailure, ChainProviderConfig, ChainQuery, ChainReadOutcome,
    ChainReader, FailureReason, HttpChainReader, Network, PROVIDER_ALCHEMY, PROVIDER_MEMPOOL_SPACE,
    PROVIDER_RPC, ProviderUsage, SecretString, TokenQuery,
};
pub use rust_decimal::Decimal;
pub use serde_json::{Value, json};
pub use tokio::net::TcpListener;

pub const KEY: &str = "fake-alchemy-key-0123456789";
pub const EVM_OWNER: &str = "0x000000000000000000000000000000000000a11c";
pub const TOKEN_AA: &str = "0x00000000000000000000000000000000000000aa";
pub const TOKEN_BB: &str = "0x00000000000000000000000000000000000000bb";
pub const BTC_ADDRESS: &str = "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4";

pub const ETH: i64 = 10;
pub const SOL: i64 = 11;
pub const BTC: i64 = 12;
pub const TOKEN_A: i64 = 20;
pub const TOKEN_B: i64 = 21;
pub const TOKEN_C: i64 = 22;

pub fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).unwrap()
}

pub fn solana_key(byte: u8) -> String {
    bs58::encode([byte; 32]).into_string()
}

pub fn word(hex_value: &str) -> String {
    format!("0x{hex_value:0>64}")
}

// ---------------------------------------------------------------------------
// Mock server
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Request {
    pub http_method: Method,
    pub path: String,
    pub rpc_method: String,
    pub params: Value,
}

pub struct Reply {
    pub status: u16,
    pub body: String,
    pub retry_after: Option<&'static str>,
}

pub fn rpc_ok(result: Value) -> Reply {
    Reply {
        status: 200,
        body: json!({ "jsonrpc": "2.0", "id": 1, "result": result }).to_string(),
        retry_after: None,
    }
}

pub fn rpc_error(code: i64, message: &str) -> Reply {
    Reply {
        status: 200,
        body: json!({ "jsonrpc": "2.0", "id": 1, "error": { "code": code, "message": message } })
            .to_string(),
        retry_after: None,
    }
}

pub fn http(status: u16, body: &str) -> Reply {
    Reply {
        status,
        body: body.to_string(),
        retry_after: None,
    }
}

pub type Responder = Arc<dyn Fn(&Request) -> Reply + Send + Sync>;

#[derive(Clone)]
pub struct Mock {
    pub responder: Responder,
    pub requests: Arc<Mutex<Vec<Request>>>,
}

pub async fn handle(State(mock): State<Mock>, method: Method, uri: Uri, body: Bytes) -> Response {
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let request = Request {
        http_method: method,
        path: uri.path().to_string(),
        rpc_method: body
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        params: body.get("params").cloned().unwrap_or(Value::Null),
    };
    mock.requests.lock().unwrap().push(request.clone());
    let reply = (mock.responder)(&request);
    let mut response = (
        StatusCode::from_u16(reply.status).unwrap(),
        [("content-type", "application/json")],
        reply.body,
    )
        .into_response();
    if let Some(retry_after) = reply.retry_after {
        response
            .headers_mut()
            .insert("retry-after", HeaderValue::from_static(retry_after));
    }
    response
}

pub async fn spawn_mock(
    responder: impl Fn(&Request) -> Reply + Send + Sync + 'static,
) -> (String, Arc<Mutex<Vec<Request>>>) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let mock = Mock {
        responder: Arc::new(responder),
        requests: requests.clone(),
    };
    let app = Router::new().fallback(handle).with_state(mock);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}"), requests)
}

pub fn alchemy_config(base: &str) -> ChainProviderConfig {
    ChainProviderConfig {
        alchemy_api_key: Some(SecretString::new(KEY)),
        alchemy_base_url_override: Some(base.to_string()),
        mempool_base_url: base.to_string(),
        ..ChainProviderConfig::default()
    }
}

pub fn evm_query(network: Network, native: bool, tokens: &[(i64, &str)]) -> ChainQuery {
    ChainQuery {
        account_id: 1,
        network,
        address: EVM_OWNER.to_string(),
        native_asset_id: native.then_some(ETH),
        tokens: tokens
            .iter()
            .map(|(asset_id, contract)| TokenQuery {
                asset_id: *asset_id,
                contract: contract.to_string(),
            })
            .collect(),
    }
}

pub fn find_balance(outcome: &ChainReadOutcome, network: Network, asset_id: i64) -> &ChainBalance {
    outcome
        .balances
        .iter()
        .find(|b| b.network == network && b.asset_id == asset_id)
        .unwrap_or_else(|| panic!("no balance for {network} / {asset_id}"))
}

pub fn failure_of(outcome: &ChainReadOutcome, network: Network, asset_id: i64) -> FailureReason {
    outcome
        .failures
        .iter()
        .find(|f| f.network == network && f.asset_id == asset_id)
        .map(|f| f.reason)
        .unwrap_or_else(|| panic!("no failure for {network} / {asset_id}"))
}

pub fn usage_of(outcome: &ChainReadOutcome, provider: &str) -> Option<ProviderUsage> {
    outcome
        .usage
        .iter()
        .find(|u| u.provider == provider)
        .cloned()
}

/// A healthy EVM node: block 21 000 000 on Ethereum and 280 000 000 on
/// Arbitrum, 1.5 ETH on Ethereum and 0.25 ETH on Arbitrum, token AA with 6
/// decimals and 50 units, token BB with 18 decimals and a zero balance.
pub fn healthy_evm(request: &Request) -> Reply {
    let arbitrum = request.path.starts_with("/arb-mainnet/");
    match request.rpc_method.as_str() {
        "eth_blockNumber" => rpc_ok(json!(if arbitrum { "0x10b07600" } else { "0x1406f40" })),
        "eth_getBalance" => rpc_ok(json!(if arbitrum {
            "0x3782dace9d90000"
        } else {
            "0x14d1120d7b160000"
        })),
        "eth_call" => {
            let call = &request.params[0];
            let to = call["to"].as_str().unwrap();
            let data = call["data"].as_str().unwrap();
            match (to, data == DECIMALS_SELECTOR) {
                (TOKEN_AA, true) => rpc_ok(json!(word("6"))),
                (TOKEN_BB, true) => rpc_ok(json!(word("12"))),
                (TOKEN_AA, false) => rpc_ok(json!(word("2faf080"))),
                (TOKEN_BB, false) => rpc_ok(json!(word("0"))),
                _ => rpc_error(-32000, "execution reverted"),
            }
        }
        _ => http(404, "unknown"),
    }
}

pub fn btc_query() -> ChainQuery {
    ChainQuery {
        account_id: 3,
        network: Network::Bitcoin,
        address: BTC_ADDRESS.to_string(),
        native_asset_id: Some(BTC),
        tokens: vec![],
    }
}
