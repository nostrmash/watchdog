//! The scheduled work: checks, delivery, transport health and Marmot upkeep.

use serde_json::Value;
use watchdog_core::clock::SystemClock;
use watchdog_core::domain::Destination;
use watchdog_core::settings::{marmot_enabled_for, Settings};
use watchdog_engine::{dispatch_transport, run_check_cycle_fenced, Dispatch, DispatchKind, Engine};
use watchdog_store::CatalogFence;
use worker::console_log;

use crate::d1_store::D1Store;
use crate::transport_health;

use super::http::WorkerHttp;
use super::locations::HintedLocations;
use super::marmot_client::{post_marmot, MarmotCall};
use super::notifier::WorkerNotifier;
use super::{now_ms, remaining_timeout};

pub(super) async fn observe_transport_health(
    store: &D1Store<'_>,
    notifier: &WorkerNotifier,
    settings: &Settings,
    get: &impl Fn(&str) -> String,
    started: i64,
) {
    let owner = uuid::Uuid::new_v4().to_string();
    let locked = store
        .acquire_lease("transport-health", &owner, started + 55_000, started)
        .await;
    if !matches!(locked, Ok(true)) {
        return;
    }
    let projects = watchdog_core::catalog::projects();
    futures_util::future::join_all(projects.into_iter().map(|project| async move {
        let subjects = transport_health::subjects(
            settings, get, &project.id, notifier.marmot_identity(&project.id).is_ok(),
        );
        let authority = if marmot_enabled_for(settings, get, &project.id) {
            notifier.marmot_evidence(&project.id).await
        } else {
            Value::Null
        };
        if transport_health::sample(store, settings, get, &project, &subjects, &authority, started).await.is_err() {
            console_log!("{}", serde_json::json!({"event": "transport_health_sample_failed", "projectId": project.id, "observedAt": started}));
        }
    })).await;
}

pub(super) async fn run_operational_cycle(
    store: &D1Store<'_>,
    notifier: &WorkerNotifier,
    locations: &HintedLocations,
    settings: &Settings,
    get: &impl Fn(&str) -> String,
    started: i64,
    catalog: CatalogFence,
) {
    let http = WorkerHttp;
    // A check with its own readiness timeout or a liveness fallback gets room
    // for both without shortening later checks.
    let health_budget_ms = crate::logic::health_budget_ms(
        watchdog_core::catalog::extra_probe_budget_ms(get, settings.timeout_ms),
    );
    let health_deadline = started + health_budget_ms;
    notifier.deadline_ms.set(health_deadline);
    let engine = Engine {
        store,
        settings,
        get,
        notifier,
        clock: &SystemClock,
    };
    if let Err(error) =
        run_check_cycle_fenced(&engine, &http, locations, started, health_deadline, catalog).await
    {
        console_log!("monitoring cycle failed: {error}");
    }
    let message_deadline = health_deadline + 5_000;
    notifier.deadline_ms.set(message_deadline);
    for (destination, critical, other) in [
        (Destination::Telegram, 2_usize, 1_usize),
        (Destination::Webhook, 2, 1),
        (Destination::SecondaryWebhook, 2, 1),
        (Destination::Email, 2, 1),
        (Destination::Nostr, 2, 1),
        (Destination::Marmot, 1, 1),
    ] {
        if message_deadline.saturating_sub(now_ms()) < 1_500 {
            break;
        }
        if let Err(error) = dispatch_transport(
            &engine,
            &Dispatch {
                destination,
                max_critical: critical,
                max_other: other,
                deadline_ms: message_deadline,
                kind: DispatchKind::Delivery,
                runtime_id: "worker",
            },
        )
        .await
        {
            console_log!("dispatch failed: {error}");
        }
    }
    let push_deadline = message_deadline + 3_000;
    notifier.deadline_ms.set(push_deadline);
    if let Err(error) = dispatch_transport(
        &engine,
        &Dispatch {
            destination: Destination::Telegram,
            max_critical: 1,
            max_other: 0,
            deadline_ms: push_deadline,
            kind: DispatchKind::Delivery,
            runtime_id: "worker",
        },
    )
    .await
    {
        console_log!("critical fallback dispatch failed: {error}");
    }
    if push_deadline.saturating_sub(now_ms()) >= 1_500 {
        if let Err(error) = dispatch_transport(
            &engine,
            &Dispatch {
                destination: Destination::Marmot,
                max_critical: 1,
                max_other: 0,
                deadline_ms: push_deadline,
                kind: DispatchKind::Push,
                runtime_id: "worker",
            },
        )
        .await
        {
            console_log!("push reconciliation failed: {error}");
        }
    }
}

pub(super) async fn drive_marmot_lifecycle(
    store: &D1Store<'_>,
    notifier: &WorkerNotifier,
    settings: &Settings,
    get: &impl Fn(&str) -> String,
    started: i64,
) {
    let (Some(namespace), Some(token)) = (&notifier.marmot, notifier.marmot_token()) else {
        return;
    };
    let deadline = started + 18_000;
    let projects = watchdog_core::catalog::projects();
    futures_util::future::join_all(projects.into_iter().map(|project| async move {
        if !marmot_enabled_for(settings, get, &project.id) {
            return;
        }
        let Ok(conversation) = notifier.conversation_config(&project.id) else {
            return;
        };
        let Ok((_, sender, recipient)) = notifier.marmot_identity(&project.id) else {
            return;
        };
        let Ok(Some(row)) = store.marmot_project(&project.id).await else {
            return;
        };
        if row.pubkey.as_deref() != Some(sender.as_str())
            || row.peer_pubkey.as_deref() != Some(recipient.as_str())
        {
            return;
        }
        let Some(url) = watchdog_core::delivery::marmot_sender_url(&project.id) else {
            return;
        };
        let owner = uuid::Uuid::new_v4().to_string();
        let now = now_ms();
        if !store
            .acquire_lease(
                &format!("marmot-sync:{}", project.id),
                &owner,
                now + settings.sync_interval_seconds * 1_000,
                now,
            )
            .await
            .unwrap_or(false)
        {
            return;
        }

        let extras = notifier
            .marmot_accounts(&project.id)
            .unwrap_or_default()
            .into_iter()
            .skip(1)
            .collect::<Vec<_>>();
        let call = |op, publish, message: Value| {
            let mut command = serde_json::json!({
                "op": op, "projectId": project.id, "senderPubkey": sender, "recipient": recipient,
                "extraRecipients": extras.clone(), "publish": publish, "conversation": conversation,
            });
            if !message.is_null() {
                command["message"] = message;
            }
            post_marmot(namespace, token, &url, command.to_string(), remaining_timeout(deadline, notifier.timeout_ms))
        };
        // A terminal D1 notification may still own DO delivery evidence.
        // Offer independently bounded expiry work every project cycle.
        let settlement_started = now_ms();
        if let MarmotCall::Response(200, value) = call("settle_due", false, Value::Null).await {
            let omitted = value["trace"]["omittedRetiredPreparationBytes"].as_u64().unwrap_or(0);
            let archived = value["retiredMwg5SourceBytes"].as_u64().unwrap_or(0);
            if omitted != 0 || archived != 0 {
                console_log!("{}", serde_json::json!({
                    "event": "marmot_retention",
                    "projectId": project.id,
                    "omittedRetiredPreparationBytes": omitted,
                    "retiredMwg5SourceBytes": archived,
                    "elapsedMs": now_ms().saturating_sub(settlement_started),
                }));
            }
        }
        let _ = call("establish", false, Value::Null).await;
        let mut synced = call("sync", false, Value::Null).await;
        if matches!(&synced, MarmotCall::Response(200, value)
            if value["projectId"].as_str() == Some(project.id.as_ref()) && value["recoveryRequired"] == true)
        {
            // The project lease covers this entire slice. There is no D1
            // replay cursor or per-batch write. The next sync rediscovers
            // committed progress after a lost response or expired lease.
            let mut skipped = std::collections::BTreeSet::new();
            let mut batches = 0;
            let mut settled = 0;
            let mut chats = 0;
            let mut reads = 0;
            let mut writes = 0;
            let mut read_bytes = 0;
            let mut written_bytes = 0;
            let mut steps = 0;
            let mut output_pages = 0;
            let mut custody = 0;
            let mut native_yields = 0;
            let mut max_native_yield_probes = 0;
            let mut output_read_bytes = 0;
            let mut output_written_bytes = 0;
            let mut state = "slice_exhausted";
            let recovery_started = now_ms();
            for _ in 0..48 {
                if deadline.saturating_sub(now_ms()) < 4_000 {
                    break;
                }
                steps += 1;
                let MarmotCall::Response(200, value) = call(
                    "recover_replay", false, serde_json::json!({"skip":skipped}),
                ).await else {
                    state = "retry";
                    break;
                };
                if value["projectId"].as_str() != Some(project.id.as_ref()) {
                    state = "retry";
                    break;
                }
                let recovery = &value["recovery"];
                match recovery["state"].as_str() {
                    Some("advanced") => {
                        let count = |key| recovery[key].as_u64().unwrap_or(0);
                        batches += count("batches");
                        settled += count("settled");
                        chats += count("chats");
                        reads += count("reads");
                        writes += count("writes");
                        read_bytes += count("readBytes");
                        written_bytes += count("writtenBytes");
                        output_pages += count("outputPages");
                        custody += count("custody");
                        if let Some(probes) = recovery["nativeYieldProbes"].as_u64() {
                            native_yields += 1;
                            max_native_yield_probes = max_native_yield_probes.max(probes);
                        }
                        output_read_bytes += count("outputReadBytes");
                        output_written_bytes += count("outputWrittenBytes");
                    }
                    Some("selector_pending") => {
                        reads += recovery["reads"].as_u64().unwrap_or(0);
                        read_bytes += recovery["readBytes"].as_u64().unwrap_or(0);
                        writes += recovery["writes"].as_u64().unwrap_or(0);
                        written_bytes += recovery["writtenBytes"].as_u64().unwrap_or(0);
                    }
                    Some("output_blocked" | "resource_refused" | "custody_blocked" | "convergence_pending") => {
                        reads += recovery["reads"].as_u64().unwrap_or(0);
                        writes += recovery["writes"].as_u64().unwrap_or(0);
                        read_bytes += recovery["readBytes"].as_u64().unwrap_or(0);
                        written_bytes += recovery["writtenBytes"].as_u64().unwrap_or(0);
                        let Some(group) = recovery["skip"].as_str() else { break; };
                        if skipped.len() >= 9 || !skipped.insert(group.to_owned()) {
                            break;
                        }
                    }
                    Some("idle" | "parked") => {
                        state = if !skipped.is_empty() { "blocked" }
                            else if recovery["state"] == "parked" { "parked" } else { "complete" };
                        break;
                    }
                    _ => {
                        state = "retry";
                        break;
                    }
                }
            }
            console_log!("{}", serde_json::json!({
                "event":"marmot_recovery_cycle","projectId":project.id,"state":state,
                "steps":steps,"batches":batches,"settledOutputs":settled,"settledChats":chats,
                "reads":reads,"writes":writes,"readBytes":read_bytes,"writtenBytes":written_bytes,
                "outputPages":output_pages,"outputReadBytes":output_read_bytes,"outputWrittenBytes":output_written_bytes,
                "custodyTransferred":custody,
                "nativeYields":native_yields,"maxNativeYieldProbes":max_native_yield_probes,
                "blockedGroups":skipped.len(),"elapsedMs":now_ms().saturating_sub(recovery_started),
            }));
            if remaining_timeout(deadline, notifier.timeout_ms) >= 1_500 {
                synced = call("sync", false, serde_json::json!({"relayOnly":true})).await;
            }
        }
        if let MarmotCall::Response(200, value) = synced {
            if value["projectId"].as_str() == Some(project.id.as_ref()) {
                if value["ok"] == true {
                    let _ = store
                        .record_marmot_sync(&project.id, &sender, &recipient, now_ms(), &owner)
                        .await;
                } else if value["recoveryRequired"] != true {
                    let reason = marmot_sync_hold(&value);
                    let _ = store
                        .record_marmot_sync_failure(
                            &project.id,
                            &sender,
                            &recipient,
                            reason,
                            now_ms(),
                            &owner,
                        )
                        .await;
                }
            }
        }
        let now = now_ms();
        if remaining_timeout(deadline, notifier.timeout_ms) >= 1_500
            && store
                .acquire_lease(
                    &format!("marmot-maintain:{}", project.id),
                    &owner,
                    now + 6 * 3_600_000,
                    now,
                )
                .await
                .unwrap_or(false)
        {
            let _ = call("maintain", true, Value::Null).await;
        }
    }))
    .await;
}

fn marmot_sync_hold(response: &serde_json::Value) -> &'static str {
    let Some(pages) = response["pages"].as_array() else {
        return "sync_ingress_failed";
    };
    for reason in [
        "timestamp_saturated",
        "custody_capacity",
        "custody_pending",
        "unowned_ingress",
        "relay_page_incomplete",
        "relay_unavailable",
        "stale_page",
    ] {
        if pages.iter().any(|page| page["hold"] == reason) {
            return reason;
        }
    }
    "sync_ingress_failed"
}
