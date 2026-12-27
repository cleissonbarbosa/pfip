//! Coinbase client against a local HTTP server that checks every request's
//! JWT with the public half of a key generated in the test. No real network,
//! no real key: keys are generated at run time and ids are fictitious.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use jiff::Timestamp;
use jiff::civil::date;
use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, SigningKey, VerifyingKey};
use p256::elliptic_curve::Generate;
use p256::pkcs8::{EncodePrivateKey, LineEnding};
use pfip_connect::{
    CoinbaseApi, CoinbaseClient, CoinbaseCredentials, CoinbaseError, KeyPermissions, build_snapshot,
};
use serde_json::{Value, json};
use tokio::net::TcpListener;

const KEY_NAME: &str = "organizations/test-org/apiKeys/test-key-name";
const ACCOUNT_ID: &str = "00000000-0000-4000-8000-0000000000e1";

// ---------------------------------------------------------------------------
// Keys
// ---------------------------------------------------------------------------

struct TestKey {
    sec1_pem: String,
    pkcs8_pem: String,
    verifying: VerifyingKey,
}

fn test_key() -> TestKey {
    let secret = p256::SecretKey::generate();
    TestKey {
        sec1_pem: secret.to_sec1_pem(LineEnding::LF).unwrap().to_string(),
        pkcs8_pem: secret.to_pkcs8_pem(LineEnding::LF).unwrap().to_string(),
        verifying: *SigningKey::from(&secret).verifying_key(),
    }
}

/// A SEC 1 `ECPrivateKey` built by hand: version 1, a 32-byte scalar and the
/// named curve. Built at run time so that no key material sits in the tree.
fn sec1_pem_with_curve(curve_oid: &[u8]) -> String {
    let mut parameters = vec![0x06, u8::try_from(curve_oid.len()).unwrap()];
    parameters.extend_from_slice(curve_oid);
    let mut body = vec![0x02, 0x01, 0x01, 0x04, 0x20];
    body.extend_from_slice(&[0x11; 32]);
    body.push(0xa0);
    body.push(u8::try_from(parameters.len()).unwrap());
    body.extend_from_slice(&parameters);
    let mut der = vec![0x30, u8::try_from(body.len()).unwrap()];
    der.extend_from_slice(&body);
    p256::pkcs8::der::pem::encode_string("EC PRIVATE KEY", LineEnding::LF, &der).unwrap()
}

/// prime256v1 / P-256: 1.2.840.10045.3.1.7.
const P256_OID: [u8; 8] = [0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
/// secp256k1: 1.3.132.0.10.
const SECP256K1_OID: [u8; 5] = [0x2b, 0x81, 0x04, 0x00, 0x0a];

/// The Ed25519 private key example of RFC 8410, section 10.3 (a published test vector).
const RFC8410_ED25519_PKCS8_BASE64: &str =
    "MC4CAQAwBQYDK2VwBCIEINTuctv5E1hK1bbY8fdp+K06/nwoy/HU++CXqI9EdVhC";

fn ed25519_pem() -> String {
    format!(
        "-----BEGIN PRIVATE KEY-----\n{RFC8410_ED25519_PKCS8_BASE64}\n-----END PRIVATE KEY-----\n"
    )
}

// ---------------------------------------------------------------------------
// Mock server
// ---------------------------------------------------------------------------

struct Reply {
    status: u16,
    body: Value,
    retry_after: Option<&'static str>,
}

fn ok(body: Value) -> Reply {
    Reply {
        status: 200,
        body,
        retry_after: None,
    }
}

type Responder = Arc<dyn Fn(&str, &str) -> Reply + Send + Sync>;

#[derive(Clone)]
struct Mock {
    responder: Responder,
    verifying: VerifyingKey,
    host: Arc<Mutex<String>>,
    requests: Arc<Mutex<Vec<String>>>,
    jwt_problems: Arc<Mutex<Vec<String>>>,
    nonces: Arc<Mutex<BTreeSet<String>>>,
}

impl Mock {
    /// Checks the Bearer JWT against the request; returns a description of the
    /// first problem found.
    fn check_jwt(&self, headers: &HeaderMap, path: &str) -> Result<(), String> {
        let auth = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .ok_or("no Authorization header")?;
        let jwt = auth.strip_prefix("Bearer ").ok_or("not a Bearer token")?;
        let parts: Vec<&str> = jwt.split('.').collect();
        if parts.len() != 3 {
            return Err("JWT does not have three parts".into());
        }
        let decode = |part: &str| -> Result<Value, String> {
            let bytes = URL_SAFE_NO_PAD.decode(part).map_err(|_| "bad base64url")?;
            serde_json::from_slice(&bytes).map_err(|_| "bad JSON".to_string())
        };
        let header = decode(parts[0])?;
        let claims = decode(parts[1])?;

        if header["alg"] != "ES256" || header["typ"] != "JWT" || header["kid"] != KEY_NAME {
            return Err(format!("bad header {header}"));
        }
        let nonce = header["nonce"].as_str().ok_or("no nonce")?;
        if nonce.is_empty() || !self.nonces.lock().unwrap().insert(nonce.to_string()) {
            return Err("nonce missing or reused".into());
        }

        let host = self.host.lock().unwrap().clone();
        let expected_uri = format!("GET {host}{path}");
        if claims["uri"] != json!(expected_uri) {
            return Err(format!("uri claim {} != {expected_uri}", claims["uri"]));
        }
        if claims["iss"] != "cdp" || claims["sub"] != KEY_NAME {
            return Err("bad iss/sub".into());
        }
        let nbf = claims["nbf"].as_i64().ok_or("no nbf")?;
        let exp = claims["exp"].as_i64().ok_or("no exp")?;
        if exp - nbf != 120 {
            return Err("JWT is not valid for 120 seconds".into());
        }
        if (Timestamp::now().as_second() - nbf).abs() > 60 {
            return Err("nbf is not now".into());
        }

        let signature_bytes = URL_SAFE_NO_PAD
            .decode(parts[2])
            .map_err(|_| "bad signature encoding")?;
        let signature = Signature::from_slice(&signature_bytes).map_err(|_| "not r||s")?;
        self.verifying
            .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &signature)
            .map_err(|_| "signature does not verify".to_string())
    }
}

async fn handle(State(mock): State<Mock>, uri: Uri, headers: HeaderMap) -> Response {
    let path = uri.path().to_string();
    let query = uri.query().unwrap_or_default().to_string();
    mock.requests.lock().unwrap().push(if query.is_empty() {
        path.clone()
    } else {
        format!("{path}?{query}")
    });
    if let Err(problem) = mock.check_jwt(&headers, &path) {
        mock.jwt_problems.lock().unwrap().push(problem);
        return (StatusCode::UNAUTHORIZED, "invalid jwt").into_response();
    }
    let reply = (mock.responder)(&path, &query);
    let mut response = (
        StatusCode::from_u16(reply.status).unwrap(),
        [("content-type", "application/json")],
        reply.body.to_string(),
    )
        .into_response();
    if let Some(retry_after) = reply.retry_after {
        response
            .headers_mut()
            .insert("retry-after", HeaderValue::from_static(retry_after));
    }
    response
}

struct Harness {
    client: CoinbaseClient,
    base_url: String,
    requests: Arc<Mutex<Vec<String>>>,
    jwt_problems: Arc<Mutex<Vec<String>>>,
}

impl Harness {
    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }

    fn assert_jwts_valid(&self) {
        let problems = self.jwt_problems.lock().unwrap();
        assert!(problems.is_empty(), "JWT problems: {problems:?}");
    }
}

async fn spawn(responder: impl Fn(&str, &str) -> Reply + Send + Sync + 'static) -> Harness {
    let key = test_key();
    let mock = Mock {
        responder: Arc::new(responder),
        verifying: key.verifying,
        host: Arc::new(Mutex::new(String::new())),
        requests: Arc::new(Mutex::new(Vec::new())),
        jwt_problems: Arc::new(Mutex::new(Vec::new())),
        nonces: Arc::new(Mutex::new(BTreeSet::new())),
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    *mock.host.lock().unwrap() = addr.to_string();
    let requests = mock.requests.clone();
    let jwt_problems = mock.jwt_problems.clone();
    let app = Router::new().fallback(handle).with_state(mock);
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let creds = CoinbaseCredentials::new(KEY_NAME.to_string(), key.sec1_pem).unwrap();
    let base_url = format!("http://{addr}");
    let client = CoinbaseClient::new(creds, base_url.clone()).unwrap();
    Harness {
        client,
        base_url,
        requests,
        jwt_problems,
    }
}

fn permissions_body(can_view: bool, can_trade: bool, can_transfer: bool) -> Value {
    json!({
        "can_view": can_view,
        "can_trade": can_trade,
        "can_transfer": can_transfer,
        "portfolio_uuid": "00000000-0000-4000-8000-0000000000f1",
        "portfolio_type": "DEFAULT"
    })
}

// ---------------------------------------------------------------------------
// Credentials
// ---------------------------------------------------------------------------

#[test]
fn sec1_and_pkcs8_p256_keys_are_accepted() {
    let key = test_key();
    assert!(CoinbaseCredentials::new(KEY_NAME.into(), key.sec1_pem.clone()).is_ok());
    assert!(CoinbaseCredentials::new(KEY_NAME.into(), key.pkcs8_pem).is_ok());
    // Pasted from the JSON file Coinbase offers: literal "\n" escapes.
    let escaped = key.sec1_pem.trim().replace('\n', "\\n");
    assert!(CoinbaseCredentials::new(format!("  {KEY_NAME}\n"), escaped).is_ok());
    // The hand-built SEC 1 encoder produces a valid P-256 key.
    assert!(CoinbaseCredentials::new(KEY_NAME.into(), sec1_pem_with_curve(&P256_OID)).is_ok());
}

#[test]
fn ed25519_and_other_curves_are_refused() {
    let der = STANDARD.decode(RFC8410_ED25519_PKCS8_BASE64).unwrap();
    assert!(
        der.windows(5).any(|w| w == [0x06, 0x03, 0x2b, 0x65, 0x70]),
        "the vector carries the Ed25519 OID 1.3.101.112"
    );
    for pem in [
        ed25519_pem(),
        sec1_pem_with_curve(&SECP256K1_OID),
        "not a key".to_string(),
        String::new(),
    ] {
        let error = CoinbaseCredentials::new(KEY_NAME.into(), pem).unwrap_err();
        assert_eq!(error, CoinbaseError::UnsupportedKey);
        let message = error.to_string();
        assert!(message.contains("ECDSA"), "{message}");
        assert!(message.contains("ES256"), "{message}");
    }
}

#[test]
fn empty_key_name_is_refused() {
    let key = test_key();
    assert_eq!(
        CoinbaseCredentials::new("   ".into(), key.sec1_pem).unwrap_err(),
        CoinbaseError::EmptyKeyName
    );
}

#[test]
fn debug_hides_key_and_key_name() {
    let key = test_key();
    let creds = CoinbaseCredentials::new(KEY_NAME.into(), key.sec1_pem.clone()).unwrap();
    let text = format!("{creds:?}");
    assert!(!text.contains("test-key-name"));
    let body_line = key.sec1_pem.lines().nth(1).unwrap();
    assert!(!text.contains(body_line));
    let client = CoinbaseClient::new(creds, "https://api.coinbase.com").unwrap();
    assert!(!format!("{client:?}").contains("test-key-name"));
}

// ---------------------------------------------------------------------------
// Permissions
// ---------------------------------------------------------------------------

#[tokio::test]
async fn read_only_key_is_confirmed() {
    let harness = spawn(|path, _| {
        assert_eq!(path, "/api/v3/brokerage/key_permissions");
        ok(permissions_body(true, false, false))
    })
    .await;
    let permissions = harness.client.key_permissions().await.unwrap();
    assert_eq!(
        permissions,
        KeyPermissions {
            can_view: true,
            can_trade: false,
            can_transfer: false
        }
    );
    assert!(permissions.is_read_only());
    assert!(permissions.ensure_read_only().is_ok());
    harness.assert_jwts_valid();
    assert_eq!(
        harness.requests(),
        vec!["/api/v3/brokerage/key_permissions"]
    );
}

#[tokio::test]
async fn mock_rejects_a_jwt_signed_by_another_key() {
    let harness = spawn(|_, _| ok(permissions_body(true, false, false))).await;
    let other = CoinbaseCredentials::new(KEY_NAME.into(), test_key().sec1_pem).unwrap();
    let client = CoinbaseClient::new(other, harness.base_url.clone()).unwrap();
    assert_eq!(
        client.key_permissions().await.unwrap_err(),
        CoinbaseError::Unauthorized { status: 401 }
    );
    let problems = harness.jwt_problems.lock().unwrap();
    assert_eq!(problems.as_slice(), ["signature does not verify"]);
}

#[tokio::test]
async fn key_with_trade_is_refused() {
    let harness = spawn(|_, _| ok(permissions_body(true, true, false))).await;
    let permissions = harness.client.key_permissions().await.unwrap();
    assert!(!permissions.is_read_only());
    let error = permissions.ensure_read_only().unwrap_err();
    assert_eq!(
        error,
        CoinbaseError::KeyNotReadOnly {
            can_view: true,
            can_trade: true,
            can_transfer: false
        }
    );
    assert!(error.to_string().contains("View"));
    harness.assert_jwts_valid();
}

#[tokio::test]
async fn key_with_transfer_is_refused() {
    let harness = spawn(|_, _| ok(permissions_body(true, false, true))).await;
    let permissions = harness.client.key_permissions().await.unwrap();
    assert!(!permissions.is_read_only());
    assert!(matches!(
        permissions.ensure_read_only(),
        Err(CoinbaseError::KeyNotReadOnly {
            can_transfer: true,
            ..
        })
    ));
    harness.assert_jwts_valid();
}

#[tokio::test]
async fn permissions_without_a_field_are_malformed() {
    let harness = spawn(|_, _| ok(json!({ "can_view": true, "can_trade": false }))).await;
    assert!(matches!(
        harness.client.key_permissions().await,
        Err(CoinbaseError::Malformed { .. })
    ));
}

// ---------------------------------------------------------------------------
// Accounts
// ---------------------------------------------------------------------------

fn account(id: &str, kind: Option<&str>, code: &str, amount: &str) -> Value {
    let mut value = json!({
        "id": id,
        "name": format!("{code} Wallet"),
        "primary": true,
        "currency": { "code": code, "name": code, "type": "crypto" },
        "balance": { "amount": amount, "currency": code },
        "created_at": "2025-01-01T00:00:00Z",
        "resource": "account",
        "nested": { "kept": [1, 2, 3] }
    });
    if let Some(kind) = kind {
        value["type"] = json!(kind);
    }
    value
}

#[tokio::test]
async fn accounts_follow_next_uri_and_keep_only_read_types() {
    let page_one = vec![
        account("acc-btc", Some("wallet"), "BTC", "0.10000000"),
        account("acc-eth", Some("vault"), "ETH", "1.50000000"),
        account("acc-other", Some("multisig"), "ETH", "9.00000000"),
    ];
    let page_two = vec![
        account("acc-brl", Some("fiat"), "BRL", "100.00"),
        account("acc-untyped", None, "SOL", "3.0"),
    ];
    let (one, two) = (page_one.clone(), page_two.clone());
    let harness = spawn(move |path, query| {
        assert_eq!(path, "/v2/accounts");
        assert!(!query.contains("fetch_all"));
        if query.contains("starting_after=acc-other") {
            ok(json!({ "pagination": { "next_uri": null, "limit": 100 }, "data": two }))
        } else {
            ok(json!({
                "pagination": { "next_uri": "/v2/accounts?limit=100&starting_after=acc-other", "limit": 100 },
                "data": one
            }))
        }
    })
    .await;

    let accounts = harness.client.list_accounts().await.unwrap();

    assert_eq!(
        accounts,
        vec![
            page_one[0].clone(),
            page_one[1].clone(),
            page_two[0].clone()
        ],
        "raw objects, unchanged, in order"
    );
    assert_eq!(
        harness.requests(),
        vec![
            "/v2/accounts?limit=100",
            "/v2/accounts?limit=100&starting_after=acc-other"
        ]
    );
    harness.assert_jwts_valid();
}

#[tokio::test]
async fn next_uri_to_another_host_is_not_followed() {
    let harness = spawn(|_, _| {
        ok(json!({
            "pagination": { "next_uri": "https://other.example.test/v2/accounts?limit=100" },
            "data": []
        }))
    })
    .await;
    assert!(matches!(
        harness.client.list_accounts().await,
        Err(CoinbaseError::Malformed { .. })
    ));
    assert_eq!(harness.requests().len(), 1);
}

#[tokio::test]
async fn repeated_next_uri_is_malformed() {
    let harness = spawn(|_, _| {
        ok(json!({
            "pagination": { "next_uri": "/v2/accounts?limit=100&starting_after=x" },
            "data": []
        }))
    })
    .await;
    assert!(matches!(
        harness.client.list_accounts().await,
        Err(CoinbaseError::Malformed { .. })
    ));
    assert_eq!(harness.requests().len(), 2);
}

// ---------------------------------------------------------------------------
// Transactions
// ---------------------------------------------------------------------------

fn transaction(id: &str, created_at: &str) -> Value {
    json!({
        "id": id,
        "type": "buy",
        "status": "completed",
        "created_at": created_at,
        "amount": { "amount": "0.01000000", "currency": "BTC" },
        "native_amount": { "amount": "3000.00", "currency": "BRL" }
    })
}

fn transaction_pages() -> impl Fn(&str, &str) -> Reply + Send + Sync + 'static {
    let base = format!("/v2/accounts/{ACCOUNT_ID}/transactions");
    move |path, query| {
        assert_eq!(path, base);
        if query.contains("starting_after=tx-1") {
            ok(json!({
                "pagination": { "next_uri": null },
                "data": [ transaction("tx-0", "2026-11-20T09:00:00Z") ]
            }))
        } else if query.contains("starting_after=tx-4") {
            ok(json!({
                "pagination": { "next_uri": format!("{base}?limit=100&starting_after=tx-1") },
                "data": [
                    transaction("tx-3", "2026-12-01T00:30:00Z"),
                    // 01:00 at UTC+3 is 2026-11-30 in UTC: before `since`.
                    transaction("tx-2", "2026-12-01T01:00:00+03:00"),
                    transaction("tx-1", "2026-11-28T15:00:00Z")
                ]
            }))
        } else {
            ok(json!({
                "pagination": { "next_uri": format!("{base}?limit=100&starting_after=tx-4") },
                "data": [
                    transaction("tx-5", "2026-12-09T10:00:00Z"),
                    transaction("tx-4", "2026-12-05T10:00:00Z")
                ]
            }))
        }
    }
}

fn ids(transactions: &[Value]) -> Vec<&str> {
    transactions
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn transactions_stop_at_the_page_that_passes_since() {
    let harness = spawn(transaction_pages()).await;
    let transactions = harness
        .client
        .list_transactions(ACCOUNT_ID, Some(date(2026, 12, 1)))
        .await
        .unwrap();

    assert_eq!(ids(&transactions), vec!["tx-5", "tx-4", "tx-3"]);
    assert_eq!(transactions[0], transaction("tx-5", "2026-12-09T10:00:00Z"));
    let requests = harness.requests();
    assert_eq!(requests.len(), 2, "the third page is never read");
    assert_eq!(
        requests[0],
        format!("/v2/accounts/{ACCOUNT_ID}/transactions?limit=100")
    );
    harness.assert_jwts_valid();
}

#[tokio::test]
async fn transactions_without_since_read_the_whole_history() {
    let harness = spawn(transaction_pages()).await;
    let transactions = harness
        .client
        .list_transactions(ACCOUNT_ID, None)
        .await
        .unwrap();
    assert_eq!(
        ids(&transactions),
        vec!["tx-5", "tx-4", "tx-3", "tx-2", "tx-1", "tx-0"]
    );
    assert_eq!(harness.requests().len(), 3);
    harness.assert_jwts_valid();
}

#[tokio::test]
async fn invalid_account_id_is_not_sent() {
    let harness = spawn(transaction_pages()).await;
    assert_eq!(
        harness
            .client
            .list_transactions("../../api/v3/brokerage/orders", None)
            .await
            .unwrap_err(),
        CoinbaseError::InvalidAccountId
    );
    assert!(harness.requests().is_empty());
}

// ---------------------------------------------------------------------------
// HTTP errors
// ---------------------------------------------------------------------------

#[tokio::test]
async fn unauthorized_maps_without_echoing_secrets() {
    let harness = spawn(|_, _| Reply {
        status: 401,
        body: json!({ "error": format!("bad key {KEY_NAME} for {ACCOUNT_ID}") }),
        retry_after: None,
    })
    .await;
    let error = harness
        .client
        .list_transactions(ACCOUNT_ID, None)
        .await
        .unwrap_err();
    assert_eq!(error, CoinbaseError::Unauthorized { status: 401 });
    let text = format!("{error} {error:?}");
    assert!(!text.contains("test-key-name"));
    assert!(!text.contains(ACCOUNT_ID));
    assert!(!error.is_retryable());
}

#[tokio::test]
async fn rate_limit_maps_with_retry_after() {
    let harness = spawn(|_, _| Reply {
        status: 429,
        body: json!({ "message": "slow down" }),
        retry_after: Some("30"),
    })
    .await;
    let error = harness.client.list_accounts().await.unwrap_err();
    assert_eq!(
        error,
        CoinbaseError::RateLimited {
            retry_after_secs: Some(30)
        }
    );
    assert!(error.is_retryable());
    assert_eq!(harness.requests().len(), 1, "no automatic retry");
}

#[tokio::test]
async fn server_error_and_bad_json() {
    let harness = spawn(|path, _| {
        if path == "/v2/accounts" {
            Reply {
                status: 503,
                body: json!({}),
                retry_after: None,
            }
        } else {
            Reply {
                status: 200,
                body: json!("just a string"),
                retry_after: None,
            }
        }
    })
    .await;
    let error = harness.client.list_accounts().await.unwrap_err();
    assert!(matches!(error, CoinbaseError::Http { status: 503, .. }));
    assert!(error.is_retryable());
    assert!(matches!(
        harness.client.key_permissions().await,
        Err(CoinbaseError::Malformed { .. })
    ));
}

#[tokio::test]
async fn unreachable_server_is_a_transport_error() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let key = test_key();
    let creds = CoinbaseCredentials::new(KEY_NAME.into(), key.sec1_pem).unwrap();
    let client = CoinbaseClient::new(creds, base.clone()).unwrap();
    let error = client.key_permissions().await.unwrap_err();
    assert!(matches!(error, CoinbaseError::Transport { .. }));
    let text = error.to_string();
    assert!(!text.contains(&base));
    assert!(!text.contains("test-key-name"));
}

// ---------------------------------------------------------------------------
// Snapshot from a read
// ---------------------------------------------------------------------------

#[tokio::test]
async fn snapshot_of_a_read_keeps_the_api_objects() {
    let harness = spawn(transaction_pages()).await;
    let transactions = harness
        .client
        .list_transactions(ACCOUNT_ID, Some(date(2026, 12, 5)))
        .await
        .unwrap();
    let accounts = vec![account("acc-btc", Some("wallet"), "BTC", "0.10000000")];
    let read_at: Timestamp = "2026-12-10T23:05:00Z".parse().unwrap();
    let pairs: Vec<(String, Value)> = transactions
        .iter()
        .map(|t| (ACCOUNT_ID.to_string(), t.clone()))
        .collect();

    let document = build_snapshot(read_at, accounts.clone(), pairs);

    assert_eq!(document["format"], json!("pfip.coinbase_api.v1"));
    assert_eq!(document["read_at"], json!("2026-12-10T23:05:00Z"));
    assert_eq!(document["accounts"], json!(accounts));
    assert_eq!(
        document["transactions"],
        json!([
            { "account_id": ACCOUNT_ID, "transaction": transaction("tx-5", "2026-12-09T10:00:00Z") },
            { "account_id": ACCOUNT_ID, "transaction": transaction("tx-4", "2026-12-05T10:00:00Z") }
        ])
    );
}
