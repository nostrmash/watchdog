use nostr::prelude::ToBech32;
use serde_json::{json, Value};
use watchdog_core::catalog::projects;
use watchdog_core::settings::load_settings;

use super::*;

#[cfg(not(target_arch = "wasm32"))]
mod delivery;

fn recipient_hex() -> String {
    nostr::prelude::Keys::generate().public_key().to_hex()
}

const NOW: i64 = 1_700_000_000_000;
const MINUTE: i64 = 60_000;

type Vars<'a> = &'a [(&'a str, &'a str)];

/// Telegram is fully configured for the project.
const TELEGRAM: [(&str, &str); 2] = [
    ("TELEGRAM_BOT_TOKEN", "fixture"),
    ("TELEGRAM_CHAT_IDS", r#"{"smartflowsocial":"-1001"}"#),
];

fn reader<'a>(vars: Vars<'a>) -> impl Fn(&str) -> String + 'a {
    move |key: &str| {
        vars.iter()
            .find(|(name, _)| *name == key)
            .map(|(_, value)| (*value).to_string())
            .unwrap_or_default()
    }
}

fn project() -> ProjectDefinition {
    projects()
        .into_iter()
        .find(|project| project.id == "smartflowsocial")
        .expect("the bundled project")
}

fn subject_for(vars: Vars<'_>, destination: Destination, identity: bool) -> (bool, bool) {
    let get = reader(vars);
    let subject = subjects(&load_settings(&get), &get, "smartflowsocial", identity)
        .into_iter()
        .find(|subject| subject.destination == destination)
        .unwrap();
    (subject.enabled, subject.configuration_valid)
}

#[test]
fn a_transport_is_a_subject_only_when_a_route_can_reach_it() {
    // NIP-17 is on by default. Marmot is opt-in.
    assert_eq!(subject_for(&[], Destination::Nostr, true), (true, true));
    assert_eq!(subject_for(&[], Destination::Marmot, true), (false, true));
    assert_eq!(
        subject_for(&[("ENABLE_MARMOT", "true")], Destination::Marmot, true),
        (true, true)
    );
    // A missing or invalid sender identity is a configuration error.
    assert_eq!(subject_for(&[], Destination::Nostr, false), (true, false));

    for off in [
        ("EMERGENCY_DISABLE_NIP17", "true"),
        ("ENABLE_NIP17", "false"),
        ("NOTIFY_SMARTFLOWSOCIAL_NIP17", "off"),
    ] {
        assert!(!subject_for(&[off], Destination::Nostr, true).0, "{off:?}");
    }
}

#[test]
fn telegram_is_a_subject_only_when_the_project_means_to_use_it() {
    // Telegram's default route exists for every project. Without a chat or a
    // route override nobody asked for it, so it is not watched.
    assert_eq!(
        subject_for(&[], Destination::Telegram, true),
        (false, false)
    );
    assert_eq!(
        subject_for(
            &[("TELEGRAM_BOT_TOKEN", "fixture")],
            Destination::Telegram,
            true
        ),
        (false, false)
    );
    assert_eq!(
        subject_for(&TELEGRAM, Destination::Telegram, true),
        (true, true)
    );
    // A declared chat without a token, or a chat id that is not a number.
    assert_eq!(
        subject_for(&TELEGRAM[1..], Destination::Telegram, true),
        (true, false)
    );
    assert_eq!(
        subject_for(
            &[
                ("TELEGRAM_BOT_TOKEN", "fixture"),
                ("TELEGRAM_CHAT_IDS", r#"{"smartflowsocial":"@channel"}"#),
            ],
            Destination::Telegram,
            true
        ),
        (true, false)
    );
    // A route override states the intent even before a chat is configured.
    assert_eq!(
        subject_for(
            &[("NOTIFY_SMARTFLOWSOCIAL_TELEGRAM", "critical")],
            Destination::Telegram,
            true
        ),
        (true, false)
    );
    // Another project's chat does not count.
    assert_eq!(
        subject_for(
            &[
                ("TELEGRAM_BOT_TOKEN", "fixture"),
                ("TELEGRAM_CHAT_IDS", r#"{"nostrmash":"-1002"}"#),
            ],
            Destination::Telegram,
            true
        ),
        (false, false)
    );
}

fn subject(destination: Destination) -> Subject {
    Subject {
        destination,
        enabled: true,
        configuration_valid: true,
    }
}

/// A channel with one confirmed delivery, a recent sync and nothing pending.
fn quiet() -> ChannelEvidence {
    ChannelEvidence {
        last_sync: Some(NOW - MINUTE),
        sync_max_age: 15 * MINUTE,
        now: NOW,
        failures: 0,
        threshold: 3,
        confirmed: Some(NOW - MINUTE),
        oldest_pending: None,
        pending_after: 10 * MINUTE,
    }
}

fn ready() -> Value {
    json!({
        "binding": "authenticated",
        "storageIntegrity": true,
        "conversationReady": true,
        "recipientTokenReady": true,
    })
}

fn judged(
    subject: &Subject,
    authority: &Value,
    evidence: ChannelEvidence,
) -> (Health, &'static str) {
    let observation = classify_channel(subject, authority, &evidence);
    (observation.health, observation.reason)
}

#[test]
fn a_channel_is_healthy_only_on_evidence_of_a_confirmed_delivery() {
    let nostr = subject(Destination::Nostr);

    assert_eq!(
        judged(&nostr, &Value::Null, quiet()),
        (Health::Healthy, "authoritative_delivery")
    );
    // Silence is not evidence: with nothing confirmed the channel is unverified.
    assert_eq!(
        judged(
            &nostr,
            &Value::Null,
            ChannelEvidence {
                confirmed: None,
                ..quiet()
            }
        ),
        (Health::Unverified, "delivery_unverified")
    );
    // A failure below the threshold is not yet a degradation, and not health.
    assert_eq!(
        judged(
            &nostr,
            &Value::Null,
            ChannelEvidence {
                failures: 2,
                ..quiet()
            }
        ),
        (Health::Unverified, "delivery_unverified")
    );
    assert_eq!(
        judged(
            &nostr,
            &Value::Null,
            ChannelEvidence {
                failures: 3,
                ..quiet()
            }
        ),
        (Health::Degraded, "consecutive_unsuccessful_operations")
    );
    assert_eq!(
        judged(
            &nostr,
            &Value::Null,
            ChannelEvidence {
                oldest_pending: Some(10 * MINUTE),
                ..quiet()
            }
        ),
        (Health::Degraded, "reconciliation_backlog")
    );
    assert_eq!(
        judged(
            &nostr,
            &Value::Null,
            ChannelEvidence {
                oldest_pending: Some(10 * MINUTE - 1),
                ..quiet()
            }
        )
        .0,
        Health::Healthy
    );
}

#[test]
fn a_disabled_or_misconfigured_channel_is_named_before_any_evidence_is_read() {
    let failing = ChannelEvidence {
        failures: 9,
        ..quiet()
    };
    let off = Subject {
        enabled: false,
        ..subject(Destination::Nostr)
    };
    assert_eq!(
        judged(&off, &Value::Null, failing),
        (Health::Disabled, "route_disabled")
    );
    let invalid = Subject {
        configuration_valid: false,
        ..subject(Destination::Telegram)
    };
    assert_eq!(
        judged(&invalid, &Value::Null, failing),
        (
            Health::ConfigurationError,
            "transport_identity_or_destination_missing"
        )
    );
}

#[test]
fn marmot_is_judged_on_its_authority_before_its_deliveries() {
    let marmot = subject(Destination::Marmot);
    let with = |field: &str, value: Value| {
        let mut authority = ready();
        authority[field] = value;
        authority
    };

    assert_eq!(
        judged(&marmot, &ready(), quiet()),
        (Health::Healthy, "authoritative_delivery")
    );
    for binding in [
        "identity_mismatch",
        "identity_invalid",
        "configuration_invalid",
        "unauthorized",
    ] {
        assert_eq!(
            judged(&marmot, &with("binding", json!(binding)), quiet()),
            (Health::ConfigurationError, "authority_configuration"),
            "{binding}"
        );
    }
    // No answer, or one the Worker does not know, is unavailability.
    for authority in [Value::Null, with("binding", json!("timeout"))] {
        assert_eq!(
            judged(&marmot, &authority, quiet()),
            (Health::Unavailable, "authority_unavailable")
        );
    }
    for (field, health, reason) in [
        (
            "storageIntegrity",
            Health::Unavailable,
            "storage_integrity_unverified",
        ),
        (
            "conversationReady",
            Health::Degraded,
            "conversation_incomplete",
        ),
        (
            "recipientTokenReady",
            Health::Degraded,
            "recipient_token_unavailable",
        ),
    ] {
        assert_eq!(
            judged(&marmot, &with(field, json!(false)), quiet()),
            (health, reason)
        );
        // Only an explicit `true` counts.
        assert_eq!(
            judged(&marmot, &with(field, Value::Null), quiet()).1,
            reason
        );
    }

    assert_eq!(
        judged(
            &marmot,
            &ready(),
            ChannelEvidence {
                last_sync: Some(NOW - 15 * MINUTE - 1),
                ..quiet()
            }
        ),
        (Health::Degraded, "synchronization_stale")
    );
    // A conversation that has never synchronized is not yet verified.
    assert_eq!(
        judged(
            &marmot,
            &ready(),
            ChannelEvidence {
                last_sync: None,
                ..quiet()
            }
        ),
        (Health::Unverified, "delivery_unverified")
    );
}

#[test]
fn storage_capacity_reports_each_reading_that_crosses_a_threshold() {
    let authority = json!({"storageCapacity": {
        "groups": {"used": 79, "limit": 100},
        "mlsEntries": {"used": 80, "limit": 100},
        "activeJournal": {"used": 95, "limit": 100},
        "messagesPerGroup": {"used": 5, "limit": 0},
        "somethingNew": {"used": 100, "limit": 100},
        "warnings": ["stale"],
    }});

    let view = capacity_view(&authority, true, 80, 95);

    assert_eq!(view["health"], "degraded");
    assert_eq!(
        view["warnings"],
        json!([
            {"type": "activeJournal", "used": 95, "limit": 100, "percentage": 95.0, "level": "critical"},
            {"type": "mlsEntries", "used": 80, "limit": 100, "percentage": 80.0, "level": "warning"},
        ])
    );
    assert_eq!(view["warningThresholdPercent"], 80);
    assert_eq!(view["criticalThresholdPercent"], 95);
    // The sender's own warning list is not copied through.
    assert!(view["readings"].get("warnings").is_none());
    assert_eq!(view["readings"]["groups"]["used"], 79);

    let healthy = capacity_view(
        &json!({"storageCapacity": {"groups": {"used": 1, "limit": 100}}}),
        true,
        80,
        95,
    );
    assert_eq!(healthy["health"], "healthy");
    assert_eq!(healthy["warnings"], json!([]));
    // No readings: the capacity is unknown, which is not the same as fine.
    assert_eq!(
        capacity_view(&Value::Null, true, 80, 95)["health"],
        "unverified"
    );
    assert_eq!(
        capacity_view(&authority, false, 80, 95)["health"],
        "disabled"
    );
}

#[test]
fn a_stored_view_is_current_for_three_minutes() {
    let view = json!({"projectId": "smartflowsocial", "observedAt": NOW});

    assert_eq!(
        view_at(view.clone(), "smartflowsocial", NOW + 180_000)["sampleStatus"],
        "current"
    );
    let stale = view_at(view, "smartflowsocial", NOW + 180_001);
    assert_eq!(stale["sampleStatus"], "stale");
    assert_eq!(stale["observedAt"], NOW);
    assert_eq!(
        view_at(Value::Null, "smartflowsocial", NOW),
        json!({"projectId": "smartflowsocial", "sampleStatus": "unverified"})
    );
}

/// Samples one project repeatedly, feeding each result into the next sample
/// the way the Worker's cache does.
struct Sampler {
    vars: Vec<(String, String)>,
    previous: Value,
    now: i64,
    issued: usize,
}

impl Sampler {
    fn new(vars: &[(&str, &str)]) -> Self {
        let mut sampler = Self {
            vars: vars
                .iter()
                .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
                .collect(),
            previous: Value::Null,
            now: NOW,
            issued: 0,
        };
        if !sampler.vars.iter().any(|(name, _)| name == "SFS_BOT_NSEC") {
            let nsec = nostr::prelude::Keys::generate()
                .secret_key()
                .to_bech32()
                .expect("test sender");
            sampler.vars.push(("SFS_BOT_NSEC".to_string(), nsec));
        }
        sampler
    }

    fn set(&mut self, key: &str, value: &str) {
        if let Some(slot) = self.vars.iter_mut().find(|(name, _)| name == key) {
            slot.1 = value.to_string();
        } else {
            self.vars.push((key.to_string(), value.to_string()));
        }
    }

    /// One sample a minute after the last. Returns the notices it queued.
    fn sample(&mut self, observations: &Value, authority: &Value) -> Vec<Value> {
        self.now += MINUTE;
        let vars = &self.vars;
        let get = |key: &str| {
            vars.iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.clone())
                .unwrap_or_default()
        };
        let settings = load_settings(get);
        let subjects = subjects(&settings, &get, "smartflowsocial", true);
        let issued = &mut self.issued;
        let project = project();
        let assessment = assess(
            &settings,
            &get,
            &project,
            &subjects,
            &Evidence {
                observations,
                previous: &self.previous,
                last_sync: Some(self.now - MINUTE),
                authority,
                now: self.now,
            },
            || {
                *issued += 1;
                format!("alt_{issued}")
            },
        );
        self.previous = assessment.payload;
        assessment.notices
    }

    fn transport(&self, key: &str) -> &Value {
        &self.previous["view"]["transports"][key]
    }
}

/// Outbox evidence: `failed` NIP-17 rows after one confirmed Telegram page.
fn nostr_failing(failed: usize, at: i64) -> Value {
    let mut recent = vec![json!({
        "destination": "telegram", "state": "relay_accepted",
        "observedAt": NOW, "lastConfirmed": NOW,
    })];
    for index in 0..failed {
        recent.push(json!({
            "destination": "nostr", "state": "failed",
            "observedAt": at - index as i64, "lastConfirmed": null,
        }));
    }
    json!({"recent": recent, "pending": {}, "notices": []})
}

fn nostr_confirmed(at: i64) -> Value {
    json!({
        "recent": [
            {"destination": "telegram", "state": "relay_accepted", "observedAt": NOW, "lastConfirmed": NOW},
            {"destination": "nostr", "state": "relay_accepted", "observedAt": at, "lastConfirmed": at},
        ],
        "pending": {},
        "notices": [],
    })
}

#[test]
fn a_first_sample_without_traffic_reports_every_channel_and_pages_nobody() {
    let mut sampler = Sampler::new(&TELEGRAM);

    let notices = sampler.sample(
        &json!({"recent": [], "pending": {}, "notices": []}),
        &Value::Null,
    );

    assert!(notices.is_empty());
    let view = &sampler.previous["view"];
    assert_eq!(view["projectId"], "smartflowsocial");
    assert_eq!(view["observedAt"], NOW + MINUTE);
    assert_eq!(view["transports"]["nostr"]["health"], "unverified");
    assert_eq!(view["transports"]["telegram"]["health"], "unverified");
    assert_eq!(view["transports"]["marmot"]["health"], "disabled");
    assert_eq!(view["transports"]["nostr"]["pendingCount"], 0);
    assert_eq!(view["transports"]["nostr"]["incidentOpen"], false);
    assert_eq!(view["capacity"]["health"], "disabled");
    for key in ["nostr", "marmot", "telegram", "capacity"] {
        assert_eq!(sampler.previous["episodes"][key]["opened"], false, "{key}");
    }
}

#[test]
fn a_failing_transport_pages_once_through_a_healthy_one_and_then_reports_recovery() {
    let mut sampler = Sampler::new(&TELEGRAM);
    let authority = Value::Null;

    // Three failed deliveries are a degradation. It has to last three samples.
    for _ in 0..2 {
        let notices = sampler.sample(&nostr_failing(3, NOW + 10), &authority);
        assert!(notices.is_empty());
        assert_eq!(sampler.transport("nostr")["health"], "degraded");
        assert_eq!(sampler.transport("nostr")["incidentOpen"], false);
    }
    let opened = sampler.sample(&nostr_failing(3, NOW + 10), &authority);

    assert_eq!(opened.len(), 1, "{opened:?}");
    let notice = &opened[0];
    assert_eq!(notice["id"], "alt_1");
    assert_eq!(notice["monitorId"], "transport-health-nostr");
    assert_eq!(notice["projectId"], "smartflowsocial");
    assert_eq!(notice["destination"], "telegram");
    assert_eq!(notice["severity"], "critical");
    // The episode began with the first failing sample.
    let chat = watchdog_core::settings::telegram_route_fingerprint(
        r#"{"smartflowsocial":"-1001"}"#,
        "smartflowsocial",
    )
    .unwrap();
    assert_eq!(
        notice["dedupeKey"],
        format!(
            "transport-health:smartflowsocial:nostr:{}:open:telegram:{chat}",
            NOW + MINUTE
        )
    );
    let text = notice["text"].as_str().unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "🔴 Delivery failing · NIP-17");
    assert!(lines[1].starts_with("SmartFlowSocial · "), "{text}");
    assert_eq!(
        lines[2],
        "3 consecutive unsuccessful or uncertain deliveries."
    );
    assert_eq!(lines[3], "No confirmed delivery yet.");
    assert_eq!(lines[4], "Sent via Telegram.");
    assert_eq!(lines[6], "Check transport diagnostics for this project.");
    assert_eq!(lines[7], "Alert · alt_1");
    assert_eq!(sampler.transport("nostr")["incidentOpen"], true);
    assert_eq!(sampler.transport("nostr")["independentChannel"], "Telegram");
    assert_eq!(
        sampler.transport("nostr")["consecutiveUnsuccessfulOperations"],
        3
    );

    // The open episode does not page again while it lasts.
    assert!(sampler
        .sample(&nostr_failing(3, NOW + 10), &authority)
        .is_empty());

    // One healthy sample is not a recovery. Two are.
    let confirmed = nostr_confirmed(sampler.now + 30_000);
    assert!(sampler.sample(&confirmed, &authority).is_empty());
    assert_eq!(sampler.transport("nostr")["health"], "healthy");
    assert_eq!(sampler.transport("nostr")["incidentOpen"], true);
    let recovered = sampler.sample(&confirmed, &authority);

    assert_eq!(recovered.len(), 1, "{recovered:?}");
    assert_eq!(recovered[0]["id"], "alt_2");
    assert_eq!(
        recovered[0]["dedupeKey"],
        format!(
            "transport-health:smartflowsocial:nostr:{}:recovery:telegram:{chat}",
            NOW + MINUTE
        )
    );
    let text = recovered[0]["text"].as_str().unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "✅ Recovered · NIP-17");
    assert_eq!(lines[2], "Transport checks passed.");
    assert_eq!(lines[3], "2 consecutive healthy checks.");
    assert_eq!(lines[4], "Open for 5 minutes.");
    assert_eq!(lines[5], "Sent via Telegram.");
    assert_eq!(lines[6], "Alert · alt_2");
    assert_eq!(sampler.transport("nostr")["incidentOpen"], false);
    assert_eq!(
        sampler.previous["episodes"]["nostr"]["startedAt"],
        Value::Null
    );
}

#[test]
fn a_failure_older_than_the_last_confirmed_delivery_is_not_counted() {
    let mut sampler = Sampler::new(&TELEGRAM);
    let observations = json!({
        "recent": [
            {"destination": "nostr", "state": "failed", "observedAt": NOW - 1, "lastConfirmed": NOW},
            {"destination": "nostr", "state": "failed", "observedAt": NOW - 2, "lastConfirmed": NOW},
            {"destination": "nostr", "state": "failed", "observedAt": NOW - 3, "lastConfirmed": NOW},
        ],
        "pending": {"nostr": {"oldest": NOW, "count": 2}},
        "notices": [],
    });

    sampler.sample(&observations, &Value::Null);

    let nostr = sampler.transport("nostr");
    assert_eq!(nostr["consecutiveUnsuccessfulOperations"], 0);
    assert_eq!(nostr["health"], "healthy");
    assert_eq!(nostr["lastConfirmedAt"], NOW);
    assert_eq!(nostr["pendingCount"], 2);
    assert_eq!(nostr["oldestPendingAgeMs"], MINUTE);
}

#[test]
fn the_last_confirmed_delivery_is_remembered_after_its_outbox_row_expires() {
    let mut sampler = Sampler::new(&TELEGRAM);
    sampler.sample(&nostr_confirmed(NOW + 10), &Value::Null);

    // The accepted row has been pruned. Only later failures remain.
    sampler.sample(&nostr_failing(2, NOW + 2 * MINUTE), &Value::Null);

    let nostr = sampler.transport("nostr");
    assert_eq!(nostr["lastConfirmedAt"], NOW + 10);
    assert_eq!(nostr["consecutiveUnsuccessfulOperations"], 2);
    assert_eq!(nostr["health"], "unverified");
}

#[test]
fn a_failing_transport_with_no_healthy_alternative_is_reported_and_not_paged() {
    // Telegram is not configured, so nothing independent can carry the notice.
    let mut sampler = Sampler::new(&[]);
    let mut observations = nostr_failing(3, NOW + 10);
    observations["recent"].as_array_mut().unwrap().remove(0);

    for _ in 0..4 {
        assert!(sampler.sample(&observations, &Value::Null).is_empty());
    }

    let nostr = sampler.transport("nostr");
    assert_eq!(nostr["health"], "degraded");
    assert_eq!(nostr["independentChannel"], Value::Null);
    assert_eq!(nostr["noIndependentHealthyChannel"], true);
    assert_eq!(nostr["incidentOpen"], true);
    // The notice is still owed: the episode is not marked as opened.
    assert_eq!(sampler.previous["episodes"]["nostr"]["opened"], false);
    assert_eq!(sampler.previous["episodes"]["nostr"]["failingSamples"], 4);
}

#[test]
fn a_notice_is_held_back_while_an_earlier_one_is_still_queued_or_alerts_are_off() {
    let mut pending = nostr_failing(3, NOW + 10);
    pending["notices"] = json!(["transport-health-nostr"]);
    let mut sampler = Sampler::new(&TELEGRAM);
    for _ in 0..4 {
        assert!(sampler.sample(&pending, &Value::Null).is_empty());
    }
    // Once the queue has drained the notice goes out.
    assert_eq!(
        sampler
            .sample(&nostr_failing(3, NOW + 10), &Value::Null)
            .len(),
        1
    );

    let mut vars = TELEGRAM.to_vec();
    vars.push(("ALERTS_ENABLED", "false"));
    let mut silent = Sampler::new(&vars);
    for _ in 0..4 {
        assert!(silent
            .sample(&nostr_failing(3, NOW + 10), &Value::Null)
            .is_empty());
    }
    assert_eq!(silent.transport("nostr")["health"], "degraded");
}

#[test]
fn full_marmot_storage_warns_first_and_turns_critical_on_its_own_threshold() {
    let vars = [
        ("ENABLE_MARMOT", "true"),
        ("TRANSPORT_HEALTH_FAILURE_THRESHOLD", "1"),
    ];
    let mut sampler = Sampler::new(&vars);
    let recipient = recipient_hex();
    sampler.set(
        "PROJECT_RECIPIENTS",
        &format!(r#"{{"smartflowsocial":"{recipient}"}}"#),
    );
    let authority = |used: u64| {
        let mut authority = ready();
        authority["storageCapacity"] = json!({"groups": {"used": used, "limit": 100}});
        authority
    };
    // NIP-17 is healthy and carries warnings as well as critical pages.
    let observations = nostr_confirmed(NOW + 10);

    assert!(sampler.sample(&observations, &authority(79)).is_empty());
    assert_eq!(sampler.previous["view"]["capacity"]["health"], "healthy");

    let warned = sampler.sample(&observations, &authority(80));
    assert_eq!(warned.len(), 1, "{warned:?}");
    assert_eq!(warned[0]["monitorId"], "transport-health-capacity");
    assert_eq!(warned[0]["severity"], "warning");
    assert_eq!(warned[0]["destination"], "nostr");
    let text = warned[0]["text"].as_str().unwrap();
    assert!(
        text.starts_with("⚠️ Storage warning · Marmot storage\n"),
        "{text}"
    );
    assert!(text.contains("Marmot storage is above the warning threshold."));
    assert!(text.contains("Sent via NIP-17."));
    assert!(text.contains("follow the storage capacity runbook"));

    let critical = sampler.sample(&observations, &authority(95));
    assert_eq!(critical.len(), 1, "{critical:?}");
    assert_eq!(critical[0]["severity"], "critical");
    let critical_key = critical[0]["dedupeKey"].as_str().unwrap();
    assert!(critical_key.contains(":critical:nostr:"), "{critical_key}");
    assert!(critical_key.ends_with(&recipient), "{critical_key}");
    assert!(critical[0]["text"]
        .as_str()
        .unwrap()
        .starts_with("🔴 Storage critical · Marmot storage\n"));
    // The critical notice is sent once.
    assert!(sampler.sample(&observations, &authority(96)).is_empty());

    assert!(sampler.sample(&observations, &authority(10)).is_empty());
    let recovered = sampler.sample(&observations, &authority(10));
    assert_eq!(recovered.len(), 1, "{recovered:?}");
    assert!(recovered[0]["text"]
        .as_str()
        .unwrap()
        .contains("Storage checks passed."));
}

#[test]
fn the_marmot_view_carries_the_authority_evidence_it_was_judged_on() {
    let mut sampler = Sampler::new(&[("ENABLE_MARMOT", "true")]);
    let mut authority = ready();
    authority["recipientTokenReady"] = json!(false);
    authority["accountInitialized"] = json!(true);
    authority["failure"] = json!({"code": "recipient_token_unavailable"});

    sampler.sample(
        &json!({"recent": [], "pending": {}, "notices": []}),
        &authority,
    );

    let marmot = sampler.transport("marmot");
    assert_eq!(marmot["health"], "degraded");
    assert_eq!(marmot["reason"], "recipient_token_unavailable");
    assert_eq!(
        marmot["authority"],
        json!({
            "binding": "authenticated",
            "projectId": null,
            "senderPubkey": null,
            "recipientPubkey": null,
            "conversationId": null,
            "canonicalMembership": null,
            "lastSuccessfulSynchronizationAt": sampler.now - MINUTE,
            "accountInitialized": true,
            "conversationReady": true,
            "recipientTokenReady": false,
            "storageIntegrity": true,
            "failure": {"code": "recipient_token_unavailable"},
        })
    );
}

#[test]
fn the_authority_contract_keeps_identity_and_does_not_treat_a_conversation_id_as_membership() {
    let mut sampler = Sampler::new(&[("ENABLE_MARMOT", "true")]);
    let mut authority = ready();
    let conversation = "ef".repeat(32);
    authority["projectId"] = json!("smartflowsocial");
    authority["senderPubkey"] = json!("ab".repeat(32));
    authority["recipientPubkey"] = json!("cd".repeat(32));
    authority["conversationId"] = json!(conversation);
    authority["canonicalMembership"] = json!(false);

    sampler.sample(
        &json!({"recent": [], "pending": {}, "notices": []}),
        &authority,
    );

    let stored = &sampler.transport("marmot")["authority"];
    assert_eq!(stored["projectId"], "smartflowsocial");
    assert_eq!(stored["senderPubkey"], "ab".repeat(32));
    assert_eq!(stored["conversationId"], conversation);
    assert_eq!(stored["canonicalMembership"], false);
}

#[test]
fn a_capacity_notice_waits_for_a_real_recipient_and_then_binds_each_one() {
    let mut sampler = Sampler::new(&[
        ("ENABLE_MARMOT", "true"),
        ("TRANSPORT_HEALTH_FAILURE_THRESHOLD", "1"),
    ]);
    let authority = {
        let mut authority = ready();
        authority["storageCapacity"] = json!({"groups": {"used": 80, "limit": 100}});
        authority
    };
    let observations = nostr_confirmed(NOW + 10);
    assert!(sampler.sample(&observations, &authority).is_empty());
    assert_eq!(
        sampler.previous["view"]["capacity"]["notificationBind"],
        "recipient_missing"
    );
    assert_eq!(sampler.previous["episodes"]["capacity"]["opened"], false);

    sampler.set("ADMIN_NPUB", "not-a-key");
    assert!(sampler.sample(&observations, &authority).is_empty());
    assert_eq!(
        sampler.previous["view"]["capacity"]["notificationBind"],
        "recipient_invalid"
    );

    let first = recipient_hex();
    let second = recipient_hex();
    sampler.set(
        "PROJECT_RECIPIENTS",
        &format!(r#"{{"smartflowsocial":["{first}","{second}"]}}"#),
    );
    let warned = sampler.sample(&observations, &authority);
    assert_eq!(warned.len(), 2, "{warned:?}");
    let keys: Vec<_> = warned
        .iter()
        .map(|notice| notice["dedupeKey"].as_str().unwrap().to_string())
        .collect();
    assert!(keys
        .iter()
        .any(|key| key.ends_with(&format!(":nostr:{first}"))));
    assert!(keys
        .iter()
        .any(|key| key.ends_with(&format!(":nostr:{second}"))));
    assert!(keys.iter().all(|key| !key.ends_with(":nostr")));
    assert_eq!(
        watchdog_core::settings::logical_notification_key(&keys[0]),
        watchdog_core::settings::logical_notification_key(&keys[1])
    );
    assert!(!watchdog_core::settings::fallback_wanted(
        &load_settings(|key: &str| {
            sampler
                .vars
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.clone())
                .unwrap_or_default()
        }),
        &|_| String::new(),
        "smartflowsocial",
        Destination::Nostr,
        Severity::Warning,
        watchdog_core::AlertClass::TransportHealth,
    ));
    assert!(sampler.sample(&observations, &authority).is_empty());
}

#[test]
fn hosted_fanout_above_the_limit_is_not_queued() {
    let keys = (0..4).map(|_| recipient_hex()).collect::<Vec<_>>();
    let listed = keys
        .iter()
        .map(|hex| format!("\"{hex}\""))
        .collect::<Vec<_>>()
        .join(",");
    let mut sampler = Sampler::new(&[
        ("ENABLE_MARMOT", "true"),
        ("TRANSPORT_HEALTH_FAILURE_THRESHOLD", "1"),
        ("HOSTED_INSTANCE", "true"),
    ]);
    sampler.set(
        "PROJECT_RECIPIENTS",
        &format!(r#"{{"smartflowsocial":[{listed}]}}"#),
    );
    let mut authority = ready();
    authority["storageCapacity"] = json!({"groups": {"used": 80, "limit": 100}});
    let notices = sampler.sample(&nostr_confirmed(NOW + 10), &authority);
    assert!(notices.is_empty(), "{notices:?}");
    assert_eq!(
        sampler.previous["view"]["capacity"]["notificationBind"],
        "recipient_limit"
    );
}

#[test]
fn transport_health_failures_are_excluded_from_the_next_sample() {
    let worker = include_str!("../../d1_store/transport.rs");
    let native = include_str!("../../../../watchdog-store/src/sqlite/outbox.rs");
    assert!(worker.matches("alert_class != 'transport_health'").count() >= 2);
    assert!(native.contains("alert_class <> 'transport_health'"));
}

#[test]
fn the_failure_threshold_is_read_within_its_bounds() {
    for (raw, expected) in [("", 3), ("5", 5), ("0", 1), ("99", 10), ("many", 3)] {
        let vars = [("TRANSPORT_HEALTH_FAILURE_THRESHOLD", raw)];
        assert_eq!(failure_threshold(&reader(&vars)), expected, "{raw:?}");
    }
    assert_eq!(
        cache_key("smartflowsocial"),
        "transport-health/v1/smartflowsocial"
    );
}

fn fallback_observations() -> Value {
    json!({
        "recent": [
            {"destination": "telegram", "state": "failed", "observedAt": NOW + 10},
            {"destination": "nostr", "state": "relay_accepted", "observedAt": NOW, "lastConfirmed": NOW},
            {
                "destination": "marmot", "state": "relay_accepted",
                "message": "relay_accepted", "push": "relay_accepted",
                "observedAt": NOW, "lastConfirmed": NOW,
            },
        ],
        "pending": {},
        "notices": [],
    })
}

fn fallback_sampler(extra: &[(&str, &str)]) -> Sampler {
    let mut vars = vec![
        ("ENABLE_MARMOT", "true"),
        ("TRANSPORT_HEALTH_FAILURE_THRESHOLD", "1"),
        ("ADMIN_NPUB", "pending"),
    ];
    vars.extend(TELEGRAM);
    vars.extend_from_slice(extra);
    let mut sampler = Sampler::new(&vars);
    let recipient = recipient_hex();
    if sampler
        .vars
        .iter()
        .any(|(name, value)| name == "ADMIN_NPUB" && value == "pending")
    {
        sampler.set("ADMIN_NPUB", &recipient);
    }
    sampler
}

fn open_telegram(sampler: &mut Sampler) -> Vec<Value> {
    sampler.sample(&fallback_observations(), &ready())
}

#[test]
fn a_healthy_route_with_a_bad_sender_is_skipped_for_the_next_route() {
    let mut sampler = fallback_sampler(&[]);
    sampler.set("SFS_BOT_NSEC", "not-a-nsec");

    let notices = open_telegram(&mut sampler);

    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0]["destination"], "marmot");
    assert!(notices[0].get("envelope").is_none());
    assert!(!notices[0]["text"].as_str().unwrap().contains("not-a-nsec"));
    let telegram = sampler.transport("telegram");
    assert_eq!(telegram["independentChannel"], "Marmot");
    assert_eq!(telegram["notificationBind"], Value::Null);
    assert_eq!(telegram["rejectedRoutes"][0]["destination"], "nostr");
    assert_eq!(telegram["rejectedRoutes"][0]["error"], "sender_key_invalid");
    assert!(sampler
        .sample(&fallback_observations(), &ready())
        .is_empty());
}

#[test]
fn a_route_that_cannot_bind_a_recipient_is_skipped() {
    let mut sampler = fallback_sampler(&[]);
    sampler.set("ADMIN_NPUB", "not-a-key");

    let notices = open_telegram(&mut sampler);

    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0]["destination"], "marmot");
    assert_eq!(
        sampler.transport("telegram")["rejectedRoutes"][0]["error"],
        "recipient_invalid"
    );
}

#[test]
fn a_missing_sender_is_a_seal_failure_and_the_next_route_is_used() {
    let mut sampler = fallback_sampler(&[]);
    sampler.set("SFS_BOT_NSEC", "");

    let notices = open_telegram(&mut sampler);

    assert_eq!(notices[0]["destination"], "marmot");
    assert_eq!(
        sampler.transport("telegram")["rejectedRoutes"][0]["error"],
        "sender_key_missing"
    );
}

#[test]
fn every_eligible_route_failing_leaves_the_episode_unnotified() {
    let mut sampler = Sampler::new(&[
        ("TRANSPORT_HEALTH_FAILURE_THRESHOLD", "1"),
        ("ADMIN_NPUB", "pending"),
    ]);
    sampler.set("ADMIN_NPUB", &recipient_hex());
    sampler.set("SFS_BOT_NSEC", "not-a-nsec");
    let mut vars_telegram = TELEGRAM.to_vec();
    for (key, value) in vars_telegram.drain(..) {
        sampler.set(key, value);
    }

    let notices = open_telegram(&mut sampler);

    assert!(notices.is_empty(), "{notices:?}");
    let telegram = sampler.transport("telegram");
    assert_eq!(telegram["independentChannel"], Value::Null);
    assert_eq!(telegram["notificationBind"], "sender_key_invalid");
    assert_eq!(telegram["noIndependentHealthyChannel"], false);
    assert_eq!(sampler.previous["episodes"]["telegram"]["opened"], false);
}

#[test]
fn a_disabled_route_is_not_a_fallback() {
    let mut sampler = fallback_sampler(&[("EMERGENCY_DISABLE_MARMOT", "true")]);
    sampler.set("SFS_BOT_NSEC", "not-a-nsec");

    let notices = open_telegram(&mut sampler);

    assert!(notices.is_empty(), "{notices:?}");
    let rejected = &sampler.transport("telegram")["rejectedRoutes"];
    assert_eq!(rejected.as_array().unwrap().len(), 1);
    assert_eq!(rejected[0]["destination"], "nostr");
}

#[test]
fn recovery_uses_the_same_dispatch_rules() {
    let mut sampler = fallback_sampler(&[]);
    sampler.set("SFS_BOT_NSEC", "not-a-nsec");
    assert_eq!(open_telegram(&mut sampler)[0]["destination"], "marmot");

    let recovered_rows = json!({
        "recent": [
            {"destination": "telegram", "state": "relay_accepted", "observedAt": NOW, "lastConfirmed": NOW},
            {"destination": "nostr", "state": "relay_accepted", "observedAt": NOW, "lastConfirmed": NOW},
            {
                "destination": "marmot", "state": "relay_accepted",
                "message": "relay_accepted", "push": "relay_accepted",
                "observedAt": NOW, "lastConfirmed": NOW,
            },
        ],
        "pending": {},
        "notices": [],
    });
    assert!(sampler.sample(&recovered_rows, &ready()).is_empty());
    let recovered = sampler.sample(&recovered_rows, &ready());

    assert_eq!(recovered.len(), 1, "{recovered:?}");
    assert_eq!(recovered[0]["destination"], "marmot");
    assert!(recovered[0]["dedupeKey"]
        .as_str()
        .unwrap()
        .contains(":recovery:"));
    assert_eq!(
        sampler.transport("telegram")["rejectedRoutes"][0]["error"],
        "sender_key_invalid"
    );
}

#[test]
fn a_route_that_seals_is_not_followed_by_another_channel() {
    let first = recipient_hex();
    let second = recipient_hex();
    let mut sampler = fallback_sampler(&[]);
    sampler.set(
        "PROJECT_RECIPIENTS",
        &format!(r#"{{"smartflowsocial":["{first}","{second}"]}}"#),
    );

    let notices = open_telegram(&mut sampler);

    assert_eq!(notices.len(), 2, "{notices:?}");
    assert!(notices
        .iter()
        .all(|notice| notice["destination"] == "nostr"));
    assert!(notices.iter().all(|notice| notice["envelope"].is_string()));
    let keys: Vec<_> = notices
        .iter()
        .map(|notice| notice["dedupeKey"].as_str().unwrap().to_string())
        .collect();
    assert!(keys
        .iter()
        .any(|key| key.ends_with(&format!(":nostr:{first}"))));
    assert!(keys
        .iter()
        .any(|key| key.ends_with(&format!(":nostr:{second}"))));
    assert_eq!(
        sampler.transport("telegram")["independentChannel"],
        "NIP-17"
    );
    assert!(sampler
        .transport("telegram")
        .get("rejectedRoutes")
        .is_none());
    assert!(sampler
        .sample(&fallback_observations(), &ready())
        .is_empty());
}

#[test]
fn granular_capacity_requires_current_protocol_envelope() {
    let mut authority = json!({"storageFormat":"granular_publications_v1", "storageIntegrityScope":"projection",
        "storageCapacity":{"activeJournal":{"used":4,"limit":128}}});
    assert_eq!(
        capacity_view(&authority, true, 80, 95)["health"],
        "unverified"
    );
    authority["storageCapacity"]["granularProtocolSealedBytes"] =
        json!({"used":1_805_000,"limit":1_900_000});
    let view = capacity_view(&authority, true, 80, 95);
    assert_eq!(view["health"], "degraded");
    assert_eq!(view["warnings"][0]["type"], "granularProtocolSealedBytes");
    assert_eq!(view["warnings"][0]["level"], "critical");
    assert_eq!(view["integrityScope"], "projection");
}

#[test]
fn capacity_trends_wait_for_recent_comparable_days() {
    let mut daily = Value::Null;
    let mut current = serde_json::json!({"binding":"authenticated","storageIntegrity":true});
    for day in 1..=31 {
        current["storageCapacity"] = serde_json::json!({
            "sampledAtMs": day * DAY_MS, "committedRevision": day,
            "sealedSnapshotBytes": {"used": 1000 + day * 10, "limit": 2000}
        });
        let (points, trend) = capacity_trend(&current, &daily, day * DAY_MS);
        assert_eq!(points.len(), day as usize);
        assert_eq!(trend["forecast"].is_object(), day >= 28);
        daily = serde_json::json!(points);
    }
    current["storageCapacity"]["sampledAtMs"] = json!(31 * DAY_MS + 300);
    current["storageCapacity"]["committedRevision"] = json!(32);
    current["storageCapacity"]["sealedSnapshotBytes"]["used"] = json!(1400);
    current["storageCapacity"]["unresolvedJournal"]["used"] = json!(4);
    let (observed, intraday) = capacity_trend(&current, &daily, 31 * DAY_MS + 300);
    assert_eq!(
        intraday["latestDailySummary"]["series"]["protocolOrAccount"],
        json!([1310, 1400, 1310, 1400])
    );
    assert_eq!(intraday["latestDailySummary"]["observations"], 2);
    assert_eq!(intraday["latestDailySummary"]["firstRevision"], 31);
    assert_eq!(intraday["latestDailySummary"]["revision"], 32);
    assert_eq!(intraday["latestDailySummary"]["series"]["unresolved"][3], 4);
    daily = json!(observed);
    let (_, stale) = capacity_trend(&current, &daily, 32 * DAY_MS);
    assert_eq!(stale["fresh"], false);
    assert!(stale["forecast"].is_null());
    let now = 31 * DAY_MS + 600;
    current["storageCapacity"]["sampledAtMs"] = json!(now);
    current["storageFormat"] = serde_json::json!("granular_publications_v2_history");
    current["storageCapacity"]["granularProtocolSealedBytes"] =
        serde_json::json!({"used": 1200, "limit": 3000});
    current["storageCapacity"]["activeGeneration"] = serde_json::json!(1);
    current["storageCapacity"]["granularPublicationLogicalBytes"] = json!(901_000);
    current["storageCapacity"]["granularReceiptsSealedBytes"] = json!(12_000);
    let (same_day, switched) = capacity_trend(&current, &daily, now);
    assert_eq!(same_day.len(), 31);
    assert_eq!(switched["consecutiveComparableDays"], 1);
    assert!(switched["forecast"].is_null());
    let series = &switched["latestDailySummary"]["series"];
    assert_eq!(
        series["publicationLogicalBytes"],
        json!([901000, 901000, 901000, 901000])
    );
    assert_eq!(series["receiptBytes"], json!([12000, 12000, 12000, 12000]));

    current["storageFormat"] = json!("granular_live_v5_inactive");
    current["storageCapacity"]
        .as_object_mut()
        .unwrap()
        .remove("sealedSnapshotBytes");
    for day in 32..=59 {
        current["storageCapacity"]["sampledAtMs"] = json!(day * DAY_MS);
        current["storageCapacity"]["committedRevision"] = json!(day + 1);
        current["storageCapacity"]["granularAdmissionBytes"] =
            json!({"used": 800_000_000 + day * 18_000, "limit": 1_000_000_000});
        let (points, trend) = capacity_trend(&current, &daily, day * DAY_MS);
        assert_eq!(trend["fresh"], true);
        assert_eq!(trend["consecutiveComparableDays"], day - 31);
        assert_eq!(trend["growth"]["admissionBytes"].is_object(), day == 59);
        if day == 59 {
            assert_eq!(trend["forecast"]["metric"], "granularAdmissionBytes");
            assert_eq!(trend["forecast"]["bytesPerDay"], 18_000.0);
            let warnings = capacity_view(&current, true, 80, 95)["warnings"].clone();
            assert!(warnings.as_array().unwrap().iter().any(|entry| {
                entry["type"] == "granularAdmissionBytes" && entry["level"] == "warning"
            }));
        }
        daily = json!(points);
    }
}
