//! Seals a credential before it is written. The same function is used by the
//! native database and the Worker. The key is supplied by the caller and is
//! not derived from a storage or operator secret.

use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{ChaCha20Poly1305, KeyInit, Nonce};
use sha2::{Digest, Sha256};

use crate::model::StoreError;

pub fn seal_secret(
    key: &[u8; 32],
    id: &str,
    secret: &str,
) -> Result<([u8; 12], Vec<u8>), StoreError> {
    let mut digest = Sha256::new();
    digest.update(b"watchdog-catalog-credential-v1");
    digest.update(id.as_bytes());
    digest.update(secret.as_bytes());
    let hashed = digest.finalize();
    let mut nonce = [0u8; 12];
    nonce.copy_from_slice(&hashed[..12]);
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
    }

    #[test]
    fn credential_sealing_is_deterministic_for_the_same_inputs() {
        let key = [3u8; 32];
        let first = seal_secret(&key, "cred-1", "fixture-secret").unwrap();
        let second = seal_secret(&key, "cred-1", "fixture-secret").unwrap();
        assert_eq!(first, second);
    }
}
