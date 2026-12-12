//! NIP-11 relay information, a read-only NIP-01 subscription, and Blossom blob integrity.
//!
//! A transport failure and a document that fails its protocol are different
//! results. This module judges a body or a frame the caller already received.
//! It does not open a socket and it does not sign or publish an event.
//!
//! Blossom retrieval is [BUD-01](https://github.com/hzrd149/blossom/blob/master/buds/01.md):
//! `GET /<sha256>` returns the bytes, and the digest is SHA-256 over those
//! exact bytes. Upload is [BUD-02](https://github.com/hzrd149/blossom/blob/master/buds/02.md):
//! `PUT /upload` answers `201` when the blob was newly stored and `200` when
//! those bytes already existed. Authorization is [BUD-11](https://github.com/hzrd149/blossom/blob/master/buds/11.md).
//! Delete is [BUD-12](https://github.com/hzrd149/blossom/blob/master/buds/12.md)
//! `DELETE /<sha256>`. The BUD-02 descriptor has no owner and no reference
//! count, so a `201` that does not add `pubkey` and `uploaders` does not
//! authorize a delete.

use sha2::{Digest, Sha256};

use crate::domain::{check_result, CheckResult, MonitorStatus};

/// NIP-33 addressable kind for one relay probe. A later event with the same
/// `d` tag replaces this one.
pub const RELAY_PROBE_KIND: u16 = 30_078;

/// The `d` tag that keeps a single probe address per test key.
pub const RELAY_PROBE_D_TAG: &str = "watchdog-relay-probe";

/// Judges a NIP-11 information document. `require_nips` must each appear in
/// `supported_nips`. An empty list accepts any JSON object.
pub fn judge_nip11(
    body: &[u8],
    require_nips: &[u64],
    latency_ms: i64,
    max_latency_ms: Option<i64>,
) -> CheckResult {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(body) else {
        return protocol(
            "The relay information document is not a NIP-11 object.",
            latency_ms,
        );
    };
    let Some(document) = value.as_object() else {
        return protocol(
            "The relay information document is not a NIP-11 object.",
            latency_ms,
        );
    };
    match document.get("supported_nips") {
        None if require_nips.is_empty() => {}
        Some(serde_json::Value::Array(items)) => {
            let mut advertised = Vec::with_capacity(items.len());
            for item in items {
                let Some(nip) = item.as_u64() else {
                    return protocol(
                        "The relay information document does not list supported NIPs.",
                        latency_ms,
                    );
                };
                advertised.push(nip);
            }
            if let Some(missing) = require_nips.iter().find(|nip| !advertised.contains(nip)) {
                return protocol(
                    format!("The relay does not advertise NIP {missing}."),
                    latency_ms,
                );
            }
        }
        _ => {
            return protocol(
                "The relay information document does not list supported NIPs.",
                latency_ms,
            );
        }
    }
    if max_latency_ms.is_some_and(|limit| latency_ms > limit) {
        return check_result(
            MonitorStatus::Degraded,
            Some("slow"),
            "The relay information document took longer than the limit.",
            Some(latency_ms),
            None,
        );
    }
    check_result(
        MonitorStatus::Healthy,
        None,
        "The relay information document matches.",
        Some(latency_ms),
        None,
    )
}

/// Judges a fetched blob. A non-200 answer and a body over the limit are not
/// integrity failures. The expected digest is 64 hexadecimal characters.
pub fn judge_blossom(
    status: u16,
    body: &[u8],
    too_large: bool,
    expected_sha256: &str,
    latency_ms: i64,
) -> CheckResult {
    if too_large {
        return check_result(
            MonitorStatus::Down,
            Some("response_limit"),
            "The blob is larger than the check allows.",
            Some(latency_ms),
            None,
        );
    }
    if status != 200 {
        return check_result(
            MonitorStatus::Down,
            Some("http"),
            "The blob request did not succeed.",
            Some(latency_ms),
            None,
        );
    }
    let actual = hex::encode(Sha256::digest(body));
    if !expected_sha256.eq_ignore_ascii_case(&actual) {
        return check_result(
            MonitorStatus::Down,
            Some("content_integrity"),
            "The blob SHA-256 does not match.",
            Some(latency_ms),
            None,
        );
    }
    check_result(
        MonitorStatus::Healthy,
        None,
        "The blob SHA-256 matches.",
        Some(latency_ms),
        None,
    )
}

/// Lowercase hex SHA-256 of the exact blob bytes. This is the Blossom digest.
pub fn blossom_digest(body: &[u8]) -> String {
    hex::encode(Sha256::digest(body))
}

/// What an upload response allows the check to do next.
///
/// `Unique` is the only case where a later `DELETE /<sha256>` is safe: the
/// server stored these bytes for this request, named this test identity, and
/// said no other identity references the blob. A path or a file name is not
/// an owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlossomUpload {
    /// The server rejected the upload. Nothing was stored for this request.
    Refused,
    /// These bytes already existed, or more than one identity references them.
    Shared,
    /// The response does not show that this identity owns a single reference.
    Unclear,
    /// This request created the only reference, and the descriptor names this identity.
    Unique,
    /// The response is not a descriptor for the bytes that were sent.
    NotThisBlob,
}

impl BlossomUpload {
    /// The sentence an operator sees. It does not include a key or a URL path.
    pub fn summary(self) -> &'static str {
        match self {
            Self::Refused => "The upload was refused.",
            Self::Shared => "Delete was skipped because the blob is shared.",
            Self::Unclear => "Delete was skipped because ownership is unclear.",
            Self::Unique => "The upload is a unique object this check created.",
            Self::NotThisBlob => "The upload response does not describe this blob.",
        }
    }

    /// Delete is allowed only for a unique object this check created.
    pub fn allows_delete(self) -> bool {
        matches!(self, Self::Unique)
    }
}

/// Judges `PUT /upload`. `signer_pubkey` is the hex public key of the test identity.
pub fn judge_blossom_upload(
    status: u16,
    body: &[u8],
    uploaded_sha256: &str,
    uploaded_len: usize,
    signer_pubkey: &str,
) -> BlossomUpload {
    if matches!(status, 401..=403) {
        return BlossomUpload::Refused;
    }
    if status != 200 && status != 201 {
        return BlossomUpload::NotThisBlob;
    }
    let Some(descriptor) = blob_descriptor(body) else {
        return BlossomUpload::NotThisBlob;
    };
    if !descriptor.sha256.eq_ignore_ascii_case(uploaded_sha256)
        || descriptor.size != uploaded_len as u64
    {
        return BlossomUpload::NotThisBlob;
    }
    // BUD-02: 200 means these bytes were already stored. They may be someone else's object.
    if status == 200 {
        return BlossomUpload::Shared;
    }
    let Some(pubkey) = descriptor.pubkey else {
        return BlossomUpload::Unclear;
    };
    if pubkey.len() != 64
        || !pubkey.bytes().all(|byte| byte.is_ascii_hexdigit())
        || !pubkey.eq_ignore_ascii_case(signer_pubkey)
    {
        return BlossomUpload::Unclear;
    }
    match descriptor.uploaders {
        Some(1) => BlossomUpload::Unique,
        Some(count) if count > 1 => BlossomUpload::Shared,
        _ => BlossomUpload::Unclear,
    }
}

/// BUD-12 treats both of these as a completed delete of that one blob.
pub fn blossom_delete_succeeded(status: u16) -> bool {
    matches!(status, 200 | 204)
}

struct BlobDescriptor {
    sha256: String,
    size: u64,
    pubkey: Option<String>,
    uploaders: Option<u64>,
}

/// Reads the descriptor fields this check is willing to trust. `url` is ignored:
/// a filename or a path prefix is not an identity.
fn blob_descriptor(body: &[u8]) -> Option<BlobDescriptor> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    let object = value.as_object()?;
    let sha256 = object.get("sha256")?.as_str()?.to_ascii_lowercase();
    if sha256.len() != 64 || !sha256.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let size = object.get("size")?.as_u64()?;
    let pubkey = match object.get("pubkey") {
        None => None,
        Some(serde_json::Value::String(value)) => Some(value.to_ascii_lowercase()),
        Some(_) => return None,
    };
    let uploaders = match object.get("uploaders") {
        None => None,
        Some(serde_json::Value::Number(value)) => Some(value.as_u64()?),
        Some(_) => return None,
    };
    Some(BlobDescriptor {
        sha256,
        size,
        pubkey,
        uploaders,
    })
}

/// Whether the information document says authentication is required.
pub fn nip11_auth_required(body: &[u8]) -> bool {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(body) else {
        return false;
    };
    value
        .get("limitation")
        .and_then(|item| item.get("auth_required"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

/// One read-only subscription. `eose` is the only completion that can be healthy.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RelayProgress {
    pub eose: bool,
    pub auth_challenged: bool,
    pub malformed: bool,
}

/// The REQ a read-only check sends. The filter matches no event id.
pub fn subscription_request(subscription: &str) -> String {
    serde_json::json!([
        "REQ",
        subscription,
        {
            "ids": ["0000000000000000000000000000000000000000000000000000000000000000"],
            "limit": 1
        }
    ])
    .to_string()
}

/// Applies one text frame for `subscription`. Returns true when the caller
/// should stop reading. An AUTH challenge is recorded and is not answered.
pub fn note_relay_frame(progress: &mut RelayProgress, subscription: &str, text: &str) -> bool {
    if text.len() > 65_536 {
        progress.malformed = true;
        return true;
    }
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        progress.malformed = true;
        return true;
    };
    let Some(items) = value.as_array() else {
        progress.malformed = true;
        return true;
    };
    let kind = items
        .first()
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    match kind {
        "EVENT" => {
            let Some(sub) = items.get(1).and_then(serde_json::Value::as_str) else {
                progress.malformed = true;
                return true;
            };
            if sub != subscription {
                return false;
            }
            if items
                .get(2)
                .and_then(serde_json::Value::as_object)
                .is_none()
            {
                progress.malformed = true;
                return true;
            }
            false
        }
        "EOSE" => {
            let Some(sub) = items.get(1).and_then(serde_json::Value::as_str) else {
                progress.malformed = true;
                return true;
            };
            if sub != subscription {
                return false;
            }
            progress.eose = true;
            true
        }
        "AUTH" => {
            let challenge = items
                .get(1)
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            if challenge.is_empty() || challenge.len() > 256 {
                progress.malformed = true;
                return true;
            }
            progress.auth_challenged = true;
            false
        }
        "NOTICE" => {
            if items.get(1).and_then(serde_json::Value::as_str).is_none() {
                progress.malformed = true;
                return true;
            }
            false
        }
        "CLOSED" => {
            let Some(sub) = items.get(1).and_then(serde_json::Value::as_str) else {
                progress.malformed = true;
                return true;
            };
            sub == subscription
        }
        "OK" => {
            let id = items
                .get(1)
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            if id.is_empty() || items.get(2).and_then(serde_json::Value::as_bool).is_none() {
                progress.malformed = true;
                return true;
            }
            false
        }
        _ => {
            progress.malformed = true;
            true
        }
    }
}

/// Judges one publish followed by a fetch of that same event.
/// A refusal does not fetch. A fetch that is not this event is not success.
pub fn judge_relay_publication(
    accepted: bool,
    fetched: Option<&str>,
    expected_id: &str,
    expected_pubkey: &str,
    expected_content: &str,
    latency_ms: i64,
) -> CheckResult {
    if !accepted {
        return check_result(
            MonitorStatus::Down,
            Some("refused"),
            "The relay refused the test event. It was not fetched.",
            Some(latency_ms),
            None,
        );
    }
    let Some(fetched) = fetched else {
        return check_result(
            MonitorStatus::Down,
            Some("protocol"),
            "The relay accepted the test event but did not return it.",
            Some(latency_ms),
            None,
        );
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(fetched) else {
        return protocol("The relay did not return the test event.", latency_ms);
    };
    let id = value
        .get("id")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    let pubkey = value
        .get("pubkey")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    let content = value
        .get("content")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    let kind = value
        .get("kind")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    if id != expected_id
        || !pubkey.eq_ignore_ascii_case(expected_pubkey)
        || content != expected_content
        || kind != u64::from(RELAY_PROBE_KIND)
    {
        return check_result(
            MonitorStatus::Down,
            Some("protocol"),
            "The relay did not return the test event.",
            Some(latency_ms),
            None,
        );
    }
    check_result(
        MonitorStatus::Healthy,
        None,
        "The relay stored the test event and returned it.",
        Some(latency_ms),
        None,
    )
}

/// Judges the subscription after the information document was accepted.
/// A socket that connected and then stopped without EOSE is a protocol failure.
pub fn judge_relay_session(
    document_degraded: bool,
    session: &RelayProgress,
    document_requires_auth: bool,
    expect_auth: Option<bool>,
    latency_ms: i64,
    max_latency_ms: Option<i64>,
) -> CheckResult {
    if session.malformed {
        return protocol(
            "The relay subscription was not a NIP-01 response.",
            latency_ms,
        );
    }
    if !session.eose {
        let summary = if session.auth_challenged {
            "The relay required AUTH before EOSE. This check does not authenticate."
        } else {
            "The relay did not finish the subscription with EOSE."
        };
        return protocol(summary, latency_ms);
    }
    let observed = session.auth_challenged || document_requires_auth;
    if expect_auth.is_some_and(|expected| expected != observed) {
        return protocol(
            "The relay AUTH requirement does not match the catalog.",
            latency_ms,
        );
    }
    let slow = document_degraded || max_latency_ms.is_some_and(|limit| latency_ms > limit);
    if slow {
        return check_result(
            MonitorStatus::Degraded,
            Some("slow"),
            "The relay subscription took longer than the limit.",
            Some(latency_ms),
            None,
        );
    }
    let summary = if observed {
        "The relay answered EOSE. AUTH is required."
    } else {
        "The relay answered EOSE. AUTH is not required."
    };
    check_result(
        MonitorStatus::Healthy,
        None,
        summary,
        Some(latency_ms),
        None,
    )
}

/// Judges an Esplora tip. The caller already fetched the height, the hash,
/// and that one block. [Esplora](https://github.com/Blockstream/esplora/blob/master/API.md)
/// serves `GET /blocks/tip/height`, `GET /blocks/tip/hash`, and `GET /block/:hash`.
/// This does not look up an address or a transaction.
pub fn judge_esplora_tip(
    height_body: &str,
    hash_body: &str,
    block_body: &[u8],
    now_secs: i64,
    max_age_secs: i64,
    latency_ms: i64,
) -> CheckResult {
    let height = height_body.trim();
    if height.is_empty()
        || height.len() > 10
        || !height.bytes().all(|byte| byte.is_ascii_digit())
        || height
            .parse::<u64>()
            .ok()
            .filter(|value| *value > 0)
            .is_none()
    {
        return protocol("The Esplora tip height was not a block number.", latency_ms);
    }
    let hash = hash_body.trim();
    if hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return protocol("The Esplora tip hash was not a block id.", latency_ms);
    }
    let Ok(block) = serde_json::from_slice::<serde_json::Value>(block_body) else {
        return protocol(
            "The Esplora block was not the expected document.",
            latency_ms,
        );
    };
    let id = block
        .get("id")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    let timestamp = block.get("timestamp").and_then(serde_json::Value::as_i64);
    if !id.eq_ignore_ascii_case(hash) {
        return protocol(
            "The Esplora block was not the tip that was named.",
            latency_ms,
        );
    }
    let Some(timestamp) = timestamp else {
        return protocol("The Esplora block did not include a timestamp.", latency_ms);
    };
    if timestamp > now_secs.saturating_add(600) {
        return protocol(
            "The Esplora tip timestamp is ahead of this clock.",
            latency_ms,
        );
    }
    let age = now_secs.saturating_sub(timestamp);
    if age > max_age_secs {
        return check_result(
            MonitorStatus::Degraded,
            Some("sync_lag"),
            format!("The Esplora tip is at height {height} and is older than the limit."),
            Some(latency_ms),
            None,
        );
    }
    let age_words = if age < 60 {
        "less than a minute".to_string()
    } else {
        let minutes = age / 60;
        if minutes == 1 {
            "1 minute".to_string()
        } else {
            format!("{minutes} minutes")
        }
    };
    check_result(
        MonitorStatus::Healthy,
        None,
        format!("The Esplora tip is at height {height} and is {age_words} old."),
        Some(latency_ms),
        None,
    )
}

fn protocol(summary: impl Into<String>, latency_ms: i64) -> CheckResult {
    check_result(
        MonitorStatus::Down,
        Some("protocol"),
        summary,
        Some(latency_ms),
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nip11_document_must_advertise_the_required_nips() {
        let body = br#"{"name":"relay","supported_nips":[1,11]}"#;
        let ok = judge_nip11(body, &[11], 20, None);
        assert_eq!(ok.status, MonitorStatus::Healthy);
        let missing = judge_nip11(body, &[42], 20, None);
        assert_eq!(missing.error_class.as_deref(), Some("protocol"));
        assert!(missing.summary.contains("42"));
        let slow = judge_nip11(body, &[1], 900, Some(100));
        assert_eq!(slow.status, MonitorStatus::Degraded);
        assert_eq!(slow.error_class.as_deref(), Some("slow"));
    }

    #[test]
    fn a_nip11_document_that_is_not_an_object_is_a_protocol_failure() {
        for body in [
            b"[]".as_slice(),
            b"not json".as_slice(),
            br#"{"supported_nips":"11"}"#,
        ] {
            let result = judge_nip11(body, &[11], 5, None);
            assert_eq!(result.error_class.as_deref(), Some("protocol"));
        }
        let open = judge_nip11(br#"{"name":"relay"}"#, &[], 5, None);
        assert_eq!(open.status, MonitorStatus::Healthy);
    }

    #[test]
    fn a_blob_mismatch_is_not_a_transport_failure() {
        let body = b"hello";
        let digest = hex::encode(Sha256::digest(body));
        let ok = judge_blossom(200, body, false, &digest, 8);
        assert_eq!(ok.status, MonitorStatus::Healthy);
        let wrong = judge_blossom(200, body, false, &"ab".repeat(32), 8);
        assert_eq!(wrong.error_class.as_deref(), Some("content_integrity"));
        let http = judge_blossom(404, body, false, &digest, 8);
        assert_eq!(http.error_class.as_deref(), Some("http"));
        let large = judge_blossom(200, body, true, &digest, 8);
        assert_eq!(large.error_class.as_deref(), Some("response_limit"));
        assert_eq!(blossom_digest(body), digest);
    }

    #[test]
    fn an_upload_deletes_only_a_unique_object_this_identity_created() {
        let body = b"unique-bytes";
        let digest = blossom_digest(body);
        let owner = "ab".repeat(32);
        let other = "cd".repeat(32);
        let base = serde_json::json!({
            "url": format!("https://fixture.example/named-prefix/{digest}.bin"),
            "sha256": digest,
            "size": body.len(),
            "type": "application/octet-stream",
            "uploaded": 1_725_105_921_u64,
        });
        let mut shared = base.clone();
        shared["pubkey"] = serde_json::json!(owner);
        shared["uploaders"] = serde_json::json!(1);
        assert_eq!(
            judge_blossom_upload(
                200,
                shared.to_string().as_bytes(),
                &digest,
                body.len(),
                &owner
            ),
            BlossomUpload::Shared
        );
        assert!(!BlossomUpload::Shared.allows_delete());
        assert!(BlossomUpload::Shared.summary().contains("shared"));

        let mut many = base.clone();
        many["pubkey"] = serde_json::json!(owner);
        many["uploaders"] = serde_json::json!(2);
        assert_eq!(
            judge_blossom_upload(
                201,
                many.to_string().as_bytes(),
                &digest,
                body.len(),
                &owner
            ),
            BlossomUpload::Shared
        );

        assert_eq!(
            judge_blossom_upload(
                201,
                base.to_string().as_bytes(),
                &digest,
                body.len(),
                &owner
            ),
            BlossomUpload::Unclear
        );
        assert!(BlossomUpload::Unclear
            .summary()
            .contains("ownership is unclear"));
        assert!(!BlossomUpload::Unclear.allows_delete());

        let mut someone_else = base.clone();
        someone_else["pubkey"] = serde_json::json!(other);
        someone_else["uploaders"] = serde_json::json!(1);
        assert_eq!(
            judge_blossom_upload(
                201,
                someone_else.to_string().as_bytes(),
                &digest,
                body.len(),
                &owner
            ),
            BlossomUpload::Unclear
        );

        let mut unique = base.clone();
        unique["pubkey"] = serde_json::json!(owner);
        unique["uploaders"] = serde_json::json!(1);
        let judgement = judge_blossom_upload(
            201,
            unique.to_string().as_bytes(),
            &digest,
            body.len(),
            &owner,
        );
        assert_eq!(judgement, BlossomUpload::Unique);
        assert!(judgement.allows_delete());
        assert_eq!(
            judge_blossom_upload(401, b"", &digest, body.len(), &owner),
            BlossomUpload::Refused
        );
        assert_eq!(
            judge_blossom_upload(403, b"no", &digest, body.len(), &owner),
            BlossomUpload::Refused
        );
        let wrong_size = serde_json::json!({"sha256": digest, "size": 1}).to_string();
        assert_eq!(
            judge_blossom_upload(201, wrong_size.as_bytes(), &digest, body.len(), &owner),
            BlossomUpload::NotThisBlob
        );
        assert!(blossom_delete_succeeded(204));
        assert!(blossom_delete_succeeded(200));
        assert!(!blossom_delete_succeeded(404));
    }

    #[test]
    fn a_subscription_is_healthy_only_after_eose_and_a_matching_auth_observation() {
        let mut progress = RelayProgress::default();
        assert!(!note_relay_frame(
            &mut progress,
            "sub",
            r#"["AUTH","challenge"]"#
        ));
        assert!(progress.auth_challenged);
        assert!(!note_relay_frame(
            &mut progress,
            "sub",
            r#"["EVENT","other",{"id":"1"}]"#
        ));
        assert!(note_relay_frame(&mut progress, "sub", r#"["EOSE","sub"]"#));
        let healthy = judge_relay_session(false, &progress, false, Some(true), 20, None);
        assert_eq!(healthy.status, MonitorStatus::Healthy);
        assert!(healthy.summary.contains("EOSE"));
        assert!(healthy.summary.contains("AUTH is required"));
        let mismatch = judge_relay_session(false, &progress, false, Some(false), 20, None);
        assert_eq!(mismatch.error_class.as_deref(), Some("protocol"));
        let open = RelayProgress {
            eose: false,
            auth_challenged: true,
            malformed: false,
        };
        let stopped = judge_relay_session(false, &open, false, Some(true), 20, None);
        assert!(stopped.summary.contains("does not authenticate"));
        let slow = judge_relay_session(false, &progress, false, None, 900, Some(100));
        assert_eq!(slow.status, MonitorStatus::Degraded);
    }

    #[test]
    fn a_malformed_frame_and_a_document_auth_flag_are_distinct() {
        let mut progress = RelayProgress::default();
        assert!(note_relay_frame(&mut progress, "sub", "not json"));
        assert!(progress.malformed);
        let result = judge_relay_session(false, &progress, false, None, 5, None);
        assert_eq!(result.error_class.as_deref(), Some("protocol"));
        let body = br#"{"limitation":{"auth_required":true},"supported_nips":[42]}"#;
        assert!(nip11_auth_required(body));
        assert!(!nip11_auth_required(br#"{"name":"relay"}"#));
        let request: serde_json::Value =
            serde_json::from_str(&subscription_request("sub")).unwrap();
        assert_eq!(request[0], "REQ");
        assert_eq!(request[2]["limit"], 1);
        assert_ne!(request[0], "EVENT");
    }

    #[test]
    fn an_esplora_tip_is_fresh_stale_or_not_the_named_block() {
        let hash = "ab".repeat(32);
        let block = format!(r#"{{"id":"{hash}","height":800000,"timestamp":100}}"#);
        let fresh = judge_esplora_tip("800000\n", &hash, block.as_bytes(), 160, 5_400, 12);
        assert_eq!(fresh.status, MonitorStatus::Healthy);
        assert!(fresh.summary.contains("800000"));
        assert!(fresh.summary.contains("1 minute"));
        assert!(!fresh.summary.contains("ab"));
        let stale = judge_esplora_tip("800000", &hash, block.as_bytes(), 10_000, 5_400, 12);
        assert_eq!(stale.error_class.as_deref(), Some("sync_lag"));
        let other = judge_esplora_tip("800000", &"cd".repeat(32), block.as_bytes(), 160, 5_400, 12);
        assert_eq!(other.error_class.as_deref(), Some("protocol"));
        assert!(
            judge_esplora_tip("0", &hash, block.as_bytes(), 160, 5_400, 1)
                .summary
                .contains("height")
        );
    }
}
