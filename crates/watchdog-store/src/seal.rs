//! Seals a credential before it is written. The same function is used by the
//! native database and the Worker. The key is supplied by the caller and is
//! not derived from a storage or operator secret.
//!
//! Each seal draws a fresh 96-bit nonce from the platform CSPRNG. The nonce is
//! stored beside the ciphertext. Opening uses that stored nonce, so records
//! written by the previous deterministic construction remain readable.

use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{ChaCha20Poly1305, KeyInit, Nonce};

use crate::model::StoreError;

pub fn seal_secret(
    key: &[u8; 32],
    id: &str,
    secret: &str,
) -> Result<([u8; 12], Vec<u8>), StoreError> {
    let mut nonce = [0u8; 12];
    getrandom::getrandom(&mut nonce).map_err(|_| StoreError::Invalid)?;
    let cipher = ChaCha20Poly1305::new_from_slice(key).map_err(|_| StoreError::Invalid)?;
    let ciphertext = cipher
        .encrypt(
            &Nonce::from(nonce),
            Payload {
                msg: secret.as_bytes(),
                aad: id.as_bytes(),
            },
        )
        .map_err(|_| StoreError::Invalid)?;
    Ok((nonce, ciphertext))
}

pub fn open_secret(
    key: &[u8; 32],
    id: &str,
    nonce: &[u8],
    ciphertext: &[u8],
) -> Result<String, StoreError> {
    if nonce.len() != 12 {
        return Err(StoreError::Invalid);
    }
    let cipher = ChaCha20Poly1305::new_from_slice(key).map_err(|_| StoreError::Invalid)?;
    let nonce = Nonce::try_from(nonce).map_err(|_| StoreError::Invalid)?;
    let plain = cipher
        .decrypt(
            &nonce,
            Payload {
                msg: ciphertext,
                aad: id.as_bytes(),
            },
        )
        .map_err(|_| StoreError::Invalid)?;
    String::from_utf8(plain).map_err(|_| StoreError::Invalid)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> serde_json::Value {
        serde_json::from_str(include_str!(
            "../../../testdata/crypto-pre-upgrade/fixtures.json"
        ))
        .expect("pre-upgrade fixtures")
    }

    fn hex32(value: &str) -> [u8; 32] {
        hex::decode(value).unwrap().try_into().unwrap()
    }

    #[test]
    fn a_sealed_credential_round_trips_and_rejects_the_wrong_binding() {
        let key = [3u8; 32];
        let (nonce, ciphertext) = seal_secret(&key, "cred-1", "fixture-secret").unwrap();
        assert_eq!(
            open_secret(&key, "cred-1", &nonce, &ciphertext).unwrap(),
            "fixture-secret"
        );
        assert!(open_secret(&key, "cred-2", &nonce, &ciphertext).is_err());
        assert!(open_secret(&[4u8; 32], "cred-1", &nonce, &ciphertext).is_err());
        let mut tampered = ciphertext.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 1;
        assert!(open_secret(&key, "cred-1", &nonce, &tampered).is_err());
        assert!(open_secret(&key, "cred-1", &nonce[..11], &ciphertext).is_err());
        assert!(open_secret(&key, "cred-1", &nonce, &ciphertext[..ciphertext.len() - 1]).is_err());
    }

    #[test]
    fn resealing_the_same_credential_draws_a_fresh_nonce() {
        let key = [3u8; 32];
        let first = seal_secret(&key, "cred-1", "fixture-secret").unwrap();
        let second = seal_secret(&key, "cred-1", "fixture-secret").unwrap();
        assert_ne!(first.0, second.0);
        assert_ne!(first.1, second.1);
        assert_eq!(
            open_secret(&key, "cred-1", &first.0, &first.1).unwrap(),
            "fixture-secret"
        );
        assert_eq!(
            open_secret(&key, "cred-1", &second.0, &second.1).unwrap(),
            "fixture-secret"
        );
    }

    #[test]
    fn a_pre_upgrade_catalog_credential_remains_readable() {
        let record = &fixture()["catalogCredential"];
        let key = hex32(record["keyHex"].as_str().unwrap());
        let nonce = hex::decode(record["nonceHex"].as_str().unwrap()).unwrap();
        let ciphertext = hex::decode(record["ciphertextHex"].as_str().unwrap()).unwrap();
        assert_eq!(
            open_secret(&key, record["id"].as_str().unwrap(), &nonce, &ciphertext).unwrap(),
            record["secret"].as_str().unwrap()
        );
        assert!(open_secret(&key, "cred-2", &nonce, &ciphertext).is_err());
        let mut truncated = ciphertext.clone();
        truncated.pop();
        assert!(open_secret(&key, "cred-1", &nonce, &truncated).is_err());
    }
}
