//! Coinbase CDP API key: the key name and an ECDSA P-256 private key.

use std::fmt;

use p256::ecdsa::SigningKey;
use p256::elliptic_curve::zeroize::Zeroize;

use super::error::CoinbaseError;

/// A CDP API key ready to sign requests. Only ECDSA P-256 keys in PEM are
/// accepted: SEC 1 (`EC PRIVATE KEY`, the format Coinbase hands out) or
/// PKCS #8 (`PRIVATE KEY`) on the P-256 curve. `Debug` hides both the private
/// key and the key name.
#[derive(Clone)]
pub struct CoinbaseCredentials {
    key_name: String,
    signing_key: SigningKey,
}

impl CoinbaseCredentials {
    /// Parses the key. Surrounding whitespace is ignored, and a PEM pasted
    /// from the JSON file Coinbase offers (with literal `\n` escapes) is
    /// accepted. The PEM text is wiped from memory after parsing.
    pub fn new(key_name: String, private_key_pem: String) -> Result<Self, CoinbaseError> {
        let mut private_key_pem = private_key_pem;
        let key_name = key_name.trim().to_string();
        if key_name.is_empty() {
            private_key_pem.zeroize();
            return Err(CoinbaseError::EmptyKeyName);
        }

        let mut pem = normalize_pem(&private_key_pem);
        private_key_pem.zeroize();
        let parsed = p256::SecretKey::from_pem(&pem);
        pem.zeroize();

        let secret = parsed.map_err(|_| CoinbaseError::UnsupportedKey)?;
        Ok(Self {
            key_name,
            signing_key: SigningKey::from(&secret),
        })
    }

    pub(crate) fn key_name(&self) -> &str {
        &self.key_name
    }

    pub(crate) fn signing_key(&self) -> &SigningKey {
        &self.signing_key
    }
}

impl fmt::Debug for CoinbaseCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CoinbaseCredentials")
            .field("key_name", &"[REDACTED]")
            .field("private_key", &"[REDACTED]")
            .finish()
    }
}

/// Trims, and turns literal `\n` escapes into line breaks when the text has
/// no real line breaks (a PEM copied out of a JSON string).
fn normalize_pem(pem: &str) -> String {
    let trimmed = pem.trim();
    if !trimmed.contains('\n') && trimmed.contains("\\n") {
        trimmed.replace("\\n", "\n").trim().to_string()
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_handles_json_escapes() {
        assert_eq!(normalize_pem("  a\nb \n"), "a\nb");
        assert_eq!(normalize_pem("a\\nb\\n"), "a\nb");
        // Real line breaks win: escapes are left alone.
        assert_eq!(normalize_pem("a\nb\\n"), "a\nb\\n");
    }
}
