//! Blockchain networks and public address validation
//! (`docs/roadmap/especificacoes/fase-8-conexoes-automaticas.md`, sections 2.1 and 2.2).
//!
//! Pure code: the closed list of networks read by the wallet connection, the protocol family
//! of each one, and the validation of public addresses and token contracts. It lives in the
//! domain so that `account_upsert` and `asset_upsert` validate what the readers of
//! `pfip-connect` will later send.

pub mod address;
pub mod network;

pub use address::{AddressError, same_address, validate_address, validate_contract};
pub use network::{Network, NetworkFamily};
