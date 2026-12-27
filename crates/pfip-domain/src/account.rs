use jiff::civil::Date;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::money::Currency;

/// Category of an account inside an institution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AccountKind {
    Brokerage,
    Bank,
    CryptoExchange,
    CryptoWallet,
    Trading,
    Pension,
    Fgts,
    PersonalAssets,
}

/// How an account's positions and history are maintained.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrackingMode {
    Ledger,
    Balance,
}

/// Custody jurisdiction determining the tax regime for assets held in the account.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Default,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Jurisdiction {
    #[default]
    Br,
    Foreign,
}

/// Lifecycle status of an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AccountStatus {
    #[default]
    Active,
    Closed,
}

/// Account holding assets or balances inside an institution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Account {
    pub id: i64,
    pub institution_id: i64,
    pub name: String,
    pub kind: AccountKind,
    pub tracking_mode: TrackingMode,
    pub jurisdiction: Jurisdiction,
    pub currency: Currency,
    pub status: AccountStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub history_complete_since: Option<Date>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub synthetic_asset_id: Option<i64>,
    #[serde(default)]
    pub external_refs: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}
