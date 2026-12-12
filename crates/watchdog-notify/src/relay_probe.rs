//! One replaceable probe event for an opt-in relay check.
//!
//! The event is [NIP-33](https://github.com/nostr-protocol/nips/blob/master/33.md)
//! kind `30078` with a fixed `d` tag, so a later check replaces it instead of
//! leaving another copy. A [NIP-40](https://github.com/nostr-protocol/nips/blob/master/40.md)
//! expiration asks the relay to drop it. The secret key is not part of the event.

use nostr::event::FinalizeEvent;
use nostr::prelude::{EventBuilder, Keys, Kind, Tag, Timestamp};

use crate::generate_operational_token;

/// The signed event and the fields a fetch must echo.
pub struct RelayProbeEvent {
    /// Canonical event JSON.
    pub json: String,
    /// Lowercase event id.
    pub id: String,
    /// Lowercase author.
    pub pubkey: String,
    /// Exact `content` the fetch must return.
    pub content: String,
}

/// Signs one probe. `created_at` is a Unix second. The content includes a
/// fresh nonce so a fetch of an older replacement does not pass.
pub fn relay_probe_event(nsec: &str, created_at: u64) -> Result<RelayProbeEvent, &'static str> {
    let keys = Keys::parse(nsec.trim()).map_err(|_| "relay_identity")?;
    let (entropy, _) = generate_operational_token()?;
    let mut nonce = String::with_capacity(16);
    for byte in entropy.iter().take(8) {
        nonce.push_str(&format!("{byte:02x}"));
    }
    let content = format!("{} {nonce}", watchdog_core::protocol::RELAY_PROBE_D_TAG);
    let expiration = created_at.saturating_add(600).to_string();
    let event = EventBuilder::new(
        Kind::Custom(watchdog_core::protocol::RELAY_PROBE_KIND),
        &content,
    )
    .tags([
        Tag::custom("d", [watchdog_core::protocol::RELAY_PROBE_D_TAG]),
        Tag::custom("expiration", [expiration.as_str()]),
    ])
    .custom_created_at(Timestamp::from_secs(created_at))
    .finalize(&keys)
    .map_err(|_| "relay_identity")?;
    Ok(RelayProbeEvent {
        json: event.as_json(),
        id: event.id.to_hex(),
        pubkey: keys.public_key().to_hex(),
        content,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use nostr::prelude::ToBech32;

    #[test]
    fn the_probe_event_is_replaceable_and_omits_the_secret() {
        let keys = Keys::generate();
        let nsec = keys.secret_key().to_bech32().unwrap();
        let event = relay_probe_event(&nsec, 1_700_000_000).unwrap();
        assert_eq!(event.id.len(), 64);
        assert_eq!(event.pubkey, keys.public_key().to_hex());
        assert!(event.content.starts_with("watchdog-relay-probe "));
        assert!(!event.json.contains("nsec"));
        assert!(!event.json.contains(&nsec));
        let parsed: serde_json::Value = serde_json::from_str(&event.json).unwrap();
        assert_eq!(parsed["kind"], 30078);
        assert_eq!(parsed["content"], event.content);
        let tags = parsed["tags"].as_array().unwrap();
        assert!(tags
            .iter()
            .any(|tag| tag[0] == "d" && tag[1] == "watchdog-relay-probe"));
        assert!(tags
            .iter()
            .any(|tag| tag[0] == "expiration" && tag[1] == "1700000600"));
        let again = relay_probe_event(&nsec, 1_700_000_000).unwrap();
        assert_ne!(event.content, again.content);
        assert_ne!(event.id, again.id);
    }
}
