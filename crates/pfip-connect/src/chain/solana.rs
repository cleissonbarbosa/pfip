//! Solana reader: standard Solana JSON-RPC.
//!
//! - `getBalance` (commitment `finalized`) for SOL, 9 decimals; `context.slot`
//!   is the `block_ref`;
//! - `getTokenAccountsByOwner` with `jsonParsed`, once for the Token program
//!   and once for Token-2022. Amounts are summed per mint, with the decimals of
//!   the mint. A queried mint with no token account reads as zero.

use std::collections::BTreeMap;

use rust_decimal::Decimal;
use serde_json::{Value, json};

use super::rpc::{CallContext, CallFailure, Method};
use super::{ChainQuery, FailureReason, QuerySink};
use crate::address::validate_contract;
use crate::units::{UnitsError, units_to_decimal};

/// Decimals of SOL (lamports).
pub const NATIVE_DECIMALS: u32 = 9;

/// SPL Token program.
pub const TOKEN_PROGRAM_ID: &str = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";

/// SPL Token-2022 program.
pub const TOKEN_2022_PROGRAM_ID: &str = "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb";

const COMMITMENT: &str = "finalized";

/// Sum of the token accounts of one mint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MintTotal {
    amount: u128,
    decimals: u32,
}

pub(crate) async fn read(
    ctx: &mut CallContext<'_, '_>,
    query: &ChainQuery,
    sink: &mut QuerySink<'_>,
) {
    if let Some(asset_id) = query.native_asset_id {
        let params = json!([query.address, { "commitment": COMMITMENT }]);
        match ctx.json_rpc(Method::SolanaGetBalance, params).await {
            Ok(result) => match native_balance(&result) {
                Ok((quantity, slot)) => sink.balance(asset_id, quantity, slot),
                Err(reason) => sink.fail(asset_id, reason),
            },
            Err(CallFailure::Asset(reason)) => sink.fail(asset_id, reason),
            Err(CallFailure::Provider(reason)) => {
                sink.fail_pending(reason);
                return;
            }
        }
    }

    let mut wanted = Vec::new();
    for token in &query.tokens {
        if validate_contract(ctx.network, &token.contract).is_ok() {
            wanted.push(token);
        } else {
            sink.fail(token.asset_id, FailureReason::Malformed);
        }
    }
    if wanted.is_empty() {
        return;
    }

    let mut totals: BTreeMap<String, Result<MintTotal, FailureReason>> = BTreeMap::new();
    let mut slot: Option<u64> = None;
    for program in [TOKEN_PROGRAM_ID, TOKEN_2022_PROGRAM_ID] {
        let params = json!([
            query.address,
            { "programId": program },
            { "encoding": "jsonParsed", "commitment": COMMITMENT }
        ]);
        let result = match ctx
            .json_rpc(Method::SolanaGetTokenAccountsByOwner, params)
            .await
        {
            Ok(result) => result,
            Err(CallFailure::Provider(reason)) => {
                sink.fail_pending(reason);
                return;
            }
            Err(CallFailure::Asset(reason)) => {
                // Without both programs no token sum is complete.
                for token in &wanted {
                    sink.fail(token.asset_id, reason);
                }
                return;
            }
        };
        let Some(page_slot) = accumulate_token_accounts(&result, &mut totals) else {
            for token in &wanted {
                sink.fail(token.asset_id, FailureReason::Malformed);
            }
            return;
        };
        slot = Some(slot.map_or(page_slot, |s| s.max(page_slot)));
    }

    let block_ref = slot.map(|s| s.to_string());
    for token in wanted {
        match totals.get(&token.contract) {
            None => sink.balance(token.asset_id, Decimal::ZERO, block_ref.clone()),
            Some(Err(reason)) => sink.fail(token.asset_id, *reason),
            Some(Ok(total)) => match units_to_decimal(&total.amount.to_string(), total.decimals) {
                Ok(quantity) => sink.balance(token.asset_id, quantity, block_ref.clone()),
                Err(UnitsError::OutOfRange) => sink.fail(token.asset_id, FailureReason::OutOfRange),
                Err(_) => sink.fail(token.asset_id, FailureReason::Malformed),
            },
        }
    }
}

/// `{"context":{"slot":N},"value":LAMPORTS}` → (SOL, slot).
fn native_balance(result: &Value) -> Result<(Decimal, Option<String>), FailureReason> {
    let lamports = result
        .get("value")
        .and_then(Value::as_u64)
        .ok_or(FailureReason::Malformed)?;
    let slot = context_slot(result).map(|s| s.to_string());
    let quantity = units_to_decimal(&lamports.to_string(), NATIVE_DECIMALS)
        .map_err(|_| FailureReason::Malformed)?;
    Ok((quantity, slot))
}

fn context_slot(result: &Value) -> Option<u64> {
    result.get("context")?.get("slot")?.as_u64()
}

/// Adds every token account of the page to `totals`, keyed by mint. Returns
/// the page slot, or `None` when the page cannot be interpreted as a whole (an
/// entry whose mint cannot be read could belong to a queried mint).
fn accumulate_token_accounts(
    result: &Value,
    totals: &mut BTreeMap<String, Result<MintTotal, FailureReason>>,
) -> Option<u64> {
    let slot = context_slot(result)?;
    let accounts = result.get("value")?.as_array()?;
    for account in accounts {
        let info = account
            .get("account")?
            .get("data")?
            .get("parsed")?
            .get("info")?;
        let mint = info.get("mint")?.as_str()?;
        let token_amount = info.get("tokenAmount")?;
        let parsed = parse_token_amount(token_amount);

        let entry = totals.entry(mint.to_string()).or_insert(Ok(MintTotal {
            amount: 0,
            decimals: parsed.map_or(0, |(_, d)| d),
        }));
        *entry = match (*entry, parsed) {
            (Err(reason), _) => Err(reason),
            (Ok(_), None) => Err(FailureReason::Malformed),
            (Ok(total), Some((amount, decimals))) => {
                if decimals != total.decimals {
                    Err(FailureReason::Malformed)
                } else {
                    total
                        .amount
                        .checked_add(amount)
                        .map(|amount| MintTotal { amount, decimals })
                        .ok_or(FailureReason::OutOfRange)
                }
            }
        };
    }
    Some(slot)
}

/// `tokenAmount`: `amount` is a string of base units (a u64), `decimals` a u8.
fn parse_token_amount(token_amount: &Value) -> Option<(u128, u32)> {
    let amount = token_amount.get("amount")?.as_str()?;
    if amount.is_empty() || !amount.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let amount: u128 = u64::try_from(amount.parse::<u128>().ok()?).ok()?.into();
    let decimals = u32::try_from(token_amount.get("decimals")?.as_u64()?).ok()?;
    Some((amount, decimals))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(mint: &str, amount: &str, decimals: u64) -> Value {
        json!({
            "pubkey": "11111111111111111111111111111111",
            "account": {
                "data": {
                    "program": "spl-token",
                    "parsed": {
                        "type": "account",
                        "info": {
                            "mint": mint,
                            "owner": "11111111111111111111111111111111",
                            "tokenAmount": { "amount": amount, "decimals": decimals, "uiAmountString": "ignored" }
                        }
                    }
                }
            }
        })
    }

    #[test]
    fn sums_per_mint_and_keeps_decimals() {
        let page = json!({
            "context": { "slot": 300 },
            "value": [account("MintA", "1500000", 6), account("MintA", "500000", 6), account("MintB", "7", 0)]
        });
        let mut totals = BTreeMap::new();
        assert_eq!(accumulate_token_accounts(&page, &mut totals), Some(300));
        assert_eq!(
            totals.get("MintA"),
            Some(&Ok(MintTotal {
                amount: 2_000_000,
                decimals: 6
            }))
        );
        assert_eq!(
            totals.get("MintB"),
            Some(&Ok(MintTotal {
                amount: 7,
                decimals: 0
            }))
        );
    }

    #[test]
    fn inconsistent_decimals_or_bad_amount_mark_the_mint() {
        let page = json!({
            "context": { "slot": 1 },
            "value": [account("MintA", "1", 6), account("MintA", "1", 9), account("MintC", "-1", 6)]
        });
        let mut totals = BTreeMap::new();
        accumulate_token_accounts(&page, &mut totals).unwrap();
        assert_eq!(totals.get("MintA"), Some(&Err(FailureReason::Malformed)));
        assert_eq!(totals.get("MintC"), Some(&Err(FailureReason::Malformed)));
    }

    #[test]
    fn unparsed_account_invalidates_the_page() {
        let page = json!({
            "context": { "slot": 1 },
            "value": [{ "account": { "data": ["base64data", "base64"] } }]
        });
        let mut totals = BTreeMap::new();
        assert_eq!(accumulate_token_accounts(&page, &mut totals), None);
        assert_eq!(
            accumulate_token_accounts(&json!({"value": []}), &mut totals),
            None
        );
    }

    #[test]
    fn native_balance_parsing() {
        let (quantity, slot) =
            native_balance(&json!({"context": {"slot": 42}, "value": 2_500_000_000_u64})).unwrap();
        assert_eq!(quantity.to_string(), "2.500000000");
        assert_eq!(slot.as_deref(), Some("42"));
        assert_eq!(
            native_balance(&json!({"value": "12"})),
            Err(FailureReason::Malformed)
        );
    }
}
