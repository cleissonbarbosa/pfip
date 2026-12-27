#![deny(clippy::float_arithmetic)]
#![deny(clippy::float_cmp)]

//! Read-only connections that send user-identifying data off the machine:
//! public wallet balances read from blockchains (`chain`), the Coinbase App
//! API read with a view-only key (`coinbase`) and the Open Finance data of the
//! Meu Pluggy, read with the client id and secret of a Pluggy application
//! without payments enabled (`pluggy`, ADR 0019).
//!
//! Nothing here moves money, signs a transaction, sends an order or calls a
//! payment operation. Addresses, keys, secrets, item and investment ids,
//! quantities and provider URLs never appear in errors, logs or `Debug`.

pub mod adapter;
pub mod address;
pub mod chain;
pub mod coinbase;
mod http;
pub mod network;
pub mod pluggy;
pub mod secret;
pub mod units;

pub use adapter::{ConnectAdapter, pluggy_app_error};
pub use address::{AddressError, same_address, validate_address, validate_contract};
pub use chain::{
    ChainBalance, ChainBudget, ChainFailure, ChainProviderConfig, ChainQuery, ChainReadOutcome,
    ChainReader, ChainSetupError, DEFAULT_MEMPOOL_BASE_URL, FailureReason, HttpChainReader,
    PROVIDER_ALCHEMY, PROVIDER_MEMPOOL_SPACE, PROVIDER_RPC, ProviderBudget, ProviderUsage,
    TokenQuery, alchemy_slug,
};
pub use coinbase::{
    COINBASE_SNAPSHOT_FORMAT, CoinbaseApi, CoinbaseClient, CoinbaseCredentials, CoinbaseError,
    DEFAULT_COINBASE_BASE_URL, KeyPermissions, build_jwt, build_snapshot,
};
pub use http::{CONNECT_USER_AGENT, DEFAULT_HTTP_TIMEOUT};
pub use network::{Network, NetworkFamily};
pub use pluggy::{
    DEFAULT_PLUGGY_BASE_URL, MAX_RATE_LIMIT_RETRIES, PluggyApi, PluggyClient, PluggyCredentials,
    PluggyError,
};
pub use secret::SecretString;
pub use units::{UnitsError, hex_units_to_decimal, units_to_decimal};
