use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Category of an institution where accounts exist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InstitutionKind {
    Bank,
    Broker,
    CryptoExchange,
    Wallet,
    Government,
    Insurer,
    #[serde(rename = "self")]
    SelfOwned,
}

/// Financial institution or custody entity (including `self` for personal assets).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Institution {
    pub id: i64,
    pub name: String,
    pub kind: InstitutionKind,
    pub country: String,
    pub created_at: String,
}
