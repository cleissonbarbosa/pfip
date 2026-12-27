//! Bitcoin reader: mempool.space REST (or any Esplora-compatible server).
//!
//! `GET {base}/api/address/{address}`; balance = `chain_stats.funded_txo_sum −
//! chain_stats.spent_txo_sum`, confirmed only, 8 decimals.

use rust_decimal::Decimal;
use serde_json::Value;

use super::rpc::{CallContext, CallFailure, Method};
use super::{ChainQuery, FailureReason, QuerySink};
use crate::units::units_to_decimal;

/// Decimals of BTC (satoshis).
pub const NATIVE_DECIMALS: u32 = 8;

pub(crate) async fn read(
    ctx: &mut CallContext<'_, '_>,
    query: &ChainQuery,
    sink: &mut QuerySink<'_>,
) {
    // Bitcoin has no token contracts; such a query is a caller mistake.
    for token in &query.tokens {
        sink.fail(token.asset_id, FailureReason::Malformed);
    }
    let Some(asset_id) = query.native_asset_id else {
        return;
    };

    // The address was validated (Bech32/Base58 alphabets only), so it is safe
    // in the path.
    let path = format!("/api/address/{}", query.address);
    match ctx.get_json(Method::MempoolAddress, &path).await {
        Ok(body) => match confirmed_balance(&body) {
            Ok(quantity) => sink.balance(asset_id, quantity, None),
            Err(reason) => sink.fail(asset_id, reason),
        },
        Err(CallFailure::Provider(reason) | CallFailure::Asset(reason)) => {
            sink.fail_pending(reason);
        }
    }
}

/// Confirmed balance from an Esplora address document.
pub(crate) fn confirmed_balance(body: &Value) -> Result<Decimal, FailureReason> {
    let stats = body.get("chain_stats").ok_or(FailureReason::Malformed)?;
    let funded = stats
        .get("funded_txo_sum")
        .and_then(Value::as_u64)
        .ok_or(FailureReason::Malformed)?;
    let spent = stats
        .get("spent_txo_sum")
        .and_then(Value::as_u64)
        .ok_or(FailureReason::Malformed)?;
    let satoshis = funded.checked_sub(spent).ok_or(FailureReason::Malformed)?;
    units_to_decimal(&satoshis.to_string(), NATIVE_DECIMALS).map_err(|_| FailureReason::Malformed)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    // Hand-checked: received 1.5 BTC + 0.25 BTC = 175 000 000 sat, spent
    // 0.4 BTC = 40 000 000 sat → 135 000 000 sat = 1.35 BTC. The unconfirmed
    // mempool_stats are ignored.
    #[test]
    fn confirmed_in_minus_out() {
        let body = json!({
            "address": "ignored",
            "chain_stats": {
                "funded_txo_count": 2, "funded_txo_sum": 175_000_000_u64,
                "spent_txo_count": 1, "spent_txo_sum": 40_000_000_u64, "tx_count": 3
            },
            "mempool_stats": {
                "funded_txo_count": 1, "funded_txo_sum": 99_000_000_u64,
                "spent_txo_count": 0, "spent_txo_sum": 0, "tx_count": 1
            }
        });
        assert_eq!(confirmed_balance(&body).unwrap().to_string(), "1.35000000");
    }

    #[test]
    fn malformed_documents() {
        assert_eq!(confirmed_balance(&json!({})), Err(FailureReason::Malformed));
        assert_eq!(
            confirmed_balance(&json!({"chain_stats": {"funded_txo_sum": "1", "spent_txo_sum": 0}})),
            Err(FailureReason::Malformed)
        );
        assert_eq!(
            confirmed_balance(&json!({"chain_stats": {"funded_txo_sum": 1, "spent_txo_sum": 2}})),
            Err(FailureReason::Malformed)
        );
        assert_eq!(
            confirmed_balance(&json!({"chain_stats": {"funded_txo_sum": 0, "spent_txo_sum": 0}}))
                .unwrap(),
            Decimal::ZERO
        );
    }
}
