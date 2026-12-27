//! Read-only client of the Meu Pluggy API, the Open Finance connector of phase 9
//! (`fase-9-open-finance.md`, ADR 0019).
//!
//! The client id and secret become an API key through `POST /auth`; the key stays in memory
//! and goes in the `X-API-KEY` header of the reads: an item, its bank accounts, its
//! investments and their transactions. There is no payment call, not even to test one.

pub mod client;
pub mod credentials;
pub mod error;

pub use client::{
    DEFAULT_KEY_MAX_AGE, DEFAULT_PLUGGY_BASE_URL, DEFAULT_RATE_LIMIT_WAIT_CAP,
    MAX_RATE_LIMIT_RETRIES, PluggyApi, PluggyClient,
};
pub use credentials::PluggyCredentials;
pub use error::PluggyError;
