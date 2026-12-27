//! The `connection_data` document written by `coinbase_sync` and read by the
//! `coinbase_api` importer (spec section 2.10). The API objects go in as they
//! came, unchanged.

use jiff::Timestamp;
use serde_json::{Value, json};

/// Value of the document's `format` field. The importer refuses any other.
pub const COINBASE_SNAPSHOT_FORMAT: &str = "pfip.coinbase_api.v1";

/// Builds the document:
///
/// ```json
/// {
///   "format": "pfip.coinbase_api.v1",
///   "read_at": "2026-12-10T23:05:00Z",
///   "accounts": [ { … account as read … } ],
///   "transactions": [ { "account_id": "…", "transaction": { … as read … } } ]
/// }
/// ```
///
/// `read_at` is written in UTC, truncated to whole seconds. `transactions`
/// pairs each transaction with the id of the Coinbase account it was listed
/// under. The order of both lists is kept.
pub fn build_snapshot(
    read_at: Timestamp,
    accounts: Vec<Value>,
    transactions: Vec<(String, Value)>,
) -> Value {
    let read_at = Timestamp::from_second(read_at.as_second()).unwrap_or(read_at);
    let transactions: Vec<Value> = transactions
        .into_iter()
        .map(|(account_id, transaction)| {
            json!({ "account_id": account_id, "transaction": transaction })
        })
        .collect();
    json!({
        "format": COINBASE_SNAPSHOT_FORMAT,
        "read_at": read_at.to_string(),
        "accounts": accounts,
        "transactions": transactions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_format() {
        let read_at: Timestamp = "2026-12-10T23:05:00.123456789Z".parse().unwrap();
        let account = json!({
            "id": "acc-eth", "type": "wallet",
            "currency": { "code": "ETH" },
            "balance": { "amount": "1.5", "currency": "ETH" },
            "unknown_field": { "kept": true }
        });
        let transaction = json!({
            "id": "tx-1", "type": "buy", "created_at": "2026-12-09T12:00:00Z",
            "amount": { "amount": "0.5", "currency": "ETH" },
            "native_amount": { "amount": "5000.00", "currency": "BRL" }
        });
        let document = build_snapshot(
            read_at,
            vec![account.clone()],
            vec![("acc-eth".to_string(), transaction.clone())],
        );
        assert_eq!(
            document,
            json!({
                "format": "pfip.coinbase_api.v1",
                "read_at": "2026-12-10T23:05:00Z",
                "accounts": [account],
                "transactions": [ { "account_id": "acc-eth", "transaction": transaction } ]
            })
        );
    }

    #[test]
    fn empty_lists() {
        let read_at: Timestamp = "2026-12-10T23:05:00Z".parse().unwrap();
        let document = build_snapshot(read_at, vec![], vec![]);
        assert_eq!(document["accounts"], json!([]));
        assert_eq!(document["transactions"], json!([]));
        assert_eq!(document["read_at"], json!("2026-12-10T23:05:00Z"));
    }
}
