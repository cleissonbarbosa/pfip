//! Budgeted HTTP calls shared by the readers: JSON-RPC POST and REST GET.
//!
//! Errors are reduced to a [`FailureReason`] plus fixed log fields (network,
//! provider, status code). No URL, address, key or response body is logged.

use reqwest::{Client, Response, StatusCode};
use serde_json::{Value, json};

use super::{Endpoint, FailureReason, PROVIDER_ALCHEMY, UsageTracker, costs};
use crate::http::{retry_after_secs, transport_kind};
use crate::network::Network;

/// JSON-RPC error codes that mean "slow down": Alchemy's 429 and the
/// conventional `-32005` (limit exceeded).
const RATE_LIMIT_CODES: [i64; 2] = [429, -32005];

/// The calls the readers make, with their Alchemy cost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Method {
    EthBlockNumber,
    EthGetBalance,
    EthCall,
    SolanaGetBalance,
    SolanaGetTokenAccountsByOwner,
    MempoolAddress,
}

impl Method {
    fn method(self) -> &'static str {
        match self {
            Method::EthBlockNumber => "eth_blockNumber",
            Method::EthGetBalance => "eth_getBalance",
            Method::EthCall => "eth_call",
            Method::SolanaGetBalance => "getBalance",
            Method::SolanaGetTokenAccountsByOwner => "getTokenAccountsByOwner",
            Method::MempoolAddress => "address",
        }
    }

    fn cost(self, provider: &str) -> u64 {
        if provider != PROVIDER_ALCHEMY {
            return costs::PER_CALL;
        }
        match self {
            Method::EthBlockNumber => costs::ALCHEMY_ETH_BLOCK_NUMBER,
            Method::EthGetBalance => costs::ALCHEMY_ETH_GET_BALANCE,
            Method::EthCall => costs::ALCHEMY_ETH_CALL,
            Method::SolanaGetBalance => costs::ALCHEMY_SOLANA_GET_BALANCE,
            Method::SolanaGetTokenAccountsByOwner => {
                costs::ALCHEMY_SOLANA_GET_TOKEN_ACCOUNTS_BY_OWNER
            }
            Method::MempoolAddress => costs::PER_CALL,
        }
    }
}

/// How a call failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CallFailure {
    /// The provider could not serve the query (transport, HTTP status, rate
    /// limit, unreadable envelope, budget). The rest of the query fails too.
    Provider(FailureReason),
    /// Only the asset of the call fails: a JSON-RPC error object for this call
    /// (e.g. a reverted `eth_call`), an unusable result, or a value out of range.
    Asset(FailureReason),
}

/// Everything a reader needs to make budgeted calls for one query.
pub(crate) struct CallContext<'a, 'b> {
    pub(crate) http: &'a Client,
    pub(crate) endpoint: &'a Endpoint,
    pub(crate) network: Network,
    pub(crate) tracker: &'a mut UsageTracker<'b>,
}

impl CallContext<'_, '_> {
    fn charge(&mut self, call: Method) -> Result<(), CallFailure> {
        let provider = self.endpoint.provider;
        if self.tracker.try_charge(provider, call.cost(provider)) {
            Ok(())
        } else {
            tracing::warn!(
                network = self.network.as_str(),
                provider,
                method = call.method(),
                "Monthly provider budget exhausted; call skipped"
            );
            Err(CallFailure::Provider(FailureReason::BudgetExhausted))
        }
    }

    /// JSON-RPC 2.0 POST to the endpoint. Returns the `result` member.
    pub(crate) async fn json_rpc(
        &mut self,
        call: Method,
        params: Value,
    ) -> Result<Value, CallFailure> {
        self.charge(call)?;
        let body = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": call.method(),
            "params": params,
        });
        let response = self
            .http
            .post(&self.endpoint.url)
            .json(&body)
            .send()
            .await
            .map_err(|error| self.transport_failure(call, error))?;
        let envelope = self.read_json(call, response).await?;

        if let Some(error) = envelope.get("error").filter(|e| !e.is_null()) {
            let code = error.get("code").and_then(Value::as_i64);
            if code.is_some_and(|c| RATE_LIMIT_CODES.contains(&c)) {
                self.log_failure(call, FailureReason::RateLimited, None);
                return Err(CallFailure::Provider(FailureReason::RateLimited));
            }
            tracing::warn!(
                network = self.network.as_str(),
                provider = self.endpoint.provider,
                method = call.method(),
                code,
                "JSON-RPC call returned an error object"
            );
            return Err(CallFailure::Asset(FailureReason::Malformed));
        }
        match envelope.get("result") {
            Some(result) => Ok(result.clone()),
            None => {
                self.log_failure(call, FailureReason::Malformed, None);
                Err(CallFailure::Provider(FailureReason::Malformed))
            }
        }
    }

    /// REST GET of `{endpoint}{path}`. `path` must already be validated.
    pub(crate) async fn get_json(
        &mut self,
        call: Method,
        path: &str,
    ) -> Result<Value, CallFailure> {
        self.charge(call)?;
        let url = format!("{}{path}", self.endpoint.url);
        let response = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|error| self.transport_failure(call, error))?;
        self.read_json(call, response).await
    }

    async fn read_json(&self, call: Method, response: Response) -> Result<Value, CallFailure> {
        let status = response.status();
        if status == StatusCode::TOO_MANY_REQUESTS {
            let retry_after = retry_after_secs(&response);
            self.log_failure(call, FailureReason::RateLimited, Some(status.as_u16()));
            tracing::debug!(
                network = self.network.as_str(),
                retry_after_secs = retry_after,
                "Provider asked to retry later"
            );
            return Err(CallFailure::Provider(FailureReason::RateLimited));
        }
        if !status.is_success() {
            self.log_failure(call, FailureReason::Unavailable, Some(status.as_u16()));
            return Err(CallFailure::Provider(FailureReason::Unavailable));
        }
        let text = response
            .text()
            .await
            .map_err(|error| self.transport_failure(call, error))?;
        serde_json::from_str::<Value>(&text).map_err(|_| {
            self.log_failure(call, FailureReason::Malformed, Some(status.as_u16()));
            CallFailure::Provider(FailureReason::Malformed)
        })
    }

    fn transport_failure(&self, call: Method, error: reqwest::Error) -> CallFailure {
        tracing::warn!(
            network = self.network.as_str(),
            provider = self.endpoint.provider,
            method = call.method(),
            kind = transport_kind(error),
            "Provider request failed"
        );
        CallFailure::Provider(FailureReason::Unavailable)
    }

    fn log_failure(&self, call: Method, reason: FailureReason, status: Option<u16>) {
        tracing::warn!(
            network = self.network.as_str(),
            provider = self.endpoint.provider,
            method = call.method(),
            status,
            reason = reason.as_str(),
            "Provider call failed"
        );
    }
}
