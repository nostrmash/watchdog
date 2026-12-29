//! Sealed account document.
//!
//! Plaintext is the MDK provider, including OpenMLS private state. ChaCha20-Poly1305
//! seals it before Durable Object storage. A wrong key or a truncated blob fails closed.

use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{ChaCha20Poly1305, KeyInit, Nonce};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::state::SavedState;

pub const FORMAT_VERSION: u32 = 2;
pub const KEY_VERSION: u8 = 1;
const MAGIC: &[u8] = b"MWDO";
pub const MAX_DOCUMENT_BYTES: usize = 8 * 1024 * 1024;
const HEADER: usize = 4 + 1 + 1 + 12;

/// Binds a snapshot to one project Durable Object and one account.
///
/// The associated data is authenticated by ChaCha20-Poly1305. A snapshot sealed
/// for another project or account does not decrypt. Restoring an older backup
/// of both the ciphertext and this binding together is still a rollback; the
/// Durable Object revision compare-and-swap is what rejects a losing writer.
#[derive(Clone, Copy)]
pub struct SealBinding<'a> {
    pub project_id: &'a str,
    pub account_hex: &'a str,
}

#[derive(Debug, thiserror::Error)]
pub enum PersistError {
    #[error("storage document is corrupt")]
    Corrupt,
    #[error("storage format {found} is not supported (latest {latest})")]
    Unsupported { found: u32, latest: u32 },
    #[error("storage capacity exhausted")]
    Capacity,
    #[error("storage export is not at a transaction boundary")]
    Busy,
    #[error("randomness failed")]
    Random,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Document {
    pub format: u32,
    pub(crate) state: SavedState,
}

pub fn seal(
    key: &[u8; 32],
    binding: SealBinding<'_>,
    document: &Document,
) -> Result<Vec<u8>, PersistError> {
    let aad = associated_data(binding, FORMAT_VERSION)?;
    let plain = Zeroizing::new(serde_json::to_vec(document).map_err(|_| PersistError::Corrupt)?);
    if plain.len() > MAX_DOCUMENT_BYTES {
        return Err(PersistError::Capacity);
    }
    // JSON contains repeated keys and byte arrays. Compress before sealing
    // so a full active journal fits within the Durable Object row limit.
    let compressed = Zeroizing::new(miniz_oxide::deflate::compress_to_vec_zlib(&plain, 3));
    let mut nonce = [0u8; 12];
    getrandom::getrandom(&mut nonce).map_err(|_| PersistError::Random)?;
    let cipher = ChaCha20Poly1305::new_from_slice(key).map_err(|_| PersistError::Corrupt)?;
    let ciphertext = cipher
        .encrypt(
            &Nonce::from(nonce),
            Payload {
                msg: &compressed,
                aad: &aad,
            },
        )
        .map_err(|_| PersistError::Corrupt)?;
    let mut out = Vec::with_capacity(HEADER + ciphertext.len());
    out.extend_from_slice(MAGIC);
    out.push(FORMAT_VERSION as u8);
    out.push(KEY_VERSION);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

pub fn open_sealed(
    key: &[u8; 32],
    binding: SealBinding<'_>,
    bytes: &[u8],
) -> Result<Document, PersistError> {
    open_sealed_with_size(key, binding, bytes).map(|(document, _)| document)
}

pub fn open_sealed_with_size(
    key: &[u8; 32],
    binding: SealBinding<'_>,
    bytes: &[u8],
) -> Result<(Document, usize), PersistError> {
    if bytes.len() < HEADER + 16 || bytes.len() > HEADER + MAX_DOCUMENT_BYTES + 16 {
        return Err(PersistError::Corrupt);
    }
    if &bytes[..4] != MAGIC {
        return Err(PersistError::Corrupt);
    }
    let version = u32::from(bytes[4]);
    if version != 1 && version != FORMAT_VERSION {
        return Err(PersistError::Unsupported {
            found: version,
            latest: FORMAT_VERSION,
        });
    }
    let key_version = bytes[5];
    if key_version != KEY_VERSION {
        return Err(PersistError::Unsupported {
            found: u32::from(key_version),
            latest: u32::from(KEY_VERSION),
        });
    }
    let aad = associated_data(binding, version)?;
    let nonce = &bytes[6..18];
    let ciphertext = &bytes[18..];
    let cipher = ChaCha20Poly1305::new_from_slice(key).map_err(|_| PersistError::Corrupt)?;
    let nonce = Nonce::try_from(nonce).map_err(|_| PersistError::Corrupt)?;
    let decoded = Zeroizing::new(cipher
        .decrypt(
            &nonce,
            Payload {
                msg: ciphertext,
                aad: &aad,
            },
        )
        .map_err(|_| PersistError::Corrupt)?);
    let plain = if version == 1 {
        decoded
    } else {
        Zeroizing::new(miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(
            &decoded, MAX_DOCUMENT_BYTES,
        ).map_err(|_| PersistError::Corrupt)?)
    };
    let document: Document = serde_json::from_slice(&plain).map_err(|_| PersistError::Corrupt)?;
    if document.format != version {
        return Err(PersistError::Unsupported {
            found: document.format,
            latest: FORMAT_VERSION,
        });
    }
    Ok((document, plain.len()))
}

fn associated_data(binding: SealBinding<'_>, version: u32) -> Result<Vec<u8>, PersistError> {
    if binding.project_id.is_empty()
        || binding.project_id.len() > 128
        || binding.account_hex.len() != 64
        || !binding.account_hex.chars().all(|ch| ch.is_ascii_hexdigit())
    {
        return Err(PersistError::Corrupt);
    }
    let mut aad = Vec::with_capacity(8 + binding.project_id.len() + binding.account_hex.len());
    aad.extend_from_slice(MAGIC);
    aad.push(version as u8);
    aad.push(KEY_VERSION);
    aad.extend_from_slice(binding.project_id.as_bytes());
    aad.push(0xff);
    aad.extend_from_slice(binding.account_hex.as_bytes());
    Ok(aad)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chacha20poly1305::aead::{Aead, KeyInit, Payload};
    use chacha20poly1305::{ChaCha20Poly1305, Nonce};

    fn hex(bytes: &[u8]) -> String {
        hex::encode(bytes)
    }

    #[test]
    fn chacha20poly1305_matches_rfc_8439_section_2_8_2() {
        let key = [
            0x80, 0x81, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x8b, 0x8c, 0x8d,
            0x8e, 0x8f, 0x90, 0x91, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0x9b,
            0x9c, 0x9d, 0x9e, 0x9f,
        ];
        let nonce = [
            0x07, 0x00, 0x00, 0x00, 0x40, 0x41, 0x42, 0x43, 0x44, 0x45, 0x46, 0x47,
        ];
        let aad = [
            0x50, 0x51, 0x52, 0x53, 0xc0, 0xc1, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7,
        ];
        let plain = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.";
        let cipher = ChaCha20Poly1305::new_from_slice(&key).unwrap();
        let sealed = cipher
            .encrypt(
                &Nonce::from(nonce),
                Payload {
                    msg: plain,
                    aad: &aad,
                },
            )
            .unwrap();
        assert_eq!(
            hex(&sealed),
            "d31a8d34648e60db7b86afbc53ef7ec2a4aded51296e08fea9e2b5a736ee62d63dbea45e8ca9671282fafb69da92728b1a71de0a9e060b2905d6a5b67ecd3b3692ddbd7f2d778b8c9803aee328091b58fab324e4fad675945585808b4831d7bc3ff4def08e4b7a9de576d26586cec64b6116\
             1ae10b594f09e26a7e902ecbd0600691"
                .replace([' ', '\n', '\\'], "")
        );
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../testdata/crypto-pre-upgrade/fixtures.json"
        ))
        .unwrap();
        assert_eq!(
            hex(&sealed),
            fixture["chacha20poly1305Rfc8439"].as_str().unwrap()
        );
        let opened = cipher
            .decrypt(
                &Nonce::from(nonce),
                Payload {
                    msg: &sealed,
                    aad: &aad,
                },
            )
            .unwrap();
        assert_eq!(opened, plain);
        let mut wrong_aad = aad;
        wrong_aad[0] ^= 1;
        assert!(cipher
            .decrypt(
                &Nonce::from(nonce),
                Payload {
                    msg: &sealed,
                    aad: &wrong_aad,
                },
            )
            .is_err());
    }

    #[test]
    fn a_pre_upgrade_sealed_snapshot_remains_readable() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../testdata/crypto-pre-upgrade/fixtures.json"
        ))
        .unwrap();
        let snapshot = &fixture["snapshot"];
        let key = hex::decode(snapshot["keyHex"].as_str().unwrap()).unwrap();
        let key: [u8; 32] = key.try_into().unwrap();
        let account_hex = snapshot["accountHex"].as_str().unwrap();
        let binding = SealBinding {
            project_id: snapshot["projectId"].as_str().unwrap(),
            account_hex,
        };
        let sealed = hex::decode(snapshot["sealedHex"].as_str().unwrap()).unwrap();
        let opened = open_sealed(&key, binding, &sealed).unwrap();
        assert_eq!(opened.format, snapshot["format"].as_u64().unwrap() as u32);
        assert!(open_sealed(&[8u8; 32], binding, &sealed).is_err());
        let other = SealBinding {
            project_id: "other-project",
            account_hex,
        };
        assert!(open_sealed(&key, other, &sealed).is_err());
        let mut truncated = sealed.clone();
        truncated.pop();
        assert!(open_sealed(&key, binding, &truncated).is_err());
        let mut bad_nonce = sealed.clone();
        bad_nonce[6] ^= 1;
        assert!(open_sealed(&key, binding, &bad_nonce).is_err());
    }

    #[test]
    fn a_fixed_nonce_snapshot_fixture_remains_readable() {
        let key = [7u8; 32];
        let binding = SealBinding {
            project_id: "smartflowsocial",
            account_hex: &"ab".repeat(32),
        };
        let document = crate::MemoryMdkStorage::empty().to_document().unwrap();
        let aad = associated_data(binding, FORMAT_VERSION).unwrap();
        let plain = serde_json::to_vec(&document).unwrap();
        let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&plain, 3);
        let nonce = [9u8; 12];
        let cipher = ChaCha20Poly1305::new_from_slice(&key).unwrap();
        let ciphertext = cipher
            .encrypt(
                &Nonce::from(nonce),
                Payload {
                    msg: &compressed,
                    aad: &aad,
                },
            )
            .unwrap();
        let mut sealed = Vec::new();
        sealed.extend_from_slice(MAGIC);
        sealed.push(FORMAT_VERSION as u8);
        sealed.push(KEY_VERSION);
        sealed.extend_from_slice(&nonce);
        sealed.extend_from_slice(&ciphertext);
        let opened = open_sealed(&key, binding, &sealed).unwrap();
        assert_eq!(opened.format, FORMAT_VERSION);
        assert!(open_sealed(&[8u8; 32], binding, &sealed).is_err());
        let other = SealBinding {
            project_id: "other-project",
            account_hex: binding.account_hex,
        };
        assert!(open_sealed(&key, other, &sealed).is_err());
        let mut truncated = sealed.clone();
        truncated.pop();
        assert!(open_sealed(&key, binding, &truncated).is_err());
        let mut bad_nonce = sealed.clone();
        bad_nonce[6] ^= 1;
        assert!(open_sealed(&key, binding, &bad_nonce).is_err());
    }

    #[test]
    fn hkdf_sha256_matches_rfc_5869_case_1() {
        let ikm = [0x0b; 22];
        let salt = [
            0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c,
        ];
        let info = [0xf0, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9];
        let hkdf = hkdf::Hkdf::<sha2::Sha256>::new(Some(&salt), &ikm);
        let mut okm = [0u8; 42];
        hkdf.expand(&info, &mut okm).unwrap();
        assert_eq!(
            hex(&okm),
            "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865"
        );
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../testdata/crypto-pre-upgrade/fixtures.json"
        ))
        .unwrap();
        assert_eq!(
            hex(&okm),
            fixture["hkdfSha256Rfc5869Case1"].as_str().unwrap()
        );
    }
}

impl Document {
    pub fn take_publications(&mut self) -> Vec<crate::PreparedPublication> {
        std::mem::take(&mut self.state.journal)
    }

    pub fn set_publications(&mut self, journal: Vec<crate::PreparedPublication>) {
        self.state.journal = journal;
    }
}

/// Application encryption for a versioned granular record. The SQL record
/// identity and its revision are part of the authenticated context.
pub struct RecordScope<'a> {
    pub generation: u64,
    pub family: &'a str,
    pub identity: &'a str,
    pub revision: u64,
}

/// Authenticated-authority pointer to one sealed record. The enclosing
/// authority must supply the expected pointer from its current revision.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RecordCommitment {
    pub revision: u64,
    pub digest: String,
    pub sealed_bytes: usize,
}

impl RecordCommitment {
    pub fn from_sealed(revision: u64, bytes: &[u8]) -> Self {
        use sha2::Digest;
        Self { revision, digest: hex::encode(sha2::Sha256::digest(bytes)), sealed_bytes: bytes.len() }
    }

    pub fn matches(&self, revision: u64, bytes: &[u8]) -> bool {
        revision == self.revision && bytes.len() == self.sealed_bytes
            && Self::from_sealed(revision, bytes).digest == self.digest
    }
}

#[derive(Clone)]
pub struct RecordCipher {
    key: Zeroizing<[u8; 32]>,
    binding: [u8; 32],
}

pub(crate) fn record_binding(binding: SealBinding<'_>) -> Result<[u8; 32], PersistError> {
    use sha2::Digest;
    Ok(sha2::Sha256::digest(associated_data(binding, FORMAT_VERSION)?).into())
}

impl RecordCipher {
    pub fn new(master: &[u8; 32], binding: SealBinding<'_>) -> Result<Self, PersistError> {
        use sha2::Digest;
        let context = associated_data(binding, FORMAT_VERSION)?;
        let mut key = Zeroizing::new([0u8; 32]);
        hkdf::Hkdf::<sha2::Sha256>::new(Some(b"watchdog/marmot/granular-publication/v1"), master)
            .expand(&context, &mut *key)
            .map_err(|_| PersistError::Corrupt)?;
        Ok(Self { key, binding: sha2::Sha256::digest(&context).into() })
    }

    pub(crate) fn binding(&self) -> [u8; 32] {
        self.binding
    }

    fn context(scope: &RecordScope<'_>) -> Result<Vec<u8>, PersistError> {
        serde_json::to_vec(&(1u8, KEY_VERSION, scope.generation, scope.family, scope.identity, scope.revision))
            .map_err(|_| PersistError::Corrupt)
    }

    pub fn seal<T: Serialize>(&self, scope: RecordScope<'_>, value: &T, limit: usize) -> Result<Vec<u8>, PersistError> {
        let bytes = Zeroizing::new(serde_json::to_vec(value).map_err(|_| PersistError::Corrupt)?);
        self.seal_record_bytes(scope, &bytes, limit)
    }

    pub(crate) fn seal_compressed<T: Serialize>(&self, scope: RecordScope<'_>, value: &T, limit: usize) -> Result<Vec<u8>, PersistError> {
        let plain = Zeroizing::new(serde_json::to_vec(value).map_err(|_| PersistError::Corrupt)?);
        if plain.len() > limit {
            return Err(PersistError::Capacity);
        }
        let compressed = Zeroizing::new(miniz_oxide::deflate::compress_to_vec_zlib(&plain, 3));
        self.seal_record_bytes(scope, &compressed, limit)
    }

    pub(crate) fn seal_record_bytes(&self, scope: RecordScope<'_>, bytes: &[u8], limit: usize) -> Result<Vec<u8>, PersistError> {
        if bytes.len() > limit { return Err(PersistError::Capacity); }
        let mut nonce = [0u8; 12];
        getrandom::getrandom(&mut nonce).map_err(|_| PersistError::Random)?;
        let cipher = ChaCha20Poly1305::new((&*self.key).into());
        let sealed = cipher.encrypt(&Nonce::from(nonce), Payload { msg: bytes, aad: &Self::context(&scope)? })
            .map_err(|_| PersistError::Corrupt)?;
        let mut output = vec![1, KEY_VERSION];
        output.extend_from_slice(&nonce);
        output.extend(sealed);
        Ok(output)
    }

    pub fn open<T: serde::de::DeserializeOwned>(&self, scope: RecordScope<'_>, bytes: &[u8], limit: usize) -> Result<T, PersistError> {
        let value = self.open_record_bytes(scope, bytes, limit)?;
        serde_json::from_slice(&value).map_err(|_| PersistError::Corrupt)
    }

    pub(crate) fn open_compressed<T: serde::de::DeserializeOwned>(&self, scope: RecordScope<'_>, bytes: &[u8], limit: usize) -> Result<T, PersistError> {
        let compressed = self.open_record_bytes(scope, bytes, limit)?;
        let value = Zeroizing::new(miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&compressed, limit)
            .map_err(|_| PersistError::Corrupt)?);
        serde_json::from_slice(&value).map_err(|_| PersistError::Corrupt)
    }

    /// Seal a bounded JSON record, using compression only when it saves bytes.
    /// The one-byte codec discriminator is inside the authenticated plaintext.
    pub fn seal_compact<T: Serialize>(&self, scope: RecordScope<'_>, value: &T, limit: usize) -> Result<Vec<u8>, PersistError> {
        let plain = Zeroizing::new(serde_json::to_vec(value).map_err(|_| PersistError::Corrupt)?);
        if plain.len() > limit {
            return Err(PersistError::Capacity);
        }
        let compressed = Zeroizing::new(miniz_oxide::deflate::compress_to_vec_zlib(&plain, 3));
        let (codec, body) = if compressed.len() < plain.len() {
            (1, compressed.as_slice())
        } else {
            (0, plain.as_slice())
        };
        let mut record = Zeroizing::new(Vec::with_capacity(body.len() + 1));
        record.push(codec);
        record.extend_from_slice(body);
        self.seal_record_bytes(scope, &record, limit + 1)
    }

    /// The decoded length stays bounded even when the sealed record is small.
    pub fn open_compact<T: serde::de::DeserializeOwned>(
        &self,
        scope: RecordScope<'_>,
        bytes: &[u8],
        limit: usize,
        expected_len: Option<usize>,
    ) -> Result<T, PersistError> {
        let record = self.open_record_bytes(scope, bytes, limit + 1)?;
        let (&codec, body) = record.split_first().ok_or(PersistError::Corrupt)?;
        let expanded;
        let plain = match codec {
            0 => body,
            1 => {
                expanded = Zeroizing::new(miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(body, limit)
                    .map_err(|_| PersistError::Corrupt)?);
                expanded.as_slice()
            }
            _ => return Err(PersistError::Corrupt),
        };
        if plain.len() > limit || expected_len.is_some_and(|expected| expected != plain.len()) {
            return Err(PersistError::Corrupt);
        }
        serde_json::from_slice(plain).map_err(|_| PersistError::Corrupt)
    }

    pub(crate) fn open_record_bytes(&self, scope: RecordScope<'_>, bytes: &[u8], limit: usize) -> Result<Zeroizing<Vec<u8>>, PersistError> {
        if !(30..=limit + 30).contains(&bytes.len()) || bytes[..2] != [1, KEY_VERSION] {
            return Err(PersistError::Corrupt);
        }
        let nonce = Nonce::try_from(&bytes[2..14]).map_err(|_| PersistError::Corrupt)?;
        let cipher = ChaCha20Poly1305::new((&*self.key).into());
        let value = cipher.decrypt(&nonce, Payload { msg: &bytes[14..], aad: &Self::context(&scope)? })
            .map_err(|_| PersistError::Corrupt)?;
        Ok(Zeroizing::new(value))
    }

    /// Use a separate derivation domain for the SQL operation lookup key.
    pub fn operation_key(&self, operation: &str) -> Result<String, PersistError> {
        let mut tag = [0u8; 32];
        hkdf::Hkdf::<sha2::Sha256>::new(Some(b"watchdog/marmot/publication-index/v1"), &*self.key)
            .expand(operation.as_bytes(), &mut tag).map_err(|_| PersistError::Corrupt)?;
        Ok(hex::encode(tag))
    }
}

#[cfg(test)]
mod compressed_record_tests {
    use super::*;

    #[test]
    fn compact_record_preserves_bounds_and_exact_decoded_length() {
        let binding = SealBinding { project_id: "compact", account_hex: &"a1".repeat(32) };
        let cipher = RecordCipher::new(&[8; 32], binding).unwrap();
        let scope = || RecordScope { generation: 1, revision: 3, family: "ledger", identity: "one" };
        for value in ["x".to_owned(), "synthetic repeated record".repeat(256)] {
            let plain_len = serde_json::to_vec(&value).unwrap().len();
            let sealed = cipher.seal_compact(scope(), &value, plain_len).unwrap();
            assert!(sealed.len() <= plain_len + 31);
            assert_eq!(cipher.open_compact::<String>(scope(), &sealed, plain_len, Some(plain_len)).unwrap(), value);
            assert!(cipher.open_compact::<String>(scope(), &sealed, plain_len - 1, None).is_err());
            assert!(cipher.open_compact::<String>(scope(), &sealed, plain_len, Some(plain_len - 1)).is_err());
            let different = RecordScope { identity: "other", ..scope() };
            assert!(cipher.open_compact::<String>(different, &sealed, plain_len, None).is_err());
        }
    }

    #[test]
    fn retained_record_enforces_the_authenticated_decompression_limit() {
        let binding = SealBinding { project_id: "images", account_hex: &"a1".repeat(32) };
        let cipher = RecordCipher::new(&[8; 32], binding).unwrap();
        let scope = || RecordScope { generation: 1, revision: 3, family: "retained_fixture", identity: "one" };
        let value = "synthetic repeated record".repeat(256);
        let sealed = cipher.seal_compressed(scope(), &value, 8192).unwrap();
        assert!(sealed.len() < 512);
        assert!(matches!(cipher.open_compressed::<String>(scope(), &sealed, 512), Err(PersistError::Corrupt)));
        assert_eq!(cipher.open_compressed::<String>(scope(), &sealed, 8192).unwrap(), value);
    }
}

/// The Phase 2A conversion takes the journal directly from the authenticated
/// document. It preserves the protocol data without round-tripping hash maps
/// or importing and exporting the OpenMLS provider.
pub fn split_sealed(
    key: &[u8; 32], binding: SealBinding<'_>, source: &[u8],
) -> Result<(Vec<u8>, Vec<crate::PreparedPublication>, crate::HistoryManifest), PersistError> {
    let mut document = open_sealed(key, binding, source)?;
    document.format = FORMAT_VERSION;
    let journal = document.take_publications();
    let history = document.state.history_manifest.clone().ok_or(PersistError::Corrupt)?;
    Ok((seal(key, binding, &document)?, journal, history))
}

pub fn verify_split_protocol(
    key: &[u8; 32], binding: SealBinding<'_>, source: &[u8], protocol: &[u8],
) -> Result<Vec<crate::PreparedPublication>, PersistError> {
    let mut source = open_sealed(key, binding, source)?;
    source.format = FORMAT_VERSION;
    let journal = source.take_publications();
    let protocol = open_sealed(key, binding, protocol)?;
    let expected = Zeroizing::new(serde_json::to_vec(&source).map_err(|_| PersistError::Corrupt)?);
    let actual = Zeroizing::new(serde_json::to_vec(&protocol).map_err(|_| PersistError::Corrupt)?);
    if *expected != *actual { return Err(PersistError::Corrupt); }
    Ok(journal)
}

#[cfg(test)]
mod granular_scope_tests {
    use super::*;

    #[test]
    fn granular_record_binds_each_context_component_independently() {
        let master = [17; 32];
        let account = "a".repeat(64);
        let key = RecordCipher::new(&master, SealBinding { project_id: "alpha", account_hex: &account }).unwrap();
        let scope = || RecordScope { generation: 1, family: "receipt", identity: "first", revision: 3 };
        let bytes = key.seal(scope(), &"record", 100).unwrap();
        assert_eq!(key.open::<String>(scope(), &bytes, 100).unwrap(), "record");
        let other_project = RecordCipher::new(&master, SealBinding { project_id: "beta", account_hex: &account }).unwrap();
        let other_account = RecordCipher::new(&master, SealBinding { project_id: "alpha", account_hex: &"b".repeat(64) }).unwrap();
        for wrong in [other_project, other_account] {
            assert!(wrong.open::<String>(scope(), &bytes, 100).is_err());
        }
        for wrong in [RecordScope { generation: 2, ..scope() }, RecordScope { family: "prepared", ..scope() },
                      RecordScope { identity: "other", ..scope() }, RecordScope { revision: 4, ..scope() }] {
            assert!(key.open::<String>(wrong, &bytes, 100).is_err());
        }
        for offset in [0, 1, 16] {
            let mut corrupted = bytes.clone();
            corrupted[offset] ^= 1;
            assert!(key.open::<String>(scope(), &corrupted, 100).is_err());
        }
        assert!(key.open::<String>(scope(), &bytes, 3).is_err());
        assert!(key.seal(scope(), &"record", 3).is_err());
    }
}
