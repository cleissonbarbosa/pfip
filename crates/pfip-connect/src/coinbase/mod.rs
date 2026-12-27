//! Read-only client of the Coinbase App API (spec sections 2.8 to 2.10).
//!
//! The key must be an ECDSA P-256 (ES256) CDP key with only the *View*
//! permission. Every request carries a fresh JWT valid for 120 seconds. The
//! client only reads: permissions, accounts and transactions.

pub mod client;
pub mod credentials;
pub mod error;
pub mod jwt;
pub mod snapshot;

pub use client::{
    ACCOUNT_TYPES, CoinbaseApi, CoinbaseClient, DEFAULT_COINBASE_BASE_URL, KeyPermissions,
};
pub use credentials::CoinbaseCredentials;
pub use error::CoinbaseError;
pub use jwt::{JWT_LIFETIME_SECS, build_jwt, new_nonce};
pub use snapshot::{COINBASE_SNAPSHOT_FORMAT, build_snapshot};
