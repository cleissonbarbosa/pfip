//! Closed list of blockchain networks read by the wallet connection.
//!
//! The list lives in `pfip_domain::chain`, so that the application layer validates what the
//! readers send; this module re-exports it to keep the crate's API.

pub use pfip_domain::chain::network::{Network, NetworkFamily};
