//! ES256 JWT for one Coinbase API request (CDP JWT authentication).
//!
//! Header `{"alg":"ES256","kid":<key name>,"nonce":<random>,"typ":"JWT"}`,
//! claims `{"iss":"cdp","sub":<key name>,"nbf":now,"exp":now+120,
//! "uri":"<METHOD> <host><path>"}`, signature as raw r‖s (64 bytes), every part
//! in base64url without padding.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use p256::ecdsa::Signature;
use p256::ecdsa::signature::Signer;
use serde::Serialize;

use super::credentials::CoinbaseCredentials;

/// Validity of each JWT: 2 minutes.
pub const JWT_LIFETIME_SECS: i64 = 120;

#[derive(Serialize)]
struct Header<'a> {
    alg: &'static str,
    kid: &'a str,
    nonce: &'a str,
    typ: &'static str,
}

#[derive(Serialize)]
struct Claims<'a> {
    iss: &'static str,
    sub: &'a str,
    nbf: i64,
    exp: i64,
    uri: String,
}

/// Builds the signed JWT for `method host path`. Any query string in `path`
/// is left out of the `uri` claim. Pure: the clock and the nonce come in as
/// arguments, and ECDSA signing is deterministic (RFC 6979).
pub fn build_jwt(
    creds: &CoinbaseCredentials,
    method: &str,
    host: &str,
    path: &str,
    now_unix: i64,
    nonce: &str,
) -> String {
    let path = path.split('?').next().unwrap_or(path);
    let header = Header {
        alg: "ES256",
        kid: creds.key_name(),
        nonce,
        typ: "JWT",
    };
    let claims = Claims {
        iss: "cdp",
        sub: creds.key_name(),
        nbf: now_unix,
        exp: now_unix.saturating_add(JWT_LIFETIME_SECS),
        uri: format!("{} {host}{path}", method.to_ascii_uppercase()),
    };
    let header_json = serde_json::to_vec(&header).expect("JWT header serializes");
    let claims_json = serde_json::to_vec(&claims).expect("JWT claims serialize");
    let signing_input = format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(header_json),
        URL_SAFE_NO_PAD.encode(claims_json)
    );
    let signature: Signature = creds.signing_key().sign(signing_input.as_bytes());
    format!(
        "{signing_input}.{}",
        URL_SAFE_NO_PAD.encode(signature.to_bytes())
    )
}

/// A fresh random nonce: 16 bytes as 32 hex digits.
pub fn new_nonce() -> String {
    hex::encode(rand::random::<[u8; 16]>())
}

#[cfg(test)]
mod tests {
    use p256::ecdsa::signature::Verifier;
    use p256::ecdsa::{SigningKey, VerifyingKey};
    use p256::elliptic_curve::Generate;
    use p256::pkcs8::LineEnding;
    use serde_json::{Value, json};

    use super::*;

    fn test_credentials() -> (CoinbaseCredentials, VerifyingKey) {
        let secret = p256::SecretKey::generate();
        let verifying = *SigningKey::from(&secret).verifying_key();
        let pem = secret.to_sec1_pem(LineEnding::LF).unwrap().to_string();
        let creds = CoinbaseCredentials::new("organizations/test-org/apiKeys/test-key".into(), pem)
            .unwrap();
        (creds, verifying)
    }

    fn decode_part(part: &str) -> Value {
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(part).unwrap()).unwrap()
    }

    #[test]
    fn header_claims_expiry_and_signature() {
        let (creds, verifying) = test_credentials();
        let jwt = build_jwt(
            &creds,
            "get",
            "api.coinbase.com",
            "/v2/accounts?limit=100",
            1_765_407_900,
            "00112233445566778899aabbccddeeff",
        );
        let parts: Vec<&str> = jwt.split('.').collect();
        assert_eq!(parts.len(), 3);
        assert!(!jwt.contains('='), "base64url without padding");

        assert_eq!(
            decode_part(parts[0]),
            json!({
                "alg": "ES256",
                "kid": "organizations/test-org/apiKeys/test-key",
                "nonce": "00112233445566778899aabbccddeeff",
                "typ": "JWT"
            })
        );
        assert_eq!(
            decode_part(parts[1]),
            json!({
                "iss": "cdp",
                "sub": "organizations/test-org/apiKeys/test-key",
                "nbf": 1_765_407_900,
                "exp": 1_765_408_020,
                "uri": "GET api.coinbase.com/v2/accounts"
            })
        );

        let signature_bytes = URL_SAFE_NO_PAD.decode(parts[2]).unwrap();
        assert_eq!(signature_bytes.len(), 64, "raw r||s");
        let signature = Signature::from_slice(&signature_bytes).unwrap();
        let signing_input = format!("{}.{}", parts[0], parts[1]);
        verifying
            .verify(signing_input.as_bytes(), &signature)
            .expect("signature verifies with the public key");
        assert!(verifying.verify(b"tampered", &signature).is_err());
    }

    #[test]
    fn deterministic_for_the_same_inputs() {
        let (creds, _) = test_credentials();
        let a = build_jwt(&creds, "GET", "h", "/p", 10, "n");
        let b = build_jwt(&creds, "GET", "h", "/p", 10, "n");
        assert_eq!(a, b);
        let c = build_jwt(&creds, "GET", "h", "/p", 11, "n");
        assert_ne!(a, c);
    }

    #[test]
    fn nonces_are_fresh_hex() {
        let a = new_nonce();
        let b = new_nonce();
        assert_eq!(a.len(), 32);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }
}
