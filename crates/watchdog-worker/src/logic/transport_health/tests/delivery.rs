//! The Worker transport-health producer and the NIP-17 consumer, together.
//!
//! `assess` decides the notices. `deliver_nip17` is what the Worker runs for
//! each claimed row. A fixture relay stands in for the network.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use nostr::prelude::{Keys, ToBech32};
use serde_json::{json, Value};
use watchdog_core::clock::ManualClock;
use watchdog_core::domain::{AlertClass, AlertDraft, Destination, Severity};
use watchdog_core::settings::{load_settings, logical_notification_key};
use watchdog_engine::{deliver_nip17, DeliveryOutcome, RelayIo};
use watchdog_notify::{parse_event, sign_inbox, InboxFrames};
use watchdog_store::{ClaimKind, OutboxClaim, SqliteStore};

use super::{Sampler, NOW};

fn marmot_down() -> Value {
    json!({
        "recent": [
            {"destination": "nostr", "state": "relay_accepted", "observedAt": NOW, "lastConfirmed": NOW},
            {"destination": "marmot", "state": "failed", "observedAt": NOW, "lastConfirmed": null},
            {"destination": "marmot", "state": "failed", "observedAt": NOW - 1, "lastConfirmed": null},
            {"destination": "marmot", "state": "failed", "observedAt": NOW - 2, "lastConfirmed": null}
        ],
        "pending": {},
        "notices": []
    })
}

fn queue(store: &SqliteStore, notices: &[Value]) {
    for notice in notices {
        store
            .insert_alert(
                &AlertDraft {
                    id: notice["id"].as_str().unwrap().to_string(),
                    alert_class: AlertClass::TransportHealth,
                    incident_id: None,
                    monitor_id: notice["monitorId"].as_str().unwrap().to_string(),
                    project_id: notice["projectId"].as_str().unwrap().to_string(),
                    dedupe_key: notice["dedupeKey"].as_str().unwrap().to_string(),
                    destination: Destination::parse(notice["destination"].as_str().unwrap())
                        .unwrap(),
                    severity: Severity::parse(notice["severity"].as_str().unwrap()).unwrap(),
                    text: notice["text"].as_str().unwrap().to_string(),
                    envelope_json: notice["envelope"].as_str().map(str::to_string),
                    bind_error: None,
                },
                NOW,
            )
            .unwrap();
    }
}

struct Relay {
    inbox_on: String,
    inbox_json: String,
    published: Mutex<Vec<(String, String)>>,
    /// Publishes fail until this many attempts have been seen.
    reject_first: usize,
    attempts: AtomicUsize,
}

impl RelayIo for Relay {
    async fn query_inbox(
        &self,
        relay: &str,
        _author: &str,
        _signer: Option<&str>,
        _timeout_ms: i64,
    ) -> Result<InboxFrames, String> {
        if relay == self.inbox_on {
            Ok(InboxFrames {
                events: vec![self.inbox_json.clone()],
                eose: true,
            })
        } else {
            Ok(InboxFrames {
                events: Vec::new(),
                eose: true,
            })
        }
    }

    async fn publish(
        &self,
        relay: &str,
        event_json: &str,
        _signer: Option<&str>,
        _timeout_ms: i64,
    ) -> Result<bool, String> {
        self.published
            .lock()
            .unwrap()
            .push((relay.to_string(), event_json.to_string()));
        let attempt = self.attempts.fetch_add(1, Ordering::SeqCst);
        Ok(attempt >= self.reject_first && relay == "wss://inbox.example")
    }
}

fn config<'a>(sender: &'a Keys, recipients: &'a str) -> impl Fn(&str) -> String + 'a {
    let secret = sender.secret_key().to_bech32().unwrap();
    let listed = recipients.to_string();
    move |key: &str| match key {
        "SFS_BOT_NSEC" => secret.clone(),
        "PROJECT_RECIPIENTS" => listed.clone(),
        "BOOTSTRAP_RELAYS" => "wss://bootstrap.example".into(),
        "DELIVERY_CLAIM_MS" => "120000".into(),
        _ => String::new(),
    }
}

fn claim(store: &SqliteStore, limit: i64) -> Vec<watchdog_store::OutboxRow> {
    store
        .claim_outbox(&OutboxClaim {
            now: NOW,
            claim_until: NOW + 120_000,
            destination: Some(Destination::Nostr),
            limit,
            kind: ClaimKind::Delivery,
            oldest: 0,
            runtime_id: "transport-health",
        })
        .unwrap()
}

async fn send(
    store: &SqliteStore,
    relay: &Relay,
    get: &impl Fn(&str) -> String,
    rows: &[watchdog_store::OutboxRow],
) -> Vec<DeliveryOutcome> {
    let clock = ManualClock::new(NOW);
    let mut outcomes = Vec::new();
    for row in rows {
        let claim = row.claim_token.clone().unwrap();
        outcomes.push(deliver_nip17(store, relay, get, row, &claim, 5_000, &clock).await);
    }
    outcomes
}

fn p_tag(event_json: &str) -> String {
    let event = parse_event(event_json).unwrap();
    event
        .tags
        .iter()
        .find_map(|tag| {
            let slice = tag.as_slice();
            (slice.first().map(String::as_str) == Some("p")).then(|| slice.get(1).cloned())?
        })
        .unwrap()
}

fn produce(recipients: &[&Keys], sender: &Keys) -> (Sampler, Vec<Value>) {
    let mut sampler = Sampler::new(&[
        ("ENABLE_MARMOT", "true"),
        ("TRANSPORT_HEALTH_FAILURE_THRESHOLD", "1"),
    ]);
    sampler.set("SFS_BOT_NSEC", &sender.secret_key().to_bech32().unwrap());
    let listed = recipients
        .iter()
        .map(|key| format!("\"{}\"", key.public_key().to_hex()))
        .collect::<Vec<_>>()
        .join(",");
    sampler.set(
        "PROJECT_RECIPIENTS",
        &format!(r#"{{"smartflowsocial":[{listed}]}}"#),
    );
    let notices = sampler.sample(&marmot_down(), &Value::Null);
    (sampler, notices)
}

#[tokio::test]
async fn the_producer_and_consumer_bind_one_recipient_and_reuse_it_after_restart() {
    let recipient = Keys::generate();
    let sender = Keys::generate();
    let (_sampler, notices) = produce(&[&recipient], &sender);
    assert_eq!(notices.len(), 1, "{notices:?}");
    let key = notices[0]["dedupeKey"].as_str().unwrap();
    assert!(key.ends_with(&format!(":nostr:{}", recipient.public_key().to_hex())));
    assert!(!key.ends_with(":nostr"));

    let store = SqliteStore::memory().unwrap();
    queue(&store, &notices);
    let inbox = sign_inbox(
        &recipient.secret_key().to_bech32().unwrap(),
        &["wss://inbox.example/"],
        1_700_000_000,
    )
    .unwrap();
    let relay = Relay {
        inbox_on: "wss://bootstrap.example".into(),
        inbox_json: inbox,
        published: Mutex::new(Vec::new()),
        reject_first: 1,
        attempts: AtomicUsize::new(0),
    };
    let listed = format!(
        r#"{{"smartflowsocial":"{}"}}"#,
        recipient.public_key().to_hex()
    );
    let get = config(&sender, &listed);
    let rows = claim(&store, 1);
    let first = send(&store, &relay, &get, &rows).await;
    assert!(!first[0].accepted, "{first:?}");
    assert!(!first[0].terminal, "{first:?}");
    let published = relay.published.lock().unwrap().clone();
    assert_eq!(published.len(), 1);
    let (text, sender_hex) = watchdog_notify::open_gift_wrap(
        &published[0].1,
        &recipient.secret_key().to_bech32().unwrap(),
    )
    .unwrap();
    assert_eq!(text, notices[0]["text"].as_str().unwrap());
    assert_eq!(sender_hex, sender.public_key().to_hex());
    assert_eq!(p_tag(&published[0].1), recipient.public_key().to_hex());

    // The claim is still held. A restarted dispatcher reads the stored wrap
    // and publishes that same recipient, not whoever is configured now.
    let second = send(&store, &relay, &get, &rows).await;
    assert!(second[0].accepted, "{second:?}");
    let again = relay.published.lock().unwrap();
    assert_eq!(again.len(), 2);
    assert_eq!(again[0].1, again[1].1);
    assert_eq!(p_tag(&again[1].1), recipient.public_key().to_hex());
}

#[tokio::test]
async fn each_recipient_is_independent_and_a_removed_one_is_not_retargeted() {
    let first = Keys::generate();
    let second = Keys::generate();
    let sender = Keys::generate();
    let (_sampler, notices) = produce(&[&first, &second], &sender);
    assert_eq!(notices.len(), 2, "{notices:?}");
    assert_eq!(
        logical_notification_key(notices[0]["dedupeKey"].as_str().unwrap()),
        logical_notification_key(notices[1]["dedupeKey"].as_str().unwrap())
    );
    let store = SqliteStore::memory().unwrap();
    queue(&store, &notices);
    let inbox = |key: &Keys| {
        sign_inbox(
            &key.secret_key().to_bech32().unwrap(),
            &["wss://inbox.example/"],
            1_700_000_000,
        )
        .unwrap()
    };
    // The fixture answers one inbox. Deliver the matching row by authorizing
    // only that recipient at dispatch time.
    let relay = Relay {
        inbox_on: "wss://bootstrap.example".into(),
        inbox_json: inbox(&first),
        published: Mutex::new(Vec::new()),
        reject_first: 0,
        attempts: AtomicUsize::new(0),
    };
    let only_first = format!(r#"{{"smartflowsocial":"{}"}}"#, first.public_key().to_hex());
    let rows = claim(&store, 2);
    let outcomes = send(&store, &relay, &config(&sender, &only_first), &rows).await;
    assert_eq!(outcomes.len(), 2, "{outcomes:?}");
    let accepted = outcomes.iter().filter(|outcome| outcome.accepted).count();
    let removed = outcomes
        .iter()
        .filter(|outcome| outcome.error.as_deref() == Some("recipient_unauthorized"))
        .count();
    assert_eq!(accepted, 1, "{outcomes:?}");
    assert_eq!(removed, 1, "{outcomes:?}");
    {
        let published = relay.published.lock().unwrap();
        assert_eq!(published.len(), 1);
        assert_eq!(p_tag(&published[0].1), first.public_key().to_hex());
        let (text, _) = watchdog_notify::open_gift_wrap(
            &published[0].1,
            &first.secret_key().to_bech32().unwrap(),
        )
        .unwrap();
        assert!(notices.iter().any(|notice| notice["text"] == text));
    }

    // A key bound to the second recipient is not sent to a replacement.
    let replacement = Keys::generate();
    let swapped = format!(
        r#"{{"smartflowsocial":"{}"}}"#,
        replacement.public_key().to_hex()
    );
    let mut unbound = notices[0].clone();
    unbound["id"] = json!("alt_unbound");
    unbound["dedupeKey"] = json!("transport-health:smartflowsocial:marmot:1:open");
    unbound["envelope"] = Value::Null;
    let store = SqliteStore::memory().unwrap();
    queue(&store, &[unbound]);
    let relay = Relay {
        inbox_on: "wss://bootstrap.example".into(),
        inbox_json: inbox(&replacement),
        published: Mutex::new(Vec::new()),
        reject_first: 0,
        attempts: AtomicUsize::new(0),
    };
    let rows = claim(&store, 1);
    let outcome = send(&store, &relay, &config(&sender, &swapped), &rows).await;
    assert_eq!(outcome[0].error.as_deref(), Some("recipient_unbound"));
    assert!(relay.published.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_recipient_change_before_dispatch_does_not_follow_the_new_list() {
    let original = Keys::generate();
    let replacement = Keys::generate();
    let sender = Keys::generate();
    let (mut sampler, notices) = produce(&[&original], &sender);
    assert_eq!(notices.len(), 1);
    let store = SqliteStore::memory().unwrap();
    queue(&store, &notices);
    let inbox = sign_inbox(
        &replacement.secret_key().to_bech32().unwrap(),
        &["wss://inbox.example/"],
        1_700_000_000,
    )
    .unwrap();
    let relay = Relay {
        inbox_on: "wss://bootstrap.example".into(),
        inbox_json: inbox,
        published: Mutex::new(Vec::new()),
        reject_first: 0,
        attempts: AtomicUsize::new(0),
    };
    let swapped = format!(
        r#"{{"smartflowsocial":"{}"}}"#,
        replacement.public_key().to_hex()
    );
    let rows = claim(&store, 1);
    let outcome = send(&store, &relay, &config(&sender, &swapped), &rows).await;
    assert_eq!(
        outcome[0].error.as_deref(),
        Some("recipient_unauthorized"),
        "{outcome:?}"
    );
    assert!(relay.published.lock().unwrap().is_empty());

    // The open episode does not mint another notice while it is already queued,
    // and a failed transport-health row is not itself a reason to page.
    sampler.set("PROJECT_RECIPIENTS", &swapped);
    let mut pending = marmot_down();
    pending["notices"] = json!(["transport-health-marmot"]);
    assert!(sampler.sample(&pending, &Value::Null).is_empty());
    let settings = load_settings(|_: &str| String::new());
    assert!(!watchdog_core::settings::fallback_wanted(
        &settings,
        &|_| String::new(),
        "smartflowsocial",
        Destination::Nostr,
        Severity::Critical,
        AlertClass::TransportHealth,
    ));
}

#[tokio::test]
async fn storage_warning_and_recovery_are_bound_to_the_same_recipient() {
    let recipient = Keys::generate();
    let sender = Keys::generate();
    let mut sampler = Sampler::new(&[
        ("ENABLE_MARMOT", "true"),
        ("TRANSPORT_HEALTH_FAILURE_THRESHOLD", "1"),
    ]);
    let listed = format!(
        r#"{{"smartflowsocial":"{}"}}"#,
        recipient.public_key().to_hex()
    );
    sampler.set("PROJECT_RECIPIENTS", &listed);
    let observations = json!({
        "recent": [
            {"destination": "nostr", "state": "relay_accepted", "observedAt": NOW, "lastConfirmed": NOW}
        ],
        "pending": {},
        "notices": []
    });
    let authority = |used: u64| {
        let mut authority = json!({
            "binding": "authenticated",
            "storageIntegrity": true,
            "conversationReady": true,
            "recipientTokenReady": true,
        });
        authority["storageCapacity"] = json!({"groups": {"used": used, "limit": 100}});
        authority
    };
    let warned = sampler.sample(&observations, &authority(80));
    assert_eq!(warned.len(), 1, "{warned:?}");
    assert_eq!(warned[0]["severity"], "warning");
    assert!(warned[0]["dedupeKey"]
        .as_str()
        .unwrap()
        .ends_with(&format!(":nostr:{}", recipient.public_key().to_hex())));
    let store = SqliteStore::memory().unwrap();
    queue(&store, &warned);
    let inbox = sign_inbox(
        &recipient.secret_key().to_bech32().unwrap(),
        &["wss://inbox.example/"],
        1_700_000_000,
    )
    .unwrap();
    let relay = Relay {
        inbox_on: "wss://bootstrap.example".into(),
        inbox_json: inbox,
        published: Mutex::new(Vec::new()),
        reject_first: 0,
        attempts: AtomicUsize::new(0),
    };
    let rows = claim(&store, 1);
    let outcome = send(&store, &relay, &config(&sender, &listed), &rows).await;
    assert!(outcome[0].accepted, "{outcome:?}");
    let published = relay.published.lock().unwrap();
    let (text, _) = watchdog_notify::open_gift_wrap(
        &published[0].1,
        &recipient.secret_key().to_bech32().unwrap(),
    )
    .unwrap();
    assert!(text.contains("Storage warning"), "{text}");
    drop(published);

    assert!(sampler.sample(&observations, &authority(10)).is_empty());
    let recovered = sampler.sample(&observations, &authority(10));
    assert_eq!(recovered.len(), 1, "{recovered:?}");
    assert!(recovered[0]["dedupeKey"]
        .as_str()
        .unwrap()
        .ends_with(&format!(
            ":recovery:nostr:{}",
            recipient.public_key().to_hex()
        )));
    assert_ne!(
        logical_notification_key(warned[0]["dedupeKey"].as_str().unwrap()),
        logical_notification_key(recovered[0]["dedupeKey"].as_str().unwrap())
    );
}

#[tokio::test]
async fn a_sender_change_after_queueing_does_not_reseal_the_notice() {
    let recipient = Keys::generate();
    let first_sender = Keys::generate();
    let rotated = Keys::generate();
    let mut sampler = Sampler::new(&[
        ("ENABLE_MARMOT", "true"),
        ("TRANSPORT_HEALTH_FAILURE_THRESHOLD", "1"),
    ]);
    sampler.set(
        "SFS_BOT_NSEC",
        &first_sender.secret_key().to_bech32().unwrap(),
    );
    let listed = format!("\"{}\"", recipient.public_key().to_hex());
    sampler.set(
        "PROJECT_RECIPIENTS",
        &format!(r#"{{"smartflowsocial":[{listed}]}}"#),
    );
    let notices = sampler.sample(&marmot_down(), &Value::Null);
    assert_eq!(notices.len(), 1, "{notices:?}");
    let (opened, sender_hex) = watchdog_notify::open_gift_wrap(
        notices[0]["envelope"].as_str().unwrap(),
        &recipient.secret_key().to_bech32().unwrap(),
    )
    .unwrap();
    assert_eq!(sender_hex, first_sender.public_key().to_hex());
    assert!(opened.contains("Delivery failing"), "{opened}");

    let store = SqliteStore::memory().unwrap();
    queue(&store, &notices);
    let inbox = sign_inbox(
        &recipient.secret_key().to_bech32().unwrap(),
        &["wss://inbox.example/"],
        1_700_000_000,
    )
    .unwrap();
    let relay = Relay {
        inbox_on: "wss://bootstrap.example".into(),
        inbox_json: inbox,
        published: Mutex::new(Vec::new()),
        reject_first: 0,
        attempts: AtomicUsize::new(0),
    };
    let rows = claim(&store, 1);
    let outcome = send(
        &store,
        &relay,
        &config(
            &rotated,
            &format!(
                r#"{{"smartflowsocial":"{}"}}"#,
                recipient.public_key().to_hex()
            ),
        ),
        &rows,
    )
    .await;
    assert!(outcome[0].accepted, "{outcome:?}");
    let published = relay.published.lock().unwrap();
    let (_, published_sender) = watchdog_notify::open_gift_wrap(
        &published[0].1,
        &recipient.secret_key().to_bech32().unwrap(),
    )
    .unwrap();
    assert_eq!(published_sender, first_sender.public_key().to_hex());
}
