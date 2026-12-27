use rand::RngCore;
use sha2::{Digest, Sha256};

/// Prefix for generated PFIP bearer tokens.
pub const TOKEN_PREFIX: &str = "pfip_";

/// Computes the lowercase hex SHA-256 digest of a raw bearer token.
///
/// Only this digest is persisted in `api_token.token_hash`; raw tokens are never stored.
pub fn hash_token(raw_token: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(raw_token.as_bytes());
    hex::encode(hasher.finalize())
}

/// Generates a cryptographically random 32-byte bearer token (`pfip_<64 hex chars>`)
/// along with its SHA-256 hex digest for storage.
pub fn generate_token() -> (String, String) {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    let raw = format!("{TOKEN_PREFIX}{}", hex::encode(bytes));
    let digest = hash_token(&raw);
    (raw, digest)
}
