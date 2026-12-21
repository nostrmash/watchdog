use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};

type HmacSha256 = Hmac<Sha256>;

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// The digest in standard base64, the form a `Content-Security-Policy` hash source takes.
pub fn sha256_base64(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(Sha256::digest(bytes))
}

pub fn hmac_sha256_hex(secret: &str, message: &str) -> String {
    let mut mac =
        HmacSha256::new_from_slice(secret.as_bytes()).expect("hmac accepts any key length");
    mac.update(message.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

pub fn verify_hmac_sha256(secret: &str, message: &str, signature_hex: &str) -> bool {
    if secret.is_empty()
        || signature_hex.len() != 64
        || !signature_hex.chars().all(|ch| ch.is_ascii_hexdigit())
    {
        return false;
    }
    let Ok(expected) = hex::decode(signature_hex) else {
        return false;
    };
    let mut mac =
        HmacSha256::new_from_slice(secret.as_bytes()).expect("hmac accepts any key length");
    mac.update(message.as_bytes());
    mac.verify_slice(&expected).is_ok()
}

pub fn operator_authorized(header: &str, operator: &str) -> bool {
    let token = header
        .strip_prefix("Bearer ")
        .or_else(|| header.strip_prefix("bearer "))
        .unwrap_or("")
        .trim();
    !operator.is_empty() && secrets_equal(operator, token)
}

/// Compare two secrets without revealing which one was longer.
/// Both values are hashed first, matching the previous Worker.
pub fn secrets_equal(left: &str, right: &str) -> bool {
    if left.is_empty() || right.is_empty() {
        return false;
    }
    let a = Sha256::digest(left.as_bytes());
    let b = Sha256::digest(right.as_bytes());
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn canonical_heartbeat(
    timestamp: &str,
    nonce: &str,
    method: &str,
    path: &str,
    body: &[u8],
) -> String {
    format!(
        "{timestamp}\n{nonce}\n{}\n{path}\n{}",
        method.to_ascii_uppercase(),
        sha256_hex(body)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_round_trip_and_constant_secret_compare() {
        let sig = hmac_sha256_hex("key", "message");
        assert!(verify_hmac_sha256("key", "message", &sig));
        assert!(!verify_hmac_sha256("key", "other", &sig));
        assert!(secrets_equal("same", "same"));
        assert!(!secrets_equal("same", "different"));
        assert!(!secrets_equal("", "same"));
    }

    #[test]
    fn sha256_matches_the_published_nist_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn hmac_sha256_matches_rfc_4231_case_1() {
        let key = [0x0b; 20];
        let mut mac = HmacSha256::new_from_slice(&key).expect("hmac key");
        mac.update(b"Hi There");
        assert_eq!(
            hex::encode(mac.finalize().into_bytes()),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        assert_eq!(
            hmac_sha256_hex("key", "The quick brown fox jumps over the lazy dog"),
            "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8"
        );
    }

    #[test]
    fn pre_upgrade_hash_and_mac_fixtures_still_match() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../testdata/crypto-pre-upgrade/fixtures.json"
        ))
        .unwrap();
        assert_eq!(
            sha256_hex(b""),
            fixture["sha256"]["empty"].as_str().unwrap()
        );
        assert_eq!(
            sha256_hex(b"abc"),
            fixture["sha256"]["abc"].as_str().unwrap()
        );
        assert_eq!(
            hmac_sha256_hex("key", "The quick brown fox jumps over the lazy dog"),
            fixture["hmacSha256"]["watchdog"].as_str().unwrap()
        );
        let key = [0x0b; 20];
        let mut mac = HmacSha256::new_from_slice(&key).expect("hmac key");
        mac.update(b"Hi There");
        assert_eq!(
            hex::encode(mac.finalize().into_bytes()),
            fixture["hmacSha256"]["rfc4231Case1"].as_str().unwrap()
        );
    }
}
