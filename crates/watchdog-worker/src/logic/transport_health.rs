//! How one project's transports are judged from stored evidence. Nothing here
//! reads or writes: the Worker gathers the evidence and stores the result.

use serde_json::{json, Map, Value};
use watchdog_core::catalog::telegram_chat;
use watchdog_core::format::{
    capacity_reading, format_elapsed, format_minute, format_notice, NoticeMessage,
};
use watchdog_core::settings::{route_for, Settings};
use watchdog_core::transport_health::{
    Capacity, CapacityLevel, Episode, Health, Notice, Observation,
};
use watchdog_core::{Destination, ProjectDefinition, Severity};

/// The transports whose health is sampled. The webhook is not one of them:
/// its failures show in the outbox and in `/v1/status`.
const CHANNELS: [Destination; 3] = [
    Destination::Nostr,
    Destination::Marmot,
    Destination::Telegram,
];
const CAPACITY_TYPES: &[&str] = &[
    "sealedSnapshotBytes",
    "plainSnapshotBytes",
    "granularProtocolSealedBytes",
    "granularAdmissionBytes",
    "granularAuthorityBytes",
    "granularDirectoryBytes",
    "granularPreparedRecordBytes",
    "granularReceiptRecordBytes",
    "activeJournal",
    "unresolvedJournal",
    "messagesPerGroup",
    "mlsEntries",
    "snapshotsPerGroup",
    "checkpointsPerGroup",
    "historyRecordsPerBucket",
    "groups",
];
const CACHE_PREFIX: &str = "transport-health/v1/";

pub(crate) struct Subject {
    pub(crate) destination: Destination,
    pub(crate) enabled: bool,
    pub(crate) configuration_valid: bool,
}

pub(crate) fn subjects(
    settings: &Settings,
    get: &impl Fn(&str) -> String,
    project: &str,
    valid_nostr_identity: bool,
) -> Vec<Subject> {
    let token = !get("TELEGRAM_BOT_TOKEN").is_empty();
    let chat_config = get("TELEGRAM_CHAT_IDS");
    let chat = telegram_chat(&chat_config, project).is_some();
    let chat_declared = serde_json::from_str::<Value>(&chat_config)
        .is_ok_and(|config| config.get(project).is_some());
    let override_key = format!(
        "NOTIFY_{}_TELEGRAM",
        project.to_ascii_uppercase().replace('-', "_")
    );
    let telegram_intended = chat_declared || !get(&override_key).is_empty();
    CHANNELS
        .iter()
        .map(|&destination| {
            let configured_route = [Severity::Info, Severity::Warning, Severity::Critical]
                .into_iter()
                .any(|severity| allows(settings, get, project, destination, severity));
            Subject {
                destination,
                enabled: configured_route
                    && (destination != Destination::Telegram || telegram_intended),
                configuration_valid: match destination {
                    Destination::Telegram => token && chat,
                    _ => valid_nostr_identity,
                },
            }
        })
        .collect()
}

fn allows(
    settings: &Settings,
    get: &impl Fn(&str) -> String,
    project: &str,
    destination: Destination,
    severity: Severity,
) -> bool {
    let route = route_for(settings, get, project, severity);
    match destination {
        Destination::Nostr => route.nip17 && !settings.emergency_disable_nip17,
        Destination::Marmot => route.marmot && !settings.emergency_disable_marmot,
        Destination::Telegram => route.telegram && !settings.emergency_disable_telegram,
        Destination::Webhook => route.webhook && !settings.emergency_disable_webhook,
        Destination::Email => route.email && !settings.emergency_disable_email,
        Destination::SecondaryWebhook => !settings.emergency_disable_webhook,
    }
}

fn setting(get: &impl Fn(&str) -> String, name: &str, default: i64, min: i64, max: i64) -> i64 {
    get(name).parse::<i64>().unwrap_or(default).clamp(min, max)
}

pub(crate) fn cache_key(project: &str) -> String {
    format!("{CACHE_PREFIX}{project}")
}

/// The stored view of one project, marked current or stale. A project that
/// was never sampled is unverified.
pub(crate) fn view_at(mut view: Value, project: &str, now: i64) -> Value {
    if view.is_null() {
        return json!({"projectId": project, "sampleStatus": "unverified"});
    }
    let sampled = view["observedAt"].as_i64().unwrap_or_default();
    view["sampleStatus"] = json!(if now.saturating_sub(sampled) > 180_000 {
        "stale"
    } else {
        "current"
    });
    view
}

fn observed(health: Health, reason: &'static str) -> Observation {
    Observation { health, reason }
}

fn accepted(row: &Value, destination: Destination) -> bool {
    row["state"] == "relay_accepted"
        && (destination != Destination::Marmot
            || (row["message"] == "relay_accepted" && row["push"] == "relay_accepted"))
}

/// What the outbox and the Marmot authority show for one channel.
#[derive(Clone, Copy)]
struct ChannelEvidence {
    last_sync: Option<i64>,
    sync_max_age: i64,
    now: i64,
    /// Consecutive unsuccessful operations, newest first.
    failures: usize,
    threshold: usize,
    /// When the last delivery was confirmed.
    confirmed: Option<i64>,
    /// Age of the oldest pending operation.
    oldest_pending: Option<i64>,
    pending_after: i64,
}

fn classify_channel(
    subject: &Subject,
    authority: &Value,
    evidence: &ChannelEvidence,
) -> Observation {
    let ChannelEvidence {
        last_sync,
        sync_max_age,
        now,
        failures,
        threshold,
        confirmed,
        oldest_pending,
        pending_after,
    } = *evidence;
    if !subject.enabled {
        return observed(Health::Disabled, "route_disabled");
    }
    if !subject.configuration_valid {
        return observed(
            Health::ConfigurationError,
            "transport_identity_or_destination_missing",
        );
    }
    if subject.destination == Destination::Marmot {
        match authority["binding"].as_str() {
            Some("authenticated") => {}
            Some(
                "identity_mismatch" | "identity_invalid" | "configuration_invalid" | "unauthorized",
            ) => return observed(Health::ConfigurationError, "authority_configuration"),
            _ => return observed(Health::Unavailable, "authority_unavailable"),
        }
        if authority["storageIntegrity"] != true {
            return observed(Health::Unavailable, "storage_integrity_unverified");
        }
        if authority["conversationReady"] != true {
            return observed(Health::Degraded, "conversation_incomplete");
        }
        if authority["recipientTokenReady"] != true {
            return observed(Health::Degraded, "recipient_token_unavailable");
        }
        if last_sync.is_some_and(|last_sync| now.saturating_sub(last_sync) > sync_max_age) {
            return observed(Health::Degraded, "synchronization_stale");
        }
    }
    if failures >= threshold {
        return observed(Health::Degraded, "consecutive_unsuccessful_operations");
    }
    if oldest_pending.is_some_and(|age| age >= pending_after) {
        return observed(Health::Degraded, "reconciliation_backlog");
    }
    if confirmed.is_some()
        && failures == 0
        && (subject.destination != Destination::Marmot || last_sync.is_some())
    {
        observed(Health::Healthy, "authoritative_delivery")
    } else {
        observed(Health::Unverified, "delivery_unverified")
    }
}

/// One dedupe key per bound delivery. NIP-17 fans out. An unbound key is not
/// queued: delivery would reject it as `recipient_unbound` or would have to
/// guess a later recipient.
fn bound_notice_keys(
    settings: &Settings,
    get: &impl Fn(&str) -> String,
    project: &str,
    destination: Destination,
    base: &str,
) -> Result<Vec<String>, &'static str> {
    Ok(
        watchdog_engine::notification_suffixes(settings, get, project, destination)?
            .into_iter()
            .map(|suffix| format!("{base}:{suffix}"))
            .collect(),
    )
}

fn display(destination: Destination) -> &'static str {
    match destination {
        Destination::Nostr => "NIP-17",
        Destination::Marmot => "Marmot",
        Destination::Telegram => "Telegram",
        Destination::Webhook => "Webhook",
        Destination::Email => "Email",
        Destination::SecondaryWebhook => "Secondary webhook",
    }
}

fn candidates(
    channels: &Map<String, Value>,
    settings: &Settings,
    get: &impl Fn(&str) -> String,
    project: &str,
    excluded: Option<Destination>,
    severity: Severity,
) -> Vec<Destination> {
    CHANNELS
        .into_iter()
        .filter(|&destination| {
            Some(destination) != excluded
                && channels[destination.as_str()]["health"] == "healthy"
                && allows(settings, get, project, destination, severity)
        })
        .collect()
}

fn fallback(
    channels: &Map<String, Value>,
    settings: &Settings,
    get: &impl Fn(&str) -> String,
    project: &str,
    excluded: Option<Destination>,
    severity: Severity,
) -> Option<Destination> {
    candidates(channels, settings, get, project, excluded, severity)
        .into_iter()
        .next()
}

fn capacity_envelope(format: &str) -> &'static str {
    match format {
        "granular_live_v5_inactive" => "granularAdmissionBytes",
        format if format.starts_with("granular_publications") => "granularProtocolSealedBytes",
        _ => "sealedSnapshotBytes",
    }
}

fn capacity_view(authority: &Value, enabled: bool, warning: u64, critical: u64) -> Value {
    let readings = &authority["storageCapacity"];
    let warnings: Vec<_> = CAPACITY_TYPES
        .iter()
        .filter_map(|&name| {
            let reading: Capacity = serde_json::from_value(readings[name].clone()).ok()?;
            let level = reading.level(warning, critical)?;
            Some(json!({
                "type": name, "used": reading.used, "limit": reading.limit,
                "percentage": reading.used as f64 * 100.0 / reading.limit as f64, "level": level,
            }))
        })
        .collect();
    let granular_limit_missing = authority["storageFormat"]
        .as_str()
        .map(capacity_envelope)
        .filter(|&metric| metric != "sealedSnapshotBytes")
        .is_some_and(|metric| readings[metric]["limit"].as_u64().unwrap_or(0) == 0);
    let status = if !enabled {
        Health::Disabled
    } else if readings.is_null() || granular_limit_missing {
        Health::Unverified
    } else if warnings.is_empty() {
        Health::Healthy
    } else {
        Health::Degraded
    };
    let mut readings = readings.clone();
    if let Some(fields) = readings.as_object_mut() {
        fields.remove("warnings");
    }
    json!({
        "health": status, "readings": readings, "warnings": warnings,
        "storageFormat": authority["storageFormat"],
        "integrityScope": authority["storageIntegrityScope"],
        "warningThresholdPercent": warning, "criticalThresholdPercent": critical,
    })
}

const DAY_MS: i64 = 86_400_000;
const CAPACITY_RETENTION_DAYS: i64 = 90;
const CAPACITY_FORECAST_DAYS: usize = 28;

/// Keep one bounded summary per UTC day in the existing health projection.
fn capacity_trend(authority: &Value, previous: &Value, now: i64) -> (Vec<Value>, Value) {
    let metric = &authority["storageCapacity"];
    let format = authority["storageFormat"]
        .as_str()
        .unwrap_or("legacy_monolithic");
    let primary = capacity_envelope(format);
    let envelope = &metric[primary];
    let day = now.div_euclid(DAY_MS);
    let mut days: Vec<_> = previous
        .as_array()
        .into_iter()
        .flatten()
        .filter(|value| {
            value["day"]
                .as_i64()
                .is_some_and(|date| (day - CAPACITY_RETENTION_DAYS + 1..=day).contains(&date))
        })
        .rev()
        .take(CAPACITY_RETENTION_DAYS as usize)
        .cloned()
        .collect();
    days.reverse();
    let sampled_ms = metric["sampledAtMs"].as_i64();
    let fresh = authority["binding"] == "authenticated"
        && authority["storageIntegrity"] == true
        && sampled_ms.is_some_and(|sample| {
            sample.abs_diff(now) <= 180_000 && sample.div_euclid(DAY_MS) == day
        })
        && metric["committedRevision"].is_u64()
        && envelope["used"].is_u64()
        && envelope["limit"].as_u64().is_some_and(|limit| limit > 0);
    let history = metric["authenticatedHistory"]["factSealedBytes"]
        .as_u64()
        .zip(metric["authenticatedHistory"]["pageSealedBytes"].as_u64())
        .map(|(facts, pages)| facts.saturating_add(pages));
    let samples = [
        ("protocolOrAccount", envelope["used"].as_u64()),
        (
            "sqliteDatabaseBytes",
            metric["sqliteDatabaseBytes"].as_u64(),
        ),
        (
            "preparedBytes",
            metric["granularPreparedSealedBytes"].as_u64(),
        ),
        (
            "receiptBytes",
            metric["granularReceiptsSealedBytes"].as_u64(),
        ),
        (
            "publicationLogicalBytes",
            metric["granularPublicationLogicalBytes"].as_u64(),
        ),
        ("historyBytes", history),
        ("retiredOperations", metric["retiredOperations"].as_u64()),
        (
            "admissionBytes",
            metric["granularAdmissionBytes"]["used"].as_u64(),
        ),
        ("reserveBytes", metric["settlementReserveBytes"].as_u64()),
        ("unresolved", metric["unresolvedJournal"]["used"].as_u64()),
        (
            "unresolvedBytes",
            metric["publicationDebt"]["unresolvedBytes"].as_u64(),
        ),
        (
            "oldestUnresolvedAgeMs",
            metric["publicationDebt"]["oldestUnresolvedAgeMs"].as_u64(),
        ),
        (
            "welcomeBytes",
            metric["publicationDebt"]["welcomeOperationBytes"].as_u64(),
        ),
        (
            "migrationStagingBytes",
            metric["migrationStagingBytes"].as_u64(),
        ),
    ];
    let same_series = |point: &Value| {
        point["format"] == format
            && point["generation"] == metric["activeGeneration"]
            && point["protocolOrAccount"]["limit"] == envelope["limit"]
            && point["admissionLimit"] == metric["granularAdmissionBytes"]["limit"]
    };
    if let Some(sample) = sampled_ms.filter(|_| fresh) {
        let reading = json!({
            "day":day,"format":format,"generation":metric["activeGeneration"],
            "revision":metric["committedRevision"],"protocolOrAccount":envelope,
            "admissionLimit":metric["granularAdmissionBytes"]["limit"],
            "firstRevision":metric["committedRevision"],"firstSampledAtMs":sample,
            "observations":0,"series":{},
        });
        if days.last().is_some_and(|last| last["day"] == day) {
            let last = days.last_mut().expect("daily sample");
            if !same_series(last) {
                *last = reading;
            }
        } else {
            days.push(reading);
        }
        let last = days.last_mut().expect("daily sample");
        if last["lastSampledAtMs"]
            .as_i64()
            .is_none_or(|prior| sample > prior)
            && last["revision"].as_u64() <= metric["committedRevision"].as_u64()
        {
            for (name, value) in samples {
                if let Some(value) = value {
                    let range = &mut last["series"][name];
                    let first = range[0].as_u64().unwrap_or(value);
                    let low = range[2].as_u64().unwrap_or(value).min(value);
                    let high = range[3].as_u64().unwrap_or(value).max(value);
                    *range = json!([first, value, low, high]);
                }
            }
            last["lastSampledAtMs"] = json!(sample);
            last["revision"] = metric["committedRevision"].clone();
            last["protocolOrAccount"] = envelope.clone();
            last["observations"] =
                json!(last["observations"].as_u64().unwrap_or(0).saturating_add(1));
        }
    }

    let comparable: Vec<_> = if fresh {
        days.iter()
            .rev()
            .enumerate()
            .take_while(|(offset, point)| {
                point["day"] == day - *offset as i64 && same_series(point)
            })
            .map(|(_, point)| point)
            .collect()
    } else {
        Vec::new()
    };
    let mut growth = Map::new();
    for (name, current) in samples {
        if matches!(
            name,
            "unresolved" | "retiredOperations" | "oldestUnresolvedAgeMs"
        ) {
            continue;
        }
        let values: Vec<_> = comparable
            .iter()
            .map(|point| {
                point["series"][name][1].as_u64().or_else(|| {
                    (name == "protocolOrAccount")
                        .then(|| point["protocolOrAccount"]["used"].as_u64())
                        .flatten()
                })
            })
            .map_while(|value| value)
            .collect();
        if let (Some(current), Some(bytes_per_day)) = (current, capacity_daily_slope(&values)) {
            let limit = match name {
                "protocolOrAccount" => envelope["limit"].as_u64(),
                "admissionBytes" => metric["granularAdmissionBytes"]["limit"].as_u64(),
                _ => None,
            };
            growth.insert(name.into(), json!({
                "metric": if name == "protocolOrAccount" { primary } else { name },
                "bytesPerDay":bytes_per_day,"comparableDays":values.len(),
                "estimatedDaysToLimit":limit.map(|limit| limit.saturating_sub(current) as f64 / bytes_per_day),
                "method":"seven_day_endpoint_medians",
            }));
        }
    }
    let summary = json!({
        "observationDays":days.len(),"consecutiveComparableDays":comparable.len(),
        "fresh":fresh,"latestDay":days.last().map(|last| &last["day"]),
        "latestDailySummary":days.last(), "forecast":growth.get("protocolOrAccount"), "growth":growth,
    });
    (days, summary)
}

fn capacity_daily_slope(samples: &[u64]) -> Option<f64> {
    if samples.len() < CAPACITY_FORECAST_DAYS {
        return None;
    }
    let median = |slice: &[u64]| {
        let mut values = slice.to_vec();
        values.sort_unstable();
        values[3]
    };
    let latest = median(&samples[..7]);
    let earliest = median(&samples[samples.len() - 7..]);
    let growth = latest.checked_sub(earliest)?;
    (growth > 0).then(|| growth as f64 / (samples.len() - 7) as f64)
}

/// The identity and readiness the authenticated Marmot authority actually
/// returned. A missing field stays null. A conversation id is not membership.
fn authority_contract(authority: &Value, last_sync: Option<i64>) -> Value {
    let mut stored = Map::new();
    for key in [
        "binding",
        "projectId",
        "senderPubkey",
        "recipientPubkey",
        "conversationId",
        "canonicalMembership",
        "accountInitialized",
        "conversationReady",
        "recipientTokenReady",
        "storageIntegrity",
        "failure",
    ] {
        stored.insert(
            key.to_owned(),
            authority.get(key).cloned().unwrap_or(Value::Null),
        );
    }
    for key in ["storageIntegrityScope", "storageFormat"] {
        if let Some(value) = authority.get(key).filter(|value| !value.is_null()) {
            stored.insert(key.to_owned(), value.clone());
        }
    }
    stored.insert(
        "lastSuccessfulSynchronizationAt".to_owned(),
        match last_sync {
            Some(at) => json!(at),
            None => Value::Null,
        },
    );
    Value::Object(stored)
}

/// What the Worker read for one project before judging it.
#[derive(Clone, Copy)]
pub(crate) struct Evidence<'a> {
    /// Recent outbox rows, pending counts and unsent notices.
    pub(crate) observations: &'a Value,
    /// What the previous sample stored: its view and its episodes.
    pub(crate) previous: &'a Value,
    /// The project's last successful Marmot synchronization.
    pub(crate) last_sync: Option<i64>,
    /// The Marmot authority's readiness answer, or null when Marmot is off.
    pub(crate) authority: &'a Value,
    pub(crate) now: i64,
}

/// The record to store for one sample and the notices to queue with it.
pub(crate) struct Assessment {
    pub(crate) payload: Value,
    pub(crate) notices: Vec<Value>,
}

/// How many consecutive unsuccessful operations make a transport degraded.
pub(crate) fn failure_threshold(get: &impl Fn(&str) -> String) -> i64 {
    setting(get, "TRANSPORT_HEALTH_FAILURE_THRESHOLD", 3, 1, 10)
}

/// Judges every transport and the Marmot storage capacity of one project.
/// `next_id` names each notice that is queued.
pub(crate) fn assess(
    settings: &Settings,
    get: &impl Fn(&str) -> String,
    project: &ProjectDefinition,
    subjects: &[Subject],
    evidence: &Evidence<'_>,
    mut next_id: impl FnMut() -> String,
) -> Assessment {
    let Evidence {
        observations,
        previous,
        last_sync,
        authority,
        now,
    } = *evidence;
    let threshold = failure_threshold(get);
    let pending_after = settings.transport_health_pending_seconds * 1_000;
    let warning = setting(get, "MARMOT_CAPACITY_WARNING_PERCENT", 80, 50, 95) as u64;
    let critical = setting(
        get,
        "MARMOT_CAPACITY_CRITICAL_PERCENT",
        95,
        warning as i64 + 1,
        100,
    ) as u64;
    let mut channels = Map::new();
    for subject in subjects {
        let key = subject.destination.as_str();
        let rows: Vec<_> = observations["recent"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| row["destination"] == key)
            .collect();
        let prior = &previous["view"]["transports"][key];
        let evidence = |row_key: &str, prior_key: &str| {
            rows.first()
                .and_then(|row| row[row_key].as_i64())
                .into_iter()
                .chain(prior[prior_key].as_i64())
                .max()
        };
        let confirmed = evidence("lastConfirmed", "lastConfirmedAt");
        let oldest_pending = observations["pending"][key]["oldest"]
            .as_i64()
            .map(|start| now.saturating_sub(start).max(0));
        // Accepted outbox records expire before dead letters. Compare the
        // surviving rows with the cached receipt, including during quiet periods.
        let failures = rows
            .iter()
            .take_while(|row| {
                !accepted(row, subject.destination)
                    && confirmed.is_none_or(|last| {
                        row["observedAt"].as_i64().is_some_and(|time| time > last)
                    })
            })
            .count();
        let reading = classify_channel(
            subject,
            authority,
            &ChannelEvidence {
                last_sync,
                sync_max_age: settings.sync_interval_seconds * 3_000,
                now,
                failures,
                threshold: threshold as usize,
                confirmed,
                oldest_pending,
                pending_after,
            },
        );
        channels.insert(
            key.to_owned(),
            json!({
                "health": reading.health, "reason": reading.reason, "lastConfirmedAt": confirmed,
                "lastAcceptedMessageAt": evidence("lastMessage", "lastAcceptedMessageAt"),
                "lastAcceptedPushAt": evidence("lastPush", "lastAcceptedPushAt"),
                "consecutiveUnsuccessfulOperations": failures,
                "pendingCount": observations["pending"][key]["count"].as_i64().unwrap_or(0),
                "oldestPendingAgeMs": oldest_pending,
            }),
        );
    }
    channels.get_mut("marmot").expect("known transport")["authority"] =
        authority_contract(authority, last_sync);
    let marmot_enabled = subjects
        .iter()
        .any(|subject| subject.destination == Destination::Marmot && subject.enabled);
    let mut capacity = capacity_view(authority, marmot_enabled, warning, critical);
    let mut episodes = Map::new();
    let mut notices = Vec::new();
    let pending_notices = observations["notices"].as_array();
    for (key, excluded) in [
        ("nostr", Some(Destination::Nostr)),
        ("marmot", Some(Destination::Marmot)),
        ("telegram", Some(Destination::Telegram)),
        ("capacity", Some(Destination::Marmot)),
    ] {
        let monitor = format!("transport-health-{key}");
        let reading = if key == "capacity" {
            &capacity
        } else {
            &channels[key]
        };
        let health: Health = serde_json::from_value(reading["health"].clone()).unwrap_or_default();
        let mut episode: Episode =
            serde_json::from_value(previous["episodes"][key].clone()).unwrap_or_default();
        let critical_capacity = reading["warnings"].as_array().is_some_and(|warnings| {
            warnings
                .iter()
                .any(|warning| warning["level"] == json!(CapacityLevel::Critical))
        });
        let notice = if key == "capacity" {
            episode.observe_capacity(health, critical_capacity, now, threshold as u32)
        } else {
            episode.observe(health, now, threshold as u32)
        };
        let severity =
            if key == "capacity" && !critical_capacity && notice != Some(Notice::Recovered) {
                Severity::Warning
            } else {
                Severity::Critical
            };
        let preferred = fallback(&channels, settings, get, &project.id, excluded, severity);
        let mut committed = None;
        let mut bind_error = None;
        let mut rejected = Vec::new();
        let mut attempted = false;
        if let Some(notice) = notice {
            if settings.enabled
                && settings.alerts_enabled
                && !pending_notices.is_some_and(|ids| ids.iter().any(|id| id == &monitor))
            {
                attempted = true;
                let phase = match notice {
                    Notice::Critical => "critical",
                    Notice::Recovered => "recovery",
                    Notice::Degraded => "open",
                };
                let label = match notice {
                    Notice::Degraded if key == "capacity" => "⚠️ Storage warning",
                    Notice::Degraded => "🔴 Delivery failing",
                    Notice::Critical => "🔴 Storage critical",
                    Notice::Recovered => "✅ Recovered",
                };
                let subject = if key == "capacity" {
                    "Marmot storage"
                } else {
                    display(excluded.unwrap())
                };
                let base = format!(
                    "transport-health:{}:{key}:{}:{phase}",
                    project.id,
                    episode.started_at.unwrap_or(now)
                );
                // Health is not dispatch. A route that cannot bind or seal is
                // skipped, and the next eligible healthy route is tried. A
                // route that does enqueue is the only one used for this sample.
                for destination in
                    candidates(&channels, settings, get, &project.id, excluded, severity)
                {
                    let keys =
                        match bound_notice_keys(settings, get, &project.id, destination, &base) {
                            Ok(keys) => keys,
                            Err(error) => {
                                rejected.push(
                                    json!({"destination": destination.as_str(), "error": error}),
                                );
                                bind_error = Some(error);
                                continue;
                            }
                        };
                    let mut sealed = Vec::new();
                    let mut failed = None;
                    for dedupe_key in keys {
                        let id = next_id();
                        let text = transport_notice(&TransportNotice {
                            notice,
                            capacity_subject: key == "capacity",
                            label,
                            subject,
                            project: &project.display_name,
                            now,
                            alert_id: &id,
                            via: display(destination),
                            reading,
                            capacity: &capacity,
                            episode: &episode,
                        });
                        let mut notice_json = json!({
                            "id": id,
                            "monitorId": monitor, "projectId": project.id,
                            "dedupeKey": dedupe_key,
                            "destination": destination.as_str(), "severity": severity.as_str(),
                            "text": text,
                        });
                        if destination == Destination::Nostr {
                            let draft = watchdog_core::domain::AlertDraft {
                                id: id.clone(),
                                alert_class: watchdog_core::domain::AlertClass::TransportHealth,
                                incident_id: None,
                                monitor_id: monitor.clone(),
                                project_id: project.id.to_string(),
                                dedupe_key: dedupe_key.clone(),
                                destination,
                                severity,
                                text: notice_json["text"].as_str().unwrap_or("").to_string(),
                                envelope_json: None,
                                bind_error: None,
                            };
                            match watchdog_engine::seal_queued_envelope(get, &draft, now) {
                                Ok(json) => notice_json["envelope"] = json!(json),
                                Err(error) => {
                                    failed = Some(error);
                                    sealed.clear();
                                    break;
                                }
                            }
                        }
                        sealed.push(notice_json);
                    }
                    if let Some(error) = failed {
                        rejected.push(json!({"destination": destination.as_str(), "error": error}));
                        bind_error = Some(error);
                        continue;
                    }
                    notices.extend(sealed);
                    // One episode covers every recipient of this sample.
                    // A bind error leaves it unnotified so a later valid
                    // recipient list can still send, without queueing an
                    // unbound row on each sample.
                    episode.record_notice(notice);
                    committed = Some(destination);
                    bind_error = None;
                    break;
                }
            }
        }
        let reading = if key == "capacity" {
            &mut capacity
        } else {
            channels.get_mut(key).expect("known transport")
        };
        let shown = if attempted { committed } else { preferred };
        reading["independentChannel"] = json!(shown.map(display));
        reading["notificationBind"] = match bind_error {
            Some(error) => json!(error),
            None => Value::Null,
        };
        if !rejected.is_empty() {
            reading["rejectedRoutes"] = json!(rejected);
        }
        reading["noIndependentHealthyChannel"] = json!(health.is_failure() && preferred.is_none());
        reading["incidentOpen"] = json!(
            episode.opened || (health.is_failure() && episode.failing_samples >= threshold as u32)
        );
        episodes.insert(key.to_owned(), json!(episode));
    }
    let (daily, trend) = capacity_trend(authority, &previous["capacityDaily"], now);
    capacity["trend"] = trend;
    let payload = json!({
        "capacityDaily": daily,
        "view": {"projectId": project.id, "observedAt": now, "transports": channels, "capacity": capacity},
        "episodes": episodes,
    });
    Assessment { payload, notices }
}

/// One transport-health notification before it is rendered.
#[derive(Clone, Copy)]
struct TransportNotice<'a> {
    notice: Notice,
    /// The subject is the project's paging capacity, not one transport.
    capacity_subject: bool,
    label: &'a str,
    subject: &'a str,
    project: &'a str,
    now: i64,
    alert_id: &'a str,
    /// The transport that carries this notification.
    via: &'a str,
    reading: &'a Value,
    capacity: &'a Value,
    episode: &'a Episode,
}

fn transport_notice(message: &TransportNotice<'_>) -> String {
    let TransportNotice {
        notice,
        capacity_subject,
        label,
        subject,
        project,
        now,
        alert_id,
        via,
        reading,
        capacity,
        episode,
    } = *message;
    let sent_via = format!("Sent via {via}.");
    let (reason, facts, action) = if notice == Notice::Recovered {
        let mut facts = vec![match episode.healthy_samples {
            1 => "1 healthy check.".to_string(),
            count => format!("{count} consecutive healthy checks."),
        }];
        if let Some(started) = episode.started_at.filter(|started| *started <= now) {
            facts.push(format!("Open for {}.", format_elapsed(started, now)));
        }
        facts.push(sent_via);
        let reason = if capacity_subject {
            "Storage checks passed."
        } else {
            "Transport checks passed."
        };
        (reason.to_string(), facts, None)
    } else if capacity_subject {
        let reason = if notice == Notice::Critical {
            "Marmot storage is above the critical threshold."
        } else {
            "Marmot storage is above the warning threshold."
        };
        let mut facts = capacity_facts(capacity);
        facts.push(sent_via);
        (
            reason.to_string(),
            facts,
            Some("Check pending operation reconciliation and follow the storage capacity runbook."),
        )
    } else {
        let reason = match reading["reason"].as_str() {
            Some("consecutive_unsuccessful_operations") => format!(
                "{} consecutive unsuccessful or uncertain deliveries.",
                reading["consecutiveUnsuccessfulOperations"]
                    .as_u64()
                    .unwrap_or_default()
            ),
            Some("reconciliation_backlog") => {
                "A pending operation exceeded the age threshold.".into()
            }
            Some("recipient_token_unavailable") => {
                "The recipient has no active notification token.".into()
            }
            Some("conversation_incomplete") => {
                "The authorized conversation is awaiting readiness.".into()
            }
            Some("storage_integrity_unverified") => {
                "The authority could not verify storage integrity.".into()
            }
            Some("authority_unavailable") => {
                "The authority did not return authenticated readiness.".into()
            }
            Some("synchronization_stale") => "The last successful synchronization is stale.".into(),
            _ => "The transport configuration requires attention.".into(),
        };
        let confirmed = reading["lastConfirmedAt"]
            .as_i64()
            .map(|at| format!("Last confirmed delivery was {}.", format_minute(at)))
            .unwrap_or_else(|| "No confirmed delivery yet.".into());
        (
            reason,
            vec![confirmed, sent_via],
            Some("Check transport diagnostics for this project."),
        )
    };
    format_notice(&NoticeMessage {
        label,
        subject,
        project,
        occurred_at: now,
        reason: &reason,
        facts: &facts,
        action,
        link_label: None,
        link: None,
        alert_id,
    })
}

fn capacity_facts(capacity: &Value) -> Vec<String> {
    capacity["warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|warning| {
            Some(capacity_reading(
                warning["type"].as_str()?,
                warning["used"].as_u64()?,
                warning["limit"].as_u64()?,
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests;
