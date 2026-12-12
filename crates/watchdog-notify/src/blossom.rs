//! A BUD-11 authorization token for one Blossom upload or delete.
//!
//! The token is a kind `24242` event. It names the action, the blob digest,
//! the server host, and an expiration. It does not contain the secret key.
//! See <https://github.com/hzrd149/blossom/blob/master/buds/11.md>.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use nostr::event::FinalizeEvent;
use nostr::prelude::{EventBuilder, Keys, Kind, Tag, Timestamp};

/// The header value and the public key that signed it.
pub struct BlossomAuth {
    /// `Authorization` value, `Nostr` plus the base64url event.
    pub header: String,
    /// Lowercase hex public key of the test identity.
    pub pubkey: String,
}

/// Signs one upload or delete for `sha256` on `server`.
///
/// `server` is the lowercase host, not a URL. `created_at` is a Unix second
/// already in the past. The token expires two minutes later.
pub fn blossom_authorization(
    nsec: &str,
    action: &str,
    sha256: &str,
    server: &str,
    created_at: u64,
) -> Result<BlossomAuth, &'static str> {
    if !matches!(action, "upload" | "delete") {
        return Err("blossom_action");
    }
    if sha256.len() != 64 || !sha256.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("blossom_digest");
    }
    if server.is_empty()
        || server
            .chars()
            .any(|c| c.is_whitespace() || c == '/' || c == ':')
    {
        return Err("blossom_server");
    }
    let keys = Keys::parse(nsec.trim()).map_err(|_| "blossom_identity")?;
    let expiration = created_at.saturating_add(120).to_string();
    let content = if action == "upload" {
        "Upload Blob"
    } else {
        "Delete Blob"
    };
    let event = EventBuilder::new(Kind::Custom(24242), content)
        .tags([
            Tag::custom("t", [action]),
            Tag::custom("expiration", [expiration.as_str()]),
            Tag::custom("x", [sha256]),
            Tag::custom("server", [server]),
        ])
        .custom_created_at(Timestamp::from_secs(created_at))
        .finalize(&keys)
        .map_err(|_| "blossom_identity")?;
    let token = URL_SAFE_NO_PAD.encode(event.as_json().as_bytes());
    Ok(BlossomAuth {
        header: format!("Nostr {token}"),
        pubkey: keys.public_key().to_hex(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use nostr::prelude::ToBech32;

    #[test]
    fn the_token_names_the_action_the_digest_and_the_host() {
        let keys = Keys::generate();
        let nsec = keys.secret_key().to_bech32().unwrap();
        let digest = "ab".repeat(32);
        let auth =
            blossom_authorization(&nsec, "upload", &digest, "fixture.example", 1_700_000_000)
                .unwrap();
        assert_eq!(auth.pubkey, keys.public_key().to_hex());
        assert!(!auth.header.contains("nsec"));
        assert!(!auth.header.contains(&nsec));
        let token = auth.header.strip_prefix("Nostr ").unwrap();
        assert!(!token.contains('='));
        let json = URL_SAFE_NO_PAD.decode(token).unwrap();
        let event: serde_json::Value = serde_json::from_slice(&json).unwrap();
        assert_eq!(event["kind"], 24242);
        assert_eq!(event["pubkey"], auth.pubkey);
        let tags = event["tags"].as_array().unwrap();
        assert!(tags.iter().any(|tag| tag[0] == "t" && tag[1] == "upload"));
        assert!(tags.iter().any(|tag| tag[0] == "x" && tag[1] == digest));
        assert!(tags
            .iter()
            .any(|tag| tag[0] == "server" && tag[1] == "fixture.example"));
        assert!(blossom_authorization(&nsec, "list", &digest, "fixture.example", 1).is_err());
        assert!(
            blossom_authorization(&nsec, "upload", &digest, "https://fixture.example", 1).is_err()
        );
    }
}
