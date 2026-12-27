//! EVM reader: standard JSON-RPC, so any node serves.
//!
//! - `eth_blockNumber` once per query, for `block_ref`;
//! - `eth_getBalance [address, "latest"]` for the native coin (18 decimals);
//! - per token, `eth_call` on `decimals()` and on `balanceOf(address)`.

use rust_decimal::Decimal;
use serde_json::{Value, json};

use super::rpc::{CallContext, CallFailure, Method};
use super::{ChainQuery, FailureReason, QuerySink, TokenQuery};
use crate::address::validate_contract;
use crate::units::{UnitsError, hex_to_decimal_string, hex_units_to_decimal};

/// Decimals of the native coin of every supported EVM network (ETH, BNB, POL).
pub const NATIVE_DECIMALS: u32 = 18;

/// Selector of `decimals()`.
pub const DECIMALS_SELECTOR: &str = "0x313ce567";

/// Selector of `balanceOf(address)`.
pub const BALANCE_OF_SELECTOR: &str = "0x70a08231";

/// ERC-20 `decimals()` is a `uint8`.
const MAX_TOKEN_DECIMALS: u32 = 255;

/// An ABI-encoded word: 32 bytes, 64 hex digits.
const WORD_HEX_LEN: usize = 64;

pub(crate) async fn read(
    ctx: &mut CallContext<'_, '_>,
    query: &ChainQuery,
    sink: &mut QuerySink<'_>,
) {
    // Lowercase is accepted by every node; the EIP-55 case was checked on input.
    let address = query.address.to_ascii_lowercase();

    let block_ref = match ctx.json_rpc(Method::EthBlockNumber, json!([])).await {
        Ok(result) => result
            .as_str()
            .and_then(|hex| hex_to_decimal_string(hex).ok()),
        Err(CallFailure::Provider(reason)) => {
            sink.fail_pending(reason);
            return;
        }
        // The block number is informative: without it the balances still count.
        Err(CallFailure::Asset(_)) => None,
    };

    if let Some(asset_id) = query.native_asset_id {
        let result = match ctx
            .json_rpc(Method::EthGetBalance, json!([address, "latest"]))
            .await
        {
            Ok(value) => quantity_from_hex(&value, NATIVE_DECIMALS),
            Err(failure) => Err(failure),
        };
        match result {
            Ok(quantity) => sink.balance(asset_id, quantity, block_ref.clone()),
            Err(CallFailure::Asset(reason)) => sink.fail(asset_id, reason),
            Err(CallFailure::Provider(reason)) => {
                sink.fail_pending(reason);
                return;
            }
        }
    }

    for token in &query.tokens {
        match read_token(ctx, &address, token).await {
            Ok(quantity) => sink.balance(token.asset_id, quantity, block_ref.clone()),
            Err(CallFailure::Asset(reason)) => sink.fail(token.asset_id, reason),
            Err(CallFailure::Provider(reason)) => {
                sink.fail_pending(reason);
                return;
            }
        }
    }
}

async fn read_token(
    ctx: &mut CallContext<'_, '_>,
    owner: &str,
    token: &TokenQuery,
) -> Result<Decimal, CallFailure> {
    if validate_contract(ctx.network, &token.contract).is_err() {
        return Err(CallFailure::Asset(FailureReason::Malformed));
    }
    let contract = token.contract.to_ascii_lowercase();

    let decimals_word = ctx
        .json_rpc(
            Method::EthCall,
            json!([{ "to": contract, "data": DECIMALS_SELECTOR }, "latest"]),
        )
        .await?;
    let decimals =
        decimals_from_word(&decimals_word).ok_or(CallFailure::Asset(FailureReason::Malformed))?;

    let balance_word = ctx
        .json_rpc(
            Method::EthCall,
            json!([{ "to": contract, "data": balance_of_data(owner) }, "latest"]),
        )
        .await?;
    if !is_word(&balance_word) {
        return Err(CallFailure::Asset(FailureReason::Malformed));
    }
    quantity_from_hex(&balance_word, decimals)
}

/// `balanceOf(address)` call data: selector + address left-padded to 32 bytes.
pub(crate) fn balance_of_data(owner: &str) -> String {
    let hex = owner.trim_start_matches("0x").to_ascii_lowercase();
    format!("{BALANCE_OF_SELECTOR}{hex:0>64}")
}

fn is_word(value: &Value) -> bool {
    value
        .as_str()
        .and_then(|s| s.strip_prefix("0x"))
        .is_some_and(|hex| hex.len() == WORD_HEX_LEN)
}

fn decimals_from_word(value: &Value) -> Option<u32> {
    if !is_word(value) {
        return None;
    }
    let digits = hex_to_decimal_string(value.as_str()?).ok()?;
    let decimals: u32 = digits.parse().ok()?;
    (decimals <= MAX_TOKEN_DECIMALS).then_some(decimals)
}

fn quantity_from_hex(value: &Value, decimals: u32) -> Result<Decimal, CallFailure> {
    let hex = value
        .as_str()
        .ok_or(CallFailure::Asset(FailureReason::Malformed))?;
    hex_units_to_decimal(hex, decimals).map_err(|error| {
        CallFailure::Asset(match error {
            UnitsError::OutOfRange => FailureReason::OutOfRange,
            UnitsError::Empty | UnitsError::InvalidDigit => FailureReason::Malformed,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn balance_of_pads_the_address_to_32_bytes() {
        let data = balance_of_data("0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed");
        assert_eq!(
            data,
            "0x70a08231\
             0000000000000000000000005aaeb6053f3e94c9b9a09f33669435e7ef1beaed"
        );
    }

    #[test]
    fn decimals_word() {
        let six = json!(format!("0x{:0>64}", "6"));
        assert_eq!(decimals_from_word(&six), Some(6));
        let eighteen = json!(format!("0x{:0>64}", "12"));
        assert_eq!(decimals_from_word(&eighteen), Some(18));
        assert_eq!(decimals_from_word(&json!("0x")), None);
        assert_eq!(decimals_from_word(&json!("0x12")), None);
        assert_eq!(decimals_from_word(&json!(18)), None);
        let too_big = json!(format!("0x{:0>64}", "100"));
        assert_eq!(decimals_from_word(&too_big), None);
    }

    #[test]
    fn quantity_errors() {
        assert_eq!(
            quantity_from_hex(&json!(null), 18),
            Err(CallFailure::Asset(FailureReason::Malformed))
        );
        assert_eq!(
            quantity_from_hex(&json!("0xnope"), 18),
            Err(CallFailure::Asset(FailureReason::Malformed))
        );
        assert_eq!(
            quantity_from_hex(&json!(format!("0x{}", "f".repeat(64))), 18),
            Err(CallFailure::Asset(FailureReason::OutOfRange))
        );
    }
}
