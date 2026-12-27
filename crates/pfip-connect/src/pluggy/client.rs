//! HTTP client of the Meu Pluggy API (`fase-9-open-finance.md`, section 2.3). Read-only: the
//! only POST is `/auth`; everything else is a GET of an item, its bank accounts, its
//! investments and the transactions of an investment.
//!
//! # Payment check (section 2.1)
//!
//! The Pluggy API reference was searched on 2026-12-10 for a read-only query that answers
//! `403 PAYMENT_INITIATION_NOT_ALLOWED` when payments are not enabled for the client. None is
//! documented: the listings of payment requests, intents, recipients, customers and Smart
//! Transfer pre-authorizations document only `200`, and the error-code reference ties
//! `PAYMENT_INITIATION_NOT_ALLOWED` to the creation of a payment intent
//! (`POST /payments/intents`), which the platform never calls. So [`PluggyApi::check`]
//! authenticates and answers [`PluggyPaymentCheck::NoCheck`]: only the written confirmation
//! from Pluggy stands.
//!
//! # Numbers
//!
//! Every response body goes through [`quote_json_numbers`] before `serde_json` reads it, so
//! each JSON number comes back as a JSON string with its original text (`1520.35`,
//! `1e-7`), and nothing passes through floating point.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use jiff::civil::Date;
use pfip_app::PluggyPaymentCheck;
use pfip_domain::{NumberTextError, quote_json_numbers};
use reqwest::header::HeaderValue;
use reqwest::{Client, RequestBuilder, StatusCode};
use serde_json::{Map, Value, json};
use tokio::sync::Mutex;

use super::credentials::PluggyCredentials;
use super::error::PluggyError;
use crate::http::{build_client, normalize_base_url, retry_after_secs, transport_kind};
use crate::secret::SecretString;

/// Production base URL of the Pluggy API.
pub const DEFAULT_PLUGGY_BASE_URL: &str = "https://api.pluggy.ai";

/// Age after which the API key is renewed before use. Pluggy issues keys valid for 2 hours
/// (`fase-9-open-finance.md`, section 2.1); renewing at 100 minutes leaves a margin.
pub const DEFAULT_KEY_MAX_AGE: Duration = Duration::from_secs(100 * 60);

/// Retries of one request answered with 429, after the first attempt.
pub const MAX_RATE_LIMIT_RETRIES: u32 = 3;

/// Longest wait before retrying a 429, whatever `Retry-After` asks for.
pub const DEFAULT_RATE_LIMIT_WAIT_CAP: Duration = Duration::from_secs(30);

/// Wait before retrying a 429 without a numeric `Retry-After`.
const DEFAULT_RETRY_WAIT_SECS: u64 = 1;

/// Safety bound on the pages followed per listing.
const MAX_PAGES: u64 = 1_000;

/// Longest item or investment id accepted in a path.
const MAX_ID_LEN: usize = 128;

/// Longest `next` cursor followed.
const MAX_CURSOR_LEN: usize = 4_096;

const API_KEY_HEADER: &str = "X-API-KEY";

/// `codeDescription` values the client tells apart. The provider's `message` is never read.
const CLIENT_SECRET_EXPIRED: &str = "CLIENT_SECRET_EXPIRED";
const CLIENT_IP_NOT_ALLOWED: &str = "CLIENT_IP_NOT_ALLOWED";

/// The reads `pluggy_sync` needs, as a port that tests can fake.
///
/// Every returned object is as the API sent it, except that each JSON number is a JSON
/// string with its original text.
#[async_trait]
pub trait PluggyApi: Send + Sync {
    /// Authenticates afresh (`POST /auth`) and runs the payment check of section 2.1. The
    /// new API key is kept for the reads that follow.
    async fn check(&self) -> Result<PluggyPaymentCheck, PluggyError>;

    /// `GET /items/{id}`.
    async fn item(&self, item_id: &str) -> Result<Value, PluggyError>;

    /// `GET /accounts?itemId=&type=BANK`, every page, only the accounts of `type = BANK`.
    async fn bank_accounts(&self, item_id: &str) -> Result<Vec<Value>, PluggyError>;

    /// `GET /v2/investments?itemId=`, every page of the cursor.
    async fn investments(&self, item_id: &str) -> Result<Vec<Value>, PluggyError>;

    /// `GET /v2/investments/{id}/transactions?dateFrom=`, every page of the cursor.
    async fn investment_transactions(
        &self,
        investment_id: &str,
        date_from: Date,
    ) -> Result<Vec<Value>, PluggyError>;

    /// HTTP requests sent so far, authentications and retries included.
    fn calls(&self) -> u64;
}

/// What a request reads, for messages (Portuguese) and logs (English).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Resource {
    Auth,
    Item,
    Accounts,
    Investments,
    Transactions,
}

impl Resource {
    fn label(self) -> &'static str {
        match self {
            Self::Auth => "a autenticação",
            Self::Item => "o item",
            Self::Accounts => "as contas",
            Self::Investments => "os investimentos",
            Self::Transactions => "as movimentações dos investimentos",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Auth => "auth",
            Self::Item => "item",
            Self::Accounts => "accounts",
            Self::Investments => "investments",
            Self::Transactions => "investment_transactions",
        }
    }

    fn malformed(self, detail: &'static str) -> PluggyError {
        PluggyError::Malformed {
            resource: self.label(),
            detail,
        }
    }
}

struct CachedKey {
    key: SecretString,
    issued_at: Instant,
}

/// Meu Pluggy API client. The API key lives only in memory.
pub struct PluggyClient {
    http: Client,
    creds: PluggyCredentials,
    base_url: String,
    key: Mutex<Option<CachedKey>>,
    calls: AtomicU64,
    key_max_age: Duration,
    rate_limit_wait_cap: Duration,
}

impl fmt::Debug for PluggyClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PluggyClient")
            .field("creds", &self.creds)
            .field("calls", &self.calls())
            .finish_non_exhaustive()
    }
}

impl PluggyClient {
    /// `base_url` is `http(s)://host[:port]` without a path; production uses
    /// [`DEFAULT_PLUGGY_BASE_URL`].
    pub fn new(
        credentials: PluggyCredentials,
        base_url: impl Into<String>,
    ) -> Result<Self, PluggyError> {
        let base_url = normalize_base_url(base_url);
        let parsed = reqwest::Url::parse(&base_url).map_err(|_| PluggyError::InvalidBaseUrl)?;
        let valid = matches!(parsed.scheme(), "http" | "https")
            && parsed.host_str().is_some()
            && parsed.username().is_empty()
            && parsed.password().is_none()
            && parsed.query().is_none()
            && parsed.fragment().is_none()
            && matches!(parsed.path(), "" | "/");
        if !valid {
            return Err(PluggyError::InvalidBaseUrl);
        }
        let http = build_client().map_err(|_| PluggyError::HttpClient)?;
        Ok(Self {
            http,
            creds: credentials,
            base_url,
            key: Mutex::new(None),
            calls: AtomicU64::new(0),
            key_max_age: DEFAULT_KEY_MAX_AGE,
            rate_limit_wait_cap: DEFAULT_RATE_LIMIT_WAIT_CAP,
        })
    }

    /// Caps the wait before retrying a 429 (tests use a few milliseconds).
    pub fn with_rate_limit_wait_cap(mut self, cap: Duration) -> Self {
        self.rate_limit_wait_cap = cap;
        self
    }

    /// Age after which the API key is renewed before use ([`DEFAULT_KEY_MAX_AGE`]).
    pub fn with_key_max_age(mut self, max_age: Duration) -> Self {
        self.key_max_age = max_age;
        self
    }

    /// Sends the request `build` makes, retrying a 429 up to [`MAX_RATE_LIMIT_RETRIES`]
    /// times. Every request sent counts in [`PluggyApi::calls`].
    async fn execute(
        &self,
        resource: Resource,
        build: impl Fn() -> RequestBuilder,
    ) -> Result<(StatusCode, String), PluggyError> {
        let transport = |error: reqwest::Error| PluggyError::Transport {
            resource: resource.label(),
            kind: transport_kind(error),
        };
        let mut retries = 0;
        loop {
            self.calls.fetch_add(1, Ordering::Relaxed);
            let response = build().send().await.map_err(transport)?;
            let status = response.status();
            if status == StatusCode::TOO_MANY_REQUESTS {
                let retry_after = retry_after_secs(&response);
                if retries < MAX_RATE_LIMIT_RETRIES {
                    retries += 1;
                    let wait = Duration::from_secs(retry_after.unwrap_or(DEFAULT_RETRY_WAIT_SECS))
                        .min(self.rate_limit_wait_cap);
                    tracing::debug!(
                        resource = resource.name(),
                        retries,
                        "Pluggy asked to slow down"
                    );
                    tokio::time::sleep(wait).await;
                    continue;
                }
                tracing::warn!(resource = resource.name(), "Pluggy rate limit persisted");
                return Err(PluggyError::RateLimited {
                    retry_after_secs: retry_after,
                });
            }
            let text = response.text().await.map_err(transport)?;
            return Ok((status, text));
        }
    }

    /// `POST /auth`: the client id and secret for a new API key.
    async fn authenticate(&self) -> Result<SecretString, PluggyError> {
        let url = format!("{}/auth", self.base_url);
        let body = json!({
            "clientId": self.creds.client_id().expose(),
            "clientSecret": self.creds.client_secret().expose(),
        });
        let (status, text) = self
            .execute(Resource::Auth, || self.http.post(&url).json(&body))
            .await?;
        if !status.is_success() {
            tracing::warn!(
                status = status.as_u16(),
                resource = Resource::Auth.name(),
                "Pluggy authentication failed"
            );
            return Err(auth_error(status, &text));
        }
        let value = parse_body(&text, Resource::Auth)?;
        let key = value
            .get("apiKey")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        if key.is_empty() || HeaderValue::from_str(key).is_err() {
            return Err(Resource::Auth.malformed("chave de API ausente ou inválida"));
        }
        Ok(SecretString::new(key))
    }

    /// Authenticates and keeps the new key in `slot`. The old key is dropped first, so a
    /// failed authentication leaves no key behind.
    async fn renew(&self, slot: &mut Option<CachedKey>) -> Result<SecretString, PluggyError> {
        *slot = None;
        let key = self.authenticate().await?;
        *slot = Some(CachedKey {
            key: key.clone(),
            issued_at: Instant::now(),
        });
        Ok(key)
    }

    /// The cached API key while it is younger than the limit and is not `refused`;
    /// otherwise a new one.
    async fn api_key(&self, refused: Option<&SecretString>) -> Result<SecretString, PluggyError> {
        let mut slot = self.key.lock().await;
        if let Some(current) = slot.as_ref() {
            let was_refused = refused.is_some_and(|r| *r == current.key);
            if !was_refused && current.issued_at.elapsed() < self.key_max_age {
                return Ok(current.key.clone());
            }
        }
        self.renew(&mut slot).await
    }

    /// GET of a path (with its query) under the base URL, with the API key. A 401 renews the
    /// key once and repeats the request.
    async fn get_json(
        &self,
        resource: Resource,
        path_and_query: &str,
    ) -> Result<Value, PluggyError> {
        let url = format!("{}{path_and_query}", self.base_url);
        let mut refused: Option<SecretString> = None;
        loop {
            let key = self.api_key(refused.as_ref()).await?;
            let mut header = HeaderValue::from_str(key.expose())
                .map_err(|_| Resource::Auth.malformed("chave de API inválida"))?;
            header.set_sensitive(true);
            let (status, text) = self
                .execute(resource, || {
                    self.http.get(&url).header(API_KEY_HEADER, header.clone())
                })
                .await?;
            if status.is_success() {
                return parse_body(&text, resource);
            }
            if status == StatusCode::UNAUTHORIZED && refused.is_none() {
                tracing::debug!(
                    resource = resource.name(),
                    "Pluggy refused the API key; authenticating again"
                );
                refused = Some(key);
                continue;
            }
            tracing::warn!(
                status = status.as_u16(),
                resource = resource.name(),
                "Pluggy request failed"
            );
            return Err(data_error(status, &text, resource));
        }
    }

    /// Follows the `next` query string of a cursor listing from `first_query`.
    async fn cursor_listing(
        &self,
        resource: Resource,
        path: &str,
        first_query: String,
    ) -> Result<Vec<Value>, PluggyError> {
        let mut items = Vec::new();
        let mut seen = BTreeSet::new();
        let mut query = Some(first_query);
        let mut pages = 0u64;
        while let Some(current) = query.take() {
            if !seen.insert(current.clone()) {
                return Err(resource.malformed("a paginação repetiu uma página"));
            }
            pages += 1;
            if pages > MAX_PAGES {
                return Err(resource.malformed("a paginação passou do limite de páginas"));
            }
            let body = self.get_json(resource, &format!("{path}{current}")).await?;
            let (results, rest) = split_page(body, resource)?;
            query = match rest.get("next") {
                Some(Value::Null) => None,
                Some(Value::String(next)) if next.is_empty() => None,
                Some(Value::String(next)) => Some(checked_cursor(next, resource)?),
                None => return Err(resource.malformed("campo next ausente")),
                Some(_) => return Err(resource.malformed("campo next inválido")),
            };
            items.extend(results);
        }
        tracing::debug!(
            resource = resource.name(),
            pages,
            items = items.len(),
            "Pluggy listing read"
        );
        Ok(items)
    }
}

#[async_trait]
impl PluggyApi for PluggyClient {
    async fn check(&self) -> Result<PluggyPaymentCheck, PluggyError> {
        let mut slot = self.key.lock().await;
        self.renew(&mut slot).await?;
        // No read-only payment query is documented (module documentation).
        Ok(PluggyPaymentCheck::NoCheck)
    }

    async fn item(&self, item_id: &str) -> Result<Value, PluggyError> {
        let id = checked_id(item_id)?;
        let item = self
            .get_json(Resource::Item, &format!("/items/{id}"))
            .await?;
        if !item.is_object() {
            return Err(Resource::Item.malformed("o item não é um objeto"));
        }
        Ok(item)
    }

    async fn bank_accounts(&self, item_id: &str) -> Result<Vec<Value>, PluggyError> {
        let resource = Resource::Accounts;
        let id = checked_id(item_id)?;
        let mut accounts = Vec::new();
        let mut page = 1u64;
        loop {
            let body = self
                .get_json(
                    resource,
                    &format!("/accounts?itemId={id}&type=BANK&page={page}"),
                )
                .await?;
            let total_pages = body
                .get("totalPages")
                .and_then(Value::as_str)
                .and_then(|text| text.parse::<u64>().ok())
                .ok_or(resource.malformed("campo totalPages ausente ou inválido"))?;
            if total_pages > MAX_PAGES {
                return Err(resource.malformed("a paginação passou do limite de páginas"));
            }
            let (results, _) = split_page(body, resource)?;
            accounts.extend(
                results
                    .into_iter()
                    .filter(|account| account.get("type").and_then(Value::as_str) == Some("BANK")),
            );
            if page >= total_pages {
                break;
            }
            page += 1;
        }
        tracing::debug!(
            resource = resource.name(),
            pages = page,
            items = accounts.len(),
            "Pluggy listing read"
        );
        Ok(accounts)
    }

    async fn investments(&self, item_id: &str) -> Result<Vec<Value>, PluggyError> {
        let id = checked_id(item_id)?;
        self.cursor_listing(
            Resource::Investments,
            "/v2/investments",
            format!("?itemId={id}"),
        )
        .await
    }

    async fn investment_transactions(
        &self,
        investment_id: &str,
        date_from: Date,
    ) -> Result<Vec<Value>, PluggyError> {
        let id = checked_id(investment_id)?;
        self.cursor_listing(
            Resource::Transactions,
            &format!("/v2/investments/{id}/transactions"),
            format!("?dateFrom={}", date_from.strftime("%Y-%m-%d")),
        )
        .await
    }

    fn calls(&self) -> u64 {
        self.calls.load(Ordering::Relaxed)
    }
}

/// The body as JSON, with every number turned into a string with its original text.
fn parse_body(text: &str, resource: Resource) -> Result<Value, PluggyError> {
    let quoted = quote_json_numbers(text).map_err(|error| match error {
        NumberTextError::OutOfRange => PluggyError::OutOfRange {
            resource: resource.label(),
        },
        NumberTextError::Malformed => resource.malformed("número fora do formato JSON"),
    })?;
    serde_json::from_str(&quoted).map_err(|_| resource.malformed("JSON inválido"))
}

/// `results` of a listing page and the rest of the page.
fn split_page(
    body: Value,
    resource: Resource,
) -> Result<(Vec<Value>, Map<String, Value>), PluggyError> {
    let Value::Object(mut page) = body else {
        return Err(resource.malformed("a resposta não é um objeto"));
    };
    match page.remove("results") {
        Some(Value::Array(results)) => Ok((results, page)),
        _ => Err(resource.malformed("campo results ausente")),
    }
}

/// `codeDescription` of an error body, when there is one. Nothing else of the body is read.
fn code_description(text: &str) -> Option<String> {
    let quoted = quote_json_numbers(text).ok()?;
    let value: Value = serde_json::from_str(&quoted).ok()?;
    value
        .get("codeDescription")
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn auth_error(status: StatusCode, text: &str) -> PluggyError {
    match code_description(text).as_deref() {
        Some(CLIENT_SECRET_EXPIRED) => PluggyError::SecretExpired,
        Some(CLIENT_IP_NOT_ALLOWED) => PluggyError::IpNotAllowed,
        _ if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) => {
            PluggyError::CredentialsRefused {
                status: status.as_u16(),
            }
        }
        _ => PluggyError::Http {
            status: status.as_u16(),
            resource: Resource::Auth.label(),
        },
    }
}

fn data_error(status: StatusCode, text: &str, resource: Resource) -> PluggyError {
    if code_description(text).as_deref() == Some(CLIENT_IP_NOT_ALLOWED) {
        return PluggyError::IpNotAllowed;
    }
    if status == StatusCode::NOT_FOUND && resource == Resource::Item {
        return PluggyError::ItemNotFound;
    }
    PluggyError::Http {
        status: status.as_u16(),
        resource: resource.label(),
    }
}

/// An item or investment id safe in a path: letters, digits and hyphen.
fn checked_id(id: &str) -> Result<&str, PluggyError> {
    let valid = !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if valid {
        Ok(id)
    } else {
        Err(PluggyError::InvalidId)
    }
}

/// `next` must be a query string (`?…`) appended to the same path: the API key never goes
/// to another path or host.
fn checked_cursor(next: &str, resource: Resource) -> Result<String, PluggyError> {
    let safe = next.len() > 1
        && next.len() <= MAX_CURSOR_LEN
        && next.starts_with('?')
        && next
            .bytes()
            .all(|b| b.is_ascii_graphic() && b != b'#' && b != b'\\');
    if safe {
        Ok(next.to_string())
    } else {
        Err(resource.malformed("cursor next fora da API"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids() {
        assert_eq!(
            checked_id("7c4f0b6e-0000-4000-8000-000000000001"),
            Ok("7c4f0b6e-0000-4000-8000-000000000001")
        );
        assert_eq!(checked_id("ABC-123"), Ok("ABC-123"));
        for bad in ["", "a/b", "a?b", "a_b", "a.b", "..", "a b", "ç"] {
            assert_eq!(checked_id(bad), Err(PluggyError::InvalidId), "{bad}");
        }
        assert!(checked_id(&"a".repeat(MAX_ID_LEN)).is_ok());
        assert!(checked_id(&"a".repeat(MAX_ID_LEN + 1)).is_err());
    }

    #[test]
    fn cursors() {
        let r = Resource::Investments;
        assert_eq!(
            checked_cursor("?itemId=x&after=abc%3D", r).unwrap(),
            "?itemId=x&after=abc%3D"
        );
        for bad in [
            "?",
            "after=x",
            "/v2/investments?after=x",
            "https://other.example.test/?after=x",
            "?after=x#frag",
            "?after=x y",
            "?after=x\ty",
            "?after=x\\y",
            "?after=é",
        ] {
            assert!(checked_cursor(bad, r).is_err(), "{bad}");
        }
        assert!(checked_cursor(&format!("?{}", "a".repeat(MAX_CURSOR_LEN)), r).is_err());
    }

    #[test]
    fn error_bodies() {
        let body = |code: &str| {
            format!(
                r#"{{"code": 401, "codeDescription": "{code}", "message": "x", "data": {{"n": 1.5}}}}"#
            )
        };
        assert_eq!(
            auth_error(StatusCode::UNAUTHORIZED, &body("CLIENT_SECRET_EXPIRED")),
            PluggyError::SecretExpired
        );
        assert_eq!(
            auth_error(StatusCode::UNAUTHORIZED, &body("CLIENT_KEYS_UNAUTHORIZED")),
            PluggyError::CredentialsRefused { status: 401 }
        );
        assert_eq!(
            auth_error(StatusCode::FORBIDDEN, "not json"),
            PluggyError::CredentialsRefused { status: 403 }
        );
        assert_eq!(
            auth_error(StatusCode::FORBIDDEN, &body("CLIENT_IP_NOT_ALLOWED")),
            PluggyError::IpNotAllowed
        );
        assert_eq!(
            auth_error(StatusCode::BAD_REQUEST, &body("INVALID_PARAMETERS")),
            PluggyError::Http {
                status: 400,
                resource: "a autenticação"
            }
        );
        assert_eq!(
            data_error(StatusCode::NOT_FOUND, "", Resource::Item),
            PluggyError::ItemNotFound
        );
        assert_eq!(
            data_error(StatusCode::NOT_FOUND, "", Resource::Accounts),
            PluggyError::Http {
                status: 404,
                resource: "as contas"
            }
        );
        assert_eq!(
            data_error(
                StatusCode::FORBIDDEN,
                &body("CLIENT_IP_NOT_ALLOWED"),
                Resource::Accounts
            ),
            PluggyError::IpNotAllowed
        );
    }

    #[test]
    fn bodies_keep_number_text() {
        let value = parse_body(r#"{"a": 0.1, "b": [1e-7, -212.45]}"#, Resource::Accounts).unwrap();
        assert_eq!(value, json!({"a": "0.1", "b": ["1e-7", "-212.45"]}));
        assert!(matches!(
            parse_body("[01]", Resource::Accounts),
            Err(PluggyError::Malformed { .. })
        ));
        assert!(matches!(
            parse_body("{", Resource::Accounts),
            Err(PluggyError::Malformed { .. })
        ));
    }

    #[test]
    fn base_url_validation() {
        let creds = PluggyCredentials::new("fake-id-1", "fake-secret-1").unwrap();
        let client = PluggyClient::new(creds.clone(), "http://127.0.0.1:8080/").unwrap();
        assert_eq!(client.base_url, "http://127.0.0.1:8080");
        assert_eq!(client.key_max_age, DEFAULT_KEY_MAX_AGE);
        assert_eq!(client.rate_limit_wait_cap, DEFAULT_RATE_LIMIT_WAIT_CAP);
        assert_eq!(client.calls(), 0);
        let text = format!("{client:?}");
        assert!(!text.contains("fake-id-1"), "{text}");
        assert!(!text.contains("fake-secret-1"), "{text}");
        assert!(
            PluggyClient::new(creds, "https://api.pluggy.ai/auth").unwrap_err()
                == PluggyError::InvalidBaseUrl
        );
    }
}
