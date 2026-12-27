//! HTTP client of the Coinbase App API. Read-only: three GET endpoints.

use std::collections::BTreeSet;
use std::fmt;

use async_trait::async_trait;
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::credentials::CoinbaseCredentials;
use super::error::CoinbaseError;
use super::jwt::{build_jwt, new_nonce};
use crate::http::{build_client, normalize_base_url, retry_after_secs, transport_kind};

/// Production base URL of the Coinbase App API.
pub const DEFAULT_COINBASE_BASE_URL: &str = "https://api.coinbase.com";

/// Coinbase account types read from `GET /v2/accounts`. Self-custody wallets
/// (`fetch_all`) are not requested: `wallet_sync` already reads them.
pub const ACCOUNT_TYPES: [&str; 3] = ["wallet", "fiat", "vault"];

const PERMISSIONS_PATH: &str = "/api/v3/brokerage/key_permissions";
const ACCOUNTS_PATH: &str = "/v2/accounts?limit=100";

/// Safety bound on followed pages per listing (100 items each).
const MAX_PAGES: usize = 5_000;

const RESOURCE_PERMISSIONS: &str = "as permissões da chave";
const RESOURCE_ACCOUNTS: &str = "as contas";
const RESOURCE_TRANSACTIONS: &str = "as transações";

/// Permissions of the API key, from `GET /api/v3/brokerage/key_permissions`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyPermissions {
    pub can_view: bool,
    pub can_trade: bool,
    pub can_transfer: bool,
}

impl KeyPermissions {
    /// View only: the only combination the platform accepts.
    pub fn is_read_only(&self) -> bool {
        self.can_view && !self.can_trade && !self.can_transfer
    }

    /// `Ok` for a view-only key; otherwise the error that refuses it.
    pub fn ensure_read_only(&self) -> Result<(), CoinbaseError> {
        if self.is_read_only() {
            Ok(())
        } else {
            Err(CoinbaseError::KeyNotReadOnly {
                can_view: self.can_view,
                can_trade: self.can_trade,
                can_transfer: self.can_transfer,
            })
        }
    }
}

/// The reads the `coinbase_sync` routine needs, as a port that tests can fake.
#[async_trait]
pub trait CoinbaseApi: Send + Sync {
    async fn key_permissions(&self) -> Result<KeyPermissions, CoinbaseError>;

    /// Accounts of type `wallet`, `fiat` and `vault`, as raw JSON objects.
    async fn list_accounts(&self) -> Result<Vec<Value>, CoinbaseError>;

    /// Transactions of one Coinbase account, newest first, as raw JSON
    /// objects. With `since`, items dated (UTC) before it are left out and the
    /// listing stops at the first page that reaches them.
    async fn list_transactions(
        &self,
        account_id: &str,
        since: Option<Date>,
    ) -> Result<Vec<Value>, CoinbaseError>;
}

/// Coinbase App API client. One fresh JWT per request.
pub struct CoinbaseClient {
    http: Client,
    creds: CoinbaseCredentials,
    base_url: String,
    /// `host[:port]` of `base_url`, for the JWT `uri` claim.
    host: String,
}

impl fmt::Debug for CoinbaseClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CoinbaseClient")
            .field("creds", &self.creds)
            .field("host", &self.host)
            .finish_non_exhaustive()
    }
}

impl CoinbaseClient {
    /// `base_url` is `http(s)://host[:port]` without a path; production uses
    /// [`DEFAULT_COINBASE_BASE_URL`].
    pub fn new(
        creds: CoinbaseCredentials,
        base_url: impl Into<String>,
    ) -> Result<Self, CoinbaseError> {
        let base_url = normalize_base_url(base_url);
        let parsed = reqwest::Url::parse(&base_url).map_err(|_| CoinbaseError::InvalidBaseUrl)?;
        let valid = matches!(parsed.scheme(), "http" | "https")
            && parsed.username().is_empty()
            && parsed.password().is_none()
            && parsed.query().is_none()
            && parsed.fragment().is_none()
            && matches!(parsed.path(), "" | "/");
        let host = parsed.host_str().ok_or(CoinbaseError::InvalidBaseUrl)?;
        if !valid {
            return Err(CoinbaseError::InvalidBaseUrl);
        }
        let host = match parsed.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_string(),
        };
        let http = build_client().map_err(|_| CoinbaseError::HttpClient)?;
        Ok(Self {
            http,
            creds,
            base_url,
            host,
        })
    }

    /// Signed GET of a path (with optional query) under the base URL.
    async fn get(
        &self,
        path_and_query: &str,
        resource: &'static str,
    ) -> Result<Value, CoinbaseError> {
        let path = path_and_query.split('?').next().unwrap_or(path_and_query);
        let jwt = build_jwt(
            &self.creds,
            "GET",
            &self.host,
            path,
            Timestamp::now().as_second(),
            &new_nonce(),
        );
        let response = self
            .http
            .get(format!("{}{path_and_query}", self.base_url))
            .bearer_auth(jwt)
            .send()
            .await
            .map_err(|error| CoinbaseError::Transport {
                resource,
                kind: transport_kind(error),
            })?;

        let status = response.status();
        if !status.is_success() {
            tracing::warn!(
                status = status.as_u16(),
                resource,
                "Coinbase request failed"
            );
            return Err(match status {
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => CoinbaseError::Unauthorized {
                    status: status.as_u16(),
                },
                StatusCode::TOO_MANY_REQUESTS => CoinbaseError::RateLimited {
                    retry_after_secs: retry_after_secs(&response),
                },
                other => CoinbaseError::Http {
                    status: other.as_u16(),
                    resource,
                },
            });
        }

        let text = response
            .text()
            .await
            .map_err(|error| CoinbaseError::Transport {
                resource,
                kind: transport_kind(error),
            })?;
        serde_json::from_str(&text).map_err(|_| CoinbaseError::Malformed {
            resource,
            detail: "JSON inválido",
        })
    }

    /// Follows `pagination.next_uri` from `first`, handing each page's items
    /// to `keep`. `keep` returns `false` to stop after the current page.
    async fn paginate(
        &self,
        first: String,
        resource: &'static str,
        mut keep: impl FnMut(Vec<Value>, &mut Vec<Value>) -> bool,
    ) -> Result<Vec<Value>, CoinbaseError> {
        let mut items = Vec::new();
        let mut next = Some(first);
        let mut seen = BTreeSet::new();
        let mut pages = 0usize;
        while let Some(path) = next.take() {
            if !seen.insert(path.clone()) {
                return Err(CoinbaseError::Malformed {
                    resource,
                    detail: "a paginação repetiu uma página",
                });
            }
            pages += 1;
            if pages > MAX_PAGES {
                return Err(CoinbaseError::Malformed {
                    resource,
                    detail: "a paginação passou do limite de páginas",
                });
            }

            let body = self.get(&path, resource).await?;
            let data = body.get("data").and_then(Value::as_array).cloned().ok_or(
                CoinbaseError::Malformed {
                    resource,
                    detail: "campo data ausente",
                },
            )?;
            let next_uri = match body.get("pagination").and_then(|p| p.get("next_uri")) {
                None | Some(Value::Null) => None,
                Some(Value::String(uri)) if uri.is_empty() => None,
                Some(Value::String(uri)) => Some(checked_next_uri(uri, resource)?),
                Some(_) => {
                    return Err(CoinbaseError::Malformed {
                        resource,
                        detail: "next_uri inválido",
                    });
                }
            };

            if !keep(data, &mut items) {
                break;
            }
            next = next_uri;
        }
        tracing::debug!(
            resource,
            pages,
            items = items.len(),
            "Coinbase listing read"
        );
        Ok(items)
    }
}

#[async_trait]
impl CoinbaseApi for CoinbaseClient {
    async fn key_permissions(&self) -> Result<KeyPermissions, CoinbaseError> {
        let body = self.get(PERMISSIONS_PATH, RESOURCE_PERMISSIONS).await?;
        let flag = |name: &str| {
            body.get(name)
                .and_then(Value::as_bool)
                .ok_or(CoinbaseError::Malformed {
                    resource: RESOURCE_PERMISSIONS,
                    detail: "permissão ausente",
                })
        };
        Ok(KeyPermissions {
            can_view: flag("can_view")?,
            can_trade: flag("can_trade")?,
            can_transfer: flag("can_transfer")?,
        })
    }

    async fn list_accounts(&self) -> Result<Vec<Value>, CoinbaseError> {
        self.paginate(
            ACCOUNTS_PATH.to_string(),
            RESOURCE_ACCOUNTS,
            |page, items| {
                items.extend(page.into_iter().filter(|account| {
                    account
                        .get("type")
                        .and_then(Value::as_str)
                        .is_some_and(|kind| ACCOUNT_TYPES.contains(&kind))
                }));
                true
            },
        )
        .await
    }

    async fn list_transactions(
        &self,
        account_id: &str,
        since: Option<Date>,
    ) -> Result<Vec<Value>, CoinbaseError> {
        if !is_valid_account_id(account_id) {
            return Err(CoinbaseError::InvalidAccountId);
        }
        let first = format!("/v2/accounts/{account_id}/transactions?limit=100");
        self.paginate(first, RESOURCE_TRANSACTIONS, |page, items| {
            let mut reached_since = false;
            for transaction in page {
                match (since, created_date_utc(&transaction)) {
                    (Some(since), Some(date)) if date < since => reached_since = true,
                    // Undated items are kept: the importer flags them.
                    _ => items.push(transaction),
                }
            }
            !reached_since
        })
        .await
    }
}

/// `next_uri` must be a path under `/v2/` on the same host: the signed request
/// is never sent anywhere else.
fn checked_next_uri(uri: &str, resource: &'static str) -> Result<String, CoinbaseError> {
    let safe = uri.starts_with("/v2/")
        && !uri.contains("://")
        && !uri.contains("..")
        && !uri.contains('#')
        && !uri
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control());
    if safe {
        Ok(uri.to_string())
    } else {
        Err(CoinbaseError::Malformed {
            resource,
            detail: "next_uri fora da API",
        })
    }
}

/// Coinbase account ids are UUIDs; accept a conservative superset, safe in a path.
fn is_valid_account_id(account_id: &str) -> bool {
    !account_id.is_empty()
        && account_id.len() <= 128
        && account_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// UTC date of `created_at`. An RFC 3339 instant is converted to UTC; a value
/// that is not one falls back to its first ten characters as a date.
fn created_date_utc(transaction: &Value) -> Option<Date> {
    let created_at = transaction.get("created_at")?.as_str()?;
    if let Ok(instant) = created_at.parse::<Timestamp>() {
        return Some(TimeZone::UTC.to_datetime(instant).date());
    }
    created_at.get(..10)?.parse::<Date>().ok()
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;
    use serde_json::json;

    use super::*;

    #[test]
    fn permissions() {
        let view = KeyPermissions {
            can_view: true,
            can_trade: false,
            can_transfer: false,
        };
        assert!(view.is_read_only());
        assert!(view.ensure_read_only().is_ok());
        for permissions in [
            KeyPermissions {
                can_trade: true,
                ..view
            },
            KeyPermissions {
                can_transfer: true,
                ..view
            },
            KeyPermissions {
                can_view: false,
                ..view
            },
        ] {
            assert!(!permissions.is_read_only());
            assert!(matches!(
                permissions.ensure_read_only(),
                Err(CoinbaseError::KeyNotReadOnly { .. })
            ));
        }
    }

    #[test]
    fn next_uri_must_stay_on_the_api() {
        assert!(checked_next_uri("/v2/accounts?&limit=100&starting_after=abc", "x").is_ok());
        for bad in [
            "https://evil.example/v2/accounts",
            "//evil.example/v2/accounts",
            "/v2/../api/v3/brokerage/orders",
            "/api/v3/brokerage/orders",
            "/v2/accounts?x=1 2",
            "v2/accounts",
        ] {
            assert!(checked_next_uri(bad, "x").is_err(), "{bad}");
        }
    }

    #[test]
    fn account_ids() {
        assert!(is_valid_account_id("2bbf394c-193b-5b2a-9155-3b4732659ede"));
        assert!(is_valid_account_id("BTC"));
        assert!(!is_valid_account_id(""));
        assert!(!is_valid_account_id("../x"));
        assert!(!is_valid_account_id("a/b"));
        assert!(!is_valid_account_id("a?b"));
    }

    #[test]
    fn created_dates() {
        assert_eq!(
            created_date_utc(&json!({"created_at": "2026-12-01T23:30:00Z"})),
            Some(date(2026, 12, 1))
        );
        // 01:00 at UTC+3 is 22:00 of the day before in UTC.
        assert_eq!(
            created_date_utc(&json!({"created_at": "2026-12-01T01:00:00+03:00"})),
            Some(date(2026, 11, 30))
        );
        assert_eq!(
            created_date_utc(&json!({"created_at": "2026-12-01"})),
            Some(date(2026, 12, 1))
        );
        assert_eq!(created_date_utc(&json!({"created_at": 5})), None);
        assert_eq!(created_date_utc(&json!({})), None);
    }

    #[test]
    fn base_url_validation() {
        let secret = {
            use p256::elliptic_curve::Generate;
            p256::SecretKey::generate()
        };
        let pem = secret
            .to_sec1_pem(p256::pkcs8::LineEnding::LF)
            .unwrap()
            .to_string();
        let creds = CoinbaseCredentials::new("test-key".into(), pem).unwrap();

        let client = CoinbaseClient::new(creds.clone(), DEFAULT_COINBASE_BASE_URL).unwrap();
        assert_eq!(client.host, "api.coinbase.com");
        let client = CoinbaseClient::new(creds.clone(), "http://127.0.0.1:8080/").unwrap();
        assert_eq!(client.host, "127.0.0.1:8080");
        assert_eq!(client.base_url, "http://127.0.0.1:8080");
        assert!(!format!("{client:?}").contains("test-key"));

        for bad in [
            "api.coinbase.com",
            "ftp://api.coinbase.com",
            "https://api.coinbase.com/v2",
            "https://user:pass@api.coinbase.com",
            "https://api.coinbase.com?x=1",
        ] {
            assert_eq!(
                CoinbaseClient::new(creds.clone(), bad).unwrap_err(),
                CoinbaseError::InvalidBaseUrl,
                "{bad}"
            );
        }
    }
}
