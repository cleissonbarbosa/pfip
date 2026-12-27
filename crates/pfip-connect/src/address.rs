//! Public address and token contract validation per network family.
//!
//! The rules live in `pfip_domain::chain`, so that `account_upsert` and `asset_upsert` apply
//! them; this module re-exports them to keep the crate's API.

pub use pfip_domain::chain::address::{
    AddressError, same_address, validate_address, validate_contract,
};
