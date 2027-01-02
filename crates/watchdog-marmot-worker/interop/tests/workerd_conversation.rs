//! Two-member Marmot conversation against the actual Worker bundle in workerd.
//!
//! Run after `worker-build` has written `worker/build/worker/shim.mjs`:
//!
//! ```text
//! cargo test -p marmot-worker-interop --test workerd_conversation -- --ignored --nocapture
//! ```

use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

use std::fs::{self, File};
use std::io::Write;
use std::net::TcpStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine as _;
use cgka_traits::transport::TransportEnvelope;
use cgka_traits::{KeyPackageSource, MessageId, TransportMessage};
use marmot_worker_interop::OfficialRecipient;
use marmot_worker_runtime::push::{self, Platform, TokenRecord};
use nostr::event::FinalizeEvent;
use nostr::key::{Keys, SecretKey};
use nostr::nips::nip59::UnwrappedGift;
use nostr::prelude::{EventBuilder, Kind, Tag, Timestamp, ToBech32};
use serde_json::{json, Value};
use sha2::Digest;
use storage_sqlite::ChatConversationKind;

const SENDER: &str = "workerdtest";
const TOKEN: &str = "local-test-token";
static STANDALONE_PORT: AtomicU16 = AtomicU16::new(0);
static STANDALONE_FIXTURE: Mutex<()> = Mutex::new(());

#[tokio::test]
#[ignore = "starts wrangler and the loopback relay; requires the built worker bundle"]
async fn cloudflare_sender_talks_to_official_mdk_across_a_workerd_restart() {
    let _standalone = choose_standalone_port();
    let worker_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    let shim = worker_dir.join("build/worker/shim.mjs");
    assert!(
        shim.is_file(),
        "worker bundle is missing at {}",
        shim.display()
    );
    let wasm_bytes = fs::metadata(worker_dir.join("build/index_bg.wasm"))
        .expect("wasm")
        .len();
    write_dev_vars(&worker_dir);

    let mut relay = start_relay(&worker_dir);
    let relay_url = relay.url.clone();
    let persist = worker_dir.join(".wrangler/workerd-conversation");
    let _ = fs::remove_dir_all(&persist);
    fs::create_dir_all(&persist).expect("persist dir");

    let occupied = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let occupied_port = occupied.local_addr().unwrap().port();
    STANDALONE_PORT.store(occupied_port, Ordering::SeqCst);
    let mut workerd = start_workerd(&worker_dir, &persist);
    assert_ne!(standalone_port(), occupied_port);
    drop(occupied);
    let mut workerd_guard = KillProcess(workerd.id());
    let relay_guard = KillProcess(relay.child.id());
    let native = OfficialRecipient::generate().expect("official recipient");
    let recipient = native.public_key_hex();

    let denied = post_raw(standalone_port(), SENDER, b"{\"op\":\"status\"}", false);
    assert_eq!(denied.0, 401, "{}", denied.1);
    let huge = vec![b' '; 300 * 1024];
    let mut limited = Command::new("curl")
        .args([
            "-sS",
            "-o",
            "/dev/null",
            "-w",
            "%{http_code}",
            "--max-time",
            "30",
            "-X",
            "POST",
            &endpoint(),
            "-H",
            &format!("authorization: Bearer {TOKEN}"),
            "-H",
            "content-type: application/json",
            "--data-binary",
            "@-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("curl");
    {
        let mut stdin = limited.stdin.take().unwrap();
        stdin.write_all(&huge).unwrap();
    }
    let limited = limited.wait_with_output().unwrap();
    assert_eq!(String::from_utf8_lossy(&limited.stdout).trim(), "413");

    let onboard = post(json!({
        "op": "onboard",
        "generateTestIdentity": true,
        "projectId": SENDER,
        "operationId": "onboarding-operation-id",
        "replace": false,
        "recipient": recipient,
        "relays": [relay_url]
    }));
    assert_eq!(onboard["ok"], true, "{onboard}");
    assert_eq!(onboard["reused"], false);
    assert_eq!(onboard["messagePhase"], "not_submitted");
    let pubkey = onboard["pubkey"].as_str().unwrap().to_owned();
    assert_eq!(pubkey.len(), 64);

    let again = post(json!({
        "op": "onboard",
        "generateTestIdentity": true,
        "projectId": SENDER,
        "operationId": "onboarding-operation-id",
        "replace": false,
        "recipient": recipient
    }));
    assert_eq!(again["reused"], true, "{again}");
    let wrong_recipient = "ab".repeat(32);
    let mismatch = post_status(json!({
        "op": "onboard",
        "generateTestIdentity": true,
        "projectId": SENDER,
        "operationId": "onboarding-operation-id",
        "replace": false,
        "recipient": wrong_recipient
    }));
    assert_eq!(mismatch.0, 400, "{}", mismatch.1);

    let package = post(json!({"op": "key_package", "operationId": "kp-1"}));
    assert!(
        package["bytesHex"].as_str().unwrap().len() > 64,
        "{package}"
    );
    assert_eq!(package["event"]["kind"], 30443, "{package}");
    assert_eq!(package["pubkey"], pubkey);
    let published_package = post(json!({
        "op": "key_package",
        "operationId": "kp-2",
        "publish": true,
        "relays": [relay_url]
    }));
    assert_eq!(published_package["event"]["kind"], 30443);
    let stats = relay_stats(&relay.http);
    assert!(
        stats["counts"]["30443"].as_u64().unwrap_or(0) >= 1,
        "{stats}"
    );

    let cas = post(json!({"op": "cas_self_test"}));
    assert_eq!(cas["firstRows"], 1, "{cas}");
    assert_eq!(cas["secondRows"], 0, "{cas}");
    assert_eq!(cas["winner"], true, "{cas}");
    assert_eq!(cas["loserWon"], false, "{cas}");
    let stale = post(json!({"op": "stale_write"}));
    assert_eq!(stale["accepted"], false, "{stale}");
    assert!(stale["ciphertext"].is_null());

    let mut member = native
        .fresh_key_package()
        .await
        .expect("recipient key package");
    member.source = Some(KeyPackageSource {
        event_id: MessageId::new(vec![0x44; 32]),
    });
    let created = post(json!({
        "op": "create_group",
        "operationId": "create-1",
        "name": "watchdog",
        "relays": [relay_url],
        "members": [{
            "bytesHex": hex::encode(&member.bytes),
            "protocolProfile": "current",
            "eventIdHex": "44".repeat(32)
        }]
    }));
    assert_eq!(created["messagePhase"], "accepted_pending", "{created}");
    assert_eq!(created["settled"], false);
    let group_hex = created["groupIdHex"].as_str().unwrap().to_owned();
    let welcome: TransportMessage =
        serde_json::from_value(created["welcomes"][0].clone()).expect("welcome");
    native.join_welcome(welcome).await.expect("process welcome");

    let placeholder = post_status(json!({
        "op": "create_group",
        "operationId": "create-bad",
        "relays": ["wss://relay.example"],
        "members": []
    }));
    assert_eq!(placeholder.0, 400, "{}", placeholder.1);
    assert!(placeholder.1.contains("placeholder") || placeholder.1.contains("relay"));

    let started = Instant::now();
    let first = post(json!({
        "op": "send",
        "operationId": "alert-1",
        "groupIdHex": group_hex,
        "text": "relay down"
    }));
    let send_ms = started.elapsed().as_millis();
    assert_eq!(first["messagePhase"], "accepted_pending", "{first}");
    assert_eq!(first["pushPhase"], "not_attempted");
    assert_eq!(first["evidence"], "prepared_message");
    assert!(first["reconcileAfterMs"].as_u64().unwrap() > 0);
    let first_message: TransportMessage =
        serde_json::from_value(first["message"].clone()).expect("first message");
    assert_eq!(
        native.ingest(first_message).await.expect("decrypt first"),
        vec!["relay down".to_owned()]
    );
    let wrong_group = post_status(json!({
        "op": "send",
        "operationId": "alert-1",
        "groupIdHex": "99".repeat(16),
        "text": "relay down"
    }));
    assert_eq!(wrong_group.0, 400, "{}", wrong_group.1);

    let server_secret = SecretKey::from_slice(&[7u8; 32]).expect("server secret");
    let server_keys = Keys::new(server_secret.clone());
    let server_hex = hex::encode(server_keys.public_key().to_bytes());
    let device_token = b"fcm-device-token".to_vec();
    let encrypted =
        push::encrypt_token(Platform::Fcm, &device_token, &server_hex).expect("encrypt token");
    let too_early = post_status(json!({
        "op": "stage_push",
        "operationId": "alert-1",
        "serverPubkeyHex": server_hex,
        "encryptedTokenHex": hex::encode(&encrypted)
    }));
    assert_eq!(too_early.0, 400, "{}", too_early.1);
    assert!(too_early.1.contains("accepted"), "{}", too_early.1);
    let published_message = post(json!({
        "op": "send",
        "operationId": "alert-1",
        "groupIdHex": group_hex,
        "text": "relay down",
        "publish": true,
        "relays": [relay_url]
    }));
    assert_eq!(
        published_message["messagePhase"], "relay_accepted",
        "{published_message}"
    );
    assert_eq!(published_message["messageEventId"], first["messageEventId"]);
    assert_eq!(
        published_message["messageAttempts"].as_u64().unwrap(),
        1,
        "{published_message}"
    );
    let staged = post(json!({
        "op": "stage_push",
        "operationId": "alert-1",
        "serverPubkeyHex": server_hex,
        "encryptedTokenHex": hex::encode(&encrypted)
    }));
    assert_eq!(staged["messagePhase"], "relay_accepted", "{staged}");
    assert_eq!(staged["pushPhase"], "prepared");
    assert_eq!(staged["messageEventId"], first["messageEventId"]);
    let opened = push::unwrap_notification(
        &server_keys,
        &serde_json::to_vec(&staged["trigger"]).unwrap(),
    )
    .expect("independent server unwrap");
    let raw = base64::engine::general_purpose::STANDARD
        .decode(opened)
        .expect("token blob");
    assert!(raw
        .windows(encrypted.len())
        .any(|window| window == encrypted));
    let restaged = post(json!({
        "op": "stage_push",
        "operationId": "alert-1",
        "serverPubkeyHex": server_hex,
        "encryptedTokenHex": hex::encode(vec![9u8; encrypted.len()])
    }));
    assert_eq!(restaged["trigger"], staged["trigger"]);
    assert_eq!(restaged["messageEventId"], first["messageEventId"]);

    let pushed = post(json!({
        "op": "stage_push",
        "operationId": "alert-1",
        "publish": true,
        "relays": [relay_url],
        "serverPubkeyHex": server_hex,
        "encryptedTokenHex": hex::encode(&encrypted)
    }));
    assert_eq!(pushed["pushPhase"], "relay_accepted", "{pushed}");
    assert_eq!(pushed["messagePhase"], "relay_accepted", "{pushed}");
    assert_eq!(pushed["messageEventId"], first["messageEventId"]);
    let stats = relay_stats(&relay.http);
    assert!(
        stats["counts"]["1059"].as_u64().unwrap_or(0) >= 1,
        "{stats}"
    );

    let reply = native
        .send_chat(&group_from_hex(&group_hex), "ack")
        .await
        .expect("native reply");
    let ingested = post(json!({
        "op": "ingest",
        "message": reply
    }));
    assert_eq!(ingested["chats"], json!(["ack"]), "{ingested}");

    let crashed = post_status(json!({
        "op": "send",
        "operationId": "alert-crash",
        "groupIdHex": group_hex,
        "text": "lost",
        "fault": "before_store"
    }));
    assert_eq!(crashed.0, 400, "{}", crashed.1);
    assert!(crashed.1.contains("crash_injected:before_store"));
    assert!(!crashed.1.contains("payload"));
    let missing = post_status(json!({"op": "publication", "operationId": "alert-crash"}));
    assert_eq!(missing.0, 400, "{}", missing.1);

    let hidden = post_status(json!({
        "op": "send",
        "operationId": "alert-held",
        "groupIdHex": group_hex,
        "text": "held",
        "fault": "after_store"
    }));
    assert_eq!(hidden.0, 500, "{}", hidden.1);
    assert!(!hidden.1.contains("held"));
    let recovered = post(json!({"op": "publication", "operationId": "alert-held"}));
    let recovered_message = recovered["message"].clone();
    let repeated = post(json!({
        "op": "send",
        "operationId": "alert-held",
        "groupIdHex": group_hex,
        "text": "held"
    }));
    assert_eq!(
        repeated["message"], recovered_message,
        "retry minted a second ciphertext"
    );
    assert_eq!(
        native
            .ingest(serde_json::from_value(repeated["message"].clone()).unwrap())
            .await
            .expect("decrypt held"),
        vec!["held".to_owned()]
    );

    let group_left = group_hex.clone();
    let group_right = group_hex.clone();
    let left = thread::spawn(move || {
        post_status(json!({
            "op": "send",
            "operationId": "alert-left",
            "groupIdHex": group_left,
            "text": "left"
        }))
    });
    let right = thread::spawn(move || {
        post_status(json!({
            "op": "send",
            "operationId": "alert-right",
            "groupIdHex": group_right,
            "text": "right"
        }))
    });
    let left = left.join().expect("left request");
    let right = right.join().expect("right request");
    let winners = [left, right]
        .into_iter()
        .filter(|(status, body)| {
            if *status == 200 {
                true
            } else {
                assert_eq!(*status, 400, "{body}");
                assert!(!body.contains("payload"), "{body}");
                false
            }
        })
        .collect::<Vec<_>>();
    assert!(!winners.is_empty(), "both competing sends were rejected");
    for (_, body) in &winners {
        let value: Value = serde_json::from_str(body).expect(body);
        let text = native
            .ingest(serde_json::from_value(value["message"].clone()).unwrap())
            .await
            .expect("decrypt competing send");
        assert!(
            text == ["left".to_owned()] || text == ["right".to_owned()],
            "{text:?}"
        );
    }

    stop_child(&mut workerd);
    assert!(port_closed(standalone_port()));
    workerd = start_workerd(&worker_dir, &persist);
    workerd_guard.0 = workerd.id();
    let status = post(json!({"op": "status"}));
    assert_eq!(status["ready"], true, "{status}");
    assert_eq!(status["pubkey"], pubkey);
    assert!(status["groups"].as_u64().unwrap() >= 1, "{status}");
    assert!(status.get("sealed").is_none());
    let after = post(json!({
        "op": "send",
        "operationId": "alert-2",
        "groupIdHex": group_hex,
        "text": "after restart"
    }));
    assert_eq!(
        native
            .ingest(serde_json::from_value(after["message"].clone()).unwrap())
            .await
            .expect("decrypt restored"),
        vec!["after restart".to_owned()]
    );
    let same = post(json!({
        "op": "send",
        "operationId": "alert-2",
        "groupIdHex": group_hex,
        "text": "after restart"
    }));
    assert_eq!(same["message"], after["message"]);
    assert_eq!(same["messageAttempts"].as_u64().unwrap(), 1, "{same}");

    let group = group_from_hex(&group_hex);
    let baseline_capacity = capacity_sample(SENDER, "before-epoch-transitions");
    for update in 1..=3 {
        let operation = format!("rotate-{update}");
        let commit = post(json!({
            "op": "self_update",
            "operationId": operation,
            "groupIdHex": group_hex
        }));
        assert_eq!(commit["messagePhase"], "accepted_pending", "{commit}");
        let confirmed = post(json!({
            "op": "ack",
            "operationId": operation,
            "accepted": true
        }));
        assert_eq!(confirmed["messagePhase"], "relay_accepted", "{confirmed}");
        let commit_message: TransportMessage =
            serde_json::from_value(commit["message"].clone()).expect("commit");
        let recipient_before = native.epoch(&group).expect("recipient epoch");
        native.ingest(commit_message).await.expect("accept remote commit");
        native.settle(&group).await.expect("apply remote commit");
        assert!(native.epoch(&group).expect("new epoch") > recipient_before);
    }
    let third = post(json!({
        "op": "send",
        "operationId": "alert-3",
        "groupIdHex": group_hex,
        "text": "new epoch"
    }));
    assert_eq!(
        native
            .ingest(serde_json::from_value(third["message"].clone()).unwrap())
            .await
            .expect("decrypt new epoch"),
        vec!["new epoch".to_owned()]
    );

    let via = native
        .send_chat(&group, "via-relay")
        .await
        .expect("relay reply");
    let event = nostr_event(&serde_json::to_value(&via).unwrap());
    let event_path = persist.join("reply.json");
    fs::write(&event_path, serde_json::to_vec(&event).unwrap()).unwrap();
    let published = Command::new("node")
        .arg(worker_dir.join("publish-event.mjs"))
        .arg(&relay_url)
        .arg(&event_path)
        .output()
        .expect("publish reply");
    assert!(
        published.status.success(),
        "{} {}",
        String::from_utf8_lossy(&published.stdout),
        String::from_utf8_lossy(&published.stderr)
    );
    let synced = post(json!({"op": "sync", "relays": [relay_url]}));
    let chats = synced["chats"].as_array().cloned().unwrap_or_default();
    assert!(
        chats.iter().any(|chat| chat == "via-relay"),
        "sync did not decrypt the relay reply: {synced}"
    );

    for index in 0..3 {
        let text = format!("capacity reply {index}");
        let reply = native.send_chat(&group, &text).await.expect("recipient reply");
        publish_value(&worker_dir, &relay_url, &persist, &serde_json::to_value(reply).unwrap());
        let synced = post(json!({"op": "sync", "relays": [relay_url]}));
        assert!(synced["chats"].as_array().unwrap().iter().any(|chat| chat == &text));
    }
    let after_epochs = capacity_sample(SENDER, "three-epochs-and-incoming-messages");
    assert!(after_epochs["messagesPerGroup"]["used"].as_u64().unwrap()
        > baseline_capacity["messagesPerGroup"]["used"].as_u64().unwrap());

    let prepared = post(json!({
        "op": "send",
        "operationId": "alert-ambiguous",
        "groupIdHex": group_hex,
        "text": "ambiguous"
    }));
    let unknown = post(json!({
        "op": "send",
        "operationId": "alert-ambiguous",
        "groupIdHex": group_hex,
        "text": "ambiguous",
        "publish": true,
        "relays": ["ws://127.0.0.1:9"]
    }));
    assert_eq!(unknown["messagePhase"], "completion_unknown", "{unknown}");
    assert_eq!(unknown["message"], prepared["message"]);
    let accepted = post(json!({
        "op": "send",
        "operationId": "alert-ambiguous",
        "groupIdHex": group_hex,
        "text": "ambiguous",
        "publish": true,
        "relays": [relay_url]
    }));
    assert_eq!(accepted["messagePhase"], "relay_accepted", "{accepted}");
    assert_eq!(accepted["message"], prepared["message"]);
    let kept = post(json!({
        "op": "send",
        "operationId": "alert-ambiguous",
        "groupIdHex": group_hex,
        "text": "ambiguous",
        "publish": true,
        "relays": ["ws://127.0.0.1:9"]
    }));
    assert_eq!(kept["messagePhase"], "relay_accepted", "{kept}");
    assert_eq!(kept["message"], prepared["message"]);

    let mut unrelated = start_relay_with(&worker_dir, Some("unrelated-only"));
    let unrelated_guard = KillProcess(unrelated.child.id());
    let mismatched = post(json!({
        "op": "send",
        "operationId": "alert-unrelated-ok",
        "groupIdHex": group_hex,
        "text": "unrelated ok",
        "publish": true,
        "relays": [unrelated.url]
    }));
    assert_ne!(mismatched["messagePhase"], "relay_accepted", "{mismatched}");
    assert_eq!(
        mismatched["messagePhase"], "completion_unknown",
        "{mismatched}"
    );
    assert_eq!(mismatched["disposition"], "reconcile", "{mismatched}");
    stop_child(&mut unrelated.child);
    std::mem::forget(unrelated_guard);

    let mut delayed = start_relay_with(&worker_dir, Some("unrelated-then-ok"));
    let delayed_guard = KillProcess(delayed.child.id());
    let matched_later = post(json!({
        "op": "send",
        "operationId": "alert-delayed-ok",
        "groupIdHex": group_hex,
        "text": "delayed ok",
        "publish": true,
        "relays": [delayed.url]
    }));
    assert_eq!(
        matched_later["messagePhase"], "relay_accepted",
        "{matched_later}"
    );
    stop_child(&mut delayed.child);
    std::mem::forget(delayed_guard);

    let status = post(json!({"op": "status"}));
    eprintln!(
        "wasm_bytes={wasm_bytes} database_bytes={} send_ms={send_ms} revision={}",
        status["databaseBytes"], status["revision"]
    );

    stop_child(&mut workerd);
    stop_child(&mut relay.child);
    std::mem::forget(workerd_guard);
    std::mem::forget(relay_guard);
}

#[tokio::test]
#[ignore = "starts wrangler and discovers a real key package and token gossip"]
async fn autonomous_delivery_discovers_tokens_and_publishes_the_trigger() {
    let _standalone = choose_standalone_port();
    let worker_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    let shim = worker_dir.join("build/worker/shim.mjs");
    assert!(
        shim.is_file(),
        "worker bundle is missing at {}",
        shim.display()
    );
    write_dev_vars(&worker_dir);
    let persist = worker_dir.join(".wrangler/autonomous");
    let _ = fs::remove_dir_all(&persist);
    fs::create_dir_all(&persist).expect("persist dir");
    let mut relay = start_relay(&worker_dir);
    let relay_url = relay.url.clone();
    let relay_guard = KillProcess(relay.child.id());
    let mut workerd = start_workerd(&worker_dir, &persist);
    let mut workerd_guard = KillProcess(workerd.id());
    let outcome_receipts = std::env::var_os("MARMOT_INTEROP_ADAPTIVE").is_some()
        && std::env::var_os("MARMOT_INTEROP_OUTCOME_AUTONOMOUS").is_some();
    let sender = if outcome_receipts { "phase2b-attempts" } else { "autonomous" };

    let native = OfficialRecipient::generate().expect("recipient");
    let recipient = native.public_key_hex();
    let onboard = post_to(
        sender,
        json!({
            "op": "onboard",
            "generateTestIdentity": true,
            "projectId": sender,
            "operationId": "onboarding-operation-id",
            "recipient": recipient,
            "relays": [relay_url]
        }),
    );
    assert_eq!(onboard["ok"], true, "{onboard}");

    publish_key_package(&worker_dir, &relay_url, &persist, &native).await;

    let interrupted = post_to(
        sender,
        json!({
            "op": "establish",
            "operationId": "establish-1",
            "fault": "before_welcome_publish"
        }),
    );
    assert_eq!(interrupted["ok"], true, "{interrupted}");
    let group_hex = interrupted["groupIdHex"].as_str().unwrap().to_owned();
    let pending = post_to(sender, json!({"op": "readiness"}));
    assert_eq!(pending["onboarding"]["groupPersisted"], true, "{pending}");
    assert_eq!(pending["onboarding"]["welcomeAccepted"], false, "{pending}");
    assert_eq!(
        pending["onboarding"]["conversationReady"], false,
        "{pending}"
    );
    stop_child(&mut workerd);
    assert!(port_closed(standalone_port()));
    workerd = start_workerd(&worker_dir, &persist);
    workerd_guard.0 = workerd.id();
    let established = post_to(
        sender,
        json!({
            "op": "establish",
            "operationId": "establish-recovered"
        }),
    );
    assert_eq!(established["ok"], true, "{established}");
    assert_eq!(established["groupIdHex"], group_hex, "{established}");
    assert_eq!(established["operationId"], "establish-1", "{established}");
    let recovered = post_to(sender, json!({"op": "readiness"}));
    assert_eq!(
        recovered["onboarding"]["welcomeAccepted"], true,
        "{recovered}"
    );
    assert_eq!(
        recovered["onboarding"]["conversationReady"], false,
        "{recovered}"
    );
    assert_eq!(
        recovered["onboarding"]["recipientParticipationObserved"], false,
        "{recovered}"
    );
    let welcome: TransportMessage =
        serde_json::from_value(established["welcomes"][0].clone()).expect("welcome");
    native
        .join_welcome(welcome)
        .await
        .expect("join discovered welcome");
    let group = group_from_hex(&group_hex);
    let leaf = native.own_leaf(&group).expect("recipient leaf");

    let server_secret = SecretKey::from_slice(&[9u8; 32]).expect("server");
    let server_keys = Keys::new(server_secret.clone());
    let server_hex = hex::encode(server_keys.public_key().to_bytes());
    let encrypted =
        push::encrypt_token(Platform::Fcm, b"fcm-device-token", &server_hex).expect("encrypt");
    let mut forged = token_record(
        &group_hex,
        &recipient,
        leaf,
        &server_hex,
        &relay_url,
        b"forged",
        &encrypted,
    );
    forged.owner_sig = "11".repeat(64);
    publish_gossip(
        &worker_dir,
        &relay_url,
        &persist,
        &native,
        &group,
        447,
        &json!({
            "v": "marmot-push-v1",
            "tokens": [gossip_entry(&forged)]
        })
        .to_string(),
    )
    .await;
    let ignored = post_to(sender, json!({"op": "sync", "relays": [relay_url]}));
    assert_eq!(
        ignored["ok"].as_bool().unwrap_or(true) || ignored.get("chats").is_some(),
        true
    );
    let empty = post_to(sender, json!({"op": "readiness"}));
    assert_eq!(
        empty["recipientTokenCount"].as_u64().unwrap_or(99),
        0,
        "{empty}"
    );

    let mut record = token_record(
        &group_hex,
        &recipient,
        leaf,
        &server_hex,
        &relay_url,
        b"fcm-device-token",
        &encrypted,
    );
    record.owner_sig = push::sign_owner_proof(native.keys(), &record, false).expect("owner proof");
    publish_gossip(
        &worker_dir,
        &relay_url,
        &persist,
        &native,
        &group,
        447,
        &json!({
            "v": "marmot-push-v1",
            "tokens": [gossip_entry(&record)]
        })
        .to_string(),
    )
    .await;
    let _synced = post_to(sender, json!({"op": "sync", "relays": [relay_url]}));
    let ready = post_to(sender, json!({"op": "readiness"}));
    assert_eq!(ready["recipientTokenCount"].as_u64().unwrap(), 1, "{ready}");

    let delivered = post_to(
        sender,
        json!({
            "op": "deliver",
            "operationId": "alert-auto",
            "text": "wake",
            "publish": true
        }),
    );
    assert_eq!(delivered["messagePhase"], "relay_accepted", "{delivered}");
    assert_eq!(delivered["pushPhase"], "relay_accepted", "{delivered}");
    assert!(delivered.get("message").is_none(), "{delivered}");
    assert!(delivered.get("trigger").is_none(), "{delivered}");
    assert_eq!(
        delivered["messageAttempts"].as_u64().unwrap(),
        1,
        "{delivered}"
    );
    let trigger = gift_wraps(&worker_dir, &relay_url)
        .into_iter()
        .find(|event| {
            event["kind"] == 1059
                && UnwrappedGift::from_gift_wrap(
                    &server_keys,
                    &serde_json::from_value(event.clone()).unwrap(),
                )
                .is_ok()
        })
        .expect("official gift unwrap");
    let opened =
        UnwrappedGift::from_gift_wrap(&server_keys, &serde_json::from_value(trigger).unwrap())
            .expect("notification rumor");
    assert_eq!(opened.rumor.kind, Kind::Custom(446));
    assert!(opened
        .rumor
        .tags
        .iter()
        .any(|tag| tag.as_slice().get(1).map(String::as_str) == Some("marmot-push-v1")));

    // The Welcome and alert occupy two entries in the 64-entry active journal.
    // Fill the remaining slots with actual settled publications so the next
    // admission has to retire an operation in the same SQLite transaction.
    capacity_sample(sender, "before-settled-messages");
    let mut latencies_ms = Vec::with_capacity(62);
    for i in 0..62 {
        let started = Instant::now();
        let response = post_to(
            sender,
            json!({
                "op": "deliver", "operationId": format!("fill-{i}"), "text": format!(
                    "Fixture maintenance window {i:03}: service unavailable after synthetic checks. Visit the isolated status endpoint to inspect the deduplicated incident. Recorded probe failures: {}. This is a controlled qualification alert.", i + 2
                ), "publish": true
            }),
        );
        assert_eq!(response["disposition"], "settled", "{response}");
        latencies_ms.push(started.elapsed().as_millis());
    }
    assert_eq!(
        post_to(sender, json!({"op": "status"}))["historicalOperations"],
        0
    );
    latencies_ms.sort_unstable();
    let median = (latencies_ms[30] + latencies_ms[31]) / 2;
    let p95 = latencies_ms[58];
    let total: u128 = latencies_ms.iter().sum();
    eprintln!("capacity sample: 62 settled sends took {total} ms, median {median} ms, p95 {p95} ms");
    let full_journal = capacity_sample(sender, "at-journal-target");
    assert_eq!(full_journal["unresolvedJournal"]["used"], 0);
    assert_eq!(full_journal["targetJournal"]["used"], 64);
    assert!(full_journal["warnings"].as_array().unwrap().iter().any(|item| item == "targetJournal"));

    assert_eq!(full_journal["publicationDebt"]["unresolvedBytes"], 0);
    assert!(full_journal["publicationDebt"]["oldestUnresolvedAgeMs"].is_null());
    let last_write = full_journal["lastAuthoritativeWriteAtMs"].as_u64().unwrap();
    assert_eq!(full_journal["committedRevision"], post_to(sender, json!({"op": "status"}))["revision"]);
    assert!(full_journal["publicationDebt"]["welcomeRecords"].as_u64().unwrap() > 0);
    assert!(full_journal["publicationDebt"]["welcomeOperationBytes"].as_u64().unwrap() > 0);
    assert!(last_write <= full_journal["sampledAtMs"].as_u64().unwrap());
    assert!(full_journal["sqliteDatabaseBytes"].as_u64().unwrap() >=
        full_journal["sealedSnapshotBytes"]["used"].as_u64().unwrap());

    let accepted_id = delivered["messageEventId"].clone();
    for fault in [
        "before_index_insert",
        "after_index_insert",
        "lose_history_cas",
        "capacity_candidate",
        "sqlite_full",
    ] {
        let command = json!({
            "op": "deliver", "operationId": format!("fail-{fault}"),
            "text": "must remain unadmitted", "publish": true, "fault": fault,
        });
        let (status, response) = post_raw(
            standalone_port(),
            sender,
            &serde_json::to_vec(&command).unwrap(),
            true,
        );
        assert_eq!(status, 400, "{response}");
        assert_eq!(
            post_to(sender, json!({"op": "status"}))["historicalOperations"],
            0
        );
        assert_eq!(
            post_to(
                sender,
                json!({"op": "reconcile", "operationId": format!("fail-{fault}")})
            )["admission"],
            "absent",
        );
    }
    let after_failed_writes = capacity_sample(sender, "failed-writes-keep-committed-reading");
    assert_eq!(after_failed_writes["lastAuthoritativeWriteAtMs"], last_write);
    assert_eq!(after_failed_writes["committedRevision"], full_journal["committedRevision"]);
    let log = fs::read_to_string(persist.join("wrangler.log")).expect("workerd log");
    assert!(log.contains("verified_candidate_limit"), "application capacity classification missing");
    assert!(log.contains("provider_error_text"), "SQLite error classification missing");
    assert_eq!(after_failed_writes["sealedSnapshotBytes"], full_journal["sealedSnapshotBytes"]);
    let revision = post_to(sender, json!({"op": "status"}))["revision"]
        .as_u64()
        .unwrap();
    post_to(sender, json!({"op": "sync"}));
    let later = post_to(sender, json!({"op": "status"}));
    assert!(later["revision"].as_u64().unwrap() > revision);
    assert_eq!(later["historicalOperations"], 0);
    let retired = post_to(
        sender,
        json!({
            "op": "deliver", "operationId": "retire-1", "text": "retire an older operation", "publish": true
        }),
    );
    assert_eq!(retired["disposition"], "settled", "{retired}");
    assert_eq!(
        post_to(sender, json!({"op": "status"}))["historicalOperations"],
        1
    );
    for index in 2..=8 {
        let response = post_to(
            sender,
            json!({
                "op": "deliver", "operationId": format!("retire-{index}"),
                "text": format!("Fixture alert after settlement {index}"), "publish": true
            }),
        );
        assert_eq!(response["disposition"], "settled", "{response}");
    }
    let after_retirement = capacity_sample(sender, "eight-operations-retired");
    assert_eq!(after_retirement["retiredOperations"], 8);
    if std::env::var_os("MARMOT_INTEROP_GRANULAR").is_some() {
        assert_eq!(post_to(sender, json!({"op":"phase2a_migration","text":"stage"}))["staged"], true);
        assert_eq!(post_to(sender, json!({"op":"phase2a_migration","text":"promote"}))["format"], "granular");
    }

    let adaptive = std::env::var_os("MARMOT_INTEROP_ADAPTIVE").is_some();
    let indexed_receipts = outcome_receipts || adaptive && std::env::var_os("MARMOT_INTEROP_INDEXED_AUTONOMOUS").is_some();
    if adaptive {
        let history = |step: &str| json!({"op":"phase2a_history", "text":step});
        let history_status = |value: &Value| post_raw(
            standalone_port(), sender, &serde_json::to_vec(value).unwrap(), true
        );
        let revision = post_to(sender, json!({"op":"status"}))["revision"].clone();
        assert_eq!(history_status(&json!({"op":"phase2a_history","text":"stage","fault":"before_checkpoint"})).0, 400);
        assert_eq!(post_to(sender, json!({"op":"status"}))["revision"], revision);
        let stage = post_to(sender, history("stage"));
        assert_eq!(stage["active"], false);
        assert_eq!(stage["ready"], false);
        assert_eq!(history_status(&history("promote")).0, 400);
        let drift = post_to(sender, json!({
            "op":"deliver","operationId":"history-source-drift","text":"retire while staging","publish":true
        }));
        assert_eq!(drift["disposition"], "settled");
        let (code, error) = history_status(&history("stage"));
        assert_eq!(code, 400);
        assert!(error.contains("history_source_revision_conflict"), "{error}");
        assert_eq!(post_to(sender, history("abort"))["abortPending"], false);
        assert_eq!(post_to(sender, history("stage"))["active"], false);
        stop_child(&mut workerd);
        workerd = start_workerd(&worker_dir, &persist);
        workerd_guard.0 = workerd.id();
        let mut stage = Value::Null;
        for _ in 0..64 {
            stage = post_to(sender, history("stage"));
            if stage["ready"] == true { break; }
        }
        assert_eq!(stage["ready"], true, "{stage}");
        let before = post_to(sender, json!({"op":"status"}));
        assert_eq!(stage["history"]["facts"], before["historicalOperations"]);
        let failure = history_status(&json!({"op":"phase2a_history","text":"promote","fault":"after_promotion"}));
        assert_eq!(failure.0, 400, "{failure:?}");
        assert_eq!(post_to(sender, json!({"op":"status"}))["revision"], before["revision"]);
        let converted = post_to(sender, json!({"op":"phase2a_history","text":"promote","message":{
            "segmentedAttempts":indexed_receipts,"indexedAttempts":indexed_receipts,"indexedOutcomes":outcome_receipts}}));
        assert_eq!(converted["active"], true);
        assert_eq!(converted["history"]["facts"], stage["history"]["facts"]);
        let active = post_to(sender, json!({"op":"status"}));
        if indexed_receipts {
            assert_eq!(post_to(sender,json!({"op":"readiness"}))["storageFormat"], if outcome_receipts {
                "granular_publications_v5_outcomes"
            } else {
                "granular_publications_v4_indexed_attempts"
            });
        }
        for fault in ["after_index_insert", "before_head", "lose_history_cas", "sqlite_full"] {
            let failure = history_status(&json!({
                "op":"deliver","operationId":format!("history-fail-{fault}"),"text":"not committed","publish":true,"fault":fault
            }));
            assert_eq!(failure.0, 400, "{failure:?}");
            let check = post_to(sender, json!({"op":"status"}));
            assert_eq!(check["revision"], active["revision"]);
            assert_eq!(check["historicalOperations"], active["historicalOperations"]);
        }
        println!("phase2b-autonomous-converted {}", converted);
    }

    let removal = {
        let mut tombstone = record.clone();
        tombstone.removed = true;
        tombstone.encrypted_token.clear();
        tombstone.owner_sig =
            push::sign_owner_proof(native.keys(), &tombstone, true).expect("removal proof");
        tombstone
    };
    publish_gossip(
        &worker_dir,
        &relay_url,
        &persist,
        &native,
        &group,
        449,
        &json!({
            "v": "marmot-push-v1",
            "removals": [gossip_entry(&removal)]
        })
        .to_string(),
    )
    .await;
    wait_for_recipient_tokens(sender, &relay_url, 0);
    let after_revoke = post_to(
        sender,
        json!({
            "op": "deliver",
            "operationId": "alert-revoked",
            "text": "revoked",
            "publish": true
        }),
    );
    assert_eq!(
        after_revoke["messagePhase"], "relay_accepted",
        "{after_revoke}"
    );
    assert_eq!(
        after_revoke["pushPhase"], "token_unavailable",
        "{after_revoke}"
    );

    let dead =
        push::encrypt_token(Platform::Fcm, b"other-device", &server_hex).expect("second token");
    let mut dead_record = token_record(
        &group_hex,
        &recipient,
        leaf,
        &server_hex,
        "ws://127.0.0.1:9",
        b"other-device",
        &dead,
    );
    dead_record.owner_ts += 1;
    dead_record.owner_sig =
        push::sign_owner_proof(native.keys(), &dead_record, false).expect("dead proof");
    publish_gossip(
        &worker_dir,
        &relay_url,
        &persist,
        &native,
        &group,
        447,
        &json!({
            "v": "marmot-push-v1",
            "tokens": [gossip_entry(&dead_record)]
        })
        .to_string(),
    )
    .await;
    wait_for_recipient_tokens(sender, &relay_url, 1);
    if outcome_receipts {
        let prepare = |id| post_to(sender, json!({"op":"send","operationId":id,"groupIdHex":group_hex,"text":id}));
        let fill = |id, source: &Value, size| {
            for first in (0..size).step_by(64) {
                let appended = post_to(sender, json!({"op":"phase2a_attempt_batch","operationId":id,"message":{
                    "eventId":source["messageEventId"], "first":first, "amount":64
                }}));
                assert_eq!(appended["evidence"]["attempts"], first + 64);
            }
        };
        let attempt_count = if std::env::var_os("MARMOT_INTEROP_M01_EXTENDED").is_some() { 16_320 } else { 128 };
        let unrelated = prepare("unrelated-push-history");
        fill("unrelated-push-history", &unrelated, attempt_count);
        for (id, count) in [("retry-short-history", 64), ("retry-long-history", attempt_count)] {
            let chat = prepare(id);
            fill(id, &chat, count);
            assert_eq!(post_to(sender, json!({"op":"phase2a_receipt","operationId":id,"message":{
                "role":"message", "outcome":"relay_accepted","eventId":chat["messageEventId"],
                "attemptId":"accept-chat-before-push","relay":relay_url,
            }}))["phase"], "relay_accepted");
            let first = post_to(sender, json!({"op":"phase2a_push_preparation","operationId":id}));
            assert_eq!(first["events"].as_array().unwrap().len(), 1, "{first}");
            let event = &first["events"][0];
            assert_eq!(post_to(sender, json!({"op":"phase2a_receipt","operationId":id,"message":{
                "role":"push", "outcome":"completion_unknown","eventId":event["id"],
                "attemptId":"synthetic-push-timeout","relay":relay_url,"reason":"publication_timeout",
            }}))["phase"], "unobservable");
            let live = || post_to(sender, json!({"op":"phase2a_live_projection","operationId":id}));
            let before = live();
            assert_eq!(before["projection"]["error"], "publication_timeout", "{before}");
            assert_eq!(before["projection"]["triggers"][0]["eventId"], event["id"]);
            assert_eq!(before["projection"]["pushPhase"], "unobservable");
            assert!(before["trace"]["readsByFamily"].get("attempt_page").is_none(), "{before}");
            assert_eq!(before["trace"]["protocolHydrations"], 0, "{before}");
            let retry = post_to(sender, json!({"op":"phase2a_push_preparation","operationId":id,"text":"rediscovery"}));
            assert_eq!(retry["events"], first["events"], "retry changed the signed trigger");
            for sample in [&first["trace"], &retry["trace"]] {
                assert_eq!(sample["unrelatedAttemptReads"], 0, "{sample}");
                assert_eq!(sample["protocolHydrations"], 1, "{sample}");
                assert_eq!(sample["protocolWrites"], 0, "{sample}");
                assert!(sample["readsByFamily"]["attempt_page"].as_u64().unwrap_or(0) <= 8, "{sample}");
                assert!(sample["recordReads"].as_u64().unwrap() < 65, "{sample}");
            }
            println!("phase2b-push-preparation {}", json!({"selectedAttempts":count,"unrelatedAttempts":attempt_count,
                "prepare":first["trace"],"retry":retry["trace"],"projection":before["trace"]}));
            if id == "retry-long-history" {
                let now = chat["startedAtMs"].as_u64().unwrap() + 900_001;
                let sweep = json!({"op":"phase2a_settle_due","message":{"nowMs":now}});
                let durable_projection = || {
                    let mut view = live()["projection"].clone();
                    view.as_object_mut().unwrap().remove("operationAgeMs");
                    view
                };
                let original = durable_projection();
                let mut interrupted = sweep.clone();
                interrupted["fault"] = json!("before_head");
                let (status, error) = post_raw(standalone_port(), sender, &serde_json::to_vec(&interrupted).unwrap(), true);
                assert_eq!(status, 400, "{error}");
                assert!(error.contains("crash_injected:before_head"), "{error}");
                assert_eq!(durable_projection(), original);
                let mut after = live();
                for _ in 0..16 {
                    let expired = post_to(sender, sweep.clone());
                    assert!(expired["trace"]["readsByFamily"].get("attempt_page").is_none(), "{expired}");
                    assert_eq!(expired["trace"]["protocolHydrations"], 0, "{expired}");
                    after = live();
                    if after["projection"]["pushPhase"] == "expired" {
                        assert!(expired["pushExpired"].as_u64().unwrap() >= 1, "{expired}");
                        println!("phase2b-push-expiry {}", expired["trace"]);
                        break;
                    }
                    assert_eq!(expired["moreDue"], true, "{expired}");
                }
                assert_eq!(after["projection"]["pushPhase"], "expired", "{after}");
                assert_eq!(after["projection"]["error"], Value::Null, "{after}");
                assert_eq!(after["projection"]["triggers"][0]["eventId"], event["id"]);
                let before_replay = durable_projection();
                let revision = post_to(sender, json!({"op":"readiness"}))["storageCapacity"]["committedRevision"].clone();
                let stale_start = json!({"op":"phase2a_bounded_attempt","operationId":id,"message":{
                    "role":"push", "eventId":event["id"], "attemptId":"start-after-expiry"
                }});
                let rejected = post_raw(standalone_port(), sender, &serde_json::to_vec(&stale_start).unwrap(), true);
                assert_eq!(rejected.0, 400, "{rejected:?}");
                assert!(rejected.1.contains("push trigger is no longer prepared"), "{rejected:?}");
                let replay = post_to(sender, json!({"op":"phase2a_receipt","operationId":id,"message":{
                    "role":"push", "outcome":"completion_unknown", "eventId":event["id"],
                    "attemptId":"synthetic-push-timeout", "relay":relay_url, "reason":"publication_timeout",
                }}));
                assert_eq!(replay["phase"], "expired", "{replay}");
                assert_eq!(replay["trace"]["recordsWritten"], 0, "{replay}");
                assert_eq!(durable_projection(), before_replay);
                assert_eq!(post_to(sender, json!({"op":"readiness"}))["storageCapacity"]["committedRevision"], revision);
            }
            assert_eq!(post_to(sender, json!({"op":"phase2a_receipt","operationId":id,"message":{
                "role":"push","outcome":"relay_accepted","eventId":event["id"],
                "attemptId":"synthetic-push-timeout","relay":relay_url,
            }}))["phase"], "relay_accepted");
            let settled = live();
            assert_eq!(settled["projection"]["error"], Value::Null, "{settled}");
            assert_eq!(settled["projection"]["settled"], true, "{settled}");
            assert!(settled["trace"]["readsByFamily"].get("attempt_page").is_none(), "{settled}");
        }
        let second_server = Keys::new(SecretKey::from_slice(&[7; 32]).unwrap());
        let second_server_hex = hex::encode(second_server.public_key().to_bytes());
        let encrypted = push::encrypt_token(Platform::Fcm, b"second-expiry-target", &second_server_hex).unwrap();
        let mut second_record = token_record(&group_hex, &recipient, leaf, &second_server_hex,
            "ws://127.0.0.1:9", b"second-expiry-target", &encrypted);
        second_record.owner_sig = push::sign_owner_proof(native.keys(), &second_record, false).unwrap();
        let send_gossip = |record: &TokenRecord| json!({"v":"marmot-push-v1","tokens":[gossip_entry(record)]}).to_string();
        publish_gossip(&worker_dir, &relay_url, &persist, &native, &group, 447, &send_gossip(&second_record)).await;
        wait_for_recipient_tokens(sender, &relay_url, 2);
        let id = "expire-multi-target";
        let chat = prepare(id);
        let ack = |role, event: &Value, attempt, outcome, reason| post_to(sender, json!({
            "op":"phase2a_receipt","operationId":id,"message":{
                "role":role,"eventId":event,"attemptId":attempt,"relay":relay_url,"outcome":outcome,"reason":reason
            }
        }));
        assert_eq!(ack("message", &chat["messageEventId"], "accepted-chat", "relay_accepted", "")["phase"], "relay_accepted");
        let prepared = post_to(sender, json!({"op":"phase2a_push_preparation","operationId":id}));
        let sent = prepared["events"].as_array().unwrap();
        assert_eq!(sent.len(), 2, "{prepared}");
        ack("push", &sent[0]["id"], "target-a", "completion_unknown", "publication_timeout");
        ack("push", &sent[1]["id"], "target-b", "rejected", "relay_rejected");
        let projection = || post_to(sender, json!({"op":"phase2a_live_projection","operationId":id}))["projection"].clone();
        for _ in 0..16 {
            if projection()["pushPhase"] == "expired" { break; }
            let sweep = post_to(sender, json!({"op":"phase2a_settle_due",
                "message":{"nowMs":chat["startedAtMs"].as_u64().unwrap() + 900_001}}));
            assert_eq!(sweep["trace"]["readsByFamily"].get("attempt_page"), None, "{sweep}");
        }
        assert_eq!(projection()["pushPhase"], "expired");
        assert_eq!(ack("push", &sent[0]["id"], "target-a", "relay_accepted", "")["phase"], "terminal_failure");
        let terminal = projection();
        for outcome in ["rejected", "completion_unknown"] {
            let stale = ack("push", &sent[1]["id"], "target-b", outcome, "publication_timeout");
            assert_eq!(stale["phase"], "terminal_failure", "{stale}");
            assert_eq!(stale["trace"]["recordsWritten"], 0, "{stale}");
        }
        let current = projection();
        for field in ["pushPhase", "targets", "pushAttempts", "settled"] {
            assert_eq!(current[field], terminal[field], "{field}");
        }
        assert_eq!(current["settled"], true, "{current}");
        println!("phase2b-multi-target-expiry terminal=true staleAcknowledgementWrites=0");
        second_record.owner_ts += 1;
        second_record.removed = true;
        second_record.encrypted_token.clear();
        second_record.owner_sig = push::sign_owner_proof(native.keys(), &second_record, true).unwrap();
        let removals = json!({"v":"marmot-push-v1","removals":[gossip_entry(&second_record)]}).to_string();
        publish_gossip(&worker_dir, &relay_url, &persist, &native, &group, 449, &removals).await;
        wait_for_recipient_tokens(sender, &relay_url, 1);
    }
    let failed = post_to(
        sender,
        json!({
            "op": "deliver",
            "operationId": "alert-fail",
            "text": "push down",
            "publish": true
        }),
    );
    assert_eq!(failed["messagePhase"], "relay_accepted", "{failed}");
    assert_eq!(failed["pushPhase"], "unobservable", "{failed}");
    let failed_event = failed["messageEventId"].clone();
    let stored = post_to(
        sender,
        json!({"op": "publication", "operationId": "alert-fail"}),
    );
    let stored_message = stored["message"].clone();

    stop_child(&mut workerd);
    assert!(port_closed(standalone_port()));
    workerd = start_workerd(&worker_dir, &persist);
    workerd_guard.0 = workerd.id();
    let reconciled = post_to(
        sender,
        json!({
            "op": "reconcile",
            "operationId": "alert-fail",
            "publish": true
        }),
    );
    assert_eq!(reconciled["messagePhase"], "relay_accepted", "{reconciled}");
    assert_eq!(reconciled["messageEventId"], failed_event, "{reconciled}");
    assert!(reconciled.get("message").is_none(), "{reconciled}");
    let again = post_to(
        sender,
        json!({"op": "publication", "operationId": "alert-fail"}),
    );
    assert_eq!(
        again["message"], stored_message,
        "reconcile minted a second ciphertext"
    );

    let recovered_history = post_to(
        sender,
        json!({"op": "reconcile", "operationId": "alert-auto", "publish": true}),
    );
    assert_eq!(recovered_history["retired"], true, "{recovered_history}");
    assert_eq!(recovered_history["messageEventId"], accepted_id);
    assert_eq!(recovered_history["disposition"], "settled");
    if std::env::var_os("MARMOT_INTEROP_GRANULAR").is_some() {
        let revision = post_to(sender, json!({"op":"status"}))["revision"].clone();
        let receipt = json!({"op":"phase2a_receipt", "operationId":"alert-auto", "message":{
            "eventId":accepted_id, "outcome":"relay_accepted", "role":"message",
            "attemptId":"late-retired-receipt", "relay":relay_url}});
        let (status, reason) = post_raw(standalone_port(), sender, &serde_json::to_vec(&receipt).unwrap(), true);
        assert_eq!(status, 400);
        assert!(reason.contains("publication is retired"), "{reason}");
        assert_eq!(post_to(sender, json!({"op":"status"}))["revision"], revision);
    }

    let fresh = post_to(
        sender,
        json!({
            "op": "deliver",
            "operationId": "alert-new",
            "text": "second",
            "publish": true
        }),
    );
    assert_eq!(fresh["messagePhase"], "relay_accepted", "{fresh}");
    assert_ne!(fresh["messageEventId"], failed_event);
    let restored = capacity_sample(sender, "retired-after-token-changes-and-restart");
    assert!(restored["retiredOperations"].as_u64().unwrap() >= 8);
    assert!(restored["unresolvedJournal"]["used"].as_u64().unwrap() > 0);
    assert!(restored["publicationDebt"]["unresolvedBytes"].as_u64().unwrap() > 0);
    assert!(restored["publicationDebt"]["oldestUnresolvedAgeMs"].as_u64().unwrap() > 0);
    if adaptive {
        assert!(restored["historyRecordsPerBucket"].is_null());
        assert_eq!(restored["authenticatedHistory"]["facts"], restored["retiredOperations"]);
        assert!(restored["authenticatedHistory"]["facts"].as_u64().unwrap() > 9);
        let conflict = json!({"op":"deliver","operationId":"alert-auto","text":"different payload","publish":true});
        assert_eq!(post_raw(standalone_port(), sender, &serde_json::to_vec(&conflict).unwrap(), true).0, 400);
    } else {
        assert!(restored["historyRecordsPerBucket"]["used"].as_u64().unwrap() > 0);
    }

    if adaptive {
        if let Some(floor) = std::env::var_os("MARMOT_HISTORY_READER_WORKER").map(PathBuf::from) {
            stop_child(&mut workerd);
            write_dev_vars(&floor);
            workerd = start_workerd(&floor, &persist);
            workerd_guard.0 = workerd.id();
            let recovered = post_to(sender, json!({"op":"reconcile","operationId":"alert-auto","publish":true}));
            assert_eq!(recovered["retired"], true);
            assert_eq!(recovered["messageEventId"], accepted_id);
            println!("phase2b-distinct-reader-preserved-retired-operation");
        }
    }
    stop_child(&mut workerd);
    assert!(port_closed(standalone_port()));
    remove_historical_record(&persist, "alert-auto", adaptive);
    workerd = start_workerd(&worker_dir, &persist);
    workerd_guard.0 = workerd.id();
    let lookup = if outcome_receipts {
        json!({"op":"phase2a_receipt","operationId":"alert-auto","message":{
            "eventId":accepted_id,"attemptId":"fixture-receipt","role":"message",
            "outcome":"relay_accepted","relay":relay_url}})
    } else {
        json!({"op": "reconcile", "operationId": "alert-auto", "publish": true})
    };
    let failure = post_raw(
        standalone_port(),
        sender,
        &serde_json::to_vec(&lookup).unwrap(),
        true,
    );
    assert_eq!(failure.0, 400, "{failure:?}");
    assert!(failure.1.contains(if adaptive { "history integrity check failed" } else { "index is incomplete" }), "{failure:?}");
    let relay_before = query_relay(&worker_dir, &relay_url, &json!({"kinds":[445],"limit":1000}));
    // Confirm the hold blocks a different operation both in the current
    // isolate and after reopening the committed database.
    for after_restart in [false, true] {
        if after_restart {
            stop_child(&mut workerd);
            assert!(port_closed(standalone_port()));
            workerd = start_workerd(&worker_dir, &persist);
            workerd_guard.0 = workerd.id();
        }
        let new_alert = json!({"op": "deliver", "operationId": format!("after-integrity-failure-{after_restart}"),
            "text": "blocked", "publish": true});
        let blocked = post_raw(
            standalone_port(),
            sender,
            &serde_json::to_vec(&new_alert).unwrap(),
            true,
        );
        assert_eq!(blocked.0, 400, "{blocked:?}");
        assert!(blocked.1.contains("integrity check failed"), "{blocked:?}");
    }
    let relay_after = query_relay(&worker_dir, &relay_url, &json!({"kinds":[445],"limit":1000}));
    assert_eq!(relay_after.len(), relay_before.len(), "a held account must publish nothing");

    stop_child(&mut workerd);
    stop_child(&mut relay.child);
    std::mem::forget(workerd_guard);
    std::mem::forget(relay_guard);
}

#[tokio::test]
#[ignore = "publishes a disposable sender and recipient through WhiteNoise relays"]
async fn public_network_marmot_exchange_survives_restart() {
    let _standalone = choose_standalone_port();
    let worker_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    let shim = worker_dir.join("build/worker/shim.mjs");
    assert!(
        shim.is_file(),
        "worker bundle is missing at {}",
        shim.display()
    );
    write_dev_vars(&worker_dir);
    let persist = worker_dir.join(".wrangler/public-network");
    let _ = fs::remove_dir_all(&persist);
    fs::create_dir_all(&persist).expect("persist dir");
    let relays = [
        "wss://relay.eu.whitenoise.chat",
        "wss://relay.us.whitenoise.chat",
    ];
    let mut workerd = start_workerd(&worker_dir, &persist);
    let mut workerd_guard = KillProcess(workerd.id());
    let sender = "public-probe";
    let native = OfficialRecipient::generate().expect("recipient");
    let recipient = native.public_key_hex();

    let onboard = post_to(
        sender,
        json!({
            "op": "onboard",
            "generateTestIdentity": true,
            "projectId": sender,
            "operationId": "public-onboard",
            "recipient": recipient,
            "relays": relays
        }),
    );
    assert_eq!(onboard["ok"], true, "onboard failed: {onboard}");
    publish_key_package(&worker_dir, relays[0], &persist, &native).await;

    let established = post_to(
        sender,
        json!({
            "op": "establish",
            "operationId": "public-establish"
        }),
    );
    assert_eq!(established["ok"], true, "establish failed: {established}");
    assert!(
        established["onboarding"]["welcomeAccepted"] == true
            || established["messagePhase"] == "relay_accepted",
        "welcome publication failed: {established}"
    );
    let group_hex = established["groupIdHex"]
        .as_str()
        .expect("group")
        .to_owned();
    let welcome = retrieve_public_event(
        &worker_dir,
        &relays,
        json!({"kinds": [1059], "#p": [recipient]}),
    );
    let group = native
        .join_welcome(retrieved_transport(welcome))
        .await
        .expect("recipient join");
    assert_eq!(hex::encode(group.as_slice()), group_hex);
    let reply = native
        .send_chat(&group, "public-reply")
        .await
        .expect("recipient chat");
    publish_value(
        &worker_dir,
        relays[0],
        &persist,
        &serde_json::to_value(&reply).unwrap(),
    );
    let synced = post_to(sender, json!({"op": "sync"}));
    let chats = synced["chats"].as_array().cloned().unwrap_or_default();
    assert!(
        chats.iter().any(|chat| chat == "public-reply"),
        "sync did not receive the public reply: {synced}"
    );

    let leaf = native.own_leaf(&group).expect("leaf");
    let server_keys = Keys::generate();
    let server_hex = hex::encode(server_keys.public_key().to_bytes());
    let encrypted =
        push::encrypt_token(Platform::Fcm, b"public-probe-token", &server_hex).expect("encrypt");
    let mut record = token_record(
        &group_hex,
        &recipient,
        leaf,
        &server_hex,
        relays[0],
        b"public-probe-token",
        &encrypted,
    );
    record.owner_sig = push::sign_owner_proof(native.keys(), &record, false).expect("owner proof");
    publish_gossip(
        &worker_dir,
        relays[0],
        &persist,
        &native,
        &group,
        447,
        &json!({"v": "marmot-push-v1", "tokens": [gossip_entry(&record)]}).to_string(),
    )
    .await;
    let _gossip = post_to(sender, json!({"op": "sync"}));
    let delivered = post_to(
        sender,
        json!({
            "op": "deliver",
            "operationId": "public-alert",
            "text": "public-alert",
            "publish": true
        }),
    );
    assert_eq!(
        delivered["messagePhase"], "relay_accepted",
        "message publication failed: {delivered}"
    );
    assert_eq!(
        delivered["pushPhase"], "relay_accepted",
        "trigger publication failed: {delivered}"
    );
    assert_eq!(delivered["projectId"], sender, "{delivered}");
    let message_id = delivered["messageEventId"].clone();
    let event = retrieve_public_event(
        &worker_dir,
        &relays,
        json!({"kinds": [445], "ids": [message_id]}),
    );
    assert_eq!(
        native.ingest(retrieved_transport(event)).await.unwrap(),
        ["public-alert"]
    );
    let trigger = retrieve_public_event(
        &worker_dir,
        &relays,
        json!({"kinds": [1059], "ids": [delivered["pushEventId"]]}),
    );
    let trigger: nostr::prelude::Event = serde_json::from_value(trigger).unwrap();
    trigger.verify().unwrap();
    let opened = UnwrappedGift::from_gift_wrap(&server_keys, &trigger).unwrap();
    assert_eq!(opened.rumor.kind, Kind::Custom(446));

    stop_child(&mut workerd);
    assert!(port_closed(standalone_port()));
    workerd = start_workerd(&worker_dir, &persist);
    workerd_guard.0 = workerd.id();
    let reconciled = post_to(
        sender,
        json!({
            "op": "reconcile",
            "operationId": "public-alert",
            "publish": true
        }),
    );
    assert_eq!(
        reconciled["messageEventId"], message_id,
        "restart changed the message: {reconciled}"
    );
    assert_eq!(reconciled["messagePhase"], "relay_accepted", "{reconciled}");
    let second = post_to(
        sender,
        json!({
            "op": "deliver",
            "operationId": "public-alert-2",
            "text": "public-alert-2",
            "publish": true
        }),
    );
    assert_eq!(
        second["messagePhase"], "relay_accepted",
        "second message failed: {second}"
    );
    assert_ne!(second["messageEventId"], message_id, "{second}");
    let event = retrieve_public_event(
        &worker_dir,
        &relays,
        json!({"kinds": [445], "ids": [second["messageEventId"]]}),
    );
    assert_eq!(
        native.ingest(retrieved_transport(event)).await.unwrap(),
        ["public-alert-2"]
    );

    eprintln!(
        "public_relay={} message={} push={} second={}",
        relays[0], delivered["messageEventId"], delivered["pushEventId"], second["messageEventId"]
    );
    stop_child(&mut workerd);
    std::mem::forget(workerd_guard);
}

fn capacity_sample(sender: &str, stage: &str) -> Value {
    let started = Instant::now();
    let result = post_to(sender, json!({"op": "readiness"}));
    let capacity = result["storageCapacity"].clone();
    if result["storageFormat"].as_str().is_some_and(|format| format.starts_with("granular_publications")) {
        assert!(capacity["granularProtocolSealedBytes"]["used"].as_u64().unwrap() > 0);
        assert!(capacity["granularAuthorityBytes"]["used"].as_u64().unwrap() > 0);
    } else {
        assert!(capacity["plainSnapshotBytes"]["used"].as_u64().unwrap() > 0);
        assert!(capacity["sealedSnapshotBytes"]["used"].as_u64().unwrap() > 0);
    }
    eprintln!("capacity sample: {stage} ({} ms) {capacity}", started.elapsed().as_millis());
    capacity
}

fn wait_for_recipient_tokens(sender: &str, relay: &str, count: u64) {
    for _ in 0..12 {
        post_to(sender, json!({"op": "sync", "relays": [relay]}));
        if post_to(sender, json!({"op": "readiness"}))["recipientTokenCount"] == count {
            return;
        }
    }
    panic!("recipient token directory did not converge to {count}");
}

fn retrieve_public_event(worker_dir: &Path, relays: &[&str], filter: Value) -> Value {
    for _ in 0..4 {
        for relay in relays {
            if let Some(event) = query_relay(worker_dir, relay, &filter).into_iter().next() {
                return event;
            }
        }
        thread::sleep(Duration::from_millis(250));
    }
    panic!("public relay retrieval returned no matching event");
}

fn post_to(sender: &str, body: Value) -> Value {
    let bytes = serde_json::to_vec(&body).unwrap();
    let (status, text) = post_raw(standalone_port(), sender, &bytes, true);
    assert_eq!(status, 200, "{}: {text}", body["op"]);
    serde_json::from_str(&text).unwrap_or_else(|_| panic!("{text}"))
}

fn token_record(
    group_hex: &str,
    member: &str,
    leaf: u32,
    server: &str,
    relay_url: &str,
    plaintext: &[u8],
    encrypted: &[u8],
) -> TokenRecord {
    TokenRecord {
        group_id_hex: group_hex.to_owned(),
        member_id_hex: member.to_owned(),
        leaf_index: leaf,
        platform: Platform::Fcm,
        token_fingerprint: push::token_fingerprint(Platform::Fcm, plaintext),
        server_pubkey_hex: server.to_owned(),
        relay_hint: Some(relay_url.to_owned()),
        owner_ts: 1_700_000_000,
        encrypted_token: encrypted.to_vec(),
        owner_sig: String::new(),
        removed: false,
    }
}

fn gossip_entry(record: &TokenRecord) -> Value {
    json!({
        "member_id_hex": record.member_id_hex,
        "leaf_index": record.leaf_index,
        "platform": record.platform.name(),
        "token_fingerprint": record.token_fingerprint,
        "server_pubkey_hex": record.server_pubkey_hex,
        "relay_hint": record.relay_hint,
        "encrypted_token": base64::engine::general_purpose::STANDARD.encode(&record.encrypted_token),
        "owner_ts": record.owner_ts,
        "owner_sig": record.owner_sig
    })
}

async fn publish_gossip(
    worker_dir: &Path,
    relay_url: &str,
    persist: &Path,
    native: &OfficialRecipient,
    group: &cgka_traits::GroupId,
    kind: u64,
    content: &str,
) {
    let message = native.send_app(group, kind, content).await.expect("gossip");
    publish_value(
        worker_dir,
        relay_url,
        persist,
        &serde_json::to_value(&message).unwrap(),
    );
}

fn publish_value(worker_dir: &Path, relay_url: &str, persist: &Path, message: &Value) {
    let event = if message.get("payload").is_some() {
        nostr_event(message)
    } else {
        message.clone()
    };
    let path = persist.join(format!(
        "event-{}.json",
        event["id"].as_str().unwrap_or("event")
    ));
    fs::write(&path, serde_json::to_vec(&event).unwrap()).unwrap();
    let published = Command::new("node")
        .arg(worker_dir.join("publish-event.mjs"))
        .arg(relay_url)
        .arg(&path)
        .output()
        .expect("publish");
    assert!(
        published.status.success(),
        "{} {}",
        String::from_utf8_lossy(&published.stdout),
        String::from_utf8_lossy(&published.stderr)
    );
}

async fn publish_key_package(
    worker_dir: &Path,
    relay_url: &str,
    persist: &Path,
    native: &OfficialRecipient,
) {
    publish_device_key_package(worker_dir, relay_url, persist, native, "watchdog").await;
}

async fn publish_device_key_package(
    worker_dir: &Path,
    relay_url: &str,
    persist: &Path,
    native: &OfficialRecipient,
    slot: &str,
) -> String {
    let package = native.fresh_key_package().await.expect("key package");
    let digest = hex::encode(sha2::Sha256::digest(&package.bytes));
    let key_event = EventBuilder::new(
        Kind::Custom(30443),
        base64::engine::general_purpose::STANDARD.encode(&package.bytes),
    )
    .tags([
        Tag::custom("d", [slot.to_owned()]),
        Tag::custom("client", ["nostr-watchdog".to_owned()]),
        Tag::custom("mls_protocol_version", ["1.0".to_owned()]),
        Tag::custom("i", [digest]),
    ])
    .custom_created_at(Timestamp::now())
    .finalize(native.keys())
    .expect("sign key package");
    key_event.verify().expect("key package verifies");
    publish_value(
        worker_dir,
        relay_url,
        persist,
        &serde_json::to_value(&key_event).unwrap(),
    );
    key_event.id.to_hex()
}

fn gift_wraps(worker_dir: &Path, relay_url: &str) -> Vec<Value> {
    query_relay(
        worker_dir,
        relay_url,
        &json!({"kinds": [1059], "limit": 10}),
    )
}

#[tokio::test]
#[ignore = "requires workerd bundles for both the current worker and the deployed legacy baseline"]
async fn legacy_key_package_repairs_real_retirement_across_distinct_builds() {
    use marmot_worker_runtime::Session;

    let _standalone = choose_standalone_port();
    let worker_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    let baseline = PathBuf::from(std::env::var_os("MARMOT_LEGACY_KEY_PACKAGE_WORKER")
        .expect("set MARMOT_LEGACY_KEY_PACKAGE_WORKER to the built v0.5.1 worker directory"));
    assert_ne!(baseline.canonicalize().unwrap(), worker_dir.canonicalize().unwrap());
    write_dev_vars(&baseline);
    write_dev_vars(&worker_dir);
    let persist = TestDirectory::new();
    let relay = start_relay(&worker_dir);
    let _relay = KillProcess(relay.child.id());
    let recovery_relay = start_relay(&worker_dir);
    let _recovery_relay = KillProcess(recovery_relay.child.id());
    let repeat_relay = start_relay(&worker_dir);
    let _repeat_relay = KillProcess(repeat_relay.child.id());
    let mut workerd = start_workerd(&baseline, &persist.0);
    let mut guard = KillProcess(workerd.id());
    let peer = OfficialRecipient::generate().unwrap();
    let onboard = post(json!({"op":"onboard", "generateTestIdentity":true, "projectId":SENDER,
        "operationId":"onboard", "recipient":peer.public_key_hex(), "relays":[relay.url]}));
    let pubkey = onboard["pubkey"].as_str().unwrap();
    let first = post(json!({"op":"key_package", "publish":true, "relays":[relay.url]}));
    let first_event = &first["event"];
    assert_eq!(query_relay(&worker_dir, &relay.url, &json!({"kinds":[30443]})), [first_event.clone()]);
    assert_eq!(post(json!({"op":"readiness"}))["keyPackagePublished"], true);

    // Keep an undelivered Welcome created from the original public KeyPackage.
    let historical_package = Session::key_package_from_relay_event(first_event, pubkey).unwrap();
    let inviter = Session::generate().unwrap();
    inviter.configure("delayed-peer", pubkey, std::slice::from_ref(&relay.url), false).unwrap();
    let (later_group, mut delayed) = inviter.create_group(
        "delayed-welcome", "delayed welcome", vec![historical_package], vec![relay.url.clone()],
    ).await.unwrap();
    let delayed_welcome = serde_json::to_value(delayed.remove(0)).unwrap();

    let member = peer.fresh_key_package().await.unwrap();
    let group = post(json!({"op":"create_group", "operationId":"initial-group", "relays":[relay.url],
        "members":[{"bytesHex":hex::encode(&member.bytes), "protocolProfile":"current", "eventIdHex":"44".repeat(32)}]}));
    let group_id = group["groupIdHex"].as_str().unwrap();
    let welcome = serde_json::from_value(group["welcomes"][0].clone()).unwrap();
    peer.join_welcome(welcome).await.unwrap();
    for index in 0..65 {
        let operation = format!("retirement-pressure-{index}");
        let prepared = post(json!({"op":"send","operationId":operation,"groupIdHex":group_id,"text":"fixture"}));
        let receipt = post(json!({"op":"phase2a_receipt","operationId":operation,"message":{
            "eventId":prepared["messageEventId"], "outcome":"rejected", "relay":relay.url, "attemptId":operation, "role":"message"}}));
        assert_eq!(receipt["phase"], "rejected");
    }
    let inspect = |operation| post(json!({"op":"inspect_operation", "operationId":operation}));
    let canonical_fact = || {
        let mut view = inspect("key-package");
        view.as_object_mut().unwrap().remove("checkedAt");
        view
    };
    let retired = canonical_fact();
    assert_eq!(retired["evidence"], "retired", "{retired}");
    assert_eq!(retired["messagePhase"], "relay_accepted");
    assert_eq!(inspect("key-package:recovery")["admission"], "absent");
    assert_eq!(post(json!({"op":"readiness"}))["keyPackagePublished"], false);
    let maintenance = |url: &str| json!({"op":"maintain", "publish":true, "relays":[url]});
    let (status, error) = post_status(maintenance(&recovery_relay.url));
    assert_eq!(status, 400, "{error}");
    assert!(error.contains("retired"), "{error}");

    stop_child(&mut workerd);
    assert!(port_closed(standalone_port()));
    workerd = start_workerd(&worker_dir, &persist.0);
    guard.0 = workerd.id();
    let rolled_back = post_status(json!({"op":"maintain","publish":true,"relays":[recovery_relay.url],"fault":"before_store"}));
    assert_eq!(rolled_back.0, 400, "{rolled_back:?}");
    assert_eq!(inspect("key-package:recovery")["admission"], "absent");
    assert!(query_relay(&worker_dir, &recovery_relay.url, &json!({"kinds":[30443]})).is_empty());
    let recovery = post(maintenance(&recovery_relay.url));
    let recovered_event = &recovery["event"];
    assert_eq!(recovery["operationId"], "key-package:recovery");
    assert_eq!(recovery["pubkey"], pubkey);
    assert_ne!(first_event["id"], recovered_event["id"]);
    assert_eq!(query_relay(&worker_dir, &recovery_relay.url, &json!({"kinds":[30443]})), [recovered_event.clone()]);
    assert_eq!(canonical_fact(), retired);
    let readiness = post(json!({"op":"readiness"}));
    assert_eq!(readiness["keyPackagePublished"], true, "{readiness}");
    assert_eq!(readiness["storageCapacity"]["sealedSnapshotBytes"]["limit"], 1_500_000);
    assert_eq!(readiness["groupIdHex"], group_id);
    assert_eq!(readiness["pubkey"], pubkey);

    stop_child(&mut workerd);
    assert!(port_closed(standalone_port()));
    workerd = start_workerd(&worker_dir, &persist.0);
    guard.0 = workerd.id();
    let repeat = post(maintenance(&repeat_relay.url));
    assert_eq!(&repeat["event"], recovered_event);
    assert_eq!(query_relay(&worker_dir, &repeat_relay.url, &json!({"kinds":[30443]})), [recovered_event.clone()]);
    assert_eq!(post(json!({"op":"join_welcome","welcome":delayed_welcome}))["joined"], true);
    let delayed_chat = inviter.send_chat("delayed-chat", &later_group, "delayed bundle still works").await.unwrap();
    assert_eq!(post(json!({"op":"ingest","message":delayed_chat}))["chats"], json!(["delayed bundle still works"]));

    // The original binary opens current MWDO state and still talks to the
    // established peer. Its readiness and trim rules predate this repair.
    stop_child(&mut workerd);
    assert!(port_closed(standalone_port()));
    workerd = start_workerd(&baseline, &persist.0);
    guard.0 = workerd.id();
    assert_eq!(canonical_fact(), retired);
    assert_eq!(inspect("key-package:recovery")["messageEventId"], recovered_event["id"]);
    let after_rollback = post(json!({"op":"send","operationId":"after-code-rollback",
        "groupIdHex":group_id,"text":"existing conversation after rollback"}));
    let message = serde_json::from_value(after_rollback["message"].clone()).unwrap();
    assert_eq!(peer.ingest(message).await.unwrap(), ["existing conversation after rollback"]);

    if std::env::var_os("MARMOT_INTEROP_MWG5_RECOVERY").is_some() {
        stop_child(&mut workerd);
        workerd = start_workerd(&worker_dir, &persist.0);
        guard.0 = workerd.id();
        let migrate = |step| post(json!({"op":"phase2a_migration","text":step}));
        assert_eq!(migrate("stage")["staged"], true);
        let mut ready = false;
        for _ in 0..96 {
            let progress = migrate("validate_history");
            assert_eq!(progress["protocolBytesRead"], 0);
            if progress["historyReady"] == true {
                ready = true;
                break;
            }
        }
        assert!(ready);
        assert_eq!(migrate("promote")["format"], "granular");
        let mut ready = false;
        for _ in 0..96 {
            if post(json!({"op":"phase2a_history","text":"stage"}))["ready"] == true {
                ready = true;
                break;
            }
        }
        assert!(ready);
        assert_eq!(post(json!({"op":"phase2a_history","text":"promote","message":{
            "segmentedAttempts":true,"indexedAttempts":true,"indexedOutcomes":true
        }}))["active"], true);
        stop_child(&mut workerd);
        workerd = start_workerd(&worker_dir, &persist.0);
        guard.0 = workerd.id();
        let granular_relay = start_relay(&worker_dir);
        let _granular_relay = KillProcess(granular_relay.child.id());
        let again = post(maintenance(&granular_relay.url));
        assert_eq!(&again["event"], recovered_event);
        assert_eq!(query_relay(&worker_dir, &granular_relay.url, &json!({"kinds":[30443]})), [recovered_event.clone()]);
        assert_eq!(canonical_fact(), retired);
        let ready = post(json!({"op":"readiness"}));
        assert_eq!(ready["keyPackagePublished"], true);
        let expiry = ready["recoveryKeyPackageExpiresAt"].as_u64().unwrap();
        assert!(expiry > marmot_worker_runtime::clock::unix_secs());
    }
    drop(guard);
    let _ = workerd.wait();
}

fn query_relay(worker_dir: &Path, relay_url: &str, filter: &Value) -> Vec<Value> {
    let script = r#"
import { WebSocket } from "ws";
const ws = new WebSocket(process.argv[1]);
const timer = setTimeout(() => process.exit(1), 5000);
ws.on("open", () => ws.send(JSON.stringify(["REQ", "s", JSON.parse(process.argv[2])])));
ws.on("message", (data) => {
  const msg = JSON.parse(data.toString());
  if (msg[0] === "EVENT") console.log(JSON.stringify(msg[2]));
  if (msg[0] === "EOSE") {
    clearTimeout(timer);
    ws.close();
  }
});
"#;
    let output = Command::new("node")
        .current_dir(worker_dir)
        .args([
            "--input-type=module",
            "-e",
            script,
            relay_url,
            &filter.to_string(),
        ])
        .output()
        .expect("query relay");
    assert!(
        output.status.success(),
        "relay query failed: {:?}",
        output.status
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).expect("relay event"))
        .collect()
}

struct KillProcess(u32);

impl Drop for KillProcess {
    fn drop(&mut self) {
        let _ = Command::new("kill")
            .args(["-KILL", "--", &format!("-{}", self.0)])
            .status();
    }
}

struct Relay {
    child: Child,
    url: String,
    http: String,
}

fn start_relay(worker_dir: &Path) -> Relay {
    start_relay_with(worker_dir, None)
}

fn start_relay_with(worker_dir: &Path, fault: Option<&str>) -> Relay {
    let mut command = Command::new("node");
    command
        .current_dir(worker_dir)
        .arg(worker_dir.join("relay-fixture.mjs"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    if let Some(fault) = fault {
        command.env("RELAY_FAULT", fault);
    }
    let mut child = command.spawn().expect("fixture relay");
    let mut url = String::new();
    let stdout = child.stdout.take().unwrap();
    let mut reader = std::io::BufReader::new(stdout);
    std::io::BufRead::read_line(&mut reader, &mut url).expect("relay port");
    let url = url.trim().to_owned();
    let http = url.replacen("ws://", "http://", 1);
    Relay { child, url, http }
}

fn start_workerd(worker_dir: &Path, persist: &Path) -> Child {
    start_workerd_configured(worker_dir, persist, false)
}

fn start_workerd_configured(worker_dir: &Path, persist: &Path, compatible_only: bool) -> Child {
    'bind: for attempt in 0..3 {
        let log_path = persist.join("wrangler.log");
        let log = File::create(&log_path).expect("wrangler log");
        let mut command = Command::new(worker_dir.join("node_modules/.bin/wrangler"));
        command
            .current_dir(worker_dir)
            .env("WRANGLER_SEND_METRICS", "false")
            .env("CLOUDFLARE_CF_FETCH_ENABLED", "false")
            .args([
                "dev",
                "--config",
                "wrangler.toml",
                "--port",
                &standalone_port().to_string(),
                "--inspector-port",
                "0",
                "--ip",
                "127.0.0.1",
                "--persist-to",
                &persist.display().to_string(),
                "--var",
                if compatible_only { "MARMOT_ALLOW_LOOPBACK:0" } else { "MARMOT_ALLOW_LOOPBACK:1" },
                "--local-protocol",
                if compatible_only { "https" } else { "http" },
                "--show-interactive-dev-session",
                "false",
            ])
            .stdout(Stdio::from(log.try_clone().expect("log")))
            .stderr(Stdio::from(log))
            .process_group(0);
        let mut child = command.spawn().expect("wrangler");
        let started = Instant::now();
        loop {
            let text = fs::read_to_string(&log_path).unwrap_or_default();
            if text.contains("Ready on") {
                return child;
            }
            let port_busy = text.contains("EADDRINUSE") || text.contains("Address already in use");
            if port_busy && attempt < 2 {
                stop_child(&mut child);
                let port = standalone_port();
                select_standalone_port();
                eprintln!("Wrangler could not bind port {port}; retrying on {}", standalone_port());
                continue 'bind;
            }
            if port_busy || text.contains("Build failed") || started.elapsed() > Duration::from_secs(60) {
                stop_child(&mut child);
                panic!("{text}");
            }
            thread::sleep(Duration::from_millis(200));
        }
    }
    unreachable!("a Wrangler bind failure on the last attempt reports its log")
}

fn stop_child(child: &mut Child) {
    let pid = child.id();
    let _ = Command::new("kill")
        .args(["-KILL", "--", &format!("-{pid}")])
        .status();
    let _ = child.kill();
    let _ = child.wait();
}

fn choose_standalone_port() -> MutexGuard<'static, ()> {
    let guard = STANDALONE_FIXTURE
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    select_standalone_port();
    guard
}

fn select_standalone_port() {
    let socket = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    STANDALONE_PORT.store(socket.local_addr().unwrap().port(), Ordering::SeqCst);
}

fn standalone_port() -> u16 {
    STANDALONE_PORT.load(Ordering::SeqCst)
}

fn port_closed(port: u16) -> bool {
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(10) {
        if TcpStream::connect(("127.0.0.1", port)).is_err() {
            return true;
        }
        thread::sleep(Duration::from_millis(100));
    }
    false
}

fn write_dev_vars(worker_dir: &Path) {
    fs::write(
        worker_dir.join(".dev.vars"),
        "MARMOT_STORAGE_KEY=00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff\nMARMOT_OPERATOR_TOKEN=local-test-token\n",
    )
    .expect("dev vars");
}

fn endpoint() -> String {
    format!(
        "http://127.0.0.1:{}/marmot?sender={SENDER}",
        standalone_port()
    )
}

fn post(body: Value) -> Value {
    let (status, text) = post_status(body.clone());
    assert_eq!(status, 200, "{}: {text}", body["op"]);
    serde_json::from_str(&text).unwrap_or_else(|_| panic!("{text}"))
}

fn post_status(body: Value) -> (u16, String) {
    let bytes = serde_json::to_vec(&body).unwrap();
    post_raw(standalone_port(), SENDER, &bytes, true)
}

fn post_raw(port: u16, sender: &str, body: &[u8], authorized: bool) -> (u16, String) {
    if sender == "phase2b-attempts" {
        if let Ok(url) = std::env::var("MARMOT_ISOLATED_QUALIFICATION_URL") {
            assert!(url.starts_with("https://marmot-qualification-") && url.ends_with(".workers.dev"));
            static HOSTED_REQUESTS: AtomicU64 = AtomicU64::new(0);
            assert!(HOSTED_REQUESTS.fetch_add(1, Ordering::SeqCst) < 1_500, "hosted qualification request budget");
            use std::io::Write as _;
            let token = std::env::var("MARMOT_ISOLATED_QUALIFICATION_TOKEN").unwrap();
            assert!(token.len() == 64 && token.bytes().all(|byte| byte.is_ascii_hexdigit()));
            let mut request = Command::new("curl")
                .args(["-sS", "-w", "\n%{http_code}", "--max-time", "25", "--config", "-",
                    "-H", "content-type: application/json"])
                .arg(&url)
                .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
            {
                let input = request.stdin.as_mut().unwrap();
                // Curl reads the body from a protected file in the hosted test.
                // Keep the secret in the config stream and out of argv.
                if authorized {
                    writeln!(input, "header = \"authorization: Bearer {token}\"").unwrap();
                }
                let upload = TestDirectory::new();
                let path = upload.0.join("synthetic-body.json");
                fs::write(&path, body).unwrap();
                writeln!(input, "data-binary = \"@{}\"", path.display()).unwrap();
                let output = request.wait_with_output().unwrap();
                let text = std::str::from_utf8(&output.stdout).unwrap();
                let (body, status) = text.rsplit_once('\n').unwrap_or((text, "0"));
                return (status.trim().parse().unwrap_or(0), body.to_owned());
            }
        }
    }
    static REQUESTS: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "marmot-request-{}-{}.json",
        std::process::id(),
        REQUESTS.fetch_add(1, Ordering::Relaxed)
    ));
    fs::write(&path, body).unwrap();
    let mut command = Command::new("curl");
    command.args([
        "-sS",
        "-w",
        "\n%{http_code}",
        "--max-time",
        "180",
        "-X",
        "POST",
        &format!("http://127.0.0.1:{port}/marmot?sender={sender}"),
        "-H",
        "content-type: application/json",
        "--data-binary",
        &format!("@{}", path.display()),
    ]);
    if authorized {
        command
            .arg("-H")
            .arg(format!("authorization: Bearer {TOKEN}"));
    }
    let output = command.output().expect("curl");
    let _ = fs::remove_file(&path);
    let text = String::from_utf8_lossy(&output.stdout).to_string();
    let (body, status) = text.rsplit_once('\n').unwrap_or((&text, "0"));
    (status.trim().parse().unwrap_or(0), body.to_owned())
}

fn remove_historical_record(persist: &Path, operation: &str, adaptive: bool) {
    let script = r#"
import pathlib, sqlite3, sys
for path in pathlib.Path(sys.argv[1], 'v3', 'do').rglob('*.sqlite'):
    with sqlite3.connect(path) as db:
        if db.execute("SELECT 1 FROM sqlite_master WHERE name = 'marmot_operation'").fetchone():
            statement = ("DELETE FROM marmot_granular WHERE family = 'history_fact' AND name = ?" if sys.argv[3] == '1'
                         else 'DELETE FROM marmot_operation WHERE alert_id = ?')
            deleted = db.execute(statement, (sys.argv[2],)).rowcount
            if deleted:
                break
else:
    raise RuntimeError('fixture historical record missing')
"#;
    assert!(Command::new("python3")
        .args(["-c", script, persist.to_str().unwrap(), operation, if adaptive { "1" } else { "0" }])
        .status()
        .unwrap()
        .success());
}

fn relay_stats(http: &str) -> Value {
    let output = Command::new("curl")
        .args(["-sS", "--max-time", "5", &format!("{http}/stats")])
        .output()
        .expect("relay stats");
    serde_json::from_slice(&output.stdout).unwrap_or(json!({}))
}

fn group_from_hex(hex_id: &str) -> cgka_traits::GroupId {
    cgka_traits::GroupId::new(hex::decode(hex_id).expect("group hex"))
}

fn nostr_event(message: &Value) -> Value {
    let bytes: Vec<u8> = serde_json::from_value(message["payload"].clone()).expect("payload bytes");
    serde_json::from_slice(&bytes).expect("nostr event")
}
#[tokio::test]
#[ignore = "requires both worker bundles and the local Wrangler dependencies"]
async fn scheduled_incident_reaches_official_recipient_via_combined_worker() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let worker_dir = root.join("crates/watchdog-marmot-worker/worker");
    let wrangler = worker_dir.join("node_modules/.bin/wrangler");
    let scratch = TestDirectory::new();
    let persist = scratch.0.join("state");
    let operational = scratch.0.join("operational.toml");
    let qualify_retained_migration = std::env::var("MARMOT_INTEROP_RETAINED_MIGRATION").as_deref() == Ok("1");
    let production = root.join("crates/watchdog-worker/production.mjs").canonicalize().unwrap();
    let main = if qualify_retained_migration {
        let entry = scratch.0.join("retained-migration.mjs");
        let module = serde_json::to_string(production.to_str().unwrap()).unwrap();
        fs::write(&entry, format!(r#"
import production, {{ MarmotSender }} from {module};
export {{ MarmotSender }};
export default {{
    scheduled: production.scheduled,
    fetch(request, env, ctx) {{
        const url = new URL(request.url);
        if (url.pathname === "/phase3-fixture-marmot" && url.hostname === "127.0.0.1") {{
            url.pathname = "/marmot";
            return env.MARMOT_SENDER.get(env.MARMOT_SENDER.idFromName(url.searchParams.get("sender")))
                .fetch(new Request(url, request));
        }}
        return production.fetch(request, env, ctx);
    }},
}};
"#)).unwrap();
        entry
    } else { production };
    let recipient = OfficialRecipient::generate().unwrap();
    let second_device = recipient.second_device().unwrap();
    let other_recipient = OfficialRecipient::generate().unwrap();
    let sender = Keys::generate();
    let other_sender = Keys::generate();
    let server = Keys::generate();
    let interrupted_server = Keys::generate();
    let relay = start_relay(&worker_dir);
    let _relay_guard = KillProcess(relay.child.id());

    let mut catalog: Value = serde_json::from_str(include_str!("../../../../examples/orders/catalog.json")).unwrap();
    // This two-recipient fixture has its own readiness contract and a second sender.
    catalog["monitors"][0]["http"]["path"] = json!("/healthcheck");
    catalog["monitors"][0]["http"]["predicates"][0]["equals"] = json!("ok");
    catalog["projects"].as_array_mut().unwrap().push(json!({
        "id": "nostrmash", "name": "NostrMash", "senderSecret": "NOSTRMASH_BOT_NSEC",
    }));
    // A complete config for this test. `main` and `migrations_dir` are absolute
    // because the file is written to a scratch directory.
    let config = format!(
        r#"name = "nostr-watchdog-rust-local"
main = "{main}"
compatibility_date = "2026-11-22"
compatibility_flags = ["nodejs_compat", "disallow_importable_env"]

[limits]
cpu_ms = 30000

[[d1_databases]]
binding = "DB"
database_name = "nostr-watchdog-rust-local"
database_id = "00000000-0000-4000-8000-0000000000aa"
migrations_dir = "{migrations}"

[vars]
ENVIRONMENT = "test"
WATCHDOG_CATALOG = '{catalog}'
WATCHDOG_ENABLED = "true"
ALERTS_ENABLED = "true"
ENABLE_MARMOT = "true"
ENABLE_ORDERS_API = "true"
PRIVATE_NETWORK_PROFILE = "true"
ORDERS_READY_URL = "{fixture}/healthcheck"
CHECK_TIMEOUT_MS = "5000"
MARMOT_ALLOW_LOOPBACK = "1"
MARMOT_BOOTSTRAP_RELAYS = "{relay}"
ENABLE_NIP17 = "false"

[[durable_objects.bindings]]
name = "MARMOT_SENDER"
class_name = "MarmotSender"

[[migrations]]
tag = "test-v1"
new_sqlite_classes = ["MarmotSender"]
"#,
        main = main.display(),
        migrations = root.join("migrations").display(),
        fixture = relay.http,
        relay = relay.url,
    );
    fs::write(operational.as_path(), config).unwrap();
    let recipients = json!({
        "orders": recipient.keys().public_key().to_bech32().unwrap(),
        "nostrmash": other_recipient.public_key_hex(),
    });
    let storage_key = Keys::generate().secret_key().to_secret_hex();
    fs::write(scratch.0.join(".dev.vars"), format!(
        "OPERATOR_TOKEN={TOKEN}\nMARMOT_OPERATOR_TOKEN={TOKEN}\nMARMOT_STORAGE_KEY={storage_key}\nORDERS_BOT_NSEC={}\nNOSTRMASH_BOT_NSEC={}\nPROJECT_RECIPIENTS='{}'\nTELEGRAM_CRITICAL_MODE=nostr_fallback\nTELEGRAM_BOT_TOKEN=local-fixture\nTELEGRAM_CHAT_IDS='{{\"orders\":\"1\"}}'\nWATCHDOG_TEST_TELEGRAM_ENDPOINT={}/telegram\n",
        sender.secret_key().to_bech32().unwrap(), other_sender.secret_key().to_secret_hex(), recipients, relay.http,
    )).unwrap();

    let state = persist.to_str().unwrap();
    let operational = operational.to_str().unwrap();
    let database = "nostr-watchdog-rust-local";
    assert!(
        Command::new(&wrangler)
            .args([
                "d1",
                "migrations",
                "apply",
                database,
                "--local",
                "--persist-to",
                state,
                "--config",
                operational
            ])
            .output()
            .unwrap()
            .status
            .success(),
        "apply isolated D1 migrations"
    );
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let worker_url = format!("http://127.0.0.1:{port}");
    let mut worker = start_watchdog_workerd(&wrangler, operational, state, port, &scratch.0);

    let request_onboard = |project, id| {
        worker_json(
            &format!("{worker_url}/v1/diagnostics/marmot/onboard"),
            Some(&json!({
                "projectId": project, "operationId": id,
            })),
        )
    };
    let invalid = worker_request(
        &format!("{worker_url}/v1/diagnostics/marmot/onboard"),
        Some(&json!({"projectId": "unknown-project", "operationId": "malformed-project"})),
    );
    assert!(!invalid.status.success(), "an unknown project was accepted");
    assert_eq!(
        serde_json::from_slice::<Value>(&invalid.stdout).unwrap()["error"],
        "bad_request"
    );
    let direct = worker_request(
        &format!("{worker_url}/marmot?sender=orders"),
        Some(&json!({"action": "diagnostics"})),
    );
    assert!(!direct.status.success());
    assert_eq!(
        direct.stdout, b"not_found",
        "direct Marmot requests stay private"
    );
    let diagnostics_url = format!("{worker_url}/v1/diagnostics/marmot?project=orders");
    let uninitialized = worker_json(&diagnostics_url, None);
    assert_eq!(uninitialized["authority"]["failure"]["code"], "account_uninitialized");
    assert_eq!(uninitialized["authority"]["failure"]["stage"], "open_account");
    assert_eq!(uninitialized["authority"]["failure"]["httpStatus"], 400);
    let onboard = |project, id| {
        let reply = request_onboard(project, id);
        assert_eq!(reply["connected"], true, "{reply}");
        assert_eq!(reply["engineStatus"], "account_initialized", "{reply}");
        reply
    };
    let orders = onboard("orders", "onboard-orders");
    assert_eq!(orders["accountPrefix"], &sender.public_key().to_hex()[..8]);
    let nm = onboard("nostrmash", "onboard-nm");
    assert_eq!(
        nm["accountPrefix"],
        &other_sender.public_key().to_hex()[..8]
    );
    let query = |sql: &str| {
        let output = Command::new(&wrangler)
            .args([
                "d1",
                "execute",
                database,
                "--local",
                "--persist-to",
                state,
                "--config",
                operational,
                "--json",
                "--command",
                sql,
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "D1: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()[0]["results"].clone()
    };

    let first_package = publish_device_key_package(&worker_dir, &relay.url, &scratch.0, &recipient, "first-device").await;
    let second_package = publish_device_key_package(&worker_dir, &relay.url, &scratch.0, &second_device, "second-device").await;
    publish_key_package(&worker_dir, &relay.url, &scratch.0, &other_recipient).await;
    let tick = || {
        worker_json(&format!("{worker_url}/__scheduled?cron=*+*+*+*+*"), None);
    };
    tick();
    let retrieve_welcome = |recipient: &OfficialRecipient, package: Option<&str>| {
        let mut welcomes = query_relay(
            &worker_dir,
            &relay.url,
            &json!({"kinds": [1059], "#p": [recipient.public_key_hex()]}),
        );
        if let Some(package) = package {
            welcomes.retain(|wrap| {
                let event = serde_json::from_value(wrap.clone()).unwrap();
                UnwrappedGift::from_gift_wrap(recipient.keys(), &event).unwrap().rumor.tags.iter()
                    .any(|tag| tag.as_slice().first().is_some_and(|kind| kind == "e")
                        && tag.as_slice().get(1).is_some_and(|id| id == package))
            });
        }
        assert_eq!(welcomes.len(), 1, "recipient did not independently retrieve its Welcome");
        retrieved_transport(welcomes.pop().unwrap())
    };
    let group = recipient.join_welcome(retrieve_welcome(&recipient, Some(&first_package))).await.unwrap();
    let sibling_group = second_device.join_welcome(retrieve_welcome(&second_device, Some(&second_package))).await.unwrap();
    let other_group = other_recipient.join_welcome(retrieve_welcome(&other_recipient, None)).await.unwrap();
    assert_ne!(group, other_group, "projects share a group");
    assert_eq!(group, sibling_group);
    for (device, id) in [(&recipient, &group), (&second_device, &group), (&other_recipient, &other_group)] {
        assert_eq!(device.project_chat(id).unwrap().conversation_kind, ChatConversationKind::Direct);
    }
    let plaintext = b"local-fcm-fixture";
    let server_hex = server.public_key().to_hex();
    let encrypted = push::encrypt_token(Platform::Fcm, plaintext, &server_hex).unwrap();
    let mut record = token_record(
        &hex::encode(group.as_slice()),
        &recipient.public_key_hex(),
        recipient.own_leaf(&group).unwrap(),
        &server_hex,
        &relay.url,
        plaintext,
        &encrypted,
    );
    record.owner_sig = push::sign_owner_proof(recipient.keys(), &record, false).unwrap();
    let mut other_record = token_record(
        &hex::encode(group.as_slice()),
        &recipient.public_key_hex(),
        recipient.own_leaf(&group).unwrap(),
        &interrupted_server.public_key().to_hex(),
        &relay.url,
        b"second-fcm-fixture",
        &push::encrypt_token(
            Platform::Fcm,
            b"second-fcm-fixture",
            &interrupted_server.public_key().to_hex(),
        )
        .unwrap(),
    );
    other_record.owner_sig =
        push::sign_owner_proof(recipient.keys(), &other_record, false).unwrap();
    let control = format!("{}/control", relay.http);
    worker_json(
        &control,
        Some(&json!({"interruptedRecipient": interrupted_server.public_key().to_hex()})),
    );
    publish_gossip(
        &worker_dir,
        &relay.url,
        &scratch.0,
        &recipient,
        &group,
        447,
        &json!({
            "v": "marmot-push-v1", "tokens": [gossip_entry(&record), gossip_entry(&other_record)],
        })
        .to_string(),
    )
    .await;
    let other_token = b"nostrmash-local-fixture";
    let encrypted_other = push::encrypt_token(Platform::Fcm, other_token, &server_hex).unwrap();
    let mut nostrmash_record = token_record(
        &hex::encode(other_group.as_slice()),
        &other_recipient.public_key_hex(),
        other_recipient.own_leaf(&other_group).unwrap(),
        &server_hex,
        &relay.url,
        other_token,
        &encrypted_other,
    );
    nostrmash_record.owner_sig =
        push::sign_owner_proof(other_recipient.keys(), &nostrmash_record, false).unwrap();
    publish_gossip(
        &worker_dir,
        &relay.url,
        &scratch.0,
        &other_recipient,
        &other_group,
        447,
        &json!({"v": "marmot-push-v1", "tokens": [gossip_entry(&nostrmash_record)]}).to_string(),
    )
    .await;
    // Advance the persisted synchronization interval without waiting a minute.
    query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
    tick();
    for project in ["orders", "nostrmash"] {
        let diagnostics = worker_json(
            &format!("{worker_url}/v1/diagnostics/marmot?project={project}"),
            None,
        );
        for field in [
            "welcomeAccepted",
            "recipientParticipationObserved",
            "conversationReady",
            "recipientTokenReady",
        ] {
            assert_eq!(diagnostics["authority"][field], true, "{project}: {diagnostics}");
        }
        assert_eq!(diagnostics["authority"]["activeConversationMode"], "direct");
        assert_eq!(diagnostics["authority"]["configuredConversationMode"], "direct");
        assert_eq!(diagnostics["authority"]["recipientAccounts"], 1);
        assert_eq!(diagnostics["authority"]["recipientDevices"], if project == "orders" { 2 } else { 1 });
        let capacity = &diagnostics["authority"]["storageCapacity"];
        assert!(capacity["sealedSnapshotBytes"]["used"].as_u64().unwrap() > 0);
        assert_eq!(capacity["groups"]["used"], 1);
    }
    query("UPDATE monitor_state SET last_check_at = 0");
    tick();
    let read_alerts = || {
        query(
        "SELECT a.id, a.payload_text, a.message_state, a.push_state, a.message_event_id, a.push_event_id,
                a.auth_message_submissions AS message_attempts, a.auth_push_publications, a.transport_disposition, a.evidence
         FROM alert_outbox a JOIN incidents i ON i.id = a.incident_id
         WHERE i.monitor_id = 'orders-api' AND a.destination = 'marmot'
         ORDER BY a.created_at, a.id"
    )
    };
    let fallback = || {
        query(
            "SELECT state FROM alert_outbox WHERE destination = 'telegram'
        AND logical_id LIKE 'fallback:%:open'",
        )
    };
    assert_eq!(fallback(), json!([{"state": "relay_accepted"}]));
    let first = read_alerts();
    let row = first
        .get(0)
        .expect("scheduled incident created a Marmot outbox row");
    assert_eq!(row["message_state"], "relay_accepted", "{first}");
    assert_eq!(row["push_state"], "unobservable", "{first}");
    assert_eq!(row["evidence"], "partial_push", "{first}");
    assert_eq!(row["auth_push_publications"], 2, "{first}");
    assert_eq!(row["message_attempts"], 1, "{first}");
    assert_eq!(row["transport_disposition"], "reconcile", "{first}");
    let message_id = row["message_event_id"].as_str().unwrap();
    let inspected = worker_json(
        &format!("{worker_url}/v1/outbox/{}/authority", row["id"].as_str().unwrap()),
        None,
    );
    assert_eq!(inspected["admission"], "admitted", "{inspected}");
    assert_eq!(inspected["messageEventId"], message_id, "{inspected}");
    assert_eq!(inspected["messageAttempts"], 1, "{inspected}");
    assert_eq!(inspected["conversationId"], hex::encode(group.as_slice()), "{inspected}");
    assert!(!inspected.to_string().contains(row["payload_text"].as_str().unwrap()));
    assert!(inspected.get("targets").is_none());
    let delivery = worker_json(
        &format!("{worker_url}/v1/outbox/{}", row["id"].as_str().unwrap()),
        None,
    );
    assert_eq!(delivery["transportFailure"]["code"], "notification_trigger_publication_failed");
    assert_eq!(delivery["transportFailure"]["admission"], "admitted");
    assert_eq!(delivery["transportFailure"]["httpStatus"], 200);
    assert_eq!(delivery["messageState"], "relay_accepted");
    let events = query_relay(
        &worker_dir,
        &relay.url,
        &json!({"ids": [message_id], "kinds": [445]}),
    );
    assert_eq!(events.len(), 1);
    let chats = recipient
        .ingest(retrieved_transport(events[0].clone()))
        .await
        .unwrap();
    assert_eq!(chats, [row["payload_text"].as_str().unwrap()]);
    assert_eq!(second_device.ingest(retrieved_transport(events[0].clone())).await.unwrap(), chats);
    let events = query_relay(
        &worker_dir,
        &relay.url,
        &json!({"#p": [server_hex], "kinds": [1059]}),
    );
    let trigger_id = events[0]["id"].as_str().unwrap();
    assert_eq!(events.len(), 1);
    let event: nostr::prelude::Event = serde_json::from_value(events[0].clone()).unwrap();
    event.verify().unwrap();
    let trigger = UnwrappedGift::from_gift_wrap(&server, &event).unwrap();
    assert_eq!(trigger.rumor.kind, Kind::Custom(446));
    let token_blob = base64::engine::general_purpose::STANDARD
        .decode(&trigger.rumor.content)
        .unwrap();
    assert!(token_blob
        .windows(encrypted.len())
        .any(|bytes| bytes == encrypted));

    stop_child(&mut worker.0);
    assert!(port_closed(port));
    worker_json(&control, Some(&json!({"interruptedRecipient": ""})));
    worker = start_watchdog_workerd(&wrangler, operational, state, port, &scratch.0);
    query("UPDATE alert_outbox SET next_attempt_at = 0 WHERE destination = 'marmot'");
    for _ in 0..2 {
        query("UPDATE monitor_state SET last_check_at = 0");
        tick();
    }
    assert_eq!(fallback(), json!([{"state": "relay_accepted"}]));
    let after = read_alerts();
    assert_eq!(
        after[0]["message_event_id"], first[0]["message_event_id"],
        "reconciliation changed the application message"
    );
    assert_eq!(after[0]["message_attempts"], 1);
    assert_eq!(after[0]["auth_push_publications"], 3);
    assert_eq!(after[0]["push_state"], "relay_accepted", "{after}");
    assert_eq!(after[0]["transport_disposition"], "settled", "{after}");
    assert_eq!(
        relay_stats(&relay.http)["attempts"][trigger_id],
        1,
        "an accepted trigger was retransmitted"
    );
    let later = after
        .get(1)
        .expect("a recovery alert uses the same conversation");
    assert_eq!(later["message_state"], "relay_accepted", "{after}");
    assert_ne!(later["message_event_id"], first[0]["message_event_id"]);
    let events = query_relay(
        &worker_dir,
        &relay.url,
        &json!({"ids": [later["message_event_id"]], "kinds": [445]}),
    );
    assert_eq!(events.len(), 1);
    assert_eq!(
        recipient
            .ingest(retrieved_transport(events[0].clone()))
            .await
            .unwrap(),
        [later["payload_text"].as_str().unwrap()]
    );
    let earlier_test = worker_json(
        &format!("{worker_url}/v1/diagnostics/test-alert"),
        Some(&json!({"projectId": "orders", "transport": "marmot", "dispatch": "scheduled"})),
    );
    assert_eq!(earlier_test["queueStatus"], "queued", "{earlier_test}");
    let earlier_id = earlier_test["alertId"].as_str().unwrap();
    let test_alert = worker_json(
        &format!("{worker_url}/v1/diagnostics/test-alert"),
        Some(&json!({
            "projectId": "nostrmash", "transport": "marmot", "dispatch": "scheduled"
        })),
    );
    assert_eq!(test_alert["queueStatus"], "queued", "{test_alert}");
    let waiting_id = test_alert["alertId"].as_str().unwrap();
    // Both rows are due. The older alert has already lost a turn to a
    // temporary refusal. Reproduce its reschedule without a relay outage.
    query(&format!(
        "UPDATE alert_outbox SET state = 'retrying', message_state = 'completion_unknown',
         created_at = created_at - 60000,
         next_attempt_at = (SELECT next_attempt_at FROM alert_outbox WHERE id = '{waiting_id}') + 1
         WHERE id = '{earlier_id}'"
    ));
    tick();
    let test_delivery = query(
        "SELECT id, message_state, push_state, auth_message_submissions FROM alert_outbox
         WHERE alert_class = 'test' AND project_id = 'nostrmash' AND destination = 'marmot'",
    );
    assert_eq!(test_delivery[0]["id"], test_alert["alertId"]);
    assert_eq!(test_delivery[0]["message_state"], "relay_accepted", "{test_delivery}");
    assert_eq!(test_delivery[0]["push_state"], "relay_accepted", "{test_delivery}");
    assert_eq!(test_delivery[0]["auth_message_submissions"], 1);
    let earlier = || query(&format!(
        "SELECT message_state, message_event_id, auth_message_submissions FROM alert_outbox WHERE id = '{earlier_id}'"
    ));
    assert_eq!(earlier()[0]["message_state"], "completion_unknown");
    assert!(earlier()[0]["message_event_id"].is_null());
    tick();
    assert_eq!(earlier()[0]["message_state"], "relay_accepted");
    assert_eq!(earlier()[0]["auth_message_submissions"], 1);
    let direct = hex::encode(other_group.as_slice());
    if qualify_retained_migration {
        let endpoint = format!("{worker_url}/phase3-fixture-marmot?sender=nostrmash");
        let raw = |command: Value| worker_json(&endpoint, Some(&command));
        let migrate = |step| raw(json!({"op":"phase2a_migration","text":step}));
        assert_eq!(migrate("stage")["staged"], true);
        assert!((0..96).any(|_| migrate("validate_history")["historyReady"] == true));
        assert_eq!(migrate("promote")["format"], "granular");
        assert!((0..96).any(|_| raw(json!({"op":"phase2a_history","text":"stage"}))["ready"] == true));
        assert_eq!(raw(json!({"op":"phase2a_history","text":"promote","message":{
            "segmentedAttempts":true,"indexedAttempts":true,"indexedOutcomes":true
        }}))["active"], true);
        let retained = |message| raw(json!({"op":"phase3_retained_rehearsal","message":message}));
        let source = retained(json!({"action":"preflight"}));
        assert_eq!(retained(json!({"action":"import","sourceRevision":source["sourceRevision"],
            "sourceGeneration":source["sourceGeneration"]}))["imported"], true);
    }
    let original_config = fs::read_to_string(operational).unwrap();
    let restart = |worker: &mut WatchdogWorkerd| {
        stop_child(&mut worker.0);
        assert!(port_closed(port));
        *worker = start_watchdog_workerd(&wrangler, operational, state, port, &scratch.0);
    };
    fs::write(operational, original_config.replace(
        "MARMOT_BOOTSTRAP_RELAYS =",
        "MARMOT_NOSTRMASH_CONVERSATION_MODE = \"group\"
MARMOT_NOSTRMASH_GROUP_NAME = \"NostrMash Alerts\"
MARMOT_BOOTSTRAP_RELAYS =",
    )).unwrap();
    restart(&mut worker);
    let diagnostics = || worker_json(&format!("{worker_url}/v1/diagnostics/marmot?project=nostrmash"), None)["authority"].clone();
    assert_eq!(diagnostics()["activeConversationMode"], "direct");
    assert_eq!(diagnostics()["migrationRequired"], true);
    let migration = |id, step| worker_json(
        &format!("{worker_url}/v1/diagnostics/marmot/onboard"),
        Some(&json!({"projectId": "nostrmash", "operationId": id, "migration": step})),
    );
    let package = publish_device_key_package(&worker_dir, &relay.url, &scratch.0, &other_recipient, "watchdog").await;
    worker_json(&control, Some(&json!({"interruptedRecipient": other_recipient.public_key_hex()})));
    let prepared = migration("nm-named-v1", "prepare");
    assert_eq!(prepared["messageState"], "completion_unknown", "{prepared}");
    let named = prepared["groupIdHex"].as_str().unwrap();
    assert_ne!(named, direct);
    assert_eq!(diagnostics()["conversationId"], direct);
    assert_eq!(migration("nm-named-v1", "commit")["blockedBy"], "migration_target_not_ready");
    restart(&mut worker);
    worker_json(&control, Some(&json!({"interruptedRecipient": ""})));
    let resumed = migration("nm-named-v1", "prepare");
    assert_eq!(resumed["groupIdHex"], named);
    assert_eq!(resumed["messageEventId"], prepared["messageEventId"]);
    assert_eq!(resumed["messageState"], "relay_accepted", "{resumed}");
    let migration_fixture_endpoint = format!("{worker_url}/phase3-fixture-marmot?sender=nostrmash");
    if qualify_retained_migration {
        let stale = worker_request(&migration_fixture_endpoint, Some(&json!({"op":"migrate_prepare",
            "operationId":"nm-named-v1","conversation":{"mode":"group","name":"Changed target"}})));
        assert!(!stale.status.success());
        assert!(String::from_utf8_lossy(&stale.stdout).contains("migration target differs from current conversation configuration"));
        assert_eq!(diagnostics()["conversationId"], direct);
    }
    let named_group = other_recipient.join_welcome(retrieve_welcome(&other_recipient, Some(&package))).await.unwrap();
    let named_chat = other_recipient.project_chat(&named_group).unwrap();
    assert_eq!(named_chat.conversation_kind, ChatConversationKind::Group);
    assert_eq!(named_chat.group_name, "NostrMash Alerts");
    let mut named_record = token_record(named, &other_recipient.public_key_hex(),
        other_recipient.own_leaf(&named_group).unwrap(), &server_hex, &relay.url, other_token, &encrypted_other);
    named_record.owner_sig = push::sign_owner_proof(other_recipient.keys(), &named_record, false).unwrap();
    publish_gossip(&worker_dir, &relay.url, &scratch.0, &other_recipient, &named_group, 447,
        &json!({"v": "marmot-push-v1", "tokens": [gossip_entry(&named_record)]}).to_string()).await;
    let sync = || {
        query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
        tick();
    };
    sync();
    assert_eq!(diagnostics()["pendingMigration"]["testReady"], true, "{}", diagnostics());
    assert_eq!(migration("nm-named-v1", "commit")["blockedBy"], "migration_test_pending");
    let pending_test = qualify_retained_migration.then(|| {
        let pending = worker_json(&migration_fixture_endpoint, Some(&json!({"op":"migrate_test",
            "operationId":"nm-named-v1","publish":false,"conversation":{"mode":"group","name":"NostrMash Alerts"}})));
        assert_eq!(pending["messagePhase"], "accepted_pending");
        assert_eq!(migration("nm-named-v1", "cancel")["blockedBy"], "migration_test_pending");
        pending["messageEventId"].clone()
    });
    let named_test = migration("nm-named-v1", "test");
    assert_eq!(named_test["messageState"], "relay_accepted", "{named_test}");
    assert_eq!(named_test["pushState"], "relay_accepted", "{named_test}");
    if let Some(pending_id) = pending_test { assert_eq!(named_test["messageEventId"], pending_id); }
    assert_eq!(migration("nm-named-v1", "test")["messageEventId"], named_test["messageEventId"]);
    assert_eq!(diagnostics()["conversationId"], direct);
    for _ in 0..2 {
        assert_eq!(migration("nm-named-v1", "commit")["migrationStatus"], "committed");
    }
    assert_eq!(diagnostics()["conversationId"], named);
    assert_eq!(diagnostics()["activeConversationMode"], "group");
    assert_eq!(diagnostics()["migrationRequired"], false);
    let assert_delivered = |id: &Value| {
        let row = query(&format!("SELECT message_event_id, payload_text, message_state, push_state, auth_message_submissions FROM alert_outbox WHERE id = '{}' AND destination = 'marmot'", id.as_str().unwrap()));
        assert_eq!(row[0]["message_state"], "relay_accepted", "{row}");
        assert_eq!(row[0]["push_state"], "relay_accepted", "{row}");
        assert_eq!(row[0]["auth_message_submissions"], 1, "{row}");
        let mut events = query_relay(&worker_dir, &relay.url, &json!({"ids": [row[0]["message_event_id"]], "kinds": [445]}));
        assert_eq!(events.len(), 1);
        (retrieved_transport(events.pop().unwrap()), row[0]["payload_text"].as_str().unwrap().to_owned())
    };
    let queue_test = || worker_json(
        &format!("{worker_url}/v1/diagnostics/test-alert"),
        Some(&json!({"projectId": "nostrmash", "transport": "marmot", "dispatch": "scheduled"})),
    )["alertId"].clone();
    let named_alert = queue_test();
    tick();
    let (ciphertext, text) = assert_delivered(&named_alert);
    let named_route = TransportEnvelope::GroupMessage { transport_group_id: other_recipient.group_route(&named_group).unwrap() };
    assert_eq!(ciphertext.envelope, named_route);
    assert_eq!(other_recipient.ingest(ciphertext).await.unwrap(), [text]);

    fs::write(operational, &original_config).unwrap();
    restart(&mut worker);
    assert_eq!(diagnostics()["activeConversationMode"], "group");
    assert_eq!(diagnostics()["configuredConversationMode"], "direct");
    assert_eq!(diagnostics()["migrationRequired"], true);
    if qualify_retained_migration {
        assert_eq!(migration("nm-direct-cancel", "prepare")["groupIdHex"], direct);
        sync();
        assert_eq!(migration("nm-direct-cancel", "test")["pushState"], "relay_accepted");
        assert_eq!(migration("nm-direct-cancel", "cancel")["migrationStatus"], "cancelled");
        assert_eq!(migration("nm-direct-cancel", "cancel")["migrationStatus"], "cancelled");
        assert_eq!(diagnostics()["conversationId"], named);
    }
    assert_eq!(migration("nm-direct-v2", "prepare")["groupIdHex"], direct);
    assert_eq!(migration("nm-direct-v2", "test")["blockedBy"], "migration_target_not_ready");
    sync();
    let direct_test = migration("nm-direct-v2", "test");
    assert_eq!(direct_test["pushState"], "relay_accepted", "{direct_test}");
    assert_eq!(migration("nm-direct-v2", "commit")["migrationStatus"], "committed");
    restart(&mut worker);
    assert_eq!(diagnostics()["conversationId"], direct);
    assert_eq!(diagnostics()["migrationRequired"], false);
    let direct_alert = queue_test();
    tick();
    let (ciphertext, text) = assert_delivered(&direct_alert);
    let direct_route = TransportEnvelope::GroupMessage { transport_group_id: other_recipient.group_route(&other_group).unwrap() };
    assert_eq!(ciphertext.envelope, direct_route);
    assert_eq!(other_recipient.ingest(ciphertext).await.unwrap(), [text]);
    assert_eq!(assert_delivered(&named_alert).0.envelope, named_route);
    assert_eq!(assert_delivered(&test_alert["alertId"]).0.envelope, direct_route);
    if qualify_retained_migration {
        println!("phase3_retained_conversation_migration {}", json!({"exactWelcomeRetry":true,
            "authoredTarget":true,"reusedPriorTarget":true,"testChatAndPush":true,"coldReopen":true,
            "pendingCancellationFenced":true,"settledCancellation":true,"changedTargetRefused":true}));
    }

    let health = || worker_json(&format!("{worker_url}/v1/status/transports"), None);
    let health_tick = || {
        query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name = 'transport-health'");
        tick();
    };
    health_tick();
    assert_eq!(health()["projects"][0]["transports"]["nostr"]["health"], "disabled");
    assert_eq!(health()["projects"][1]["transports"]["marmot"]["health"], "healthy");
    query("INSERT INTO alert_outbox (id, alert_class, monitor_id, project_id, dedupe_key,
        destination, severity, state, payload_text, next_attempt_at, created_at, updated_at)
        SELECT 'health-test-' || id, 'outage', 'orders-api', 'orders', 'health-test-' || id,
            'marmot', 'critical', 'failed', '', 0, 0, unixepoch() * 1000
        FROM (SELECT 1 AS id UNION ALL SELECT 2 UNION ALL SELECT 3)");
    for _ in 0..5 { health_tick(); }
    let health_rows = || query("SELECT destination, state, dedupe_key FROM alert_outbox
        WHERE alert_class = 'transport_health' AND monitor_id = 'transport-health-marmot'
        ORDER BY created_at");
    let opened = health_rows();
    assert_eq!(opened.as_array().unwrap().len(), 1, "{opened}");
    assert_eq!(opened[0]["destination"], "telegram", "{opened}");
    assert_eq!(opened[0]["state"], "relay_accepted", "{opened}");
    let transports = health()["projects"][0]["transports"].clone();
    assert_eq!(transports["marmot"]["health"], "degraded", "{transports}");
    assert_eq!(transports["marmot"]["independentChannel"], "Telegram", "{transports}");
    assert_eq!(transports["marmot"]["consecutiveUnsuccessfulOperations"], 3, "{transports}");
    let repair_test = worker_json(&format!("{worker_url}/v1/diagnostics/test-alert"),
        Some(&json!({"projectId": "orders", "transport": "marmot", "dispatch": "scheduled"})));
    tick();
    assert_delivered(&repair_test["alertId"]);
    for _ in 0..4 { health_tick(); }
    let recovered = health_rows();
    assert_eq!(recovered.as_array().unwrap().len(), 2, "{recovered}");
    assert_eq!(recovered[1]["destination"], "telegram", "{recovered}");
    assert_eq!(recovered[1]["state"], "relay_accepted", "{recovered}");
    let recovery_key = recovered[1]["dedupe_key"].as_str().unwrap();
    assert!(recovery_key.contains(":recovery:telegram:"), "{recovery_key}");

    // At retention time the accepted rows can expire before older dead letters.
    // The last confirmed receipt still proves those earlier failures were cleared.
    query("DELETE FROM alert_outbox WHERE project_id = 'orders'
        AND destination = 'marmot' AND state = 'relay_accepted'");
    for _ in 0..4 { health_tick(); }
    let quiet = health()["projects"][0]["transports"]["marmot"].clone();
    assert_eq!(quiet["health"], "healthy", "{quiet}");
    assert_eq!(quiet["consecutiveUnsuccessfulOperations"], 0, "{quiet}");
    assert_eq!(health_rows().as_array().unwrap().len(), 2);
    stop_child(&mut worker.0);

}

fn retrieved_transport(event: Value) -> TransportMessage {
    serde_json::from_value::<transport_nostr_peeler::NostrTransportEvent>(event)
        .unwrap()
        .to_transport_message()
        .unwrap()
}

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        let output = Command::new("mktemp").arg("-d").output().unwrap();
        assert!(output.status.success());
        Self(PathBuf::from(
            String::from_utf8(output.stdout).unwrap().trim(),
        ))
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        if thread::panicking() {
            eprintln!("test files: {}", self.0.display());
        } else {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

struct WatchdogWorkerd(Child);

impl Drop for WatchdogWorkerd {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            stop_child(&mut self.0);
        }
    }
}

fn start_watchdog_workerd(
    wrangler: &Path,
    operational: &str,
    state: &str,
    port: u16,
    scratch: &Path,
) -> WatchdogWorkerd {
    let log_path = scratch.join("watchdog-wrangler.log");
    let log = File::create(&log_path).unwrap();
    let mut process = WatchdogWorkerd(
        Command::new(wrangler)
            .args([
                "dev",
                "--test-scheduled",
                "--config",
                operational,
                "--port",
                &port.to_string(),
                "--inspector-port",
                "0",
                "--ip",
                "127.0.0.1",
                "--persist-to",
                state,
                "--show-interactive-dev-session",
                "false",
            ])
            .stdout(Stdio::from(log.try_clone().unwrap()))
            .stderr(Stdio::from(log))
            .process_group(0)
            .spawn()
            .unwrap(),
    );
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(45) && process.0.try_wait().unwrap().is_none() {
        if fs::read_to_string(&log_path).unwrap().contains("Ready on") {
            return process;
        }
        thread::sleep(Duration::from_millis(200));
    }
    panic!("{}", fs::read_to_string(&log_path).unwrap());
}

fn worker_json(url: &str, body: Option<&Value>) -> Value {
    worker_json_auth(url, body, TOKEN)
}

fn worker_json_auth(url: &str, body: Option<&Value>, token: &str) -> Value {
    let reply = worker_request_auth(url, body, token);
    assert!(
        reply.status.success(),
        "{}: {}",
        url,
        String::from_utf8_lossy(&reply.stdout)
    );
    serde_json::from_slice(&reply.stdout).unwrap_or(Value::Null)
}

fn worker_request(url: &str, body: Option<&Value>) -> std::process::Output {
    worker_request_auth(url, body, TOKEN)
}

fn worker_request_auth(url: &str, body: Option<&Value>, token: &str) -> std::process::Output {
    let mut curl = Command::new("curl");
    curl.args([
        "--silent",
        "--show-error",
        "--fail-with-body",
        "--max-time",
        "30",
        url,
    ]);
    curl.args(["-H", &format!("Authorization: Bearer {token}")]);
    if let Some(body) = body {
        curl.args([
            "-H",
            "Content-Type: application/json",
            "--data-binary",
            &body.to_string(),
        ]);
    }
    curl.output().unwrap()
}

const POSITIVE_OPERATOR: &str = "positive-browser-operator-token";

#[tokio::test]
#[ignore = "opens /setup in Chrome against workerd and an independent recipient decrypts the test alert"]
async fn browser_setup_sends_one_test_alert_through_the_operator_page() {
    let chrome = std::env::var("CHROME")
        .ok()
        .filter(|path| Path::new(path).is_file());
    assert!(
        chrome.is_some(),
        "CHROME must point at a browser binary for this qualification"
    );
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let production = root.join("crates/watchdog-worker/production.mjs");
    let marmot_shim = root.join("crates/watchdog-marmot-worker/worker/build/worker/shim.mjs");
    assert!(
        production.is_file() && marmot_shim.is_file(),
        "run scripts/build-production-workers.sh before this test"
    );
    let worker_dir = root.join("crates/watchdog-marmot-worker/worker");
    let wrangler = worker_dir.join("node_modules/.bin/wrangler");
    assert!(wrangler.is_file(), "npm ci in crates/watchdog-marmot-worker/worker");
    let scratch = TestDirectory::new();
    let persist = scratch.0.join("state");
    let operational = scratch.0.join("operational.toml");
    let recipient = OfficialRecipient::generate().unwrap();
    let recipient_hex = recipient.public_key_hex();
    let server = Keys::generate();
    let sender = Keys::generate();
    let relay = start_relay(&worker_dir);
    let _relay_guard = KillProcess(relay.child.id());

    let mut catalog: Value =
        serde_json::from_str(include_str!("../../../../examples/orders/catalog.json")).unwrap();
    catalog["monitors"][0]["http"]["path"] = json!("/healthcheck");
    catalog["monitors"][0]["http"]["predicates"][0]["equals"] = json!("ok");
    let config = format!(
        r#"name = "nostr-watchdog-browser-positive"
main = "{main}"
compatibility_date = "2026-11-22"
compatibility_flags = ["nodejs_compat", "disallow_importable_env"]

[limits]
cpu_ms = 30000

[[d1_databases]]
binding = "DB"
database_name = "nostr-watchdog-browser-positive"
database_id = "00000000-0000-4000-8000-0000000000cc"
migrations_dir = "{migrations}"

[vars]
ENVIRONMENT = "test"
WATCHDOG_CATALOG = '{catalog}'
WATCHDOG_ENABLED = "true"
ALERTS_ENABLED = "true"
ENABLE_MARMOT = "true"
ENABLE_ORDERS_API = "true"
PRIVATE_NETWORK_PROFILE = "true"
ORDERS_READY_URL = "{fixture}/healthcheck"
CHECK_TIMEOUT_MS = "5000"
MARMOT_ALLOW_LOOPBACK = "1"
MARMOT_BOOTSTRAP_RELAYS = "{relay}"
ENABLE_NIP17 = "false"

[[durable_objects.bindings]]
name = "MARMOT_SENDER"
class_name = "MarmotSender"

[[migrations]]
tag = "browser-positive-v1"
new_sqlite_classes = ["MarmotSender"]
"#,
        main = production.display(),
        migrations = root.join("migrations").display(),
        catalog = catalog.to_string(),
        fixture = relay.http,
        relay = relay.url,
    );
    fs::write(&operational, config).unwrap();
    let storage_key = Keys::generate().secret_key().to_secret_hex();
    let catalog_seal = Keys::generate().secret_key().to_secret_hex();
    let recipients = json!({
        "positive-orders": recipient.keys().public_key().to_bech32().unwrap(),
    });
    fs::write(
        scratch.0.join(".dev.vars"),
        format!(
            "OPERATOR_TOKEN={operator}\nMARMOT_OPERATOR_TOKEN={operator}\nMARMOT_STORAGE_KEY={storage_key}\n\
             CATALOG_SEAL_KEY={catalog_seal}\nORDERS_BOT_NSEC={sender_nsec}\nPROJECT_RECIPIENTS='{recipients}'\n\
             TELEGRAM_CRITICAL_MODE=nostr_fallback\nTELEGRAM_BOT_TOKEN=local-fixture\n\
             TELEGRAM_CHAT_IDS='{{\"positive-orders\":\"1\",\"orders\":\"1\"}}'\n",
            operator = POSITIVE_OPERATOR,
            sender_nsec = sender.secret_key().to_bech32().unwrap(),
            recipients = recipients,
        ),
    )
    .unwrap();
    let database = "nostr-watchdog-browser-positive";
    let state = persist.to_str().unwrap();
    let operational = operational.to_str().unwrap();
    assert!(
        Command::new(&wrangler)
            .args([
                "d1",
                "migrations",
                "apply",
                database,
                "--local",
                "--persist-to",
                state,
                "--config",
                operational,
            ])
            .output()
            .unwrap()
            .status
            .success(),
        "apply D1 migrations"
    );

    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let worker_url = format!("http://127.0.0.1:{port}");
    let mut worker = start_watchdog_workerd(&wrangler, operational, state, port, &scratch.0);
    let tick = |url: &str| {
        worker_json_auth(&format!("{url}/__scheduled?cron=*+*+*+*+*"), None, POSITIVE_OPERATOR)
    };
    publish_key_package(&worker_dir, &relay.url, &scratch.0, &recipient).await;

    let script = root.join("tests/setup-browser-positive.mjs");
    let browser_out = scratch.0.join("browser.out");
    let browser_err = scratch.0.join("browser.err");
    let mut browser = Command::new("node")
        .arg(&script)
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("BASE_URL", &worker_url)
        .env("OPERATOR_TOKEN", POSITIVE_OPERATOR)
        .env("RECIPIENT", &recipient_hex)
        .env("CHROME", chrome.as_ref().unwrap())
        .env("ACTIVATE_MONITORING", "true")
        .stdout(File::create(&browser_out).unwrap())
        .stderr(File::create(&browser_err).unwrap())
        .spawn()
        .expect("chrome setup");

    let query = |sql: &str| {
        let output = Command::new(&wrangler)
            .args([
                "d1",
                "execute",
                database,
                "--local",
                "--persist-to",
                state,
                "--config",
                operational,
                "--json",
                "--command",
                sql,
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "D1: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()[0]["results"].clone()
    };

    let mut group_hex = String::new();
    let mut gossiped = false;
    let mut republished_key = false;
    let mut last_onboard_nudge = Instant::now() - Duration::from_secs(30);
    let started = Instant::now();
    while browser.try_wait().unwrap().is_none() {
        assert!(
            started.elapsed() < Duration::from_secs(480),
            "browser timed out\n{}",
            fs::read_to_string(&browser_err).unwrap_or_default()
        );
        let _ = query(
            "UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'",
        );
        tick(&worker_url);
        if !republished_key && started.elapsed() > Duration::from_secs(12) && group_hex.is_empty() {
            publish_key_package(&worker_dir, &relay.url, &scratch.0, &recipient).await;
            republished_key = true;
        }
        if group_hex.is_empty() && last_onboard_nudge.elapsed() > Duration::from_secs(10) {
            last_onboard_nudge = Instant::now();
            let output = worker_request_auth(
                &format!("{worker_url}/v1/operator/onboarding?project=positive-orders"),
                None,
                POSITIVE_OPERATOR,
            );
            if let Ok(onboarding) = serde_json::from_slice::<Value>(&output.stdout) {
                let recipient_set = onboarding
                    .get("recipientKey")
                    .and_then(Value::as_str)
                    .is_some_and(|value| !value.is_empty());
                let authority = onboarding
                    .get("conversationAuthority")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if recipient_set && authority != "established" {
                    let _ = worker_request_auth(
                        &format!("{worker_url}/v1/diagnostics/marmot/onboard"),
                        Some(&json!({
                            "projectId": "positive-orders",
                            "operationId": "initial:positive-orders",
                            "replace": false
                        })),
                        POSITIVE_OPERATOR,
                    );
                }
            }
        }
        let welcomes = query_relay(
            &worker_dir,
            &relay.url,
            &json!({"kinds": [1059], "#p": [recipient_hex.clone()], "limit": 20}),
        );
        if group_hex.is_empty() {
            for wrap in welcomes {
                if let Ok(group) = recipient
                    .join_welcome(retrieved_transport(wrap))
                    .await
                {
                    group_hex = hex::encode(group.as_slice());
                    break;
                }
            }
        }
        if !group_hex.is_empty() && !gossiped {
            let group = group_from_hex(&group_hex);
            let plaintext = b"positive-browser-fcm";
            let server_hex = server.public_key().to_hex();
            let encrypted =
                push::encrypt_token(Platform::Fcm, plaintext, &server_hex).unwrap();
            let mut record = token_record(
                &group_hex,
                &recipient_hex,
                recipient.own_leaf(&group).unwrap(),
                &server_hex,
                &relay.url,
                plaintext,
                &encrypted,
            );
            record.owner_sig =
                push::sign_owner_proof(recipient.keys(), &record, false).unwrap();
            publish_gossip(
                &worker_dir,
                &relay.url,
                &scratch.0,
                &recipient,
                &group,
                447,
                &json!({"v": "marmot-push-v1", "tokens": [gossip_entry(&record)]}).to_string(),
            )
            .await;
            gossiped = true;
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    let log_tail = fs::read_to_string(scratch.0.join("watchdog-wrangler.log"))
        .unwrap_or_default()
        .chars()
        .rev()
        .take(4000)
        .collect::<String>()
        .chars()
        .rev()
        .collect::<String>();
    assert!(
        browser.wait().unwrap().success(),
        "setup browser failed: {}\nwrangler:\n{}",
        fs::read_to_string(&browser_err).unwrap_or_default(),
        log_tail
    );
    let stdout = fs::read_to_string(&browser_out).unwrap_or_default();
    let sent: Value =
        serde_json::from_str(stdout.trim()).expect("browser did not print setup result");
    let alert_id = sent["alertId"].as_str().expect("alert id");
    assert!(alert_id.starts_with("alt_"));
    assert_eq!(sent["monitoring"], "enabled");

    let rows = query(&format!(
        "SELECT payload_text, message_event_id FROM alert_outbox WHERE id = '{alert_id}'"
    ));
    let row = rows
        .get(0)
        .expect("the test alert is not in the outbox");
    let text = row["payload_text"].as_str().unwrap();
    assert!(!text.is_empty());
    let message_id = row["message_event_id"].as_str().unwrap();
    let events = query_relay(
        &worker_dir,
        &relay.url,
        &json!({"ids": [message_id], "kinds": [445]}),
    );
    assert_eq!(events.len(), 1);
    assert_eq!(
        recipient
            .ingest(retrieved_transport(events[0].clone()))
            .await
            .unwrap(),
        vec![text.to_string()]
    );

    query("UPDATE monitor_state SET last_check_at = 0 WHERE monitor_id = 'positive-orders-web'");
    for _ in 0..4 {
        tick(&worker_url);
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let checks = query(
        "SELECT COUNT(*) AS n FROM check_history WHERE monitor_id = 'positive-orders-web'",
    );
    assert!(
        checks[0]["n"].as_i64().unwrap_or(0) > 0,
        "no check history after monitoring was enabled"
    );
    stop_child(&mut worker.0);
}

#[tokio::test]
#[ignore = "requires the candidate worker bundle and local Wrangler"]
async fn granular_publications_migrate_and_commit_canonical_receipts() {
    let _standalone = choose_standalone_port();
    let worker_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    write_dev_vars(&worker_dir);
    let persist = TestDirectory::new();
    let mut server = start_phase2a(&worker_dir, &persist.0, false);
    let mut guard = KillProcess(server.id());
    let mut relay = start_relay(&worker_dir);
    let _relay_guard = KillProcess(relay.child.id());
    let peer = OfficialRecipient::generate().unwrap();
    let package = peer.fresh_key_package().await.unwrap();
    let onboard = post(json!({"op":"onboard", "generateTestIdentity":true, "operationId":"phase2a-onboard",
        "recipient":peer.public_key_hex(), "relays":[relay.url]}));
    assert_eq!(onboard["ok"], true);
    let created = post(json!({"op":"create_group", "operationId":"phase2a-welcome", "relays":[relay.url],
        "members":[{"bytesHex":hex::encode(package.bytes), "protocolProfile":"current", "eventIdHex":"37".repeat(32)}]}));
    let group = created["groupIdHex"].as_str().unwrap();
    let group_id = group_from_hex(group);
    let welcome: TransportMessage = serde_json::from_value(created["welcomes"][0].clone()).unwrap();
    assert_eq!(peer.join_welcome(welcome).await.unwrap(), group_id);
    let target = std::env::var("MARMOT_PHASE2A_FIXTURE_BYTES").ok().map(|value| value.parse::<u64>().unwrap()).unwrap_or(0);
    assert!(target <= 1_300_000);
    if target > 0 {
        let mut size = 0;
        let mut count = 0u32;
        while size < target && count < 520 {
            for _ in 0..4 {
                count += 1;
                let text = (0..24u32).map(|part| {
                    hex::encode(sha2::Sha256::digest([count.to_le_bytes(), part.to_le_bytes()].concat()))
                }).collect::<String>();
                let message = peer.send_chat(&group_id, &text).await.unwrap();
                let result = post(json!({"op":"ingest", "message":message}));
                assert_eq!(result["chats"][0], text);
            }
            let sample = post(json!({"op":"readiness"}));
            size = sample["storageCapacity"]["sealedSnapshotBytes"]["used"].as_u64().unwrap();
        }
        assert!(size >= target, "only reached {size} bytes");
        println!("phase2a-synthetic-backlog target={target} bytes={size} incoming={count}");
    }
    publish_key_package(&worker_dir, &relay.url, &persist.0, &peer).await;
    let next_group = post(json!({"op":"migrate_prepare", "operationId":"phase2a-second-group", "relays":[relay.url],
        "conversation":{"mode":"group", "name":"Second Phase 2A conversation"}}));
    let next_welcome: TransportMessage = serde_json::from_value(next_group["welcomes"][0].clone()).unwrap();
    let next_welcome_event = marmot_worker_runtime::Session::message_id_hex(&next_welcome);
    let other_group = peer.join_welcome(next_welcome).await.unwrap();
    assert_ne!(other_group, group_id);
    let send = |id: &str, text: &str| json!({"op":"send", "operationId":id, "groupIdHex":group,"text":text});
    let active = std::env::var("MARMOT_PHASE2A_ACTIVE").ok().map(|value| value.parse::<usize>().unwrap()).unwrap_or(0);
    assert!(active <= 124);
    for index in 0..active {
        let prepared = post(send(&format!("phase2a-backlog-{index}"), "unresolved fixture"));
        assert_eq!(prepared["messagePhase"], "accepted_pending");
        let event = serde_json::from_value(prepared["message"].clone()).unwrap();
        assert_eq!(peer.ingest(event).await.unwrap(), ["unresolved fixture"]);
    }
    let pending = post(send("phase2a-chat", "original event before migration"));
    let pending_protocol_update = post(json!({"op":"self_update", "operationId":"phase2a-update", "groupIdHex":group}));
    let receipt = |id: &str, event: &Value, outcome: &str, fault: &str| {
        let mut body = json!({"op":"phase2a_receipt", "operationId":id, "message":{
            "eventId":event, "outcome":outcome, "relay":relay.url, "attemptId":"phase2a-attempt", "role":"message"}});
        if !fault.is_empty() { body["fault"] = json!(fault); }
        body
    };
    let status = || post(json!({"op":"status"}));
    let migration = |action| json!({"op":"phase2a_migration", "text":action});
    let combined = std::env::var_os("MARMOT_INTEROP_COMBINED_LEGACY").is_some();
    let outcome_conversion = combined && std::env::var_os("MARMOT_INTEROP_OUTCOME_COMBINED").is_some();
    let indexed_conversion = outcome_conversion
        || combined && std::env::var_os("MARMOT_INTEROP_INDEXED_COMBINED").is_some();
    let mut migration_metrics = serde_json::Map::new();
    if combined {
        assert!(target >= 1_220_000 && active >= 16);
        let seed = Instant::now();
        for bucket in 0..256 {
            let state = post(json!({"op":"phase2a_history","text":"qualify_legacy","message":{
                "bucket":bucket,"records":256
            }}));
            assert_eq!(state["facts"], (bucket + 1) * 256);
        }
        migration_metrics.insert("seedWallMs".into(), json!(seed.elapsed().as_millis()));
    }
    let legacy_revision = status()["revision"].clone();
    let legacy_bytes = capacity_sample(SENDER, "phase2a-legacy")["sealedSnapshotBytes"]["used"].as_u64().unwrap();
    let legacy_copy = TestDirectory::new();
    stop_child(&mut server);
    copy_fixture(&persist.0, &legacy_copy.0);
    server = start_phase2a(&worker_dir, &legacy_copy.0, false);
    guard.0 = server.id();
    let started = Instant::now();
    let legacy_ack = post(receipt("phase2a-chat", &pending["messageEventId"], "relay_accepted", ""));
    println!("phase2a-legacy-ack {} {}", started.elapsed().as_millis(), legacy_ack["trace"]);
    assert_eq!(legacy_ack["phase"], "relay_accepted");
    assert_eq!(legacy_ack["trace"]["protocolWrites"], 1);
    stop_child(&mut server);
    server = start_phase2a(&worker_dir, &persist.0, false);
    guard.0 = server.id();
    assert_eq!(post(migration("partial"))["staged"], false);
    stop_child(&mut server);
    server = start_phase2a(&worker_dir, &persist.0, false);
    guard.0 = server.id();
    assert_eq!(post_status(migration("promote")).0, 400);
    assert_eq!(status()["revision"], legacy_revision);
    let started = Instant::now();
    let staged = post(migration("stage"));
    assert_eq!(staged["staged"], true);
    println!("phase2a-stage {} {}", started.elapsed().as_millis(), staged["trace"]);
    assert_eq!(post_status(migration("abort_promotion")).0, 400);
    assert_eq!(status()["revision"], legacy_revision);
    // The old authority remains writable during staging. A source change
    // invalidates its old staged generation without overwriting current data.
    let unchanged = post(json!({"op":"publication", "operationId":"phase2a-chat"}));
    assert_eq!(unchanged["message"], pending["message"]);
    let latest_source = status()["revision"].as_u64().unwrap();
    assert!(latest_source > legacy_revision.as_u64().unwrap());
    assert_eq!(post_status(migration("promote")).0, 400);
    assert_eq!(status()["revision"], latest_source);
    let stage_wall = Instant::now();
    let restaged = post(migration("stage"));
    assert_eq!(restaged["staged"], true);
    if combined {
        migration_metrics.insert("publicationStage".into(), json!({
            "wallMs":stage_wall.elapsed().as_millis(),"trace":restaged["trace"]
        }));
        let started = Instant::now();
        let mut maximum = 0;
        let mut batches = 0;
        loop {
            let step = Instant::now();
            let progress = post(migration("validate_history"));
            maximum = maximum.max(step.elapsed().as_millis());
            batches += 1;
            assert_eq!(progress["protocolBytesRead"], 0);
            assert_eq!(progress["trace"]["protocolHydrations"], 0);
            if progress["historyReady"] == true {
                assert_eq!(progress["validatedFacts"], 65_536);
                break;
            }
            assert!(batches < 2_100);
        }
        migration_metrics.insert("legacyValidation".into(), json!({
            "wallMs":started.elapsed().as_millis(),"steps":batches,
            "maxStepMs":maximum,"protocolHydrations":0,"protocolBytesRead":0
        }));
    }
    let started = Instant::now();
    let promoted = post(migration("promote"));
    assert_eq!(promoted["format"], "granular");
    println!("phase2a-promote {} {}", started.elapsed().as_millis(), promoted["trace"]);
    let mut promoted_revision = status()["revision"].as_u64().unwrap();
    assert!(promoted_revision > legacy_revision.as_u64().unwrap());
    if combined {
        migration_metrics.insert("publicationPromotion".into(), json!({
            "wallMs":started.elapsed().as_millis(),"trace":promoted["trace"]
        }));
        let mut maximum = 0;
        let mut imports = 0;
        let mut validations = 0;
        let mut import_ms = 0;
        let mut validation_ms = 0;
        let mut validation = false;
        loop {
            let step = Instant::now();
            let progress = post(json!({"op":"phase2a_history","text":"stage"}));
            let elapsed = step.elapsed().as_millis();
            maximum = maximum.max(elapsed);
            if validation {
                validations += 1;
                validation_ms += elapsed;
            } else {
                imports += 1;
                import_ms += elapsed;
            }
            validation = progress["validation"] == true;
            if progress["ready"] == true {
                assert_eq!(progress["history"]["facts"], 65_536);
                break;
            }
            assert!(imports + validations < 4_200);
        }
        migration_metrics.insert("adaptive".into(), json!({
            "importSteps":imports,"validateSteps":validations,
            "importWallMs":import_ms,"validateWallMs":validation_ms,"maxStepMs":maximum
        }));
        let started = Instant::now();
        let converted = post(json!({"op":"phase2a_history","text":"promote",
            "message":{"segmentedAttempts":true,"indexedAttempts":indexed_conversion,"indexedOutcomes":outcome_conversion}}));
        assert_eq!(converted["history"]["facts"], 65_536);
        assert_eq!(post(json!({"op":"readiness"}))["storageFormat"], if outcome_conversion {
            "granular_publications_v5_outcomes"
        } else if indexed_conversion {
            "granular_publications_v4_indexed_attempts"
        } else { "granular_publications_v3_attempts" });
        migration_metrics.insert("adaptivePromotion".into(), json!({
            "wallMs":started.elapsed().as_millis(),"history":converted["history"]
        }));
        promoted_revision = status()["revision"].as_u64().unwrap();
    }

    stop_child(&mut server);
    if let Some(old) = std::env::var_os("MARMOT_PHASE2A_LEGACY_WORKER") {
        let old_worker = PathBuf::from(old);
        write_dev_vars(&old_worker);
        let old_state = TestDirectory::new();
        copy_fixture(&persist.0, &old_state.0);
        let mut old = start_phase2a(&old_worker, &old_state.0, false);
        let old_guard = KillProcess(old.id());
        let old_status = post_status(json!({"op":"status"}));
        let old_write = post_status(send("stale-binary", "must remain absent"));
        assert_eq!(old_status.0, 400, "{old_status:?}");
        assert_eq!(old_write.0, 400, "{old_write:?}");
        assert!(old_write.1.contains("corrupt"), "{old_write:?}");
        println!("phase2a-pre-compatible-binary-rejected read={} write={}", old_status.0, old_write.0);
        stop_child(&mut old);
        std::mem::forget(old_guard);
    }
    server = start_phase2a(&worker_dir, &persist.0, false);
    guard.0 = server.id();
    let pressure = std::env::var_os("MARMOT_INTEROP_PRESSURE").is_some();
    if pressure {
        assert!(legacy_bytes < 1_500_000);
        promote_adaptive_history(SENDER, Some(15_000_000));
        promoted_revision = status()["revision"].as_u64().unwrap();
        let readiness = capacity_sample(SENDER, "phase2b-admission-pressure");
        assert!(readiness["settlementReserveBytes"].as_u64().unwrap() > 0);
        assert!(readiness["warnings"].as_array().unwrap().iter().any(|name| name == "granularAdmissionBytes"));

    }
    let stored = |id| post(json!({"op":"publication", "operationId":id}));
    assert_eq!(stored("phase2a-chat")["message"], pending["message"]);
    assert_eq!(stored("phase2a-update")["message"], pending_protocol_update["message"]);
    let integrity = post(json!({"op":"phase2a_integrity", "operationId":"phase2a-chat"}));
    if !combined {
        assert_eq!(integrity["historyStorageErrorDidNotLatchHold"], true, "{integrity}");
    }
    assert_eq!(integrity["protocolCiphertextOutsideReadinessScope"], true, "{integrity}");
    assert!(integrity.as_object().unwrap().values().all(|value| *value == true), "{integrity}");
    assert_eq!(post_status(receipt("phase2a-chat", &json!("00".repeat(32)), "relay_accepted", "")).0, 400);
    let mut unrelated_push = receipt("phase2a-chat", &json!("23".repeat(32)), "relay_accepted", "");
    unrelated_push["message"]["role"] = json!("push");
    assert_eq!(post_status(unrelated_push).0, 400);
    for fault in ["before_head", "after_receipt", "sqlite_full", "capacity_candidate"] {
        assert_eq!(post_status(receipt("phase2a-chat", &pending["messageEventId"], "relay_accepted", fault)).0, 400);
        assert_eq!(status()["revision"], promoted_revision);
        assert_ne!(stored("phase2a-chat")["messagePhase"], "relay_accepted");
    }
    let started = Instant::now();
    let ack = post(receipt("phase2a-chat", &pending["messageEventId"], "relay_accepted", ""));
    let trace = &ack["trace"];
    assert_eq!(ack["phase"], "relay_accepted");
    for field in ["protocolHydrations", "protocolSerializations", "protocolWrites", "preparedWrites"] {
        assert_eq!(trace[field], 0, "{ack}");
    }
    assert_eq!(trace["recordsWritten"], if indexed_conversion { 6 } else if combined { 5 } else { 3 }, "{ack}");
    assert!(trace["authorityBytes"].as_u64().unwrap() < 4134);
    println!("phase2a-ack {legacy_bytes} {} {trace}", started.elapsed().as_millis());
    let ready = capacity_sample(SENDER, "phase2a-granular");
    assert!(ready["publicationDebt"]["welcomeRecords"].as_u64().unwrap() >= 2);
    assert!(ready["publicationDebt"]["unresolvedBytes"].as_u64().unwrap() > 0);
    assert_eq!(ready["committedRevision"], status()["revision"]);
    if target > 0 {
        assert!(legacy_ack["trace"]["payloadWritten"].as_u64().unwrap() >= 100 * trace["payloadWritten"].as_u64().unwrap());
    }
    let prior = status()["revision"].clone();
    let duplicate = post(receipt("phase2a-chat", &pending["messageEventId"], "relay_accepted", ""));
    assert_eq!(duplicate["trace"]["recordsWritten"], 0);
    assert_eq!(status()["revision"], prior);
    assert_eq!(stored("phase2a-chat")["message"], pending["message"]);
    assert_eq!(peer.ingest(serde_json::from_value(pending["message"].clone()).unwrap()).await.unwrap(), ["original event before migration"]);
    for fault in ["before_head", "sqlite_full"] {
        assert_eq!(post_status(receipt("phase2a-update", &pending_protocol_update["messageEventId"], "relay_accepted", fault)).0, 400);
        assert_eq!(status()["revision"], prior);
    }
    assert_ne!(stored("phase2a-update")["messagePhase"], "relay_accepted");
    let confirmed = post(receipt("phase2a-update", &pending_protocol_update["messageEventId"], "relay_accepted", ""));
    assert_eq!(confirmed["trace"]["protocolWrites"], 1, "requires combined commit");
    println!("phase2a-protocol-confirm {}", confirmed["trace"]);
    assert_eq!(confirmed["phase"], "relay_accepted");
    assert_eq!(stored("phase2a-update")["message"], pending_protocol_update["message"]);
    stop_child(&mut server);
    server = start_phase2a(&worker_dir, &persist.0, false);
    guard.0 = server.id();
    let epoch = peer.epoch(&group_id).unwrap();
    peer.ingest(serde_json::from_value(pending_protocol_update["message"].clone()).unwrap()).await.unwrap();
    peer.settle(&group_id).await.unwrap();
    assert!(peer.epoch(&group_id).unwrap() > epoch);
    if pressure {
        let settled_revision = status()["revision"].clone();
        let denied = post_status(send("pressure-denied", "must not be externalized"));
        assert_eq!(denied.0, 400, "{denied:?}");
        assert!(denied.1.contains("elective admission capacity"), "{denied:?}");
        assert_eq!(status()["revision"], settled_revision);
        assert_eq!(post(json!({"op":"inspect_operation","operationId":"pressure-denied"}))["admission"], "absent");
        assert!(capacity_sample(SENDER, "phase2b-pressure-after-settlement")["unresolvedJournal"]["used"].is_u64());
        let incoming = peer.send_chat(&other_group, "required inbound under pressure").await.unwrap();
        assert_eq!(post(json!({"op":"ingest","message":incoming}))["chats"][0], "required inbound under pressure");
        assert_eq!(stored("phase2a-chat")["message"], pending["message"]);

        assert_eq!(post(receipt("migration-welcome:phase2a-second-group", &json!(next_welcome_event),
            "relay_accepted", ""))["phase"], "relay_accepted");
        let target_hex = hex::encode(other_group.as_slice());
        let push_server = Keys::new(SecretKey::from_slice(&[9; 32]).unwrap());
        let push_server_hex = hex::encode(push_server.public_key().to_bytes());
        let encrypted = push::encrypt_token(Platform::Fcm, b"synthetic-migration-device", &push_server_hex).unwrap();
        let mut token = token_record(&target_hex, &peer.public_key_hex(), peer.own_leaf(&other_group).unwrap(),
            &push_server_hex, &relay.url, b"synthetic-migration-device", &encrypted);
        token.owner_sig = push::sign_owner_proof(peer.keys(), &token, false).unwrap();
        publish_gossip(&worker_dir, &relay.url, &persist.0, &peer, &other_group, 447, &json!({
            "v":"marmot-push-v1","tokens":[gossip_entry(&token)]
        }).to_string()).await;
        post(json!({"op":"sync","relays":[relay.url]}));

        let before = status();
        let relay_before = query_relay(&worker_dir, &relay.url, &json!({"kinds":[445],"limit":100}));
        let denied_derived = post_status(json!({
            "op":"migrate_test","operationId":"phase2a-second-group",
            "conversation":{"mode":"group","name":"Second Phase 2A conversation"},"publish":true
        }));
        assert_eq!(denied_derived.0, 400, "{denied_derived:?}");
        assert!(denied_derived.1.contains("elective admission capacity"), "{denied_derived:?}");
        assert_eq!(status()["revision"], before["revision"]);
        assert_eq!(post(json!({"op":"inspect_operation",
            "operationId":"migration-test:phase2a-second-group"}))["admission"], "absent");
        let exact = post(send("phase2a-chat", "original event before migration"));
        assert_eq!(exact["messageEventId"], pending["messageEventId"]);
        let relay_events = query_relay(&worker_dir, &relay.url, &json!({"kinds":[445],"limit":100}));
        assert_eq!(relay_events.len(), relay_before.len(), "a denied migration test was externalized");
        stop_child(&mut relay.child);
        stop_child(&mut server);
        std::mem::forget(guard);
        return;
    }
    let mut following = send("phase2a-after", "new epoch after compatible reopen");
    following["publish"] = json!(true);
    let following = post(following);
    assert_eq!(following["messagePhase"], "relay_accepted", "{following}");
    let event = stored("phase2a-after");
    assert_eq!(peer.ingest(serde_json::from_value(event["message"].clone()).unwrap()).await.unwrap(), ["new epoch after compatible reopen"]);
    assert_eq!(stored("phase2a-chat")["message"], pending["message"]);
    assert_eq!(status()["groups"], 2);
    let second_group_message = peer.send_chat(&other_group, "separate migrated group").await.unwrap();
    let inbound = post(json!({"op":"ingest", "message":second_group_message}));
    assert_eq!(inbound["chats"][0], "separate migrated group");
    assert_eq!(stored("phase2a-chat")["message"], pending["message"]);
    if target == 0 && active == 0 {
        qualify_granular_multi_welcome(&worker_dir, &persist.0, &relay.url).await;
    }
    let rollback_reader = std::env::var_os("MARMOT_HISTORY_READER_WORKER").map(PathBuf::from);
    let segmented_rollback = std::env::var_os("MARMOT_INTEROP_SEGMENTED_ROLLBACK").is_some();
    let mut received = event;
    let mut latest_operation = "phase2a-after";
    if rollback_reader.is_some() {
        if !combined {
            promote_adaptive_history_with_attempts(SENDER, None, segmented_rollback);
        }
        let epoch = peer.epoch(&group_id).unwrap();
        let update = post(json!({"op":"self_update", "operationId":"history-floor-update", "groupIdHex":group}));
        let change = post(receipt("history-floor-update", &update["messageEventId"], "relay_accepted", ""));
        assert_eq!(change["trace"]["protocolWrites"], 1);
        peer.ingest(serde_json::from_value(update["message"].clone()).unwrap()).await.unwrap();
        peer.settle(&group_id).await.unwrap();
        assert!(peer.epoch(&group_id).unwrap() > epoch);
        latest_operation = "history-floor-after";
        let mut message = send(latest_operation, "peer reads the new history-era MLS epoch");
        message["publish"] = json!(true);
        assert_eq!(post(message)["messagePhase"], "relay_accepted");
        received = stored(latest_operation);
        assert_eq!(peer.ingest(serde_json::from_value(received["message"].clone()).unwrap()).await.unwrap(),
            ["peer reads the new history-era MLS epoch"]);
    }
    let received_id = received["messageEventId"].clone();
    let revision = status()["revision"].clone();
    stop_child(&mut server);
    if rollback_reader.is_some() {
        if let Some(incompatible) = std::env::var_os("MARMOT_PHASE2A_READER_WORKER").map(PathBuf::from) {
            write_dev_vars(&incompatible);
            let copy = TestDirectory::new();
            copy_fixture(&persist.0, &copy.0);
            let mut older = start_phase2a(&incompatible, &copy.0, false);
            let older_guard = KillProcess(older.id());
            assert_eq!(post_status(json!({"op":"status"})).0, 400);
            assert_eq!(post_status(send("prehistory-floor-writer", "must be fenced")).0, 400);
            stop_child(&mut older);
            std::mem::forget(older_guard);
        }
    }
    let floor = rollback_reader.as_deref().unwrap_or(&worker_dir);
    write_dev_vars(floor);
    server = start_phase2a(floor, &persist.0, true);
    guard.0 = server.id();
    let (code, response) = phase2a_https(json!({"op":"status"}));
    assert_eq!(code, 200, "{response}");
    assert_eq!(response["revision"], revision);
    let (code, response) = phase2a_https(json!({"op":"publication", "operationId":latest_operation}));
    assert_eq!(code, 200, "{response}");
    assert_eq!(response["messageEventId"], received_id);
    assert_eq!(response["messagePhase"], "relay_accepted");
    assert_eq!(phase2a_https(migration("stage")).0, 403);
    if rollback_reader.is_some() {
        assert_eq!(phase2a_https(json!({"op":"phase2a_history","text":"stage"})).0, 403);
        if indexed_conversion {
            assert_eq!(phase2a_https(json!({"op":"readiness"})).1["storageFormat"], "granular_publications_v4_indexed_attempts");
        } else if segmented_rollback {
            assert_eq!(phase2a_https(json!({"op":"readiness"})).1["storageFormat"], "granular_publications_v3_attempts");
        }
        let message = peer.send_chat(&group_id, "the rollback reader continues the current epoch").await.unwrap();
        let (code, following) = phase2a_https(json!({"op":"ingest","message":message}));
        assert_eq!(code, 200, "{following}");
        assert_eq!(following["chats"][0], "the rollback reader continues the current epoch");
        assert!(phase2a_https(json!({"op":"status"})).1["revision"].as_u64().unwrap() > revision.as_u64().unwrap());
        println!("phase2b-distinct-reader-continued-current-state revision={revision} segmented={segmented_rollback}");
    } else {
        println!("phase2a-compatible-reader-current-state revision={revision} activation=403");
    }
    if combined {
        migration_metrics.insert("legacySealedBytes".into(), json!(legacy_bytes));
        migration_metrics.insert("currentRevision".into(), revision);
        println!("phase2b-combined-migration {}", Value::Object(migration_metrics));
    }
    stop_child(&mut relay.child);
    stop_child(&mut server);
    std::mem::forget(guard);
}

#[tokio::test]
#[ignore = "qualifies segmented receipts beyond the previous envelope in local workerd"]
async fn long_lived_attempts_settle_without_a_single_receipt_blob() {
    let _standalone = choose_standalone_port();
    let worker_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    let persist = TestDirectory::new();
    let hosted = std::env::var_os("MARMOT_ISOLATED_QUALIFICATION_URL").is_some();
    let mut server = (!hosted).then(|| {
        write_dev_vars(&worker_dir);
        start_phase2a(&worker_dir, &persist.0, false)
    });
    let mut guard = server.as_ref().map(|server| KillProcess(server.id()));
    let project = "phase2b-attempts";
    let peer = OfficialRecipient::generate().unwrap();
    let package = peer.fresh_key_package().await.unwrap();
    let relay = "ws://127.0.0.1:8556";
    assert_eq!(post_to(project, json!({"op":"onboard","generateTestIdentity":true,"operationId":"segmented-onboard",
        "recipient":peer.public_key_hex(),"relays":[relay]}))["ok"], true);
    let welcome = post_to(project, json!({"op":"create_group","operationId":"segmented-welcome","relays":[relay],
        "members":[{"bytesHex":hex::encode(package.bytes),"protocolProfile":"current","eventIdHex":"38".repeat(32)}]}));
    let group = welcome["groupIdHex"].as_str().unwrap();
    let group_id = group_from_hex(group);
    assert_eq!(peer.join_welcome(serde_json::from_value(welcome["welcomes"][0].clone()).unwrap()).await.unwrap(), group_id);
    let prepared = post_to(project, json!({"op":"send","operationId":"long-lived","groupIdHex":group,"text":"exact original"}));
    let event_id = prepared["messageEventId"].as_str().unwrap();
    let migrate = |step: &str| post_to(project, json!({"op":"phase2a_migration","text":step}));
    let request = |first, amount| json!({"op":"phase2a_attempt_batch","operationId":"long-lived",
        "message":{"eventId":event_id,"first":first,"amount":amount}});
    if std::env::var_os("MARMOT_INTEROP_OVERSIZED_LEGACY_RECEIPT").is_some() {
        assert!(!hosted, "the migration rejection check needs a cold local reopen");
        let mut evidence = Value::Null;
        for index in 0..18 {
            evidence = post_to(project, request(index * 64, 64))["evidence"].clone();
        }
        assert!(evidence["plainEvidenceBytes"].as_u64().unwrap() > 512 * 1024);
        let status = || post_to(project, json!({"op":"status"}));
        let committed = status()["revision"].clone();
        let stage = serde_json::to_vec(&json!({"op":"phase2a_migration","text":"stage"})).unwrap();
        let rejection = post_raw(standalone_port(), project, &stage, true);
        assert_eq!(rejection.0, 400, "{rejection:?}");
        assert!(rejection.1.contains("receipt exceeds the supported granular envelope"), "{rejection:?}");
        let worker = server.as_mut().unwrap();
        stop_child(worker);
        *worker = start_phase2a(&worker_dir, &persist.0, false);
        guard.as_mut().unwrap().0 = worker.id();
        assert_eq!(status()["revision"], committed);
        let read = post_to(project, json!({"op":"publication","operationId":"long-lived"}));
        assert_eq!(read["message"], prepared["message"]);
        let settled = post_to(project, json!({"op":"phase2a_receipt","operationId":"long-lived","message":{
            "eventId":event_id,"outcome":"relay_accepted","relay":relay,"attemptId":"attempt-000000000000000000000000","role":"message"}}));
        assert_eq!(settled["phase"], "relay_accepted");
        assert_eq!(settled["trace"]["protocolWrites"], 1, "legacy remains authoritative");
        assert_eq!(peer.ingest(serde_json::from_value(read["message"].clone()).unwrap()).await.unwrap(), ["exact original"]);
        println!("phase2b-oversized-legacy-migration-preflight {evidence}");
        stop_child(worker);
        std::mem::forget(guard);
        return;
    }
    assert_eq!(migrate("stage")["staged"], true);
    assert_eq!(migrate("promote")["format"], "granular");
    promote_adaptive_history_with_attempts(project, None, true);
    let mut report = Value::Null;
    let mut latencies = Vec::new();
    let start = Instant::now();
    for index in 0..28 {
        let sent = Instant::now();
        report = post_to(project, request(index * 64, 64));
        latencies.push(sent.elapsed().as_millis());
        assert_eq!(report["evidence"]["attempts"], (index + 1) * 64);
    }
    assert!(report["evidence"]["plainEvidenceBytes"].as_u64().unwrap() > 512 * 1024);
    let mut failed = request(1792, 1);
    failed["fault"] = json!("after_receipt");
    let code = post_raw(standalone_port(), project, &serde_json::to_vec(&failed).unwrap(), true);
    assert_eq!(code.0, 400, "{code:?}");
    assert!(code.1.contains("after_receipt"));
    if let Some(server) = &mut server {
        stop_child(server);
        *server = start_phase2a(&worker_dir, &persist.0, false);
        guard.as_mut().unwrap().0 = server.id();
    }
    let append = post_to(project, request(1792, 1));
    assert_eq!(append["evidence"]["attempts"], 1793);
    assert!(append["trace"]["payloadWritten"].as_u64().unwrap() < 64 * 1024);
    assert_eq!(append["trace"]["protocolWrites"], 0);
    let capacity = post_to(project, json!({"op":"readiness"}))["storageCapacity"].clone();
    assert!(capacity["granularPublicationLogicalBytes"].as_u64().unwrap()
        > append["evidence"]["plainEvidenceBytes"].as_u64().unwrap());
    assert!(capacity["granularReceiptsSealedBytes"].as_u64().unwrap() < 512 * 1024);
    let read = || post_to(project, json!({"op":"publication","operationId":"long-lived"}));
    assert_eq!(read()["message"], prepared["message"]);
    let accept = json!({"op":"phase2a_receipt","operationId":"long-lived","message":{
        "eventId":event_id,"outcome":"relay_accepted","relay":relay,"attemptId":"attempt-000000000000000000000000","role":"message"}});
    let settled = post_to(project, accept.clone());
    assert_eq!(settled["phase"], "relay_accepted");
    assert_eq!(settled["trace"]["protocolWrites"], 0);
    assert!(settled["trace"]["payloadWritten"].as_u64().unwrap() < 64 * 1024);
    assert!(settled["trace"]["payloadRead"].as_u64().unwrap() < 128 * 1024, "{settled}");
    assert!(settled["trace"]["recordReads"].as_u64().unwrap() <= 20, "{settled}");
    assert_eq!(post_to(project, accept)["trace"]["recordsWritten"], 0);
    assert_eq!(read()["message"], prepared["message"]);
    assert_eq!(peer.ingest(serde_json::from_value(prepared["message"].clone()).unwrap()).await.unwrap(),
        ["exact original"]);
    latencies.sort_unstable();
    let envelope: Vec<_> = [1_900_000, 7_900_000, 8_500_000].into_iter()
        .filter(|_| std::env::var_os("MARMOT_INTEROP_ROW_ENVELOPE").is_some())
        .map(|bytes| {
        let result = post_to(project, json!({"op":"phase2a_storage_envelope","message":{"bytes":bytes}}));
        assert_eq!(result["authorityPreserved"], true, "{result}");
        assert_eq!(result["accepted"], bytes < 8_000_000, "{result}");
        if bytes > 8_000_000 {
            assert_eq!(result["providerLimit"], true, "{result}");
        }
        result
    }).collect();
    println!("phase2b-segmented-attempts {}", json!({
        "rowEnvelope":envelope,
        "execution": if hosted { "isolated_hosted" } else { "local_workerd" },
        "batchP50Ms":latencies[latencies.len()/2], "batchP95Ms":latencies[(latencies.len()-1)*95/100],
        "attempts": 1793, "elapsedMs": start.elapsed().as_millis(),
        "logicalEvidenceBytes": append["evidence"]["plainEvidenceBytes"],
        "appendTrace":append["trace"], "settlementTrace":settled["trace"],
    }));
    if let Some(server) = &mut server {
        stop_child(server);
    }
    std::mem::forget(guard);
}

async fn fill_scoped_protocol(
    peer: &OfficialRecipient, group: &cgka_traits::GroupId, project: &str,
    incoming: &mut u32, reading: &str, target: u64, message_limit: u32,
) -> Value {
    loop {
        for _ in 0..4 {
            *incoming += 1;
            assert!(*incoming <= message_limit, "protocol fixture did not reach {target} sealed bytes");
            let text = (0..24u32).map(|part| {
                hex::encode(sha2::Sha256::digest([incoming.to_le_bytes(), part.to_le_bytes()].concat()))
            }).collect::<String>();
            let message = peer.send_chat(group, &text).await.unwrap();
            assert_eq!(post_to(project, json!({"op":"ingest","message":message}))["chats"][0], text);
        }
        let capacity = post_to(project, json!({"op":"readiness"}))["storageCapacity"].clone();
        if capacity[reading]["used"].as_u64().unwrap() >= target {
            return capacity;
        }
    }
}

#[tokio::test]
#[ignore = "qualifies indexed attempt and push outcome persistence in isolated workerd"]
async fn indexed_chat_attempts_append_and_settle_without_a_history_scan() {
    let _standalone = choose_standalone_port();
    let worker_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    let persist = TestDirectory::new();
    let hosted = std::env::var_os("MARMOT_ISOLATED_QUALIFICATION_URL").is_some();
    let mut server = (!hosted).then(|| {
        write_dev_vars(&worker_dir);
        start_phase2a(&worker_dir, &persist.0, false)
    });
    let mut guard = server.as_ref().map(|server| KillProcess(server.id()));
    let project = "phase2b-attempts";
    let relay = "ws://127.0.0.1:8556";
    let peer = OfficialRecipient::generate().unwrap();
    let package = peer.fresh_key_package().await.unwrap();
    assert_eq!(post_to(project, json!({"op":"onboard","generateTestIdentity":true,
        "operationId":"indexed-onboard","recipient":peer.public_key_hex(),"relays":[relay]}))["ok"], true);
    let near_envelope = std::env::var_os("MARMOT_INTEROP_INDEXED_NEAR_ENVELOPE").is_some();
    let welcome = post_to(project, json!({"op":"create_group","operationId":"indexed-welcome","relays":[relay],
        "members":[{"bytesHex":hex::encode(package.bytes),"protocolProfile":"current","eventIdHex":"83".repeat(32)}]}));
    let group = welcome["groupIdHex"].as_str().unwrap();
    let group_id = group_from_hex(group);
    assert_eq!(peer.join_welcome(serde_json::from_value(welcome["welcomes"][0].clone()).unwrap()).await.unwrap(), group_id);
    if near_envelope {
        use marmot_worker_runtime::Session;
        let account_package = post_to(project, json!({"op":"key_package"}));
        let identity = account_package["pubkey"].as_str().unwrap();
        let package = Session::key_package_from_relay_event(&account_package["event"], identity).unwrap();
        let inviter = Session::generate().unwrap();
        inviter.configure("hosted-envelope-peer", identity, &[relay.to_owned()], false).unwrap();
        let (_, mut welcomes) = inviter.create_group(
            "capacity-second-group", "second synthetic group", vec![package], vec![relay.to_owned()],
        ).await.unwrap();
        let joined = post_to(project, json!({"op":"join_welcome","welcome":welcomes.remove(0)}));
        assert_eq!(joined["joined"], true);
    }
    let mut incoming = 0u32;
    if near_envelope || std::env::var_os("MARMOT_INTEROP_INDEXED_PROTOCOL_LOAD").is_some() {
        let target = if near_envelope { 1_465_000 } else { 1_420_000 };
        let capacity = fill_scoped_protocol(&peer, &group_id, project, &mut incoming, "sealedSnapshotBytes", target, 560).await;
        println!("phase2b-indexed-protocol {}", json!({
            "sealedBytes":capacity["sealedSnapshotBytes"]["used"],
            "plainBytes":capacity["plainSnapshotBytes"]["used"],"incomingMessages":incoming
        }));
    }
    let prepare = |id| post_to(project,json!({"op":"send","operationId":id,"groupIdHex":group,"text":id}));
    let primary = prepare("indexed-primary");
    let unrelated = prepare("indexed-unrelated");
    let reconcile_target = (!hosted).then(|| prepare("indexed-reconcile"));
    let event = primary["messageEventId"].as_str().unwrap();
    let migration = |step| post_to(project,json!({"op":"phase2a_migration","text":step}));
    assert_eq!(migration("stage")["staged"], true);
    assert_eq!(migration("promote")["format"], "granular");
    for step in 0..96 {
        let progress = post_to(project,json!({"op":"phase2a_history","text":"stage"}));
        if progress["ready"] == true { break; }
        assert!(step < 95);
    }
    assert_eq!(post_to(project,json!({"op":"phase2a_history","text":"promote","message":{
        "indexedAttempts":true,"indexedOutcomes":true,"segmentedAttempts":true}}))["active"], true);
    assert_eq!(post_to(project,json!({"op":"readiness"}))["storageFormat"], "granular_publications_v5_outcomes");
    if near_envelope {
        let capacity = fill_scoped_protocol(&peer, &group_id, project, &mut incoming,
            "granularProtocolSealedBytes", 1_790_000, 780).await;
        let reopened = post_to(project, json!({"op":"status"}));
        assert_eq!(reopened["groups"], 2);
        let decoded = reopened["decodedProtocolBytes"].as_u64().unwrap();
        assert!(decoded > 4_070_000, "{decoded}");
        let maintenance = post_to(project, json!({"op":"maintain"}));
        assert_eq!(maintenance["operationId"], "key-package");
        assert!(maintenance["event"]["id"].is_string());
        println!("phase2b-indexed-near-envelope {}", json!({
            "sealedBytes":capacity["granularProtocolSealedBytes"]["used"],
            "applicationLimitBytes":capacity["granularProtocolSealedBytes"]["limit"],
            "decodedProtocolBytes":decoded,"sqliteDatabaseBytes":capacity["sqliteDatabaseBytes"],
            "groups":reopened["groups"], "incomingMessages":incoming,
        }));
    }
    async fn confirm_update(
        project: &str, group: &str, group_id: &cgka_traits::GroupId, relay: &str,
        peer: &OfficialRecipient, operation: &str, inject_failure: bool,
    ) -> Value {
        let epoch = peer.epoch(group_id).unwrap();
        let update = post_to(project, json!({"op":"self_update","operationId":operation,"groupIdHex":group}));
        let ack = json!({"op":"phase2a_receipt","operationId":operation,"message":{
            "eventId": update["messageEventId"], "outcome":"relay_accepted", "relay":relay,
            "attemptId":format!("attempt-{operation}"), "role":"message"}});
        if inject_failure {
            let before = post_to(project, json!({"op":"status"}))["revision"].clone();
            let mut failed = ack.clone();
            failed["fault"] = json!("before_head");
            let (_, response) = post_raw(standalone_port(), project, &serde_json::to_vec(&failed).unwrap(), true);
            assert!(response.contains("crash_injected:before_head"), "{response}");
            assert_eq!(post_to(project, json!({"op":"status"}))["revision"], before);
            assert_eq!(post_to(project, json!({"op":"publication","operationId":operation}))["message"], update["message"]);
        }
        let acknowledged = post_to(project, ack.clone());
        assert_eq!(acknowledged["phase"], "relay_accepted");
        let trace = &acknowledged["trace"];
        assert_eq!(trace["unrelatedAttemptReads"], 0, "{trace}");
        assert_eq!(trace["protocolHydrations"], 1, "{trace}");
        assert_eq!(trace["readsByFamily"]["protocol"], 1, "{trace}");
        assert_eq!(trace["protocolWrites"], 1, "{trace}");
        assert_eq!(trace["preparedWrites"], 0, "{trace}");
        assert!(trace["recordReads"].as_u64().unwrap() < 45, "{trace}");
        assert_eq!(post_to(project, ack)["trace"]["recordsWritten"], 0);
        peer.ingest(serde_json::from_value(update["message"].clone()).unwrap()).await.unwrap();
        peer.settle(group_id).await.unwrap();
        assert!(peer.epoch(group_id).unwrap() > epoch);
        trace.clone()
    }
    let small_combined = confirm_update(project, group, &group_id, relay, &peer, "scoped-mls-empty", false).await;
    let seed = |id, event: &Value, first, amount| post_to(project,json!({"op":"phase2a_attempt_batch","operationId":id,
        "message":{"eventId":event,"first":first,"amount":amount}}));
    seed("indexed-primary", &primary["messageEventId"], 0, 64);
    let append = |id: &str| json!({"op":"phase2a_bounded_attempt","operationId":"indexed-primary",
        "message":{"eventId":event,"attemptId":id}});
    let http = |command: &Value| post_raw(standalone_port(), project, &serde_json::to_vec(command).unwrap(), true);
    let sampled = |id: &str| post_to(project, append(id));
    let small = sampled("sample-after-64");
    // Fixture ingestion may read the entire list. Each sampled mutation below
    // bypasses it and uses the same point path as live relay publication.
    let batches = if std::env::var_os("MARMOT_INTEROP_INDEXED_EXTENDED").is_some() {
        256
    } else if std::env::var_os("MARMOT_INTEROP_INDEXED_LARGE").is_some() {
        64
    } else {
        10
    };
    let mut intermediate = None;
    let mut at_four_thousand = None;
    for index in 1..batches {
        seed("indexed-primary", &primary["messageEventId"], index * 64, 64);
        seed("indexed-unrelated", &unrelated["messageEventId"], (index - 1) * 64, 64);
        if index == 16 {
            intermediate = Some(confirm_update(project, group, &group_id, relay, &peer, "scoped-mls-1024", false).await);
        }
        if index == 64 {
            at_four_thousand = Some(confirm_update(project, group, &group_id, relay, &peer, "scoped-mls-4096", false).await);
        }
    }
    let capacity = || post_to(project, json!({"op":"readiness"}))["storageCapacity"].clone();
    let before = capacity();
    let mut interrupted = append("after-outage");
    interrupted["fault"] = json!("after_receipt");
    let revision = post_to(project,json!({"op":"status"}))["revision"].clone();
    assert!(http(&interrupted).1.contains("crash_injected:after_receipt"));
    if let Some(server) = &mut server {
        stop_child(server);
        *server = start_phase2a(&worker_dir, &persist.0, false);
        guard.as_mut().unwrap().0 = server.id();
    }
    assert_eq!(post_to(project,json!({"op":"status"}))["revision"], revision);
    let large = sampled("after-outage");
    let duplicate = sampled("after-outage");
    assert_eq!(large["started"], true);
    assert_eq!(duplicate["trace"]["recordsWritten"], 0);
    let mut wrong = append("after-outage");
    wrong["message"]["eventId"] = json!("00".repeat(32));
    assert_eq!(http(&wrong).0, 400);
    let ack = |id: &str, outcome: &str| json!({"op":"phase2a_receipt","operationId":"indexed-primary","message":{
        "eventId":event,"outcome":outcome,"relay":relay,"attemptId":id,"role":"message"}});
    let mut append_latencies = Vec::new();
    let mut receipt_latencies = Vec::new();
    for index in 0..24 {
        let id = format!("latency-{index}");
        let start = Instant::now();
        assert_eq!(sampled(&id)["started"], true);
        append_latencies.push(start.elapsed().as_millis());
        let start = Instant::now();
        assert_eq!(post_to(project, ack(&id, "completion_unknown"))["phase"], "completion_unknown");
        receipt_latencies.push(start.elapsed().as_millis());
    }
    let distribution = |mut observations: Vec<u128>| {
        observations.sort_unstable();
        let last = observations.len() - 1;
        json!({"samples":observations.len(),"p50Ms":observations[last/2],"p95Ms":observations[last*95/100],"maxMs":observations[last]})
    };
    let unknown = post_to(project, ack("after-outage", "completion_unknown"));
    assert_eq!(unknown["phase"], "completion_unknown");
    let settled = post_to(project, ack("attempt-000000000000000000000000", "relay_accepted"));
    assert_eq!(settled["phase"], "relay_accepted");
    let stale = post_to(project, ack("after-outage", "rejected"));
    assert_eq!(stale["phase"], "relay_accepted");
    assert_eq!(stale["trace"]["recordsWritten"], 0);
    let integrity = post_to(project, json!({"op":"phase2a_attempt_index_integrity","operationId":"indexed-primary",
        "message":{"attemptId":"after-outage","absentId":"not-admitted"}}));
    for check in ["missing", "stale", "substitution", "orphan", "presenceRestored", "absenceRestored"] {
        assert_eq!(integrity[check], true, "{integrity}");
    }
    let other_settled = post_to(project, json!({"op":"phase2a_receipt","operationId":"indexed-unrelated","message":{
        "eventId":unrelated["messageEventId"],"outcome":"relay_accepted","relay":relay,
        "attemptId":"attempt-000000000000000000000000","role":"message"}}));
    assert_eq!(other_settled["phase"], "relay_accepted");
    let after = capacity();
    for sample in [&small, &large, &unknown, &settled, &stale, &other_settled] {
        let trace = &sample["trace"];
        assert_eq!(trace["protocolHydrations"], 0);
        assert_eq!(trace["preparedWrites"], 0);
        assert!(trace["recordReads"].as_u64().unwrap() < 45, "{trace}");
        assert!(trace["payloadRead"].as_u64().unwrap() < 128 * 1024, "{trace}");
        assert!(trace["payloadWritten"].as_u64().unwrap() < 64 * 1024, "{trace}");
    }
    let read = post_to(project,json!({"op":"publication","operationId":"indexed-primary"}));
    let message: TransportMessage = serde_json::from_value(read["message"].clone()).unwrap();
    assert_eq!(read["message"], primary["message"]);
    assert_eq!(peer.ingest(message).await.unwrap(), ["indexed-primary"]);
    let combined = confirm_update(project, group, &group_id, relay, &peer, "scoped-mls-large", !hosted).await;
    for trace in [&small_combined, &combined].into_iter().chain(intermediate.as_ref()).chain(at_four_thousand.as_ref()) {
        let total = trace["payloadRead"].as_u64().unwrap();
        let protocol = trace["readBytesByFamily"]["protocol"].as_u64().unwrap();
        assert!(total - protocol < 128 * 1024, "{trace}");
    }
    let inbound = peer.send_chat(&group_id, "scoped inbound after confirmation").await.unwrap();
    assert_eq!(post_to(project, json!({"op":"ingest","message":inbound}))["chats"][0], "scoped inbound after confirmation");
    let selected_push = {
        use marmot_worker_runtime::push::{Platform, encrypt_token};
        let server = peer.public_key_hex();
        let token = encrypt_token(Platform::Fcm, b"scoped-integration-token", &server).unwrap();
        let trigger = post_to(project, json!({"op":"stage_push","operationId":"indexed-primary",
            "encryptedTokenHex":hex::encode(token), "serverPubkeyHex":server}));
        let event = trigger["trigger"]["id"].as_str().expect("prepared synthetic push event");
        let receipt = |id: &str, outcome| json!({"op":"phase2a_receipt","operationId":"indexed-primary","message":{
            "eventId":event, "outcome":outcome, "relay":relay, "attemptId":id, "role":"push"}});
        let first = "scoped-push-late-success";
        let uncertain = post_to(project, receipt(first, "completion_unknown"));
        assert_eq!(uncertain["phase"], "unobservable");
        // Exercise the real acknowledgement path with enough push attempts to
        // cross several leaf pages. The selected message attempts are present too.
        let samples = if batches == 10 { 40 } else { batches * 4 };
        let mut latest = Value::Null;
        for ordinal in 0..samples {
            let id = format!("push-during-outage-{ordinal}");
            latest = post_to(project, receipt(&id, "completion_unknown"));
        }
        let older_rejected = post_to(project, receipt(first, "rejected"));
        assert_eq!(older_rejected["phase"], "unobservable", "newer inserted attempt stays effective");
        let older_duplicate = post_to(project, receipt(first, "rejected"));
        assert_eq!(older_duplicate["phase"], "unobservable");
        assert_eq!(older_duplicate["trace"]["writesByFamily"].get("attempt_page"), None);
        let mut conflicting = receipt("attempt-000000000000000000000000", "relay_accepted");
        assert!(http(&conflicting).1.contains("push acknowledgement conflicts with the stored attempt"));
        if !hosted {
            let before = post_to(project, json!({"op":"status"}))["revision"].clone();
            conflicting = receipt(first, "relay_accepted");
            conflicting["fault"] = json!("after_index_insert");
            assert!(http(&conflicting).1.contains("crash_injected:after_index_insert"));
            assert_eq!(post_to(project, json!({"op":"status"}))["revision"], before);
        }
        let start = json!({"op":"phase2a_bounded_attempt","operationId":"indexed-primary","message":{
            "eventId":event,"attemptId":"push-start-after-outage","role":"push"}});
        let push_start = post_to(project, start.clone());
        assert_eq!(push_start["started"], true);
        let trace = &push_start["trace"];
        assert_eq!(trace["unrelatedAttemptReads"], 0, "{trace}");
        assert_eq!(trace["preparedWrites"], 0, "{trace}");
        assert_eq!(trace["protocolWrites"], 0, "{trace}");
        assert!(trace["recordReads"].as_u64().unwrap() < 45, "{trace}");
        assert!(trace["payloadRead"].as_u64().unwrap() - trace["readBytesByFamily"]["protocol"].as_u64().unwrap() < 128 * 1024, "{trace}");
        assert_eq!(post_to(project, start)["trace"]["recordsWritten"], 0);
        let integrity = post_to(project, json!({"op":"phase2a_push_index_integrity","operationId":"indexed-primary",
            "message":{"eventId":event,"absentId":"not-yet-published"}}));
        for check in ["missing", "stale", "substitution", "orphan", "presenceRestored", "absenceRestored"] {
            assert_eq!(integrity[check], true, "{integrity}");
        }
        let accepted = post_to(project, receipt(first, "relay_accepted"));
        assert_eq!(accepted["phase"], "relay_accepted");
        let stale_push = post_to(project, receipt("push-during-outage-0", "rejected"));
        assert_eq!(stale_push["phase"], "relay_accepted");
        assert_eq!(stale_push["trace"]["recordsWritten"], 0);
        let stale_chat = post_to(project, ack("after-outage", "rejected"));
        assert_eq!(stale_chat["phase"], "relay_accepted");
        assert_eq!(stale_chat["trace"]["recordsWritten"], 0);
        for sample in [&uncertain, &latest, &older_rejected, &accepted, &stale_push, &stale_chat] {
            let trace = &sample["trace"];
            assert_eq!(trace["unrelatedAttemptReads"], 0, "{trace}");
            assert_eq!(trace["preparedWrites"], 0, "{trace}");
            assert_eq!(trace["protocolHydrations"], 0, "{trace}");
            assert!(trace["recordReads"].as_u64().unwrap() < 45, "{trace}");
            assert!(trace["payloadRead"].as_u64().unwrap() < 128 * 1024, "{trace}");
        }
        let reopened = post_to(project, json!({"op":"publication","operationId":"indexed-primary"}));
        assert_eq!(reopened["message"], primary["message"]);
        json!({"appendedUnknownAttempts":samples,"ambiguous":uncertain["trace"],
            "appendAfterOutage":latest["trace"],"startAfterOutage":push_start["trace"],
            "indexIntegrity":integrity,"lateAccepted":accepted["trace"],
            "messageAckAfterPushEvidence":stale_chat["trace"]})
    };
    println!("phase2b-indexed-chat {}", json!({
        "environment": if hosted { "isolated_hosted" } else { "local_workerd" },
        "primaryAttempts":batches*64 + 26, "unrelatedAttempts":(batches-1)*64,
        "appendAfter64":small["trace"],"appendAfterBacklog":large["trace"],
        "unknown":unknown["trace"],"settled":settled["trace"],"stale":stale["trace"],
        "secondSettlement":other_settled["trace"],
        "sqliteBefore":before["sqliteDatabaseBytes"], "sqliteAfter":after["sqliteDatabaseBytes"],
        "logicalPublicationsBefore":before["granularPublicationLogicalBytes"],
        "logicalPublicationsAfter":after["granularPublicationLogicalBytes"],
        "appendLatency":distribution(append_latencies),"unknownLatency":distribution(receipt_latencies),
        "combinedMlsWithoutUnrelatedHistory":small_combined, "combinedMlsWith1024UnrelatedAttempts":intermediate,
        "combinedMlsWith4096UnrelatedAttempts":at_four_thousand,
        "combinedMlsWithUnrelatedHistory":combined,
        "pushWithLongSelectedHistory":selected_push,
    }));
    if let Some(server) = &mut server {
        // A scheduled establishment of an existing group consumes the Welcome
        // commitment. Reading a different operation's missing attempt page
        // would fail as an integrity error, even if its trace omitted the read.
        let accepted = post_to(project, json!({"op":"phase2a_receipt","operationId":"indexed-welcome","message":{
            "eventId":welcome["messageEventId"],"attemptId":"welcome-settlement",
            "role":"message","outcome":"relay_accepted","relay":relay
        }}));
        assert_eq!(accepted["phase"], "relay_accepted", "{accepted}");
        let established = json!({"op":"establish","operationId":"scheduled-establishment"});
        let before = post_to(project, established.clone());
        assert_eq!(before["operationId"], "indexed-welcome");
        assert_eq!(before["messagePhase"], "relay_accepted");
        let account = post_to(project, json!({"op":"readiness"}));
        let storage_key: [u8; 32] = hex::decode("00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff").unwrap().try_into().unwrap();
        let cipher = marmot_worker_runtime::RecordCipher::new(&storage_key, marmot_worker_runtime::SealBinding {
            project_id: project, account_hex: account["pubkey"].as_str().unwrap(),
        }).unwrap();
        let unrelated_identity = cipher.operation_key("indexed-unrelated").unwrap();
        stop_child(server);
        let sql = r#"
import pathlib, sqlite3, sys
for path in pathlib.Path(sys.argv[1], 'v3', 'do').rglob('*.sqlite'):
    with sqlite3.connect(path) as db:
        if db.execute("SELECT 1 FROM sqlite_master WHERE name='marmot_granular'").fetchone():
            deleted = db.execute(
                "DELETE FROM marmot_granular WHERE family='attempt_page' AND name=?",
                (sys.argv[2] + ':0:0',),
            ).rowcount
            if deleted == 1:
                break
else:
    raise RuntimeError('unrelated fixture page missing')
"#;
        assert!(Command::new("python3").args(["-c", sql, persist.0.to_str().unwrap(), &unrelated_identity]).status().unwrap().success());
        *server = start_phase2a(&worker_dir, &persist.0, false);
        guard.as_mut().unwrap().0 = server.id();
        let after = post_to(project, established);
        assert_eq!(after["groupIdHex"], group);
        assert_eq!(after["operationId"], before["operationId"]);
        assert_eq!(after["onboarding"], before["onboarding"]);
        assert_eq!(after["messagePhase"], before["messagePhase"]);

        let prepared = reconcile_target.as_ref().unwrap();
        let mut reconciliation_relay = start_relay(&worker_dir);
        let relay_guard = KillProcess(reconciliation_relay.child.id());
        let reply = post_to(project, json!({
            "op":"reconcile", "operationId":"indexed-reconcile",
            "publish":true, "relays":[reconciliation_relay.url],
        }));
        assert_eq!(reply["messagePhase"], "relay_accepted", "{reply}");
        assert_eq!(reply["messageEventId"], prepared["messageEventId"]);
        let actual = query_relay(&worker_dir, &reconciliation_relay.url, &json!({"ids":[prepared["messageEventId"]]}));
        let original: TransportMessage = serde_json::from_value(prepared["message"].clone()).unwrap();
        assert_eq!(actual, vec![marmot_worker_runtime::Session::transport_json(&original).unwrap()]);
        let inspected = post_to(project, json!({"op":"inspect_operation","operationId":"indexed-reconcile"}));
        assert_eq!(inspected["admission"], "admitted");
        assert_eq!(inspected["conversationId"], group);
        assert_eq!(inspected["messageEventId"], prepared["messageEventId"]);
        let maintained = post_to(project, json!({"op":"maintain","publish":true,"relays":[reconciliation_relay.url]}));
        assert_eq!(maintained["operationId"], "key-package");
        assert_eq!(maintained["messagePhase"], "relay_accepted");
        assert_eq!(query_relay(&worker_dir, &reconciliation_relay.url, &json!({"kinds":[30443]})),
            vec![maintained["event"].clone()]);
        stop_child(&mut reconciliation_relay.child);
        std::mem::forget(relay_guard);

        let admit = json!({"op":"send","operationId":"admitted-without-journal-hydration",
            "groupIdHex":group, "text":"scoped admission with unrelated history unavailable"});
        let admitted = post_to(project, admit.clone());
        assert_eq!(admitted["messagePhase"], "accepted_pending");
        let revision = post_to(project, json!({"op":"readiness"}))["storageCapacity"]["committedRevision"].clone();
        let retry = post_to(project, admit);
        assert_eq!(retry["message"], admitted["message"]);
        assert_eq!(post_to(project, json!({"op":"readiness"}))["storageCapacity"]["committedRevision"], revision);

        let update = json!({"op":"self_update","operationId":"scoped-update-after-reopen","groupIdHex":group});
        let mut interrupted = update.clone();
        interrupted["fault"] = json!("before_head");
        let fault = http(&interrupted);
        assert!(fault.1.contains("crash_injected:before_head"), "{fault:?}");
        assert_eq!(post_to(project, json!({"op":"readiness"}))["storageCapacity"]["committedRevision"], revision);
        assert_eq!(post_to(project, json!({"op":"inspect_operation","operationId":"scoped-update-after-reopen"}))["admission"], "absent");
        let prepared_update = post_to(project, update.clone());
        assert_eq!(prepared_update["messagePhase"], "accepted_pending");
        assert_eq!(post_to(project, update)["message"], prepared_update["message"]);
        let ack = post_to(project, json!({"op":"phase2a_receipt","operationId":"scoped-update-after-reopen","message":{
            "eventId":prepared_update["messageEventId"], "outcome":"relay_accepted", "relay":relay,
            "attemptId":"reopened-update-ack", "role":"message"}}));
        assert_eq!(ack["phase"], "relay_accepted");
        assert_eq!(ack["trace"]["unrelatedAttemptReads"], 0);
        let epoch = peer.epoch(&group_id).unwrap();
        peer.ingest(serde_json::from_value(prepared_update["message"].clone()).unwrap()).await.unwrap();
        peer.settle(&group_id).await.unwrap();
        assert!(peer.epoch(&group_id).unwrap() > epoch);

        let mut migration_relay = start_relay(&worker_dir);
        let relay_guard = KillProcess(migration_relay.child.id());
        publish_key_package(&worker_dir, &migration_relay.url, &persist.0, &peer).await;
        let migration = json!({"op":"migrate_prepare","operationId":"scoped-migration-after-reopen",
            "relays":[migration_relay.url],"conversation":{"mode":"group","name":"Scoped target group"}});
        let target = post_to(project, migration.clone());
        assert_eq!(target["operationId"], "migration-welcome:scoped-migration-after-reopen", "{target}");
        assert_eq!(target["messagePhase"], "relay_accepted");
        assert_ne!(target["groupIdHex"], group);
        let welcome: TransportMessage = serde_json::from_value(target["welcomes"][0].clone()).unwrap();
        let event = marmot_worker_runtime::Session::transport_json(&welcome).unwrap();
        assert_eq!(query_relay(&worker_dir, &migration_relay.url, &json!({"ids":[event["id"]]})), vec![event]);
        assert_eq!(peer.join_welcome(welcome).await.unwrap(), group_from_hex(target["groupIdHex"].as_str().unwrap()));
        let resumed = post_to(project, migration);
        assert_eq!(resumed["groupIdHex"], target["groupIdHex"]);
        assert_eq!(resumed["messagePhase"], "relay_accepted");
        assert!(resumed.get("welcomes").is_none());
        stop_child(&mut migration_relay.child);
        std::mem::forget(relay_guard);

        // For this publication the authenticated outcome index has no push
        // evidence. Token discovery may still advance its receipt without
        // restoring the selected publication's missing message attempt page.
        let token_wait = post_to(project, json!({"op":"reconcile","operationId":"indexed-unrelated"}));
        assert_eq!(token_wait["messagePhase"], "relay_accepted");
        assert_eq!(token_wait["messageEventId"], unrelated["messageEventId"]);
        assert_eq!(token_wait["pushPhase"], "token_unavailable");
        let lost = http(&json!({"op":"publication","operationId":"indexed-unrelated"}));
        assert_eq!(lost.0, 400, "{lost:?}");
        assert!(lost.1.contains("integrity check failed"), "{lost:?}");
        stop_child(server);
    }
    std::mem::forget(guard);
}

#[tokio::test]
#[ignore = "qualifies the authenticated archive contract in isolated workerd"]
async fn indexed_attempt_archive_is_anchored_to_the_retired_fact() {
    let _standalone = choose_standalone_port();
    let worker_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    write_dev_vars(&worker_dir);
    let persist = TestDirectory::new();
    let mut server = start_phase2a(&worker_dir, &persist.0, false);
    let mut guard = KillProcess(server.id());
    let project = "phase2b-history-scale";
    let peer = OfficialRecipient::generate().unwrap();
    let post = |body| post_to(project, body);
    let relay = "ws://127.0.0.1:8556";
    assert_eq!(post(json!({"op":"onboard","generateTestIdentity":true,"operationId":"archive-proof",
        "recipient":peer.public_key_hex(),"relays":[relay]}))["ok"], true);
    let package = peer.fresh_key_package().await.unwrap();
    let welcome = post(json!({"op":"create_group","operationId":"archive-welcome","relays":[relay],
        "members":[{"bytesHex":hex::encode(package.bytes),"protocolProfile":"current","eventIdHex":"91".repeat(32)}]}));
    let group = welcome["groupIdHex"].as_str().unwrap();
    let prepare = |id: &str| post(json!({"op":"send","operationId":id,"groupIdHex":group,"text":id}));
    let inline = prepare("archive-inline");
    let indexed = prepare("archive-indexed");
    let protected = prepare("archive-protected");
    let unknown = |operation, event: &Value| post(json!({"op":"phase2a_receipt","operationId":operation,"message":{
        "eventId":event, "outcome":"completion_unknown", "relay":relay,"attemptId":"prior-attempt","role":"message"}}));
    assert_eq!(unknown("archive-inline", &inline["messageEventId"])["phase"], "completion_unknown");
    assert_eq!(post(json!({"op":"phase2a_migration","text":"stage"}))["staged"], true);
    assert_eq!(post(json!({"op":"phase2a_migration","text":"promote"}))["format"], "granular");
    for step in 0..96 {
        let progress = post(json!({"op":"phase2a_history","text":"stage"}));
        if progress["ready"] == true { break; }
        assert!(step < 95);
    }
    assert_eq!(post(json!({"op":"phase2a_history","text":"promote","message":{
        "segmentedAttempts":true,"indexedAttempts":true}}))["active"], true);
    assert_eq!(unknown("archive-indexed", &indexed["messageEventId"])["phase"], "completion_unknown");
    for index in 0..62 {
        assert!(prepare(&format!("archive-filler-{index}"))["messageEventId"].is_string());
    }
    let runtime_archive = |operation| post(json!({"op":"phase2a_history","text":"qualify_runtime_archive","message":{
        "operation":operation}}));
    for (operation, record) in [("archive-inline", &inline), ("archive-indexed", &indexed)] {
        let mut settle = json!({"op":"phase2a_retirement_commit","message":{"operation":operation,"event":record["messageEventId"],
            "protected":"archive-protected","protectedEvent":protected["messageEventId"]}});
        let revision = post(json!({"op":"status"}))["revision"].clone();
        settle["fault"] = json!("after_index_insert");
        let (_, error) = post_raw(standalone_port(), project, &serde_json::to_vec(&settle).unwrap(), true);
        assert!(error.contains("crash_injected:after_index_insert"), "{error}");
        assert_eq!(runtime_archive(operation)["fact"], Value::Null);
        assert_eq!(post(json!({"op":"status"}))["revision"], revision);
        assert_eq!(post(json!({"op":"publication","operationId":operation}))["message"], record["message"]);
        settle.as_object_mut().unwrap().remove("fault");
        assert!(post(settle)["trace"]["writesByFamily"]["history_fact"].is_number());
        let retired = runtime_archive(operation);
        assert_eq!(retired["fact"]["message_phase"], "relay_accepted", "{retired}");
        assert_eq!(retired["fact"]["message_event_id"], record["messageEventId"]);
        assert_eq!(retired["archive"]["count"], 2, "{retired}");
        assert_eq!(retired["archive"]["records"][0]["attempt_id"], "prior-attempt");
        assert_eq!(retired["archive"]["records"][0]["phase"], "rejected");
        assert_eq!(retired["archive"]["records"][1]["attempt_id"], "final-attempt");
        assert_eq!(retired["archive"]["records"][1]["phase"], "relay_accepted");
    }
    let work = |action| json!({"op":"phase2a_history","text":action,"message":{
        "index":0,"records":1,"archive":true}});
    let mut interrupted = work("qualify_insert");
    interrupted["fault"] = json!("after_pages");
    let (status, err) = post_raw(standalone_port(), project, &serde_json::to_vec(&interrupted).unwrap(), true);
    assert_eq!(status, 400);
    assert!(err.contains("crash_injected:after_history_pages"));
    assert_eq!(post(work("qualify_lookup"))["present"], false);
    assert_eq!(post(work("qualify_insert"))["history"]["facts"], 3);
    stop_child(&mut server);
    server = start_phase2a(&worker_dir, &persist.0, false);
    guard.0 = server.id();
    assert_eq!(post(work("qualify_lookup"))["present"], true);
    assert_eq!(runtime_archive("archive-inline")["archive"]["records"][1]["phase"], "relay_accepted");
    assert_eq!(runtime_archive("archive-indexed")["archive"]["records"][1]["phase"], "relay_accepted");
    let integrity = post(work("qualify_archive_integrity"));
    for check in ["missingArchive", "staleArchive", "substitutedArchive", "missingArchivePage", "archiveRestored"] {
        assert_eq!(integrity[check], true, "{integrity}");
    }
    stop_child(&mut server);
    std::mem::forget(guard);
}

#[tokio::test]
#[ignore = "qualifies bounded pressure retirement of an indexed receipt"]
async fn journal_pressure_transfers_attempt_archive_without_hydrating_it() {
    let _standalone = choose_standalone_port();
    let worker = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    let persist = TestDirectory::new();
    write_dev_vars(&worker);
    let mut server = start_phase2a(&worker, &persist.0, false);
    let mut guard = KillProcess(server.id());
    let project = "phase2b-history-scale";
    let peer = OfficialRecipient::generate().unwrap();
    let package = peer.fresh_key_package().await.unwrap();
    let post = |command| post_to(project, command);
    let relay = "ws://127.0.0.1:8556";
    assert_eq!(post(json!({"op":"onboard","generateTestIdentity":true,"recipient":peer.public_key_hex(),
        "operationId":"onboard","relays":[relay]}))["ok"], true);
    let group = post(json!({"op":"create_group","operationId":"welcome","relays":[relay],
        "members":[{"bytesHex":hex::encode(package.bytes),"protocolProfile":"current","eventIdHex":"2d".repeat(32)}]}));
    let prepare = |id: &str| post(json!({"op":"send","operationId":id,"groupIdHex":group["groupIdHex"],"text":id}));
    let aged = (0..8).map(|index| {
        let operation = format!("push-debt-{index}");
        let prepared = prepare(&operation);
        (operation, prepared)
    }).collect::<Vec<_>>();
    let blocked = (0..8).map(|index| {
        let operation = format!("push-pressure-{index}");
        let prepared = prepare(&operation);
        (operation, prepared)
    }).collect::<Vec<_>>();
    let flight = prepare("pressure-in-flight");
    let retiring = prepare("pressure-old");
    let selected = prepare("pressure-selected");
    assert_eq!(post(json!({"op":"phase2a_migration","text":"stage"}))["staged"], true);
    assert_eq!(post(json!({"op":"phase2a_migration","text":"promote"}))["format"], "granular");
    for step in 0..96 {
        if post(json!({"op":"phase2a_history","text":"stage"}))["ready"] == true { break; }
        assert!(step < 95);
    }
    assert_eq!(post(json!({"op":"phase2a_history","text":"promote","message":{
        "segmentedAttempts":true,"indexedAttempts":true,"indexedOutcomes":true
    }}))["active"], true);
    for i in 0..256 {
        let written = post(json!({"op":"phase2a_receipt","operationId":"pressure-old","message":{
            "eventId":retiring["messageEventId"],"attemptId":format!("attempt-{i:024}"),
            "role":"message","outcome":"completion_unknown","relay":relay
        }}));
        assert_eq!(written["phase"], "completion_unknown");
    }
    let settle = |id: &str, prepared: &Value, attempt: &str| json!({"op":"phase2a_receipt","operationId":id,"message":{
        "eventId":prepared["messageEventId"],"role":"message","attemptId":attempt,"relay":relay,"outcome":"relay_accepted"
    }});
    for (operation, prepared) in &aged {
        let settled = post(settle(operation, prepared, "message-before-aging"));
        assert_eq!(settled["phase"], "relay_accepted");
    }
    let server_key = peer.public_key_hex();
    let token = push::encrypt_token(Platform::Fcm, b"pressure-token", &server_key).unwrap();
    let blocked = blocked.into_iter().map(|(operation, prepared)| {
        assert_eq!(post(settle(&operation, &prepared, "chat-before-trigger"))["phase"], "relay_accepted");
        let trigger = post(json!({"op":"stage_push", "operationId":operation,
            "serverPubkeyHex":server_key, "encryptedTokenHex":hex::encode(&token)}));
        assert!(trigger["trigger"]["id"].is_string(), "{trigger}");
        (operation, trigger["trigger"]["id"].clone())
    }).collect::<Vec<_>>();
    let next_settlement = prepare("pressure-filler-0");
    for i in 1..64 {
        assert_eq!(prepare(&format!("pressure-filler-{i}"))["messagePhase"], "accepted_pending");
    }
    let confirmed_update = {
        let event = flight["messageEventId"].as_str().unwrap();
        let mut delayed = start_relay_with(&worker, Some("audit-late-accept"));
        let delayed_guard = KillProcess(delayed.child.id());
        let relay_url = delayed.url.clone();
        let publish = std::thread::spawn(move || {
            let body = json!({"op":"reconcile","operationId":"pressure-in-flight","publish":true,"relays":[relay_url]});
            post_raw(standalone_port(), project, &serde_json::to_vec(&body).unwrap(), true)
        });
        let started = Instant::now();
        while relay_stats(&delayed.http)["attempts"][event].is_null() {
            assert!(started.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(10));
        }
        let mut rejected = settle("pressure-in-flight", &flight, "another-attempt");
        rejected["message"]["outcome"] = json!("rejected");
        assert_eq!(post(rejected)["phase"], "rejected");
        // Preparing a commit under pressure must keep a settled row while
        // its original relay response is still in flight.
        let update = post(json!({"op":"self_update","operationId":"pressure-concurrent-update",
            "groupIdHex":group["groupIdHex"]}));
        assert_eq!(update["messagePhase"], "accepted_pending");
        let retained = post(json!({"op":"inspect_operation","operationId":"pressure-in-flight"}));
        assert_eq!(retained["admission"], "admitted");
        assert_ne!(retained["evidence"], "retired");
        let received = publish.join().unwrap();
        assert_eq!(received.0, 200, "{received:?}");
        assert_eq!(serde_json::from_str::<Value>(&received.1).unwrap()["messagePhase"], "relay_accepted");
        let pending = post(json!({"op":"inspect_operation","operationId":"pressure-concurrent-update"}));
        assert_eq!(pending["messagePhase"], "accepted_pending");
        assert_ne!(pending["evidence"], "retired");
        let commit = settle("pressure-concurrent-update", &update, "settle-after-race");
        assert_eq!(post(commit)["phase"], "relay_accepted");
        stop_child(&mut delayed.child);
        std::mem::forget(delayed_guard);
        update
    };
    let capacity = || post(json!({"op":"readiness"}))["storageCapacity"].clone();
    for index in 0..64 {
        if capacity()["activeJournal"]["used"] == 127 {
            break;
        }
        let admitted = prepare(&format!("pressure-hard-slot-{index}"));
        assert_eq!(admitted["messagePhase"], "accepted_pending");
    }
    assert_eq!(capacity()["activeJournal"]["used"], 127);

    // Eight terminal push receipts must retain their canonical terminal maps.
    // They fill one bounded scan batch before the next message-only victim.
    for (index, (operation, trigger)) in blocked.iter().enumerate() {
        let unobservable = post(json!({"op":"phase2a_receipt","operationId":operation,"message":{
            "eventId":trigger,"role":"push","attemptId":"push-unknown","relay":relay,"outcome":"completion_unknown",
            "reason":"publication_timeout",
        }}));
        assert_eq!(unobservable["phase"], "unobservable");
        let (phase, reason) = if index % 2 == 0 { ("relay_accepted", "") } else { ("rejected", "relay_rejected") };
        let settled = post(json!({"op":"phase2a_receipt","operationId":operation,"message":{
            "eventId":trigger,"role":"push","attemptId":"push-final","relay":relay,"outcome":phase,"reason":reason,
        }}));
        assert_eq!(settled["phase"], phase);
    }
    let mut settle_old = settle("pressure-old", &retiring, "attempt-000000000000000000000000");
    settle_old["message"]["outcome"] = json!("rejected");
    let first = post(settle_old);
    assert_eq!(first["phase"], "rejected");
    let previous = capacity()["committedRevision"].clone();
    let denied = json!({"op":"send","operationId":"pressure-denied-admission",
        "groupIdHex":group["groupIdHex"],"text":"no admission before the reserved slot is available"});
    for _ in 0..2 {
        let (status, error) = post_raw(standalone_port(), project, &serde_json::to_vec(&denied).unwrap(), true);
        assert_eq!(status, 400, "{error}");
        assert!(error.contains("KeyPackage slot reserved"), "{error}");
        assert_eq!(capacity()["committedRevision"], previous);
    }
    let raw = |command: &Value| post_raw(standalone_port(), project, &serde_json::to_vec(command).unwrap(), true);
    let sweep = json!({"op":"settle_due"});
    let interrupted = raw(&json!({"op":"phase2a_settle_due","fault":"before_head",
        "message":{"nowMs":retiring["startedAtMs"]}}));
    assert_eq!(interrupted.0, 400, "{interrupted:?}");
    assert!(interrupted.1.contains("crash_injected:before_head"), "{interrupted:?}");
    assert_eq!(capacity()["committedRevision"], previous);
    let age = aged.iter().map(|(_, row)| row["startedAtMs"].as_u64().unwrap()).max().unwrap() + 900_001;
    let mixed = post(json!({"op":"phase2a_settle_due","message":{"nowMs":age}}));
    assert_eq!(mixed["settled"], 0, "{mixed}");
    assert_eq!(mixed["pushExpired"], 2, "{mixed}");
    let opened = mixed["trace"]["readsByFamily"]["prepared"].as_u64().unwrap();
    assert!((2..=8).contains(&opened), "{mixed}");
    assert!(mixed["trace"]["readBytesByFamily"]["prepared"].as_u64().unwrap()
        + mixed["trace"]["readBytesByFamily"]["receipt"].as_u64().unwrap() <= 4 * 1024 * 1024, "{mixed}");
    assert_eq!(mixed["trace"]["readsByFamily"].get("attempt_page"), None, "{mixed}");
    let mut resumed = false;
    let mut outcome = Value::Null;
    for _ in 0..8 {
        let step = post(sweep.clone());
        assert_eq!(step["settled"], 0, "{step}");
        assert_eq!(step["trace"]["unrelatedAttemptReads"], 0, "{step}");
        assert!(step["trace"]["readsByFamily"]["prepared"].as_u64().unwrap_or(0) <= 8, "{step}");
        assert!(step["pressureRetired"].as_u64().unwrap() <= 2, "{step}");
        if resumed && step["pressureRetired"].as_u64().unwrap() != 0
            && post(json!({"op":"inspect_operation","operationId":"pressure-old"}))["evidence"] == "retired"
        {
            outcome = step;
            break;
        }
        if !resumed && step["morePressure"] == true {
            stop_child(&mut server);
            server = start_phase2a(&worker, &persist.0, false);
            guard.0 = server.id();
            resumed = true;
        }
    }
    assert!(resumed && outcome.is_object(), "bounded scheduler pressure did not resume");
    assert!(capacity()["activeJournal"]["used"].as_u64().unwrap() < 127);
    let admitted = post(denied);
    assert_eq!(admitted["messagePhase"], "accepted_pending");
    assert!(capacity()["activeJournal"]["used"].as_u64().unwrap() <= 127);
    assert_eq!(post(settle("pressure-filler-0", &next_settlement, "next-settlement"))["phase"], "relay_accepted");
    assert_eq!(outcome["trace"]["unrelatedAttemptReads"], 0, "{outcome}");
    assert_eq!(outcome["trace"]["readsByFamily"].get("attempt_page"), None, "{outcome}");
    assert!(outcome["trace"]["writesByFamily"]["retired_receipt"].as_u64().unwrap() >= 1, "{outcome}");
    stop_child(&mut server);
    server = start_phase2a(&worker, &persist.0, false);
    guard.0 = server.id();
    let inspect_update = json!({"op":"inspect_operation","operationId":"pressure-concurrent-update"});
    for _ in 0..8 {
        if post(inspect_update.clone())["evidence"] == "retired" { break; }
        let step = post(sweep.clone());
        assert_eq!(step["trace"]["readsByFamily"].get("attempt_page"), None, "{step}");
    }
    assert_eq!(post(inspect_update)["evidence"], "retired", "confirmed updates must release a journal slot");
    let update_archive = post(json!({"op":"phase2a_history","text":"qualify_runtime_archive","message":{
        "operation":"pressure-concurrent-update","index":0,
    }}));
    assert_eq!(update_archive["fact"]["message_event_id"], confirmed_update["messageEventId"]);
    assert_eq!(update_archive["archive"]["records"][0]["phase"], "relay_accepted");
    let mut index = 0;
    for page in 0..16 {
        let archive = post(json!({"op":"phase2a_history","text":"qualify_runtime_archive","message":{
            "operation":"pressure-old", "index":page,
        }}));
        assert_eq!(archive["fact"]["message_event_id"], retiring["messageEventId"]);
        assert_eq!(archive["archive"]["count"], 256);
        let records = archive["archive"]["records"].as_array().unwrap();
        assert_eq!(records.len(), 16);
        for record in records {
            assert_eq!(record["attempt_id"], format!("attempt-{index:024}"));
            assert_eq!(record["phase"], if index == 0 { "rejected" } else { "completion_unknown" });
            index += 1;
        }
    }
    assert_eq!(index, 256);
    assert_eq!(post(json!({"op":"phase2a_settlement_evidence","operationId":"pressure-old"}))["message"],
        retiring["message"]);
    assert_eq!(post(json!({"op":"publication","operationId":"pressure-selected"}))["message"], selected["message"]);
    for (index, (operation, trigger)) in blocked.iter().enumerate() {
        let active = post(json!({"op":"inspect_operation","operationId":operation}));
        let (phase, reason) = if index % 2 == 0 { ("relay_accepted", "") } else { ("rejected", "relay_rejected") };
        assert_eq!(active["pushPhase"], phase);
        assert_eq!(active["evidence"], "retired");
        let archive = |event: &Value| post(json!({"op":"phase2a_history","text":"qualify_runtime_archive","message":{
            "operation":operation,"terminalEvent":event,
        }}));
        let present = archive(trigger);
        assert_eq!(present["terminalOutcome"], json!([phase, reason]), "{present}");
        assert_eq!(present["archive"]["records"][1]["attempt_id"], "push-unknown");
        assert_eq!(present["archive"]["records"][2]["attempt_id"], "push-final");
        assert_eq!(archive(&json!("no-trigger-with-this-id"))["terminalOutcome"], Value::Null);
    }
    let integrity = post(json!({"op":"phase2a_history","text":"qualify_terminal_archive","message":{
        "operation":blocked[0].0,"present":blocked[0].1,"absent":"no-trigger-with-this-id"
    }}));
    for evidence in ["missing", "stale", "substitution", "orphan", "presenceRestored", "absenceRestored"] {
        assert_eq!(integrity[evidence], true, "{integrity}");
    }
    for (operation, prepared) in &aged {
        let unchanged = post(json!({"op":"inspect_operation","operationId":operation}));
        assert_eq!(unchanged["messageEventId"], prepared["messageEventId"]);
        if unchanged["evidence"] == "retired" {
            assert_eq!(unchanged["pushPhase"], "expired", "{unchanged}");
        }
    }
    println!("phase2b-mixed-scheduler-bound {}", mixed["trace"]);
    println!("phase2b-pressure-archive {}", outcome["trace"]);
    if let Some(reader) = std::env::var_os("MARMOT_HISTORY_READER_WORKER").map(PathBuf::from) {
        assert_ne!(reader.canonicalize().unwrap(), worker.canonicalize().unwrap());
        let group_id = group_from_hex(group["groupIdHex"].as_str().unwrap());
        let joined = peer.join_welcome(serde_json::from_value(group["welcomes"][0].clone()).unwrap()).await.unwrap();
        assert_eq!(joined, group_id);
        let epoch = peer.epoch(&group_id).unwrap();
        peer.ingest(serde_json::from_value(confirmed_update["message"].clone()).unwrap()).await.unwrap();
        peer.settle(&group_id).await.unwrap();
        assert!(peer.epoch(&group_id).unwrap() > epoch);

        let current = post(json!({"op":"status"}));
        stop_child(&mut server);
        write_dev_vars(&reader);
        server = start_phase2a(&reader, &persist.0, false);
        guard.0 = server.id();
        let recovered = post(json!({"op":"status"}));
        for field in ["revision", "pubkey", "groups", "historicalOperations"] {
            assert_eq!(recovered[field], current[field], "{field}");
        }
        let terminal = |event: &Value| post(json!({"op":"phase2a_history","text":"qualify_runtime_archive","message":{
            "operation":blocked[0].0,"terminalEvent":event,
        }}));
        assert_eq!(terminal(&blocked[0].1)["terminalOutcome"], json!(["relay_accepted",""]));
        assert_eq!(terminal(&json!("no-trigger-with-this-id"))["terminalOutcome"], Value::Null);
        let incoming = peer.send_chat(&group_id, "peer after terminal archive rollback").await.unwrap();
        assert_eq!(post(json!({"op":"ingest","message":incoming}))["chats"][0], "peer after terminal archive rollback");
        assert!(post(json!({"op":"status"}))["revision"].as_u64().unwrap() > current["revision"].as_u64().unwrap());
    }
    stop_child(&mut server);
    std::mem::forget(guard);
}

#[tokio::test]
#[ignore = "qualifies purpose-bound activation on isolated local workerd storage"]
async fn persistence_activation_is_fenced_and_default_disabled() {
    use std::io::Write as _;
    let _standalone = choose_standalone_port();
    let worker_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    let persist = TestDirectory::new();
    write_dev_vars(&worker_dir);
    let mut server = start_phase2a(&worker_dir, &persist.0, false);
    let mut guard = KillProcess(server.id());
    let peer = OfficialRecipient::generate().unwrap();
    let initialized = post(json!({"op":"onboard","generateTestIdentity":true,"operationId":"activation-fixture",
        "recipient":peer.public_key_hex()}));
    let account = initialized["pubkey"].as_str().unwrap();
    assert_eq!(post(json!({"op":"key_package"}))["operationId"], "key-package");
    assert_eq!(post(json!({"op":"phase2a_history","text":"qualify_legacy",
        "message":{"bucket":0,"records":40}}))["facts"], 40);
    let revision = post(json!({"op":"status"}))["revision"].as_u64().unwrap();
    let secret = "31".repeat(32);
    let plan = |source, target, gen, rev, step| json!({"project":SENDER,"accountHex":account,
        "expectedGeneration":gen,"expectedRevision":rev,"source":source,"target":target,
        "action":step,"approvalId":"approval-local-proof"});
    let request = |body: Value, token: &str| {
        let endpoint = format!("https://127.0.0.1:{}/marmot/persistence-activation?sender={SENDER}", standalone_port());
        let output = Command::new("curl").args([
            "-ksS", "--max-time", "10", "-w", "\n%{http_code}",
            "-H", &format!("Authorization: Bearer {TOKEN}"),
            "-H", &format!("X-Watchdog-Persistence-Authorization: Bearer {token}"),
            "-H", "content-type: application/json", "--data-binary", &body.to_string(), &endpoint,
        ]).output().unwrap();
        let data = std::str::from_utf8(&output.stdout).unwrap();
        let (body, status) = data.rsplit_once('\n').unwrap();
        (status.parse::<u16>().unwrap(), serde_json::from_str::<Value>(body).unwrap_or_default())
    };
    stop_child(&mut server);
    server = start_phase2a(&worker_dir, &persist.0, true);
    guard.0 = server.id();
    let call = |action| request(plan("MWDO", "MWGP", 0, revision, action), &secret);
    assert_eq!(call("stage").0, 404);
    stop_child(&mut server);
    let configure = |budget, write| {
        write_dev_vars(&worker_dir);
        let mut devvars = std::fs::OpenOptions::new().append(true).open(worker_dir.join(".dev.vars")).unwrap();
        let grant = json!({"token":secret,"project":SENDER,"budget":budget,"mayStageOrPromote":write});
        writeln!(devvars, "MARMOT_PERSISTENCE_ACTIVATION_GRANT='{grant}'").unwrap();
    };
    configure(64_000_000, false);
    server = start_phase2a(&worker_dir, &persist.0, true);
    guard.0 = server.id();
    assert_eq!(call("preflight").1["withinBudget"], true);
    for action in ["stage", "validate", "promote", "abort"] {
        assert_eq!(call(action).1["error"], "preflight_only");
    }
    assert_eq!(phase2a_https(json!({"op":"status"})).1["revision"], revision);
    stop_child(&mut server);
    configure(64_000_000, true);
    server = start_phase2a(&worker_dir, &persist.0, true);
    guard.0 = server.id();
    assert_eq!(request(plan("MWDO", "MWGP", 0, revision, "stage"), "wrong").0, 403);
    assert_eq!(request(plan("MWDO", "MWGP", 0, revision + 1, "stage"), &secret).1["error"], "source_drift");
    let mut injected = plan("MWDO", "MWGP", 0, revision, "stage");
    injected["fault"] = json!("after_promotion");
    assert_eq!(request(injected, &secret).1["error"], "invalid_plan");
    let preflight = call("preflight").1;
    assert_eq!(preflight["withinBudget"], true);
    let budget_without_stage = preflight["sqliteDatabaseBytes"].as_u64().unwrap()
        + preflight["estimatedSettlementBytes"].as_u64().unwrap()
        + preflight["estimatedPromotionBytes"].as_u64().unwrap();
    assert!(preflight["estimatedRemainingStagingBytes"].as_u64().unwrap() > 0);
    assert_eq!(preflight["historyFacts"], 40);
    assert_eq!(preflight["historyVerification"], "authenticated");
    assert_eq!(preflight["estimatedRemainingHistoryStagingBytes"], 40 * 8192);
    assert_eq!(preflight["estimatedRemainingStagingBytes"].as_u64().unwrap(),
        preflight["estimatedRemainingPublicationStagingBytes"].as_u64().unwrap() + 40 * 8192);
    assert_eq!(phase2a_https(json!({"op":"status"})).1["revision"], revision);
    stop_child(&mut server);
    configure(budget_without_stage, true);
    server = start_phase2a(&worker_dir, &persist.0, true);
    guard.0 = server.id();
    assert_eq!(call("preflight").1["withinBudget"], false);
    assert_eq!(call("stage").1["error"], "migration_reserve_deficit");
    assert_eq!(phase2a_https(json!({"op":"status"})).1["revision"], revision);
    stop_child(&mut server);
    configure(budget_without_stage + preflight["estimatedRemainingPublicationStagingBytes"].as_u64().unwrap(), true);
    server = start_phase2a(&worker_dir, &persist.0, true);
    guard.0 = server.id();
    let publication_only = call("preflight").1;
    assert_eq!(publication_only["withinBudget"], false, "{publication_only}");
    assert_eq!(call("stage").1["error"], "migration_reserve_deficit");
    assert_eq!(phase2a_https(json!({"op":"status"})).1["revision"], revision);
    stop_child(&mut server);
    configure(64_000_000, true);
    server = start_phase2a(&worker_dir, &persist.0, true);
    guard.0 = server.id();
    assert_eq!(call("promote").1["error"], "incomplete_stage");
    assert_eq!(call("stage").1["staged"], true);
    assert_eq!(call("stage").1["resumed"], true);
    let staged = call("preflight").1;
    assert!(staged["inactiveStagedSealedBytes"].as_u64().unwrap() > 0);
    assert_eq!(staged["estimatedRemainingPublicationStagingBytes"], 0);
    assert_eq!(staged["estimatedRemainingStagingBytes"], 40 * 8192);
    assert_eq!(call("validate").1["protocolBytesRead"], 0);
    assert_eq!(call("abort").1["abortPending"], false);
    assert_eq!(phase2a_https(json!({"op":"status"})).1["revision"], revision);
    assert_eq!(call("stage").1["staged"], true);
    let granular = call("promote");
    assert_eq!(granular.0, 200, "{granular:?}");
    let superseded = call("stage");
    assert_eq!(superseded.1["error"], "source_drift");
    let next = granular.1["revision"].as_u64().unwrap();
    assert_eq!(request(plan("MWGP", "MWG3", 1, next, "promote"), &secret).1["error"], "unsupported_transition");
    let history_preflight = || request(plan("MWGP", "MWG5", 1, next, "preflight"), &secret).1;
    let unstaged = history_preflight();
    assert_eq!(unstaged["estimatedRemainingStagingBytes"], 40 * 8192);
    let first = request(plan("MWGP", "MWG5", 1, next, "stage"), &secret);
    assert_eq!(first.0, 200, "{first:?}");
    let progress = history_preflight();
    assert_eq!(progress["estimatedRemainingStagingBytes"], 8 * 8192);
    assert!(progress["inactiveStagedSealedBytes"].as_u64().unwrap() > 0);
    let mut ready = false;
    for _ in 0..96 {
        let progress = request(plan("MWGP", "MWG5", 1, next, "stage"), &secret);
        assert_eq!(progress.0, 200, "{progress:?}");
        if progress.1["ready"] == true {
            ready = true;
            break;
        }
    }
    assert!(ready);
    assert_eq!(history_preflight()["estimatedRemainingStagingBytes"], 0);
    stop_child(&mut server);
    for case in ["damaged-protocol", "missing-receipt", "damaged-preparation", "orphan-preparation"] {
        let damaged = TestDirectory::new();
        copy_fixture(&persist.0, &damaged.0);
        let script = r#"
import pathlib, sqlite3, sys
statements = {
    'damaged-protocol': "UPDATE marmot_granular SET sealed=zeroblob(length(sealed)) WHERE family='protocol'",
    'missing-receipt': "DELETE FROM marmot_granular WHERE family='receipt'",
    'damaged-preparation': "UPDATE marmot_granular SET sealed=zeroblob(length(sealed)) WHERE family='prepared'",
    'orphan-preparation': "INSERT INTO marmot_granular SELECT generation,family,'fixture-orphan',revision,sealed FROM marmot_granular WHERE family='prepared' LIMIT 1",
}
for path in pathlib.Path(sys.argv[1], 'v3', 'do').rglob('*.sqlite'):
    with sqlite3.connect(path) as db:
        if db.execute("SELECT 1 FROM sqlite_master WHERE name='marmot_granular'").fetchone():
            if db.execute(statements[sys.argv[2]]).rowcount:
                break
else:
    raise RuntimeError('fixture storage record missing')
"#;
        assert!(Command::new("python3").args(["-c", script, damaged.0.to_str().unwrap(), case]).status().unwrap().success());
        server = start_phase2a(&worker_dir, &damaged.0, true);
        guard.0 = server.id();
        assert_eq!(history_preflight()["error"], "integrity_or_storage_rejected", "{case}");
        let denied = request(plan("MWGP", "MWG5", 1, next, "promote"), &secret);
        assert_eq!(denied.0, 409, "{case}");
        assert_eq!(denied.1["error"], "integrity_or_storage_rejected", "{case}");
        let (status, projection) = phase2a_https(json!({"op":"readiness"}));
        assert_eq!(status, 200);
        assert_eq!(projection["storageCapacity"]["committedRevision"], next);
        assert_eq!(projection["storageFormat"], "granular_publications_v1");
        stop_child(&mut server);
    }
    server = start_phase2a(&worker_dir, &persist.0, true);
    guard.0 = server.id();
    assert_eq!(request(plan("MWGP", "MWG5", 1, next, "promote"), &secret).1["active"], true);
    let verified = phase2a_https(json!({"op":"readiness"}));
    assert_eq!(verified.0, 200);
    assert_eq!(verified.1["storageFormat"], "granular_publications_v5_outcomes");
    assert_eq!(verified.1["storageCapacity"]["granularAdmissionBytes"]["limit"], 64_000_000);
    stop_child(&mut server);

    let oversized = TestDirectory::new();
    server = start_phase2a(&worker_dir, &oversized.0, false);
    guard.0 = server.id();
    let source = post(json!({"op":"onboard","generateTestIdentity":true,"recipient":peer.public_key_hex(),
        "operationId":"encodability-fixture","relays":["ws://127.0.0.1:8556"]}));
    let package = peer.fresh_key_package().await.unwrap();
    let group = post(json!({"op":"create_group","operationId":"encodability-welcome","relays":["ws://127.0.0.1:8556"],
        "members":[{"bytesHex":hex::encode(package.bytes),"protocolProfile":"current","eventIdHex":"34".repeat(32)}]}));
    let chat = post(json!({"op":"send","operationId":"encodability-chat","groupIdHex":group["groupIdHex"],"text":"preserve original"}));
    let batch = post(json!({"op":"phase2a_attempt_batch","operationId":"encodability-chat",
        "message":{"eventId":chat["messageEventId"],"first":0,"amount":16,"destinationBytes":17000}}));
    let inline = batch["evidence"]["plainEvidenceBytes"].as_u64().unwrap();
    assert!(inline > 256 * 1024 && inline < 512 * 1024, "{batch}");
    let rev = post(json!({"op":"status"}))["revision"].as_u64().unwrap();
    stop_child(&mut server);
    server = start_phase2a(&worker_dir, &oversized.0, true);
    guard.0 = server.id();
    for action in ["preflight", "stage"] {
        let mut candidate = plan("MWDO", "MWGP", 0, rev, action);
        candidate["accountHex"] = source["pubkey"].clone();
        let response = request(candidate, &secret);
        assert_eq!(response.0, 409, "{response:?}");
        assert_eq!(response.1["error"], "publication_attempt_history_not_encodable", "{response:?}");
    }
    assert_eq!(phase2a_https(json!({"op":"status"})).1["revision"], rev);
    assert_eq!(phase2a_https(json!({"op":"readiness"})).1["storageFormat"], Value::Null);
    stop_child(&mut server);
    server = start_phase2a(&worker_dir, &oversized.0, false);
    guard.0 = server.id();
    assert_eq!(post(json!({"op":"publication","operationId":"encodability-chat"}))["message"], chat["message"]);
    assert_eq!(post(json!({"op":"phase2a_receipt","operationId":"encodability-chat","message":{
        "role":"message","eventId":chat["messageEventId"],"attemptId":"late-after-refusal","outcome":"relay_accepted",
        "relay":"ws://127.0.0.1:8556"}}))["phase"], "relay_accepted");
    stop_child(&mut server);
    write_dev_vars(&worker_dir);
    std::mem::forget(guard);
}

#[tokio::test]
#[ignore = "qualifies effect-based admission at conversation and roster entry points"]
async fn alternate_admission_routes_cannot_bypass_settlement_reserve() {
    let _standalone = choose_standalone_port();
    let worker_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    let persist = TestDirectory::new();
    write_dev_vars(&worker_dir);
    let mut server = start_phase2a(&worker_dir, &persist.0, false);
    let server_guard = KillProcess(server.id());
    let mut relay = start_relay(&worker_dir);
    let relay_guard = KillProcess(relay.child.id());
    let peer = OfficialRecipient::generate().unwrap();
    let replacement = OfficialRecipient::generate().unwrap();
    publish_key_package(&worker_dir, &relay.url, &persist.0, &peer).await;
    let boot = |project| post_to(project, json!({"op":"onboard","generateTestIdentity":true,"operationId":"reserve-onboard",
        "recipient":peer.public_key_hex(),"relays":[relay.url]}));
    let promote = |project, budget| {
        assert_eq!(post_to(project, json!({"op":"phase2a_migration","text":"stage"}))["staged"], true);
        assert_eq!(post_to(project, json!({"op":"phase2a_migration","text":"promote"}))["format"], "granular");
        for step in 0..96 {
            let progress = post_to(project, json!({"op":"phase2a_history","text":"stage"}));
            if progress["ready"] == true { break; }
            assert!(step < 95, "{progress}");
        }
        let promoted = post_to(project,json!({"op":"phase2a_history","text":"promote","message":{
            "indexedAttempts":true,"indexedOutcomes":true,"segmentedAttempts":true,"admissionBudgetBytes":budget}}));
        assert_eq!(promoted["active"], true, "{promoted}");
        assert_eq!(post_to(project, json!({"op":"readiness"}))["storageFormat"], "granular_publications_v5_outcomes");
    };
    let rejected = |project, command: Value| {
        let before = post_to(project, json!({"op":"status"}));
        let result = post_raw(standalone_port(), project, &serde_json::to_vec(&command).unwrap(), true);
        assert_eq!(result.0, 400, "{}: {result:?}", command["op"]);
        assert!(result.1.contains("elective admission capacity"), "{}: {result:?}", command["op"]);
        let after = post_to(project, json!({"op":"status"}));
        assert_eq!(after["revision"], before["revision"]);
        assert_eq!(after["groups"], before["groups"]);
        assert_eq!(after["historicalOperations"], before["historicalOperations"]);
    };
    let empty = "phase2b-no-existing-group";
    let relay_before = query_relay(&worker_dir, &relay.url, &json!({"limit":64})).len();
    assert_eq!(boot(empty)["ok"], true);
    promote(empty, 8_000_000);
    rejected(empty, json!({"op":"establish","operationId":"under-pressure-establish"}));
    let bound = "phase2b-existing-group";
    assert_eq!(boot(bound)["ok"], true);
    let package = peer.fresh_key_package().await.unwrap();
    let group = post_to(bound,json!({"op":"create_group","operationId":"under-pressure-source", "relays":[relay.url],
        "name":"existing explicit group","members":[{"bytesHex":hex::encode(package.bytes),
        "protocolProfile":"current","eventIdHex":"30".repeat(32)}]}));
    assert!(group["groupIdHex"].is_string());
    promote(bound, 8_000_000);
    rejected(bound, json!({"op":"migrate_prepare","operationId":"under-pressure-migrate",
        "conversation":{"mode":"group","name":"new voluntary group"}}));
    let package = replacement.fresh_key_package().await.unwrap();
    rejected(bound, json!({"op":"roster_prepare","operationId":"under-pressure-roster",
        "name":"replacement roster","relays":[relay.url],"roster":[replacement.public_key_hex()],
        "members":[{"bytesHex":hex::encode(package.bytes),"protocolProfile":"current","eventIdHex":"31".repeat(32)}]}));
    let events = query_relay(&worker_dir, &relay.url, &json!({"limit":64}));
    assert_eq!(events.len(), relay_before, "a denied obligation was externalized");
    let admitted = "phase2b-admission-with-headroom";
    assert_eq!(boot(admitted)["ok"], true);
    promote(admitted, 9_000_000);
    let allowed = post_to(admitted, json!({"op":"establish","operationId":"with-reserve"}));
    assert_eq!(allowed["messagePhase"], "relay_accepted", "{allowed}");
    assert_eq!(post_to(admitted, json!({"op":"status"}))["groups"], 1);
    let event: TransportMessage = serde_json::from_value(allowed["welcomes"][0].clone()).unwrap();
    let id = marmot_worker_runtime::Session::message_id_hex(&event);
    let events = query_relay(&worker_dir, &relay.url, &json!({"ids":[id]}));
    assert_eq!(events.len(), 1, "the admitted Welcome was persisted then published");
    let migrate = |id| json!({"op":"migrate_prepare","operationId":id,
        "conversation":{"mode":"group","name":"Reusable local group"}});
    let target = post_to(admitted, migrate("reuse-cancelled-target"));
    assert_eq!(target["messagePhase"], "relay_accepted", "{target}");
    assert_ne!(target["groupIdHex"], allowed["groupIdHex"]);
    let cancelled = post_to(admitted, json!({"op":"migrate_cancel","operationId":"reuse-cancelled-target"}));
    assert_eq!(cancelled["migrationStatus"], "cancelled");
    let events_before = query_relay(&worker_dir, &relay.url, &json!({"limit":64}));
    let reused = post_to(admitted, migrate("reuse-existing-target"));
    assert_eq!(reused["groupIdHex"], target["groupIdHex"], "{reused}");
    assert_eq!(reused["operationId"], target["operationId"]);
    assert_eq!(reused["messagePhase"], "relay_accepted");
    assert!(reused.get("welcomes").is_none());
    assert_eq!(post_to(admitted, json!({"op":"status"}))["groups"], 2);
    assert_eq!(query_relay(&worker_dir, &relay.url, &json!({"limit":64})), events_before);
    let scoped = "phase2b-attempts";
    assert_eq!(boot(scoped)["ok"], true);
    let package = peer.fresh_key_package().await.unwrap();
    let source = post_to(scoped, json!({"op":"create_group","operationId":"scoped-source","relays":[relay.url],
        "name":"existing explicit group","members":[{"bytesHex":hex::encode(package.bytes),
        "protocolProfile":"current","eventIdHex":"40".repeat(32)}]}));
    promote(scoped, 64_000_000);
    let unrelated = post_to(scoped, json!({"op":"send","operationId":"scoped-unrelated",
        "groupIdHex":source["groupIdHex"],"text":"long unrelated history"}));
    for first in (0..1_024).step_by(64) {
        let written = post_to(scoped, json!({"op":"phase2a_attempt_batch","operationId":"scoped-unrelated",
            "message":{"eventId":unrelated["messageEventId"],"first":first,"amount":64}}));
        assert_eq!(written["evidence"]["attempts"], first + 64);
    }
    let candidate = post_to(scoped, migrate("scoped-migration"));
    assert_eq!(candidate["messagePhase"], "relay_accepted", "{candidate}");
    let cancelled_migration = post_to(scoped, json!({"op":"migrate_cancel","operationId":"scoped-migration","fault":"trace"}));
    assert_eq!(cancelled_migration["migrationStatus"], "cancelled");
    let retained = cfg!(mdk_selected_queries) && std::env::var_os("MARMOT_PHASE3_RETAINED_ROSTER").is_some();
    if retained {
        let source = post_to(scoped, json!({"op":"phase3_retained_rehearsal","message":{"action":"preflight"}}));
        let imported = post_to(scoped, json!({"op":"phase3_retained_rehearsal","message":{
            "action":"import","sourceRevision":source["sourceRevision"],"sourceGeneration":source["sourceGeneration"]
        }}));
        assert_eq!(imported["imported"], true);
    }
    let package = replacement.fresh_key_package().await.unwrap();
    let roster = json!({"op":"roster_prepare","operationId":"scoped-roster","fault":"trace",
        "name":"replacement roster","relays":[relay.url],"roster":[replacement.public_key_hex()],
        "members":[{"bytesHex":hex::encode(package.bytes),"protocolProfile":"current","eventIdHex":"41".repeat(32)}]});
    let first = post_to(scoped, roster.clone());
    let retry = post_to(scoped, roster);
    assert_eq!(retry["welcomes"], first["welcomes"]);
    assert_eq!(retry["groupIdHex"], first["groupIdHex"]);
    let cancelled = post_to(scoped, json!({"op":"roster_cancel","operationId":"scoped-roster","fault":"trace"}));
    assert_eq!(cancelled["cancelled"], true);
    let colliding = post_to(scoped, json!({"op":"send","operationId":"delayed-roster",
        "groupIdHex":source["groupIdHex"],"text":"an unrelated chat using the raw transition ID"}));
    publish_key_package(&worker_dir, &relay.url, &persist.0, &replacement).await;
    let host_request = json!({"op":"roster_prepare","operationId":"delayed-roster","fault":"trace",
        "name":"replacement roster","relays":[relay.url],"roster":[replacement.public_key_hex()]});
    let delayed = post_to(scoped, host_request.clone());
    assert_eq!(delayed["messagePhase"], "relay_accepted", "{delayed}");
    assert_eq!(delayed["operationId"], "delayed-roster");
    assert_ne!(delayed["messageEventId"], colliding["messageEventId"]);
    let recovered = post_to(scoped, host_request);
    assert_eq!(recovered["welcomes"], delayed["welcomes"]);
    assert_eq!(recovered["messagePhase"], "relay_accepted", "{recovered}");
    let target_group = group_from_hex(delayed["groupIdHex"].as_str().unwrap());
    assert_eq!(replacement.join_welcome(serde_json::from_value(delayed["welcomes"][0].clone()).unwrap()).await.unwrap(),
        target_group);
    let proof = post_to(scoped, json!({"op":"roster_test","operationId":"delayed-roster","fault":"trace"}));
    let inspect = || post_to(scoped, json!({"op":"inspect_operation","operationId":"roster-test:delayed-roster"}));
    let test = inspect();
    assert_eq!(test["admission"], "admitted", "{test}");
    let before = test["messageEventId"].clone();
    let mut checked_transition = false;
    for _ in 0..8 {
        let sweep = post_to(scoped, json!({"op":"phase2a_settle_due",
            "message":{"nowMs":test["startedAtMs"].as_u64().unwrap() + 900_001}}));
        assert_eq!(sweep["trace"]["readsByFamily"].get("attempt_page"), None, "{sweep}");
        let hydrations = sweep["trace"]["protocolHydrations"].as_u64().unwrap();
        assert!(hydrations <= 1, "{sweep}");
        // The retained settlement scan authenticates the binding directly.
        checked_transition |= hydrations == 1 || (retained
            && sweep["trace"]["readsByFamily"]["retained_metadata"].as_u64().unwrap_or_default() > 0);
        if sweep["moreDue"] == false { break; }
    }
    assert!(checked_transition, "scheduler did not reach the roster qualification");
    assert_eq!(inspect()["messageEventId"], before);
    assert_ne!(inspect()["evidence"], "retired");
    let streams = || post_to(scoped, json!({"op":"sync","message":{"relayOnly":true}}))["pages"]
        .as_array().unwrap().iter().filter_map(|page| page["stream"].as_str().map(str::to_owned)).collect::<Vec<_>>();
    let target_stream = if retained {
        let message: TransportMessage = serde_json::from_value(proof["message"].clone()).unwrap();
        let TransportEnvelope::GroupMessage { transport_group_id } = &message.envelope else { panic!("expected roster test chat") };
        let target_stream = format!("group-445:{}", hex::encode(transport_group_id));
        let opened = replacement.ingest(message).await.unwrap();
        assert_eq!(opened, ["Watchdog roster transition test (delayed-roster)."]);
        let before = streams();
        assert!(before.contains(&"group-445".to_owned()), "{before:?}");
        assert_eq!(before.iter().filter(|stream| *stream == &target_stream).count(), 1);
        Some(target_stream)
    } else { None };
    let committed = post_to(scoped, json!({"op":"roster_commit","operationId":"delayed-roster","fault":"trace"}));
    assert_eq!(committed["groupIdHex"], delayed["groupIdHex"]);
    assert_eq!(committed["messageEventId"], Value::Null);
    if retained {
        let ready = post_to(scoped, json!({"op":"readiness"}));
        assert_eq!(ready["groupIdHex"], delayed["groupIdHex"]);
        assert_eq!(ready["storageFormatVersion"], 5);
        let after = streams();
        assert!(!after.contains(&"group-445".to_owned()), "{after:?}");
        assert_eq!(after.iter().filter(|stream| Some(*stream) == target_stream.as_ref()).count(), 1);
        for sample in [&first, &retry, &cancelled, &proof, &committed] {
            assert_eq!(sample["trace"]["protocolHydrations"], 0, "{sample}");
            assert_eq!(sample["trace"]["unrelatedAttemptReads"], 0, "{sample}");
        }
        println!("phase3b_retained_roster {}", json!({"unrelatedAttempts":1024,
            "prepared":first["trace"],"test":proof["trace"],"committed":committed["trace"]}));
        stop_child(&mut server);
        stop_child(&mut relay.child);
        return;
    }
    let additional = peer.fresh_key_package().await.unwrap();
    let retained = replacement.fresh_key_package().await.unwrap();
    let mut multiple = json!({"op":"roster_prepare","operationId":"two-welcomes", "name":"Expanded roster",
        "roster":[peer.public_key_hex(),replacement.public_key_hex()],"relays":[relay.url],
        "members":[{"bytesHex":hex::encode(additional.bytes),"protocolProfile":"current","eventIdHex":"51".repeat(32)},
            {"bytesHex":hex::encode(retained.bytes),"protocolProfile":"current","eventIdHex":"52".repeat(32)}]});
    let welcomes = post_to(scoped, multiple.clone());
    assert_eq!(welcomes["welcomes"].as_array().unwrap().len(), 2);
    let last: TransportMessage = serde_json::from_value(welcomes["welcomes"][1].clone()).unwrap();
    let last_id = marmot_worker_runtime::Session::message_id_hex(&last);
    let partial = post_to(scoped, json!({"op":"phase2a_receipt","operationId":"roster-welcome:two-welcomes","message":{
        "role":"message","eventId":last_id,"attemptId":"accepted-second-welcome","relay":relay.url,"outcome":"relay_accepted"
    }}));
    assert_ne!(partial["phase"], "relay_accepted");
    multiple["publish"] = json!(true);
    multiple["relays"] = json!(["ws://127.0.0.1:9"]);
    let retried = post_to(scoped, multiple);
    assert_eq!(retried["operationId"], "two-welcomes");
    assert_eq!(retried["messagePhase"], "completion_unknown", "{retried}");
    assert_eq!(retried["welcomes"], welcomes["welcomes"]);
    for sample in [&first, &retry, &cancelled, &cancelled_migration, &proof, &committed] {
        let trace = &sample["trace"];
        assert_eq!(trace["unrelatedAttemptReads"], 0, "{sample}");
        assert_eq!(trace["readsByFamily"].get("attempt_page"), None, "{sample}");
        assert_eq!(trace["protocolHydrations"], 1, "{sample}");
        assert!(trace["recordReads"].as_u64().unwrap() < 65, "{sample}");
    }
    println!("phase2b-scoped-control {}", json!({"unrelatedAttempts":1024,
        "rosterPrepare":first["trace"],"rosterRetry":retry["trace"],
        "rosterCancel":cancelled["trace"],"migrationCancel":cancelled_migration["trace"]}));
    stop_child(&mut server);
    stop_child(&mut relay.child);
    std::mem::forget(server_guard);
    std::mem::forget(relay_guard);
}

// Use the same settlement statements as D1Store without adding its full
// operational dependency graph to the isolated Marmot workspace.
macro_rules! statements {
    ($( $(#[$meta:meta])* $name:ident = $sql:expr; )+) => {
        $( $(#[$meta])* pub const $name: &str = $sql; )+
    };
}
#[allow(dead_code)]
#[path = "../../../watchdog-store/src/sql/outbox.rs"]
mod d1_settlement_sql;

fn exercise_d1_settlement(worker: &Path, directory: &Path, started: u64, event: &Value) {
    use d1_settlement_sql::{CLAIM, FINISH_DELIVERY, SETTLE, SETTLEMENT_IDS};
    let initial = include_str!("../../../../migrations/0001_init.sql")
        .split("CREATE TABLE alert_outbox (").nth(1).unwrap()
        .split_once(';').unwrap().0;
    let changes = [
        include_str!("../../../../migrations/0002_hardening.sql"),
        include_str!("../../../../migrations/0006_marmot.sql"),
        include_str!("../../../../migrations/0009_operations.sql"),
        include_str!("../../../../migrations/0010_lifecycle.sql"),
        include_str!("../../../../migrations/0011_delivery_fencing.sql"),
        include_str!("../../../../migrations/0012_transport_evidence.sql"),
    ].into_iter().flat_map(str::lines).filter(|line| line.starts_with("ALTER TABLE alert_outbox ")).collect::<Vec<_>>();
    let input = json!({"create":format!("CREATE TABLE alert_outbox ({initial}"),"changes":changes,
        "started":started,"event":event,"select":SETTLEMENT_IDS,"settle":SETTLE,
        "claim":CLAIM,"finishDelivery":FINISH_DELIVERY});
    let mut child = Command::new("node").current_dir(worker)
        .arg(worker.join("settlement-fixture.mjs")).arg(directory)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(input.to_string().as_bytes()).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
}

#[tokio::test]
#[ignore = "uses local D1, the Marmot Durable Object and a disposable relay"]
async fn ambiguous_terminal_d1_delivery_releases_only_safe_do_debt() {
    let _standalone = choose_standalone_port();
    let worker = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    let persist = TestDirectory::new();
    let d1 = TestDirectory::new();
    write_dev_vars(&worker);
    let mut server = start_phase2a(&worker, &persist.0, false);
    let mut guard = KillProcess(server.id());
    let mut relay = start_relay(&worker);
    let mut relay_guard = KillProcess(relay.child.id());
    let peer = OfficialRecipient::generate().unwrap();
    let package = peer.fresh_key_package().await.unwrap();
    let project = "phase2b-settlement";
    let post = |command| post_to(project, command);
    let capacity = || post(json!({"op":"readiness"}))["storageCapacity"].clone();
    assert_eq!(post(json!({"op":"onboard","generateTestIdentity":true,"recipient":peer.public_key_hex(),
        "operationId":"onboard","relays":[relay.url]}))["ok"], true);
    let welcome = post(json!({"op":"create_group","operationId":"welcome","relays":[relay.url],
        "members":[{"bytesHex":hex::encode(package.bytes),"protocolProfile":"current","eventIdHex":"2d".repeat(32)}]}));
    let group = welcome["groupIdHex"].as_str().unwrap();
    let group_id = peer.join_welcome(serde_json::from_value(welcome["welcomes"][0].clone()).unwrap()).await.unwrap();
    let accept = |operation, event: &Value| json!({"op":"phase2a_receipt","operationId":operation,
        "message":{"eventId":event,"attemptId":"accept","role":"message","outcome":"relay_accepted","relay":"wss://fixture.invalid"}});
    assert_eq!(post(accept("welcome", &welcome["messageEventId"]))["phase"], "relay_accepted");
    assert_eq!(post(json!({"op":"phase2a_migration","text":"stage"}))["staged"], true);
    assert_eq!(post(json!({"op":"phase2a_migration","text":"promote"}))["format"], "granular");
    for step in 0..96 {
        if post(json!({"op":"phase2a_history","text":"stage"}))["ready"] == true { break; }
        assert!(step < 95);
    }
    assert_eq!(post(json!({"op":"phase2a_history","text":"promote","message":{
        "admissionBudgetBytes":21000000,"segmentedAttempts":true,"indexedAttempts":true,"indexedOutcomes":true
    }}))["active"], true);
    let prepared = post(json!({"op":"send","operationId":"ambiguous","groupIdHex":group,"text":"fixture alert"}));
    stop_child(&mut relay.child);
    let uncertain = post(json!({"op":"reconcile","operationId":"ambiguous","publish":true,"relays":[relay.url]}));
    assert_eq!(uncertain["messagePhase"], "completion_unknown");
    assert_eq!(uncertain["messageEventId"], prepared["messageEventId"]);
    let pending = post(json!({"op":"self_update","operationId":"pending-update","groupIdHex":group}));
    let before = capacity();
    assert_eq!(before["unresolvedJournal"]["used"], 2);

    let started = uncertain["startedAtMs"].as_u64().unwrap();
    exercise_d1_settlement(&worker, &d1.0, started, &prepared["messageEventId"]);
    let before_deadline = post(json!({"op":"phase2a_settle_due","message":{"nowMs":started+900000}}));
    assert_eq!(before_deadline["settled"], 0);
    assert_eq!(capacity()["committedRevision"], before["committedRevision"]);
    assert_eq!(post(json!({"op":"inspect_operation","operationId":"ambiguous"}))["messageEventId"],
        prepared["messageEventId"]);
    stop_child(&mut server);
    server = start_phase2a(&worker, &persist.0, false);
    guard.0 = server.id();
    relay = start_relay(&worker);
    relay_guard.0 = relay.child.id();
    let mut expire = json!({"op":"phase2a_settle_due","message":{"nowMs":started+910000}});
    expire["fault"] = json!("after_index_insert");
    let (status, error) = post_raw(standalone_port(), project, &serde_json::to_vec(&expire).unwrap(), true);
    assert_eq!(status, 400, "{error}");
    assert!(error.contains("crash_injected:after_index_insert"), "{error}");
    assert_eq!(capacity()["committedRevision"], before["committedRevision"]);
    expire.as_object_mut().unwrap().remove("fault");
    let result = post(expire.clone());
    assert_eq!(result["settled"], 1, "{result}");
    assert_eq!(result["trace"]["protocolHydrations"], 0);
    assert_eq!(result["trace"]["unrelatedAttemptReads"], 0);
    let after = capacity();
    assert_eq!(after["unresolvedJournal"]["used"], 1);
    assert_eq!(after["activeJournal"]["used"].as_u64().unwrap() + 1, before["activeJournal"]["used"]);
    assert!(after["settlementReserveBytes"].as_u64().unwrap() < before["settlementReserveBytes"].as_u64().unwrap());
    assert_eq!(post(expire)["settled"], 0);
    let closed = post(json!({"op":"reconcile","operationId":"ambiguous","publish":true,"relays":[relay.url]}));
    assert_eq!(closed["retired"], true);
    assert_eq!(closed["messagePhase"], "completion_unknown");
    assert_eq!(closed["messageEventId"], prepared["messageEventId"]);
    assert_eq!(post(json!({"op":"phase2a_settlement_evidence","operationId":"ambiguous"}))["message"], prepared["message"]);
    assert!(query_relay(&worker, &relay.url, &json!({"ids":[prepared["messageEventId"]]})).is_empty());
    let late = accept("ambiguous", &prepared["messageEventId"]);
    let (status, error) = post_raw(standalone_port(), project, &serde_json::to_vec(&late).unwrap(), true);
    assert_eq!(status, 400, "{error}");
    assert!(error.contains("publication is retired"), "{error}");
    assert_eq!(capacity()["committedRevision"], after["committedRevision"]);
    assert_eq!(post(accept("pending-update", &pending["messageEventId"]))["phase"], "relay_accepted");
    peer.ingest(serde_json::from_value(pending["message"].clone()).unwrap()).await.unwrap();
    peer.settle(&group_id).await.unwrap();
    assert_eq!(capacity()["unresolvedJournal"]["used"], 0);
    {
        let prepared = post(json!({"op":"send","operationId":"audit-race","groupIdHex":group,"text":"fixture"}));
        let event = prepared["messageEventId"].as_str().unwrap();
        let mut delayed = start_relay_with(&worker, Some("audit-late-accept"));
        let relay_url = delayed.url.clone();
        let publish = std::thread::spawn(move || {
            let body = json!({"op":"reconcile","operationId":"audit-race","publish":true,"relays":[relay_url]});
            post_raw(standalone_port(), project, &serde_json::to_vec(&body).unwrap(), true)
        });
        let before = Instant::now();
        while relay_stats(&delayed.http)["attempts"][event].is_null() {
            assert!(before.elapsed() < std::time::Duration::from_secs(3));
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let now = prepared["startedAtMs"].as_u64().unwrap() + 910000;
        let settled = post(json!({"op":"phase2a_settle_due","message":{"nowMs":now}}));
        assert_eq!(settled["settled"], 0, "{settled}");
        let received = publish.join().unwrap();
        assert_eq!(received.0, 200, "{received:?}");
        let outcome = post(json!({"op":"reconcile","operationId":"audit-race"}));
        assert_eq!(outcome["messagePhase"], "relay_accepted");
        assert_eq!(outcome["messageEventId"], event);
        assert_eq!(query_relay(&worker, &delayed.url, &json!({"ids":[event]})).len(), 1);
        stop_child(&mut delayed.child);
    }
    {
        let prepared = post(json!({"op":"send","operationId":"abandoned-relay","groupIdHex":group,"text":"fixture"}));
        let event = prepared["messageEventId"].as_str().unwrap();
        let mut delayed = start_relay_with(&worker, Some("audit-late-accept"));
        let delayed_guard = KillProcess(delayed.child.id());
        let relay_url = delayed.url.clone();
        let publish = std::thread::spawn(move || {
            let body = json!({"op":"reconcile","operationId":"abandoned-relay","publish":true,"relays":[relay_url]});
            post_raw(standalone_port(), project, &serde_json::to_vec(&body).unwrap(), true)
        });
        let started = Instant::now();
        while relay_stats(&delayed.http)["attempts"][event].is_null() {
            assert!(started.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(10));
        }
        stop_child(&mut server);
        let interrupted = publish.join().unwrap();
        assert_ne!(interrupted.0, 200, "{interrupted:?}");
        server = start_phase2a(&worker, &persist.0, false);
        guard.0 = server.id();
        let prev = post(json!({"op":"inspect_operation","operationId":"abandoned-relay"}));
        assert_eq!(prev["messageEventId"], event);
        assert_ne!(prev["messagePhase"], "relay_accepted");
        let later = prepared["startedAtMs"].as_u64().unwrap() + 910000;
        let settled = post(json!({"op":"phase2a_settle_due","message":{"nowMs":later}}));
        assert_eq!(settled["settled"], 1, "{settled}");
        let archived = post(json!({"op":"phase2a_settlement_evidence","operationId":"abandoned-relay"}));
        assert_eq!(archived["message"], prepared["message"]);
        assert_eq!(archived["messagePhase"], "completion_unknown");
        assert_eq!(relay_stats(&delayed.http)["attempts"][event], 1);
        let replay = post(json!({"op":"reconcile","operationId":"abandoned-relay","publish":true,
            "relays":[delayed.url]}));
        assert_eq!(replay["retired"], true);
        assert_eq!(relay_stats(&delayed.http)["attempts"][event], 1);
        stop_child(&mut delayed.child);
        std::mem::forget(delayed_guard);
    }
    stop_child(&mut server);
    stop_child(&mut relay.child);
    std::mem::forget(guard);
    std::mem::forget(relay_guard);
}

#[tokio::test]
#[ignore = "exercises the authoritative KeyPackage across journal pressure and a cold reopen"]
async fn accepted_canonical_key_package_is_reused_without_reannouncement() {
    let _standalone = choose_standalone_port();
    let worker = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    let persist = TestDirectory::new();
    write_dev_vars(&worker);
    let mut server = start_phase2a(&worker, &persist.0, false);
    let mut guard = KillProcess(server.id());
    let mut relay = start_relay(&worker);
    let mut relay_guard = KillProcess(relay.child.id());
    let project = "phase2b-key-package";
    let peer = OfficialRecipient::generate().unwrap();
    let package = peer.fresh_key_package().await.unwrap();
    let post = |command| post_to(project, command);
    assert_eq!(post(json!({"op":"onboard","generateTestIdentity":true,"recipient":peer.public_key_hex(),
        "operationId":"onboard","relays":[relay.url]}))["ok"], true);
    let group = post(json!({"op":"create_group","operationId":"welcome","relays":[relay.url],
        "members":[{"bytesHex":hex::encode(package.bytes),"protocolProfile":"current","eventIdHex":"2d".repeat(32)}]}));
    assert!(group["groupIdHex"].is_string());
    let first = post(json!({"op":"maintain","publish":true,"relays":[relay.url]}));
    assert_eq!(first["operationId"], "key-package");
    let event = &first["event"];
    assert_eq!(query_relay(&worker, &relay.url, &json!({"ids":[event["id"]]})), vec![event.clone()]);
    assert_eq!(post(json!({"op":"phase2a_migration","text":"stage"}))["staged"], true);
    assert_eq!(post(json!({"op":"phase2a_migration","text":"promote"}))["format"], "granular");
    for step in 0..96 {
        if post(json!({"op":"phase2a_history","text":"stage"}))["ready"] == true { break; }
        assert!(step < 95);
    }
    assert_eq!(post(json!({"op":"phase2a_history","text":"promote","message":{
        "segmentedAttempts":true,"indexedAttempts":true,"indexedOutcomes":true
    }}))["active"], true);
    for num in 0..64 {
        let operation = format!("pressure-{num}");
        let prepared = post(json!({"op":"send","operationId":operation,"groupIdHex":group["groupIdHex"],"text":"pressure fixture"}));
        let result = post(json!({"op":"phase2a_receipt","operationId":operation,
            "message":{"eventId":prepared["messageEventId"],"role":"message","attemptId":"rejected",
                "relay":relay.url,"outcome":"rejected","reason":"relay_rejected"}}));
        assert_eq!(result["phase"], "rejected");
    }
    assert!(post(json!({"op":"status"}))["historicalOperations"].as_u64().unwrap() > 0);
    stop_child(&mut server);
    server = start_phase2a(&worker, &persist.0, false);
    guard.0 = server.id();
    stop_child(&mut relay.child);
    relay = start_relay(&worker);
    relay_guard.0 = relay.child.id();
    let second = post(json!({"op":"maintain","publish":true,"relays":[relay.url]}));
    assert_eq!(second["operationId"], first["operationId"]);
    assert_eq!(second["event"], *event);
    assert!(query_relay(&worker, &relay.url, &json!({"ids":[event["id"]]})).is_empty());
    assert_eq!(post(json!({"op":"readiness"}))["keyPackagePublished"], true);
    stop_child(&mut server);
    stop_child(&mut relay.child);
    std::mem::forget(guard);
    std::mem::forget(relay_guard);
}

#[tokio::test]
#[ignore = "qualifies the reserved KeyPackage slot at the actual MWG5 journal ceiling"]
async fn granular_admission_leaves_a_live_slot_for_key_package_maintenance() {
    let _standalone = choose_standalone_port();
    let worker = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    let persist = TestDirectory::new();
    write_dev_vars(&worker);
    let mut server = start_phase2a(&worker, &persist.0, false);
    let guard = KillProcess(server.id());
    let mut relay = start_relay(&worker);
    let relay_guard = KillProcess(relay.child.id());
    let project = "phase2b-key-package-slot";
    let peer = OfficialRecipient::generate().unwrap();
    let package = peer.fresh_key_package().await.unwrap();
    let post = |command| post_to(project, command);
    assert_eq!(post(json!({"op":"onboard","generateTestIdentity":true,"recipient":peer.public_key_hex(),
        "operationId":"onboard","relays":[relay.url]}))["ok"], true);
    let group = post(json!({"op":"create_group","operationId":"welcome","relays":[relay.url],
        "members":[{"bytesHex":hex::encode(package.bytes),"protocolProfile":"current","eventIdHex":"2d".repeat(32)}]}));
    assert!(group["groupIdHex"].is_string());
    assert_eq!(post(json!({"op":"phase2a_migration","text":"stage"}))["staged"], true);
    assert_eq!(post(json!({"op":"phase2a_migration","text":"promote"}))["format"], "granular");
    for step in 0..96 {
        if post(json!({"op":"phase2a_history","text":"stage"}))["ready"] == true { break; }
        assert!(step < 95);
    }
    assert_eq!(post(json!({"op":"phase2a_history","text":"promote","message":{
        "admissionBudgetBytes":900_000_000,"segmentedAttempts":true,
        "indexedAttempts":true,"indexedOutcomes":true
    }}))["active"], true);
    let capacity = || post(json!({"op":"readiness"}))["storageCapacity"].clone();
    let active = capacity()["activeJournal"]["used"].as_u64().unwrap();
    let mut newest_start = 0;
    for index in active..127 {
        let prepared = post(json!({"op":"send","operationId":format!("slot-{index}"),
            "groupIdHex":group["groupIdHex"],"text":"unresolved slot fixture"}));
        assert_eq!(prepared["messagePhase"], "accepted_pending");
        newest_start = newest_start.max(prepared["startedAtMs"].as_u64().unwrap());
    }
    let before = capacity();
    assert_eq!(before["activeJournal"]["used"], 127);
    assert_eq!(before["activeJournal"]["limit"], 128);
    let (status, error) = post_raw(standalone_port(), project, &serde_json::to_vec(&json!({
        "op":"send","operationId":"denied-slot","groupIdHex":group["groupIdHex"],
        "text":"must preserve the KeyPackage slot","publish":true,
    })).unwrap(), true);
    assert_eq!(status, 400, "{error}");
    assert!(error.contains("KeyPackage slot reserved"), "{error}");
    assert_eq!(capacity()["committedRevision"], before["committedRevision"]);
    assert_eq!(post(json!({"op":"inspect_operation","operationId":"denied-slot"}))["admission"], "absent");
    assert_eq!(relay_stats(&relay.http)["counts"].get("445"), None);
    let maintained = post(json!({"op":"maintain","publish":true,"relays":[relay.url]}));
    assert_eq!(maintained["operationId"], "key-package");
    assert_eq!(post(json!({"op":"readiness"}))["keyPackagePublished"], true);
    assert_eq!(capacity()["activeJournal"]["used"], 128);
    assert_eq!(query_relay(&worker, &relay.url, &json!({"kinds":[30443]})), [maintained["event"].clone()]);

    let now = newest_start + 900_001;
    let sweep = || post(json!({"op":"phase2a_settle_due","message":{"nowMs":now}}));
    let due = 127 - active;
    let first = sweep();
    assert_eq!(first["settled"], 2, "{first}");
    assert_eq!(first["moreDue"], true, "{first}");
    let previous = capacity();
    stop_child(&mut server);
    server = start_phase2a(&worker, &persist.0, false);
    let mut guard = guard;
    guard.0 = server.id();
    assert_eq!(capacity()["committedRevision"], previous["committedRevision"]);
    let mut retired = 2;
    for iteration in 0..(due + 1) {
        if iteration < 4 {
            let fresh = post(json!({"op":"send","operationId":format!("fresh-slot-{iteration}"),
                "groupIdHex":group["groupIdHex"],"text":"fresh publication during bounded settlement"}));
            assert_eq!(fresh["messagePhase"], "accepted_pending");
            assert!(fresh["startedAtMs"].as_u64().unwrap() > newest_start);
        }
        let progressed = sweep();
        let count = progressed["settled"].as_u64().unwrap();
        assert!(count <= 2, "{progressed}");
        retired += count;
        assert!(retired <= due, "{progressed}");
        if progressed["moreDue"] == false {
            break;
        }
    }
    assert_eq!(retired, due);
    assert_eq!(capacity()["activeJournal"]["used"], active + 5);
    assert_eq!(post(json!({"op":"inspect_operation","operationId":format!("slot-{active}")}))["evidence"], "retired");
    assert_eq!(post(json!({"op":"inspect_operation","operationId":"slot-126"}))["evidence"], "retired");
    assert_ne!(post(json!({"op":"inspect_operation","operationId":"fresh-slot-0"}))["evidence"], "retired");
    assert_eq!(post(json!({"op":"readiness"}))["keyPackagePublished"], true);
    assert_eq!(sweep()["settled"], 0);
    assert_eq!(relay_stats(&relay.http)["counts"].get("445"), None);
    stop_child(&mut server);
    stop_child(&mut relay.child);
    std::mem::forget(guard);
    std::mem::forget(relay_guard);
}

#[tokio::test]
#[ignore = "qualifies several already-admitted obligations under a positive granular budget"]
async fn outcome_format_preserves_multiple_settlements_under_admission_pressure() {
    use marmot_worker_runtime::push::{Platform, encrypt_token};

    let _standalone = choose_standalone_port();
    let worker_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    let persist = TestDirectory::new();
    let hosted = std::env::var_os("MARMOT_ISOLATED_QUALIFICATION_URL").is_some();
    let combined = std::env::var_os("MARMOT_INTEROP_COMBINED_PRESSURE").is_some();
    let mut server = (!hosted).then(|| {
        write_dev_vars(&worker_dir);
        start_phase2a(&worker_dir, &persist.0, false)
    });
    let mut guard = server.as_ref().map(|server| KillProcess(server.id()));
    let mut relay = (!hosted).then(|| start_relay(&worker_dir));
    let relay_guard = relay.as_ref().map(|relay| KillProcess(relay.child.id()));
    let relay_url = relay.as_ref().map_or_else(|| "ws://127.0.0.1:8556".to_owned(), |relay| relay.url.clone());
    let project = if hosted || combined { "phase2b-attempts" } else { "phase2b-multi-settlement" };
    let peer = OfficialRecipient::generate().unwrap();
    let second = OfficialRecipient::generate().unwrap();
    let send = |command| post_to(project, command);
    let raw = |command: &Value| post_raw(standalone_port(), project, &serde_json::to_vec(command).unwrap(), true);
    let state = || send(json!({"op":"readiness"}))["storageCapacity"].clone();
    assert_eq!(send(json!({"op":"onboard","generateTestIdentity":true,"recipient":peer.public_key_hex(),
        "extraRecipients":[second.public_key_hex()],"conversation":{"mode":"group","name":"Reserve fixture"},
        "operationId":"pressure-bootstrap","relays":[relay_url]}))["ok"], true);
    let first_package = peer.fresh_key_package().await.unwrap();
    let second_package = second.fresh_key_package().await.unwrap();
    let group = send(json!({"op":"create_group","operationId":"pressure-welcome","relays":[relay_url],
        "members":[{"bytesHex":hex::encode(first_package.bytes),"protocolProfile":"current","eventIdHex":"30".repeat(32)},
            {"bytesHex":hex::encode(second_package.bytes),"protocolProfile":"current","eventIdHex":"31".repeat(32)}]}));
    let group_id = group_from_hex(group["groupIdHex"].as_str().unwrap());
    assert_eq!(group["welcomes"].as_array().unwrap().len(), 2);
    let first_welcome: TransportMessage = serde_json::from_value(group["welcomes"][0].clone()).unwrap();
    let second_welcome: TransportMessage = serde_json::from_value(group["welcomes"][1].clone()).unwrap();
    assert_eq!(peer.join_welcome(first_welcome.clone()).await.unwrap(), group_id);
    assert_eq!(second.join_welcome(second_welcome.clone()).await.unwrap(), group_id);
    let first_welcome_id = json!(marmot_worker_runtime::Session::message_id_hex(&first_welcome));
    let second_welcome_id = json!(marmot_worker_runtime::Session::message_id_hex(&second_welcome));
    let settle = |op: &str, event: &Value, id: &str, role: &str, outcome: &str| json!({
        "op":"phase2a_receipt","operationId":op,"message":{
            "eventId":event,"attemptId":id,"role":role,"relay":relay_url,"outcome":outcome
        }
    });
    let alternate_group = if hosted || combined {
        use marmot_worker_runtime::Session;
        let key_package = send(json!({"op":"key_package"}));
        let identity = key_package["pubkey"].as_str().unwrap();
        let package = Session::key_package_from_relay_event(&key_package["event"], identity).unwrap();
        let accepted = settle("key-package", &key_package["event"]["id"], "synthetic-key-package", "message", "relay_accepted");
        assert_eq!(send(accepted)["phase"], "relay_accepted");
        let inviter = Session::generate().unwrap();
        inviter.configure("alternate-pressure-group", identity, &[relay_url.clone()], false).unwrap();
        let (group, mut welcomes) = inviter.create_group(
            "pressure-alternate-welcome", "Independent pressure test group", vec![package], vec![relay_url.clone()],
        ).await.unwrap();
        assert_eq!(send(json!({"op":"join_welcome","welcome":welcomes.remove(0)}))["joined"], true);
        Some(hex::encode(group.as_slice()))
    } else {
        None
    };
    let welcome_a = settle("pressure-welcome", &first_welcome_id, "accepted-welcome-a", "message", "relay_accepted");
    assert_ne!(send(welcome_a)["phase"], "relay_accepted");
    let mut incoming_count = 0u32;
    if combined {
        // Put canonical terminal preparations in the same authority before
        // filling the protocol envelope. The positive-budget test then
        // exercises journal retirement and settlement on one near-capacity DO.
        for index in 0..62 {
            let operation = format!("pressure-settled-{index}");
            let prepared = send(json!({"op":"send","operationId":operation,
                "text":"small synthetic pressure entry","groupIdHex":group["groupIdHex"]}));
            let rejected = settle(&operation, &prepared["messageEventId"], "setup-rejected", "message", "rejected");
            assert_eq!(send(rejected)["phase"], "rejected");
        }
        assert!(state()["activeJournal"]["used"].as_u64().unwrap() >= 60);
        fill_scoped_protocol(&peer, &group_id, project, &mut incoming_count, "sealedSnapshotBytes", 1_445_000, 560).await;
    }
    assert_eq!(send(json!({"op":"phase2a_migration","text":"stage"}))["staged"], true);
    assert_eq!(send(json!({"op":"phase2a_migration","text":"promote"}))["format"], "granular");
    for step in 0..96 {
        if send(json!({"op":"phase2a_history","text":"stage"}))["ready"] == true { break; }
        assert!(step < 95);
    }
    let budget = if combined { 27_500_000 } else { 21_000_000 };
    assert_eq!(send(json!({"op":"phase2a_history","text":"promote","message":{
        "admissionBudgetBytes":budget,"indexedAttempts":true,"indexedOutcomes":true,"segmentedAttempts":true
    }}))["active"], true);
    let protocol_fixture = if combined {
        let capacity = fill_scoped_protocol(&peer, &group_id, project, &mut incoming_count,
            "granularProtocolSealedBytes", 1_790_000, 780).await;
        let status = send(json!({"op":"status"}));
        assert_eq!(status["groups"], 2);
        assert!(status["decodedProtocolBytes"].as_u64().unwrap() >= 4_070_000, "{status}");
        json!({"sealed":capacity["granularProtocolSealedBytes"]["used"],
            "decoded":status["decodedProtocolBytes"], "groups":status["groups"], "inboundMessages":incoming_count})
    } else {
        Value::Null
    };
    let initial = state();
    assert_eq!(initial["unresolvedJournal"]["used"], 1, "{initial}");
    let request = json!({"op":"send","operationId":"pressure-chat","text":"reserve test",
        "groupIdHex":group["groupIdHex"]});
    let chat = send(request.clone());
    let unrelated = combined.then(|| send(json!({"op":"send","operationId":"pressure-unrelated",
        "text":"pending unrelated operation","groupIdHex":group["groupIdHex"]})));
    let before_fault = state()["committedRevision"].clone();
    let interrupted = raw(&json!({"op":"send","operationId":"pressure-interrupted","text":"before head",
        "groupIdHex":group["groupIdHex"], "publish":!hosted, "fault":"before_head"}));
    assert_eq!(interrupted.0, 400, "{interrupted:?}");
    assert!(interrupted.1.contains("crash_injected:before_head"), "{interrupted:?}");
    assert_eq!(state()["committedRevision"], before_fault);
    assert_eq!(send(json!({"op":"inspect_operation","operationId":"pressure-interrupted"}))["admission"], "absent");
    if let Some(relay) = &relay {
        assert_eq!(relay_stats(&relay.http)["counts"].get("445"), None);
    }
    let update = send(json!({"op":"self_update","operationId":"pressure-update","groupIdHex":group["groupIdHex"]}));
    let count = if combined { 4 } else { 3 };
    let prepared = state();
    assert_eq!(prepared["unresolvedJournal"]["used"], count, "{prepared}");
    let new_debt = (prepared["settlementReserveBytes"].as_u64().unwrap()
        - initial["settlementReserveBytes"].as_u64().unwrap()) / (count - 1);
    let mut attempts = 0;
    let mut append = Value::Null;
    let mut append_ms = Vec::new();
    if let Some(unrelated) = &unrelated {
        for first in (0..4096).step_by(64) {
            for (operation, event) in [("pressure-chat",&chat["messageEventId"]), ("pressure-unrelated",&unrelated["messageEventId"])] {
                let progress = send(json!({"op":"phase2a_attempt_batch","operationId":operation,
                    "message":{"eventId":event,"first":first,"amount":64}}));
                assert_eq!(progress["evidence"]["attempts"], first + 64);
            }
            attempts = first + 64;
            if attempts >= 1024 && attempts % 256 == 0
                && state()["granularAdmissionBytes"]["used"].as_u64().unwrap() + new_debt > budget
            {
                break;
            }
        }
        for index in 0..8 {
            let time = Instant::now();
            let result = send(json!({"op":"phase2a_bounded_attempt","operationId":"pressure-chat",
                "message":{"eventId":chat["messageEventId"],"attemptId":format!("combined-point-{index}")}}));
            append_ms.push(time.elapsed().as_millis());
            assert_eq!(result["trace"]["unrelatedAttemptReads"], 0, "{result}");
            assert!(result["trace"]["readsByFamily"]["attempt_page"].as_u64().unwrap_or(0) <= 8, "{result}");
            append = result["trace"].clone();
        }
    }
    let loaded = state();
    let used = loaded["granularAdmissionBytes"]["used"].as_u64().unwrap();
    println!("phase2b-pressure-setup {}", json!({"protocol":protocol_fixture, "attemptsPerChat":attempts,
        "usedBytes":used,"budgetBytes":budget,"reservePerOperation":new_debt,"storageBytes":loaded["sqliteDatabaseBytes"]}));
    assert!(used + new_debt > budget, "{loaded}");
    // Growing evidence for already-admitted work can cross the elective
    // budget. The deficit must be visible and cannot deny mandatory writes.
    assert_eq!(loaded["remainingElectiveBytes"], budget.saturating_sub(used));
    assert_eq!(loaded["settlementReserveDeficitBytes"], used.saturating_sub(budget));
    assert_eq!(prepared["settlementReserveDeficitBytes"], 0);
    if combined {
        assert!(loaded["activeJournal"]["used"].as_u64().unwrap() >= 60, "{loaded}");
        assert!(loaded["retiredOperations"].as_u64().unwrap() > 0, "{loaded}");
    }
    assert_eq!(send(request)["message"], chat["message"]);
    assert_eq!(state()["committedRevision"], loaded["committedRevision"]);

    let before = send(json!({"op":"status"}));
    let denied = if let Some(relay) = relay.as_ref().filter(|_| !combined) {
        publish_key_package(&worker_dir, &relay.url, &persist.0, &peer).await;
        publish_key_package(&worker_dir, &relay.url, &persist.0, &second).await;
        let before_events = query_relay(&worker_dir, &relay.url, &json!({"limit":64}));
        let result = raw(&json!({"op":"migrate_prepare","operationId":"pressure-denied",
            "conversation":{"mode":"group","name":"Denied elective conversation"},"relays":[relay_url]}));
        assert_eq!(query_relay(&worker_dir, &relay.url, &json!({"limit":64})), before_events);
        result
    } else {
        // A separate group with no pending epoch tests admission rather than
        // tripping the canonical guard against preparing another MLS commit.
        raw(&json!({"op":"self_update","operationId":"pressure-denied",
            "groupIdHex":alternate_group.as_deref().unwrap()}))
    };
    assert_eq!(denied.0, 400, "{denied:?}");
    assert!(denied.1.contains("elective admission capacity"), "{denied:?}");
    let after = send(json!({"op":"status"}));
    for field in ["revision", "pubkey", "groups", "historicalOperations"] {
        assert_eq!(before[field], after[field], "{field}");
    }

    let chat_ack = settle("pressure-chat", &chat["messageEventId"], "chat-accepted", "message", "relay_accepted");
    assert_eq!(send(chat_ack)["phase"], "relay_accepted");
    let notify = encrypt_token(Platform::Fcm, b"synthetic-reserve-token", &peer.public_key_hex()).unwrap();
    let trigger = send(json!({"op":"stage_push","operationId":"pressure-chat","encryptedTokenHex":hex::encode(&notify),
        "serverPubkeyHex":peer.public_key_hex()}));
    let unknown = settle("pressure-chat", &trigger["trigger"]["id"], "push-outcome", "push", "completion_unknown");
    assert_eq!(send(unknown)["phase"], "unobservable");
    if combined {
        let maintenance = send(json!({"op":"maintain"}));
        assert_eq!(maintenance["operationId"], "key-package");
        assert!(maintenance["event"]["id"].is_string());
    }
    let update_ack = settle("pressure-update", &update["messageEventId"], "update-accepted", "message", "relay_accepted");
    let mut full = update_ack.clone();
    full["fault"] = json!("sqlite_full");
    let before_full = send(json!({"op":"status"}))["revision"].clone();
    assert!(raw(&full).1.contains("SQLITE_FULL"));
    assert_eq!(send(json!({"op":"status"}))["revision"], before_full);

    if let Some(server) = &mut server {
        stop_child(server);
        qualify_native_sqlite_quota(&persist.0);
        *server = start_phase2a(&worker_dir, &persist.0, false);
        guard.as_mut().unwrap().0 = server.id();
    }
    if hosted && combined {
        let before = state();
        let aborted = raw(&json!({"op":"qualification_restart"}));
        assert_eq!(aborted.0, 400, "{aborted:?}");
        assert!(aborted.1.contains("qualification requested a cold restart"), "{aborted:?}");
        assert_eq!(state()["committedRevision"], before["committedRevision"]);
    }
    assert_eq!(state()["settlementReserveBytes"], loaded["settlementReserveBytes"]);
    assert_eq!(send(json!({"op":"publication","operationId":"pressure-update"}))["message"], update["message"]);
    let update_result = send(update_ack);
    assert_eq!(update_result["phase"], "relay_accepted");
    let after_update = state();
    assert_eq!(after_update["unresolvedJournal"]["used"], count - 1);
    let welcome = settle("pressure-welcome", &second_welcome_id, "accepted-welcome-b", "message", "relay_accepted");
    let welcome_result = send(welcome);
    assert_eq!(welcome_result["phase"], "relay_accepted");
    let after_welcome = state();
    assert_eq!(after_welcome["unresolvedJournal"]["used"], count - 2);
    let push = settle("pressure-chat", &trigger["trigger"]["id"], "push-outcome", "push", "relay_accepted");
    let push_result = send(push);
    assert_eq!(push_result["phase"], "relay_accepted");
    let after_push = state();
    assert_eq!(after_push["unresolvedJournal"]["used"], count - 3);
    if let Some(unrelated) = &unrelated {
        let sweep = send(json!({"op":"phase2a_settle_due",
            "message":{"nowMs":unrelated["startedAtMs"].as_u64().unwrap()+900_001}}));
        assert_eq!(sweep["settled"], 1, "{sweep}");
        assert_eq!(sweep["trace"]["readsByFamily"].get("attempt_page"), None, "{sweep}");
        assert_eq!(send(json!({"op":"inspect_operation","operationId":"pressure-unrelated"}))["evidence"], "retired");
        for sample in [&update_result["trace"], &welcome_result["trace"], &push_result["trace"]] {
            assert_eq!(sample["unrelatedAttemptReads"], 0, "{sample}");
            assert!(sample["readsByFamily"]["attempt_page"].as_u64().unwrap_or(0) <= 8, "{sample}");
        }
    }
    let final_state = state();
    assert_eq!(final_state["unresolvedJournal"]["used"], 0);
    assert!(final_state["settlementReserveBytes"].as_u64().unwrap() < after_welcome["settlementReserveBytes"].as_u64().unwrap());

    let epoch = peer.epoch(&group_id).unwrap();
    peer.ingest(serde_json::from_value(update["message"].clone()).unwrap()).await.unwrap();
    peer.settle(&group_id).await.unwrap();
    assert!(peer.epoch(&group_id).unwrap() > epoch);
    let incoming = peer.send_chat(&group_id, "peer after reserve pressure").await.unwrap();
    assert_eq!(send(json!({"op":"ingest","message":incoming}))["chats"][0], "peer after reserve pressure");
    let snapshot = |phase: &Value| json!({
        "sqliteBytes":phase["sqliteDatabaseBytes"],"reserveBytes":phase["settlementReserveBytes"],
        "protocolBytes":phase["granularProtocolSealedBytes"]["used"],"active":phase["activeJournal"]["used"],
        "electiveCapacity":phase["granularAdmissionBytes"],"unresolved":phase["unresolvedJournal"]["used"],
    });
    println!("phase2b-multi-obligation {}", json!({
        "confirmedAdmissionBudgetBytes":budget,"initial":snapshot(&initial),"loaded":snapshot(&loaded),
        "afterUpdate":snapshot(&after_update),"afterWelcome":snapshot(&after_welcome),"afterPush":snapshot(&after_push),
        "final":snapshot(&final_state),"protocolFixture":protocol_fixture,"syntheticAttemptsPerChat":attempts,
        "append":append,"appendHttpMs":append_ms,"welcomeWrite":welcome_result["trace"],
        "combinedWrite":update_result["trace"],"pushWrite":push_result["trace"],
    }));
    if let Some(reader) = std::env::var_os("MARMOT_HISTORY_READER_WORKER").map(PathBuf::from) {
        let mut writer = server.take().expect("distinct build qualification requires local workerd");
        assert_ne!(reader.canonicalize().unwrap(), worker_dir.canonicalize().unwrap());
        let prepare = |id| send(json!({"op":"send","operationId":id,"groupIdHex":group["groupIdHex"],"text":id}));
        let retired = prepare("rollback-retired");
        let retired_ack = settle("rollback-retired", &retired["messageEventId"], "retired-unknown", "message", "completion_unknown");
        assert_eq!(send(retired_ack)["phase"], "completion_unknown");
        let started = retired["startedAtMs"].as_u64().unwrap();
        assert_eq!(send(json!({"op":"phase2a_settle_due","message":{"nowMs":started+900001}}))["settled"], 1);
        assert_eq!(send(json!({"op":"phase2a_settlement_evidence","operationId":"rollback-retired"}))["message"],
            retired["message"]);
        let expiring = prepare("rollback-push-expiry");
        let message = settle("rollback-push-expiry", &expiring["messageEventId"], "rollback-chat-accepted", "message", "relay_accepted");
        assert_eq!(send(message)["phase"], "relay_accepted");
        let expires = send(json!({"op":"stage_push","operationId":"rollback-push-expiry","encryptedTokenHex":hex::encode(notify),
            "serverPubkeyHex":peer.public_key_hex()}));
        let expired_trigger = &expires["trigger"]["id"];
        let timeout = settle("rollback-push-expiry", expired_trigger, "rollback-push-ack", "push", "completion_unknown");
        assert_eq!(send(timeout)["phase"], "unobservable");
        let sweep = send(json!({"op":"phase2a_settle_due",
            "message":{"nowMs":expiring["startedAtMs"].as_u64().unwrap() + 900_001}}));
        assert_eq!(sweep["pushExpired"], 1, "{sweep}");
        let late = settle("rollback-push-expiry", expired_trigger, "rollback-push-ack", "push", "relay_accepted");
        assert_eq!(send(late)["phase"], "relay_accepted");
        let expired_then_accepted = send(json!({"op":"inspect_operation","operationId":"rollback-push-expiry"}));
        let pending = prepare("rollback-reconcile");
        let pending_ack = settle("rollback-reconcile", &pending["messageEventId"], "still-uncertain", "message", "completion_unknown");
        assert_eq!(send(pending_ack)["phase"], "completion_unknown");
        let push = send(json!({"op":"publication","operationId":"pressure-chat"}));
        let current = send(json!({"op":"status"}));
        stop_child(&mut writer);
        let copy = TestDirectory::new();
        copy_fixture(&persist.0, &copy.0);
        let incoming = peer.send_chat(&group_id, "peer after MWG5 application rollback").await.unwrap();
        for old in ["MARMOT_PHASE2A_READER_WORKER", "MARMOT_EXPERIMENTAL_MWG5_READER_WORKER"]
            .into_iter().filter_map(std::env::var_os).map(PathBuf::from)
        {
            write_dev_vars(&old);
            let mut older = start_phase2a(&old, &copy.0, false);
            let older_guard = KillProcess(older.id());
            for command in [json!({"op":"status"}), json!({"op":"send","operationId":"incompatible-writer",
                "groupIdHex":group["groupIdHex"],"text":"must be fenced"}), json!({"op":"ingest","message":incoming})] {
                let refused = raw(&command);
                assert_eq!(refused.0, 400, "{refused:?}");
                assert!(refused.1.contains("granular account integrity check failed"), "{refused:?}");
            }
            stop_child(&mut older);
            std::mem::forget(older_guard);
        }
        // Reopen the very copy the incompatible reader tried to mutate.
        write_dev_vars(&reader);
        let mut reader_server = start_phase2a(&reader, &copy.0, true);
        guard.as_mut().unwrap().0 = reader_server.id();
        let reopen = |command| {
            let (status, response) = phase2a_https_for(project, command);
            assert_eq!(status, 200, "{response}");
            response
        };
        let observed = reopen(json!({"op":"status"}));
        for field in ["revision", "pubkey", "groups", "historicalOperations"] {
            assert_eq!(observed[field], current[field], "{field}");
        }
        let reopened = reopen(json!({"op":"readiness"}));
        assert_eq!(reopened["storageFormat"], "granular_publications_v5_outcomes");
        assert_eq!(reopened["groupIdHex"], group["groupIdHex"]);
        let archived = reopen(json!({"op":"inspect_operation","operationId":"rollback-retired"}));
        assert_eq!(archived["evidence"], "retired");
        assert_eq!(archived["messageEventId"], retired["messageEventId"]);
        let live = reopen(json!({"op":"inspect_operation","operationId":"rollback-reconcile"}));
        assert_eq!(live["messageEventId"], pending["messageEventId"]);
        assert_eq!(live["messagePhase"], "completion_unknown");
        let reopened_push = reopen(json!({"op":"publication","operationId":"pressure-chat"}));
        assert_eq!(reopened_push["messageEventId"], chat["messageEventId"]);
        assert_eq!(reopened_push["pushPhase"], "relay_accepted");
        assert_eq!(reopened_push["targets"], push["targets"]);
        assert_eq!(phase2a_https_for(project, json!({"op":"phase2a_history","text":"stage"})).0, 403);
        let replayed = reopen(json!({"op":"inspect_operation","operationId":"rollback-push-expiry"}));
        for field in ["messageEventId", "pushPhase", "targets", "triggers", "pushAttempts", "settled"] {
            assert_eq!(replayed[field], expired_then_accepted[field], "{field}");
        }
        assert_eq!(replayed["pushPhase"], "relay_accepted");
        assert_eq!(reopen(json!({"op":"ingest","message":incoming}))["chats"][0], "peer after MWG5 application rollback");
        assert!(reopen(json!({"op":"status"}))["revision"].as_u64().unwrap() > current["revision"].as_u64().unwrap());
        stop_child(&mut reader_server);
    }
    if let Some(server) = &mut server { stop_child(server); }
    if let Some(relay) = &mut relay { stop_child(&mut relay.child); }
    std::mem::forget(guard);
    std::mem::forget(relay_guard);
}

/// Use a native SQLite page quota on a copy of the stopped workerd fixture.
/// The live WASM test independently injects its failure at the writer boundary.
fn qualify_native_sqlite_quota(fixture: &Path) {
    let copy = TestDirectory::new();
    copy_fixture(fixture, &copy.0);
    let script = r#"
import pathlib, sqlite3, sys
from contextlib import closing
for path in pathlib.Path(sys.argv[1], 'v3', 'do').rglob('*.sqlite'):
    with closing(sqlite3.connect(path)) as db:
        if db.execute("SELECT 1 FROM sqlite_master WHERE name='marmot_granular'").fetchone():
            break
else:
    raise RuntimeError("no synthetic granular SQLite fixture")

def rows(db):
    authority = db.execute("SELECT * FROM marmot_account").fetchall()
    records = db.execute("SELECT * FROM marmot_granular ORDER BY generation, family, name").fetchall()
    return authority, records

with closing(sqlite3.connect(path)) as db:
    before = rows(db)
    assert len(before[0]) == 1 and before[1]
    page_count = db.execute("PRAGMA page_count").fetchone()[0]
    page_size = db.execute("PRAGMA page_size").fetchone()[0]
    unused = db.execute("PRAGMA freelist_count").fetchone()[0]
    assert db.execute(f"PRAGMA max_page_count = {page_count}").fetchone()[0] == page_count
    overflow = (unused + 4) * page_size
    assert 0 < overflow <= 8 * 1024 * 1024
    db.execute("BEGIN IMMEDIATE")
    assert db.execute("UPDATE marmot_account SET revision = revision + 1").rowcount == 1
    try:
        db.execute(
            "INSERT INTO marmot_granular (generation, family, name, revision, sealed)"
            " VALUES (1, 'history_fact', 'native-quota-fixture', 1, zeroblob(?))",
            (overflow,),
        )
    except sqlite3.OperationalError as error:
        code = getattr(error, "sqlite_errorcode", None)
        if code is None:
            # Python <3.11 exposes only the SQLite exception message.
            assert str(error) == "database or disk is full", error
        else:
            assert code == sqlite3.SQLITE_FULL, error
    else:
        raise AssertionError("native SQLite accepted a write beyond its fixed page quota")
    if db.in_transaction:
        db.rollback()

with closing(sqlite3.connect(path)) as reopened:
    assert rows(reopened) == before
print(f"phase2b-native-quota sqlite={sqlite3.sqlite_version} pages={page_count} pageBytes={page_size} reusablePages={unused} rejectedBytes={overflow}")
"#;
    let status = Command::new("python3").args(["-c", script]).arg(&copy.0).status().unwrap();
    assert!(status.success(), "native quota fixture did not establish the previous authority");
}

fn promote_adaptive_history(project: &str, budget: Option<u64>) -> Value {
    promote_adaptive_history_with_attempts(project, budget, false)
}

fn promote_adaptive_history_with_attempts(project: &str, budget: Option<u64>, segmented: bool) -> Value {
    let mut progress = Value::Null;
    for _ in 0..96 {
        progress = post_to(project, json!({"op":"phase2a_history","text":"stage"}));
        if progress["ready"] == true { break; }
    }
    assert_eq!(progress["ready"], true, "{progress}");
    let promoted = post_to(project, json!({"op":"phase2a_history","text":"promote",
        "message":{"admissionBudgetBytes":budget,"segmentedAttempts":segmented}}));
    assert_eq!(promoted["active"], true);
    promoted
}

#[tokio::test]
#[ignore = "qualifies the actual encrypted history in isolated workerd SQLite"]
async fn adaptive_history_scales_and_fails_closed_in_workerd() {
    let _standalone = choose_standalone_port();
    let worker_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    write_dev_vars(&worker_dir);
    let persist = TestDirectory::new();
    let mut server = start_phase2a(&worker_dir, &persist.0, false);
    let mut guard = KillProcess(server.id());
    let project = "phase2b-history-scale";
    let peer = OfficialRecipient::generate().unwrap();
    let onboard = post_to(project, json!({"op":"onboard","generateTestIdentity":true,
        "operationId":"history-scale-bootstrap", "recipient":peer.public_key_hex()}));
    assert_eq!(onboard["ok"], true);
    assert_eq!(post_to(project, json!({"op":"phase2a_migration","text":"stage"}))["staged"], true);
    assert_eq!(post_to(project, json!({"op":"phase2a_migration","text":"promote"}))["format"], "granular");
    assert_eq!(promote_adaptive_history(project, None)["history"]["facts"], 0);
    let amount = std::env::var("MARMOT_INTEROP_HISTORY_FACTS").ok()
        .map(|value| value.parse::<usize>().unwrap()).unwrap_or(96);
    assert!((96..=1_000_000).contains(&amount));
    let command = |action: &str, index, records| json!({"op":"phase2a_history","text":action,
        "message":{"index":index,"records":records}});
    let raw = |request: &Value| post_raw(standalone_port(), project, &serde_json::to_vec(request).unwrap(), true);
    let mut fault = command("qualify_insert", 0, 32);
    fault["fault"] = json!("after_pages");
    assert_eq!(raw(&fault).0, 400);
    assert_eq!(post_to(project, command("qualify_lookup", 16, 0))["present"], false);
    let start = Instant::now();
    let mut observations = Vec::new();
    let mut proof_reads = Vec::new();
    let mut sample = Value::Null;
    for index in (0..amount).step_by(256) {
        let before = Instant::now();
        sample = post_to(project, command("qualify_insert", index, 256.min(amount - index)));
        observations.push(before.elapsed().as_millis());
        if (index / 256) % 25 == 0 {
            let lookup = post_to(project, command("qualify_lookup", index, 0));
            assert_eq!(lookup["present"], true);
            proof_reads.push(lookup["trace"]["recordReads"].as_u64().unwrap());
        }
    }
    let integrity = post_to(project, command("qualify_integrity", 16, 0));
    assert!(integrity.as_object().unwrap().values().all(|value| *value == true), "{integrity}");
    assert_eq!(sample["history"]["facts"], amount);
    assert!(sample["history"]["splits"].as_u64().unwrap() > 0);
    assert_eq!(raw(&command("qualify_insert", amount - 1, 1)).0, 400);
    stop_child(&mut server);
    server = start_phase2a(&worker_dir, &persist.0, false);
    guard.0 = server.id();
    for index in [0, amount / 2, amount - 1] {
        assert_eq!(post_to(project, command("qualify_lookup", index, 0))["present"], true);
    }
    assert_eq!(post_to(project, command("qualify_lookup", amount, 0))["present"], false);
    let reopened = post_to(project, json!({"op":"status"}));
    assert_eq!(reopened["historicalOperations"], amount);
    observations.sort_unstable();
    println!("phase2b-history-scale {}", json!({
        "history": sample["history"], "lastBatchTrace": sample["trace"],
        "databaseBytes": reopened["databaseBytes"], "batches": observations.len(),
        "batchP50Ms": observations[observations.len()/2],
        "batchP95Ms": observations[(observations.len()-1)*95/100],
        "batchMaxMs": observations.last(), "wallMs": start.elapsed().as_millis(),
        "maximumSampledProofRecordReads": proof_reads.into_iter().max(),
    }));
    stop_child(&mut server);
    if std::env::var_os("MARMOT_INTEROP_LAYOUT").is_some() {
        // Inspect only the stopped synthetic fixture. dbstat measures SQLite
        // pages and unused bytes, independently of the hosted size metric.
        let output = Command::new("python3").args(["-c", r#"
import json, pathlib, sqlite3, sys, tempfile

for path in pathlib.Path(sys.argv[1], 'v3', 'do').rglob('*.sqlite'):
    with sqlite3.connect(path.resolve().as_uri() + '?mode=ro', uri=True) as db:
        if not db.execute("SELECT 1 FROM sqlite_schema WHERE name='marmot_granular'").fetchone():
            continue
        result = {key: db.execute(f'PRAGMA {key}').fetchone()[0]
                  for key in ('page_size', 'page_count', 'freelist_count')}
        result['sql_families'] = db.execute('''SELECT family, count(*), sum(length(sealed))
            FROM marmot_granular GROUP BY family ORDER BY family''').fetchall()
        result['dbstat'] = db.execute('''SELECT name, pagetype, count(*), sum(payload),
            sum(unused), sum(pgsize) FROM dbstat GROUP BY name,pagetype ORDER BY name,pagetype''').fetchall()
        # Compare a densely populated, separate synthetic copy. The row bytes
        # are identical; its insertion order and table format are experimental.
        with tempfile.TemporaryDirectory() as scratch:
            with sqlite3.connect(pathlib.Path(scratch, 'rowid.sqlite')) as alternative:
                alternative.execute('''CREATE TABLE granular (
                    generation INTEGER NOT NULL, family TEXT NOT NULL, name TEXT NOT NULL,
                    revision INTEGER NOT NULL, sealed BLOB NOT NULL,
                    PRIMARY KEY (generation, family, name))''')
                alternative.execute('ATTACH DATABASE ? AS fixture', (path.resolve().as_uri() + '?mode=ro',))
                alternative.execute('''INSERT INTO granular SELECT generation, family, name, revision, sealed
                    FROM fixture.marmot_granular ORDER BY generation, family, name''')
                result['synthetic_rowid_copy'] = {
                    key: alternative.execute(f'PRAGMA main.{key}').fetchone()[0]
                    for key in ('page_size', 'page_count', 'freelist_count')}
                result['synthetic_rowid_copy']['dbstat'] = alternative.execute('''SELECT name, pagetype,
                    count(*), sum(payload), sum(unused), sum(pgsize) FROM dbstat
                    GROUP BY name,pagetype ORDER BY name,pagetype''').fetchall()
        print(json.dumps(result, sort_keys=True))
        break
else:
    raise SystemExit('synthetic granular database not found')
"#]).arg(&persist.0).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        println!("phase2b-history-layout {}", String::from_utf8(output.stdout).unwrap().trim());
    }
    std::mem::forget(guard);
}

#[tokio::test]
#[ignore = "qualifies bounded conversion of authenticated legacy operation history in workerd"]
async fn bounded_legacy_history_conversion_resumes_in_workerd() {
    let _standalone = choose_standalone_port();
    let worker_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    write_dev_vars(&worker_dir);
    let persist = TestDirectory::new();
    let mut server = start_phase2a(&worker_dir, &persist.0, false);
    let mut guard = KillProcess(server.id());
    let project = "phase2b-history-legacy";
    let peer = OfficialRecipient::generate().unwrap();
    let onboard = post_to(project, json!({"op":"onboard","generateTestIdentity":true,
        "operationId":"history-legacy-bootstrap","recipient":peer.public_key_hex()}));
    assert_eq!(onboard["ok"], true);
    let full = std::env::var_os("MARMOT_INTEROP_MAX_LEGACY_HISTORY").is_some();
    let bucket_count = if full { 256 } else { 1 };
    let fact_count = if full { 256 } else { 132 };
    let mut sample = Value::Null;
    let seed = Instant::now();
    for bucket in 0..bucket_count {
        sample = post_to(project, json!({"op":"phase2a_history","text":"qualify_legacy",
            "message":{"bucket":bucket,"records":fact_count}}));
    }
    let setup_ms = seed.elapsed().as_millis();
    assert_eq!(sample["facts"], bucket_count * fact_count);
    let id = sample["identity"].as_str().unwrap();
    let publication = json!({"op":"reconcile","operationId":id});
    let prior = post_to(project, publication.clone());
    assert_eq!(prior["retired"], true);
    let migrate = |step: &str| json!({"op":"phase2a_migration","text":step});
    let history = || json!({"op":"phase2a_history","text":"stage"});
    let migration = Instant::now();
    assert_eq!(post_to(project, migrate("stage"))["staged"], true);
    let unavailable = post_raw(standalone_port(), project, &serde_json::to_vec(&migrate("promote")).unwrap(), true);
    assert_eq!(unavailable.0, 400, "{unavailable:?}");
    assert!(unavailable.1.contains("validation is incomplete"), "{unavailable:?}");
    let progress = post_to(project, migrate("validate_history"));
    assert_eq!(progress["validatedFacts"], 32);
    assert_eq!(progress["protocolBytesRead"], 0);
    assert_eq!(progress["trace"]["protocolHydrations"], 0);
    stop_child(&mut server);
    server = start_phase2a(&worker_dir, &persist.0, false);
    guard.0 = server.id();
    let mut validation_batches = 1;
    loop {
        let progress = post_to(project, migrate("validate_history"));
        assert_eq!(progress["protocolBytesRead"], 0);
        assert_eq!(progress["trace"]["protocolHydrations"], 0);
        validation_batches += 1;
        if progress["historyReady"] == true {
            assert_eq!(progress["validatedFacts"], sample["facts"]);
            break;
        }
        assert!(validation_batches < 2100);
    }
    assert_eq!(post_to(project, migrate("promote"))["format"], "granular");
    let mut batches = 0;
    let began = Instant::now();
    loop {
        batches += 1;
        let progress = post_to(project, history());
        if progress["ready"] == true { break; }
        assert!(batches < 4200);
    }
    let converted = post_to(project, json!({"op":"phase2a_history","text":"promote"}));
    assert_eq!(converted["history"]["facts"], sample["facts"]);
    let after = post_to(project, publication);
    assert_eq!(after["retired"], true);
    assert_eq!(after["messageEventId"], prior["messageEventId"]);
    println!("phase2b-legacy-conversion {}", json!({
        "facts": sample["facts"], "validationBatches": validation_batches,
        "stagingAndValidationBatches": batches, "seedMs": setup_ms,
        "fullMigrationMs": migration.elapsed().as_millis(),
        "adaptiveMigrationMs": began.elapsed().as_millis(), "history": converted["history"],
    }));
    stop_child(&mut server);
    std::mem::forget(guard);
}

async fn qualify_granular_multi_welcome(worker_dir: &Path, persist: &Path, relay: &str) {
    let project = "phase2a-welcomes";
    let one = OfficialRecipient::generate().unwrap();
    let two = OfficialRecipient::generate().unwrap();
    let profile = json!({"mode":"group", "name":"Phase 2A two recipients"});
    let onboard = post_to(project, json!({"op":"onboard", "generateTestIdentity":true, "operationId":"setup",
        "recipient":one.public_key_hex(), "extraRecipients":[two.public_key_hex()], "relays":[relay], "conversation":profile}));
    assert_eq!(onboard["ok"], true);
    publish_key_package(worker_dir, relay, persist, &one).await;
    publish_key_package(worker_dir, relay, persist, &two).await;
    let create = post_to(project, json!({"op":"establish", "operationId":"welcome-many", "relays":[relay],
        "conversation":profile, "fault":"before_welcome_publish"}));
    let original = create["welcomes"].as_array().unwrap();
    assert_eq!(original.len(), 2);
    let stage = |action| post_to(project, json!({"op":"phase2a_migration", "text":action}));
    assert_eq!(stage("stage")["staged"], true);
    assert_eq!(stage("promote")["format"], "granular");
    let indexed = std::env::var_os("MARMOT_INTEROP_INDEXED_WELCOMES").is_some();
    if indexed {
        let progress = || post_to(project, json!({"op":"phase2a_history","text":"stage"}));
        assert!((0..96).any(|_| progress()["ready"] == true));
        assert_eq!(post_to(project, json!({"op":"phase2a_history","text":"promote","message":{
            "segmentedAttempts":true,"indexedAttempts":true}}))["active"], true);
    }
    let receipt = |index: usize| {
        let event: TransportMessage = serde_json::from_value(original[index].clone()).unwrap();
        post_to(project, json!({"op":"phase2a_receipt", "operationId":"welcome-many", "message":{
            "eventId":marmot_worker_runtime::Session::message_id_hex(&event), "outcome":"relay_accepted", "relay":relay,
            "attemptId":format!("welcome-result-{index}"), "role":"message"}}))
    };
    let partial = receipt(0);
    assert_ne!(partial["phase"], "relay_accepted");
    let duplicate = receipt(0);
    assert_ne!(duplicate["phase"], "relay_accepted");
    let ready = || post_to(project, json!({"op":"readiness", "conversation":profile}));
    assert_eq!(ready()["onboarding"]["welcomeAccepted"], false);
    let settled = receipt(1);
    assert_eq!(settled["phase"], "relay_accepted");
    if indexed {
        for result in [&partial, &duplicate, &settled] {
            assert_eq!(result["trace"]["unrelatedAttemptReads"], 0, "{result}");
            assert_eq!(result["trace"]["preparedWrites"], 0, "{result}");
        }
        assert_eq!(duplicate["trace"]["recordsWritten"], 0, "{duplicate}");
    }
    assert_eq!(ready()["onboarding"]["welcomeAccepted"], true);
    let saved = post_to(project, json!({"op":"publication", "operationId":"welcome-many"}));
    assert_eq!(saved["message"], create["welcomes"][0]);
}

fn start_phase2a(worker: &Path, persist: &Path, compatible_only: bool) -> Child {
    select_standalone_port();
    start_workerd_configured(worker, persist, compatible_only)
}

fn phase2a_https(body: Value) -> (u16, Value) {
    phase2a_https_for(SENDER, body)
}

fn phase2a_https_for(project: &str, body: Value) -> (u16, Value) {
    let output = Command::new("curl").args([
        "--silent", "--show-error", "--insecure", "--max-time", "10", "--write-out", "\n%{http_code}",
        "-H", &format!("Authorization: Bearer {TOKEN}"), "-H", "content-type: application/json", "--data-binary",
        &body.to_string(), &format!("https://127.0.0.1:{}/marmot?sender={project}", standalone_port()),
    ]).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let text = std::str::from_utf8(&output.stdout).unwrap();
    let (body, code) = text.rsplit_once('\n').unwrap();
    (code.parse().unwrap(), serde_json::from_str(body).unwrap_or(Value::Null))
}

fn profile_phase3_sqlite(fixture: &Path, label: &str, compact: bool) {
    if std::env::var_os("MARMOT_INTEROP_SQLITE_PROFILE").is_none() {
        return;
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(3).unwrap();
    let mut command = Command::new("python3");
    command.arg(repo.join("probes/marmot-phase3/profile-sqlite.py")).arg(fixture).arg(label);
    if compact {
        command.arg("--compact-models");
    }
    let output = command.output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    println!("phase3_sqlite_profile {}", String::from_utf8_lossy(&output.stdout).trim());
}

fn copy_fixture(source: &Path, target: &Path) {
    for entry in source.read_dir().unwrap() {
        let entry = entry.unwrap();
        let destination = target.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            fs::create_dir(&destination).unwrap();
            copy_fixture(&entry.path(), &destination);
        } else {
            fs::copy(entry.path(), destination).unwrap();
        }
    }
}

#[tokio::test]
#[ignore = "runs the isolated Worker and a loopback relay"]
async fn mwg5_delivery_recovers_from_a_pending_optional_notification_output() {
    let _standalone = choose_standalone_port();
    let worker_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    let persist = TestDirectory::new();
    write_dev_vars(&worker_dir);
    let mut server = start_phase2a(&worker_dir, &persist.0, false);
    let mut guard = KillProcess(server.id());
    let mut relay = start_relay(&worker_dir);
    let _relay_guard = KillProcess(relay.child.id());
    let peer = OfficialRecipient::generate().unwrap();
    let package = peer.fresh_key_package().await.unwrap();
    assert_eq!(post(json!({"op":"onboard","generateTestIdentity":true,"operationId":"admission-onboard",
        "recipient":peer.public_key_hex(),"relays":[relay.url]}))["ok"], true);
    let created = post(json!({"op":"create_group","operationId":"admission-welcome","relays":[relay.url],
        "members":[{"bytesHex":hex::encode(package.bytes),"protocolProfile":"current","eventIdHex":"27".repeat(32)}]}));
    let group = created["groupIdHex"].as_str().unwrap();
    let welcome: TransportMessage = serde_json::from_value(created["welcomes"][0].clone()).unwrap();
    let welcome_id = marmot_worker_runtime::Session::message_id_hex(&welcome);
    let peer_group = peer.join_welcome(welcome).await.unwrap();
    let receipt = |operation: &str, event: &str| post(json!({"op":"phase2a_receipt","operationId":operation,
        "message":{"eventId":event,"role":"message","outcome":"relay_accepted","attemptId":operation,"relay":relay.url}}));
    assert_eq!(receipt("admission-welcome", &welcome_id)["phase"], "relay_accepted");

    // Prepare the same synthetic authority format that the deployed application uses.
    assert_eq!(post(json!({"op":"phase2a_migration","text":"stage"}))["staged"], true);
    assert_eq!(post(json!({"op":"phase2a_migration","text":"promote"}))["format"], "granular");
    for step in 0..96 {
        let progress = post(json!({"op":"phase2a_history","text":"stage"}));
        if progress["ready"] == true { break; }
        assert!(step < 95, "{progress}");
    }
    assert_eq!(post(json!({"op":"phase2a_history","text":"promote","message":{
        "indexedAttempts":true,"indexedOutcomes":true,"segmentedAttempts":true}}))["active"], true);
    let ready = || post(json!({"op":"readiness"}));
    assert_eq!(ready()["storageFormat"], "granular_publications_v5_outcomes");

    let update = post(json!({"op":"self_update","operationId":"admission-update","groupIdHex":group}));
    let update_message: TransportMessage = serde_json::from_value(update["message"].clone()).unwrap();
    let update_id = marmot_worker_runtime::Session::message_id_hex(&update_message);
    #[cfg(mdk_selected_queries)]
    {
        stop_child(&mut server);
        server = start_phase2a(&worker_dir, &persist.0, true);
        guard.0 = server.id();
        let revision = || {
            let (code, status) = phase2a_https(json!({"op":"status"}));
            assert_eq!(code, 200, "{status}");
            status["revision"].as_u64().expect("committed revision")
        };
        let before = revision();
        let (code, failure) = phase2a_https(json!({
            "op": "deliver", "operationId": "epoch-refusal", "text": "test alert",
        }));
        assert_eq!(code, 400, "{failure}");
        assert_eq!(failure["failure"], json!({
            "code": "epoch_unsettled", "stage": "admit", "retryable": true, "admission": "not_attempted",
        }));
        assert_eq!(failure["admissionObservation"]["reason"], "app_message_epoch_unsettled");
        assert!(failure.get("nativeRefusalReason").is_none());
        let (code, absent) = phase2a_https(json!({"op":"inspect_operation","operationId":"epoch-refusal"}));
        assert_eq!(code, 200, "{absent}");
        assert_eq!(absent["admission"], "absent");
        assert_eq!(revision(), before);
        let logs = fs::read_to_string(persist.0.join("wrangler.log")).unwrap();
        assert!(logs.lines().any(|line| line.contains("\"operationId\":\"epoch-refusal\"")
            && line.contains("\"nativeRefusalReason\":\"resolving_local_publish\"")),
            "expected the sanitized native refusal reason in Workerd logs");

        stop_child(&mut server);
        server = start_phase2a(&worker_dir, &persist.0, false);
        guard.0 = server.id();
    }
    let input = peer.send_app(&peer_group, 447, "invalid optional content").await.unwrap();
    assert_eq!(post(json!({"op":"ingest","message":input}))["chats"], json!([]));
    assert_eq!(receipt("admission-update", &update_id)["phase"], "relay_accepted");
    stop_child(&mut server);
    server = start_phase2a(&worker_dir, &persist.0, false);
    guard.0 = server.id();
    assert_eq!(ready()["canonicalMembership"], true);
    let status = || post(json!({"op":"status"}));
    let inspect = || post(json!({"op":"inspect_operation","operationId":"admission-chat"}));
    let revision = status()["revision"].clone();
    let mut delivery = json!({"op":"deliver","operationId":"admission-chat","text":"normal alert"});
    delivery["fault"] = json!("before_store");
    let aborted = post_raw(standalone_port(), SENDER, &serde_json::to_vec(&delivery).unwrap(), true);
    assert_eq!(aborted.0, 400);
    assert!(aborted.1.contains("crash_injected:before_store"), "{aborted:?}");
    assert_eq!(status()["revision"], revision);
    assert_eq!(inspect()["admission"], "absent");

    delivery.as_object_mut().unwrap().remove("fault");
    let prepared = post(delivery.clone());
    assert_eq!(prepared["messageEventId"].is_string(), true, "{prepared}");
    let committed = inspect();
    assert_eq!(committed["admission"], "admitted");
    let retry = post(delivery);
    assert_eq!(retry["messageEventId"], committed["messageEventId"]);
    peer.ingest(update_message).await.unwrap();
    peer.settle(&peer_group).await.unwrap();
    let publication = post(json!({"op":"publication","operationId":"admission-chat"}));
    let message: TransportMessage = serde_json::from_value(publication["message"].clone()).unwrap();
    assert_eq!(peer.ingest(message).await.unwrap(), ["normal alert"]);

    stop_child(&mut server);
    server = start_phase2a(&worker_dir, &persist.0, true);
    guard.0 = server.id();
    let (http, refused) = phase2a_https(json!({
        "op":"deliver","operationId":"admission-chat","text":"different fixture payload",
    }));
    assert_eq!(http, 400);
    assert_eq!(refused["failure"]["stage"], "admit");
    assert_eq!(refused["admissionObservation"], json!({
        "check":"operation_binding","reason":"operation_conflict",
    }));
    assert!(!refused.to_string().contains("different fixture payload"));
    let (http, after) = phase2a_https(json!({"op":"inspect_operation","operationId":"admission-chat"}));
    assert_eq!(http, 200);
    assert_eq!(after["messageEventId"], committed["messageEventId"]);

    #[cfg(mdk_selected_queries)]
    {
        stop_child(&mut server);
        server = start_phase2a(&worker_dir, &persist.0, false);
        guard.0 = server.id();
        // Advance the genuine native peer without delivering those updates to
        // Watchdog. Its later-epoch chats must stay owned while the sweep runs.
        for _ in 0..2 {
            peer.self_update_for_qualification(&peer_group).await.unwrap();
        }
        for index in 0..9 {
            let input = peer.send_chat(&peer_group, &format!("later epoch {index}")).await.unwrap();
            assert_eq!(post(json!({"op":"ingest","message":input}))["chats"], json!([]));
        }
        let outgoing = json!({"op":"deliver","operationId":"deferred-budget-alert","text":"after deferred sweep"});
        let status = || post(json!({"op":"status"}))["revision"].as_u64().unwrap();
        let inspect = || post(json!({"op":"inspect_operation","operationId":"deferred-budget-alert"}));
        let before = status();
        let mut interrupted = outgoing.clone();
        interrupted["fault"] = json!("before_head");
        let (http, failed) = post_status(interrupted);
        assert_eq!(http, 400, "{failed}");
        assert!(failed.contains("crash_injected:before_head"), "{failed}");
        assert_eq!(status(), before);
        assert_eq!(inspect()["admission"], "absent");

        let (http, refused) = post_status(outgoing.clone());
        assert_eq!(http, 400, "{refused}");
        assert!(refused.contains("group epoch is unsettled"), "{refused}");
        assert!(status() > before);
        assert_eq!(inspect()["admission"], "absent");

        stop_child(&mut server);
        server = start_phase2a(&worker_dir, &persist.0, false);
        guard.0 = server.id();
        let prepared = (0..4).find_map(|_| {
            let (http, body) = post_status(outgoing.clone());
            if http == 200 {
                Some(serde_json::from_str::<Value>(&body).unwrap())
            } else {
                assert_eq!(http, 400, "{body}");
                assert!(body.contains("group epoch is unsettled"), "{body}");
                assert_eq!(inspect()["admission"], "absent");
                None
            }
        }).expect("ordinary retry must complete after cold reopen");
        assert!(prepared["messageEventId"].is_string());
        assert_eq!(post(outgoing)["messageEventId"], prepared["messageEventId"]);
        let publication = post(json!({"op":"publication","operationId":"deferred-budget-alert"}));
        let message = serde_json::from_value(publication["message"].clone()).unwrap();
        assert_eq!(peer.ingest(message).await.unwrap(), ["after deferred sweep"]);
    }

    stop_child(&mut server);
    stop_child(&mut relay.child);
}

#[tokio::test]
#[ignore = "runs the isolated Worker and a loopback relay"]
async fn sync_cursor_ignores_invalid_relay_timestamp_after_restart() {
    let _standalone = choose_standalone_port();
    let worker_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    let persist = TestDirectory::new();
    write_dev_vars(&worker_dir);
    let mut server = start_phase2a(&worker_dir, &persist.0, false);
    let mut guard = KillProcess(server.id());
    let mut relay = start_relay_with(&worker_dir, Some("sync-over-return"));
    let _relay_guard = KillProcess(relay.child.id());
    let peer = OfficialRecipient::generate().unwrap();
    let package = peer.fresh_key_package().await.unwrap();
    let onboard = post(json!({"op":"onboard", "generateTestIdentity":true, "operationId":"cursor-onboard",
        "recipient":peer.public_key_hex(), "relays":[relay.url]}));
    assert_eq!(onboard["ok"], true);
    let created = post(json!({"op":"create_group", "operationId":"cursor-welcome", "relays":[relay.url],
        "members":[{"bytesHex":hex::encode(package.bytes), "protocolProfile":"current", "eventIdHex":"34".repeat(32)}]}));
    let group = group_from_hex(created["groupIdHex"].as_str().unwrap());
    let welcome: TransportMessage = serde_json::from_value(created["welcomes"][0].clone()).unwrap();
    assert_eq!(peer.join_welcome(welcome).await.unwrap(), group);
    let migrate = |step| post(json!({"op":"phase2a_migration","text":step}));
    assert_eq!(migrate("stage")["staged"], true);
    assert!((0..96).any(|_| migrate("validate_history")["historyReady"] == true));
    assert_eq!(migrate("promote")["format"], "granular");
    assert!((0..96).any(|_| post(json!({"op":"phase2a_history","text":"stage"}))["ready"] == true));
    assert_eq!(post(json!({"op":"phase2a_history","text":"promote","message":{
        "segmentedAttempts":true,"indexedAttempts":true,"indexedOutcomes":true
    }}))["active"], true);
    assert_eq!(post(json!({"op":"readiness"}))["storageFormat"], "granular_publications_v5_outcomes");
    let publish = |event: &Value| {
        let path = persist.0.join("sync-event.json");
        fs::write(&path, serde_json::to_vec(event).unwrap()).unwrap();
        let published = Command::new("node").current_dir(&worker_dir)
            .arg(worker_dir.join("publish-event.mjs"))
            .arg(&relay.url).arg(&path).output().unwrap();
        assert!(published.status.success(), "{}", String::from_utf8_lossy(&published.stderr));
    };
    let first = peer.send_chat(&group, "first verified chat").await.unwrap();
    let first: Value = serde_json::from_slice(&first.payload).unwrap();
    publish(&first);
    let mut malformed = first.clone();
    malformed["id"] = json!("f1".repeat(32));
    malformed["created_at"] = json!(first["created_at"].as_u64().unwrap() + 3600);
    publish(&malformed);
    use nostr::event::FinalizeEvent;
    use nostr::prelude::{EventBuilder, Kind, Tag, Timestamp};
    let out_of_scope = EventBuilder::new(Kind::Custom(999), "wrong synchronization stream")
        .custom_created_at(Timestamp::from_secs(first["created_at"].as_u64().unwrap() + 7200))
        .finalize(peer.keys()).unwrap();
    publish(&serde_json::to_value(&out_of_scope).unwrap());
    let failure = post(json!({"op":"sync","relays":[relay.url],"fault":"sync_after_ingress"}));
    assert_eq!(failure["ok"], false, "{failure}");
    assert_eq!(failure["chats"], json!([]));
    assert!(failure["pages"].as_array().unwrap().iter().any(|page|
        page["stream"] == "group-445" && page["failed"] == true));
    let sync = || post(json!({"op":"sync","relays":[relay.url]}));
    let page = sync();
    assert_eq!(page["ok"], true, "{page}");
    assert_eq!(page["chats"], json!(["first verified chat"]));

    stop_child(&mut server);
    server = start_phase2a(&worker_dir, &persist.0, false);
    guard.0 = server.id();
    while marmot_worker_runtime::clock::unix_secs() <= first["created_at"].as_u64().unwrap() {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let second = peer.send_chat(&group, "second verified chat").await.unwrap();
    let second: Value = serde_json::from_slice(&second.payload).unwrap();
    assert!(second["created_at"].as_u64().unwrap() > first["created_at"].as_u64().unwrap());
    publish(&second);
    let page = sync();
    assert_eq!(page["ok"], true, "{page}");
    assert_eq!(page["chats"], json!(["second verified chat"]));
    assert_eq!(sync()["chats"], json!([]));

    // Distinct relay cuts, duplicate IDs and reversed response order all use
    // the same real Worker cursor. Each relay applies the filter's limit.
    let mut lower = start_relay_with(&worker_dir, Some("sync-cap-20"));
    let mut upper = start_relay_with(&worker_dir, Some("sync-reverse"));
    let _lower_guard = KillProcess(lower.child.id());
    let _upper_guard = KillProcess(upper.child.id());
    let route = first["tags"].as_array().unwrap().iter()
        .find(|tag| tag[0] == "h").unwrap()[1].as_str().unwrap();
    let signed_gossip = |stamp, content: String| {
        let event = EventBuilder::new(Kind::Custom(447), content)
            .tag(Tag::custom("h", [route]))
            .custom_created_at(Timestamp::from_secs(stamp))
            .finalize(peer.keys()).unwrap();
        serde_json::to_value(event).unwrap()
    };
    let gossip = |stamp, sequence| signed_gossip(stamp, format!("cursor fixture {sequence}"));
    let publish_page = |relay: &str, events: Vec<Value>| {
        let path = persist.0.join("sync-batch.json");
        fs::write(&path, serde_json::to_vec(&events).unwrap()).unwrap();
        let script = r#"
          import { readFileSync } from 'node:fs';
          import { WebSocket } from 'ws';
          const events = JSON.parse(readFileSync(process.argv[2], 'utf8'));
          const pending = new Set(events.map(event => event.id));
          const socket = new WebSocket(process.argv[1]);
          const timer = setTimeout(() => process.exit(1), 5000);
          socket.on('open', () => events.forEach(event => socket.send(JSON.stringify(['EVENT', event]))));
          socket.on('message', raw => {
            const frame = JSON.parse(raw);
            if (frame[0] === 'OK' && frame[2] === true) pending.delete(frame[1]);
            if (!pending.size) { clearTimeout(timer); socket.close(); }
          });
        "#;
        let output = Command::new("node").current_dir(&worker_dir)
            .args(["--input-type=module", "-e", script, relay]).arg(&path).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    };
    let page_for = |result: &Value, stream: &str| result["pages"].as_array().unwrap()
        .iter().find(|page| page["stream"] == stream).unwrap().clone();
    publish_page(&lower.url, (90..=110).map(|stamp| gossip(stamp, stamp)).collect());
    publish_page(&upper.url, (120..=140).map(|stamp| gossip(stamp, stamp)).collect());
    publish_page(&lower.url, vec![gossip(140, 140)]);
    let multi_sync = || post(json!({"op":"sync","relays":[lower.url,upper.url]}));
    let first_page = page_for(&multi_sync(), "group-gossip");
    assert_eq!(first_page["until"], 121, "{first_page}");
    assert_eq!(first_page["since"], 0, "{first_page}");

    stop_child(&mut server);
    server = start_phase2a(&worker_dir, &persist.0, false);
    guard.0 = server.id();
    let next_page = page_for(&multi_sync(), "group-gossip");
    assert_eq!(next_page["until"], 91, "{next_page}");
    let caught_up = page_for(&multi_sync(), "group-gossip");
    assert_eq!(caught_up["since"], 140, "{caught_up}");
    assert_eq!(caught_up["until"], Value::Null, "{caught_up}");
    assert_eq!(caught_up["caughtUp"], true, "{caught_up}");
    assert_eq!(page_for(&multi_sync(), "group-gossip")["caughtUp"], true);

    let mut burst = start_relay_with(&worker_dir, Some("sync-reverse"));
    let _burst_guard = KillProcess(burst.child.id());
    let burst_sync = || post(json!({"op":"sync","relays":[lower.url,burst.url]}));
    publish_page(&burst.url, (0..21).map(|sequence| gossip(200, sequence)).collect());
    assert_eq!(page_for(&burst_sync(), "group-gossip")["until"], 200);
    let third = peer.send_chat(&group, "independent chat while gossip is saturated").await.unwrap();
    publish_page(&lower.url, vec![serde_json::from_slice(&third.payload).unwrap()]);
    let held = burst_sync();
    let saturated = page_for(&held, "group-gossip");
    assert_eq!(saturated["hold"], "timestamp_saturated", "{held}");
    assert_eq!(saturated["since"], 140);
    assert_eq!(saturated["until"], 200);
    assert_eq!(held["chats"], json!(["independent chat while gossip is saturated"]));

    // An older event proves that the uncapped relay crossed the saturated
    // second in its larger page. A short same-second reply alone cannot.
    publish_page(&burst.url, vec![gossip(199, 199)]);
    stop_child(&mut server);
    server = start_phase2a(&worker_dir, &persist.0, false);
    guard.0 = server.id();
    let wider = page_for(&burst_sync(), "group-gossip");
    assert_eq!(wider["until"], 199, "{wider}");
    assert_eq!(wider["since"], 140, "{wider}");
    let finished = page_for(&burst_sync(), "group-gossip");
    assert_eq!(finished["since"], 200, "{finished}");
    assert_eq!(finished["caughtUp"], true, "{finished}");

    // A hard-capped relay still owes its saturated second even when an older
    // event exists on that relay and a separate relay has finished its page.
    publish_page(&lower.url, (0..21).map(|sequence| gossip(260, sequence)).collect());
    publish_page(&lower.url, vec![gossip(259, 259)]);
    assert_eq!(page_for(&multi_sync(), "group-gossip")["until"], 260);
    let capped = page_for(&multi_sync(), "group-gossip");
    assert_eq!(capped["hold"], "timestamp_saturated", "{capped}");
    assert_eq!(capped["since"], 200, "{capped}");
    assert_eq!(capped["until"], 260, "{capped}");

    // An unavailable relay cannot attest the window, while the other
    // streams still execute and expose their own health independently.
    stop_child(&mut upper.child);
    let partial = multi_sync();
    assert_eq!(page_for(&partial, "group-gossip")["hold"], "relay_unavailable");
    assert_eq!(page_for(&partial, "group-gossip")["until"], 260);

    let mut large = start_relay(&worker_dir);
    let _large_guard = KillProcess(large.child.id());
    publish_page(&large.url, (0..21).map(|sequence| signed_gossip(240,
        format!("{sequence}{}", "x".repeat(6_500)))).collect());
    publish_page(&large.url, vec![gossip(239, 239)]);
    let large_sync = || post(json!({"op":"sync","relays":[large.url]}));
    assert_eq!(page_for(&large_sync(), "group-gossip")["until"], 240);
    let over_budget = page_for(&large_sync(), "group-gossip");
    assert_eq!(over_budget["hold"], "timestamp_saturated", "{over_budget}");
    assert_eq!(over_budget["since"], 200, "{over_budget}");
    assert_eq!(over_budget["until"], 240, "{over_budget}");
    stop_child(&mut large.child);
    stop_child(&mut burst.child);
    stop_child(&mut lower.child);
    stop_child(&mut server);
    stop_child(&mut relay.child);
}

#[tokio::test]
#[ignore = "qualifies inactive retained-image authority in isolated workerd"]
async fn scoped_retained_images_and_prepared_chat_share_authority_commit() {
    scoped_retained_images_fixture(None).await;
}


#[cfg(mdk_selected_queries)]
#[tokio::test]
#[ignore = "qualifies optional terminal chat compaction on MWIL in optimized workerd"]
async fn settled_chat_retirement_omits_only_the_redundant_preparation() {
    use marmot_worker_runtime::push::{Platform, encrypt_token};
    use std::io::Write as _;

    let _standalone = choose_standalone_port();
    let worker = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    let persist = TestDirectory::new();
    let control = TestDirectory::new();
    let source_case = TestDirectory::new();
    let capacity_reader = std::env::var_os("MARMOT_INTEROP_CAPACITY_READER").map(PathBuf::from);
    let rollback = std::env::var_os("WATCHDOG_PHASE3_ROLLBACK_READER").map(|path| {
        let path = PathBuf::from(path);
        let fixture = TestDirectory::new();
        std::os::unix::fs::symlink(path.join("build").canonicalize().unwrap(), fixture.0.join("build")).unwrap();
        std::os::unix::fs::symlink(worker.join("node_modules").canonicalize().unwrap(), fixture.0.join("node_modules")).unwrap();
        fs::copy(worker.join("wrangler.toml"), fixture.0.join("wrangler.toml")).unwrap();
        write_dev_vars(&fixture.0);
        fixture
    });
    write_dev_vars(&worker);
    let mut server = start_phase2a(&worker, &persist.0, false);
    let mut guard = KillProcess(server.id());
    let project = if capacity_reader.is_some() {
        "phase4-capacity-density"
    } else {
        "phase2b-history-scale"
    };
    let relay = "ws://127.0.0.1:8556";
    let peer = OfficialRecipient::generate().unwrap();
    let peer_key = peer.public_key_hex();
    let package = peer.fresh_key_package().await.unwrap();
    let post = |command| post_to(project, command);
    assert_eq!(post(json!({"op":"onboard","generateTestIdentity":true,"recipient":peer_key,
        "operationId":"onboard","relays":[relay]}))["ok"], true);
    let welcome = post(json!({"op":"create_group","operationId":"welcome","relays":[relay],
        "members":[{"bytesHex":hex::encode(package.bytes),"protocolProfile":"current","eventIdHex":"2d".repeat(32)}]}));
    let group = welcome["groupIdHex"].as_str().unwrap();
    let welcome_message: TransportMessage = serde_json::from_value(welcome["welcomes"][0].clone()).unwrap();
    assert_eq!(peer.join_welcome(welcome_message).await.unwrap(), group_from_hex(group));

    let migrate = |step| post(json!({"op":"phase2a_migration","text":step}));
    assert_eq!(migrate("stage")["staged"], true);
    assert!((0..96).any(|_| migrate("validate_history")["historyReady"] == true));
    assert_eq!(migrate("promote")["format"], "granular");
    assert!((0..96).any(|_| post(json!({"op":"phase2a_history","text":"stage"}))["ready"] == true));
    assert_eq!(post(json!({"op":"phase2a_history","text":"promote","message":{
        "admissionBudgetBytes":if capacity_reader.is_some() {27_500_000} else {900_000_000},"segmentedAttempts":true,"indexedAttempts":true,"indexedOutcomes":true
    }}))["active"], true);
    let notification_token = encrypt_token(Platform::Fcm, b"phase4-test", &peer_key).unwrap();
    let receipt = |operation: &str, role: &str, event: &Value, id: &str, outcome: &str| {
        post(json!({"op":"phase2a_receipt","operationId":operation,"message":{
            "eventId":event,"role":role,"attemptId":id,"relay":relay,"outcome":outcome
        }}))
    };
    let prepare = |operation: &str| post(json!({"op":"send","operationId":operation,
        "groupIdHex":group,"text":"retention qualification"}));
    let operation = "alt_6728f069-ae70-4e56-aeee-fa57ddf4cb00";
    let first = prepare(operation);
    assert_eq!(prepare(operation)["message"], first["message"]);
    assert_eq!(receipt(operation, "message", &first["messageEventId"], "unknown", "completion_unknown")["phase"], "completion_unknown");
    assert_eq!(prepare(operation)["message"], first["message"]);

    let finish = |operation: &str, chat: &Value| {
        assert_eq!(receipt(operation, "message", &chat["messageEventId"], "chat-accepted", "relay_accepted")["phase"], "relay_accepted");
        let push = post(json!({"op":"stage_push","operationId":operation,
            "serverPubkeyHex":peer_key,"encryptedTokenHex":hex::encode(&notification_token)}));
        assert!(push["trigger"]["id"].is_string(), "{push}");
        assert_eq!(receipt(operation, "push", &push["trigger"]["id"], "push-accepted", "relay_accepted")["phase"], "relay_accepted");
        push["trigger"]["id"].clone()
    };
    let trigger = finish(operation, &first);
    let readiness = || post(json!({"op":"readiness"}));
    let inspect = || post(json!({"op":"inspect_operation","operationId":operation}));
    let receive = |message: &TransportMessage| {
        assert_eq!(post(json!({"op":"ingest","message":message}))["custody"], "retained");
        let mut chats = 0;
        for _ in 0..8 {
            let outcome = post(json!({"op":"recover_replay"}));
            chats += outcome["recovery"]["chats"].as_u64().unwrap_or_default();
            if outcome["recovery"]["state"] == "idle" {
                assert_eq!(chats, 1, "{outcome}");
                assert_eq!(post(json!({"op":"ingest","message":message}))["custody"], "canonical");
                return;
            }
        }
        panic!("one native chat did not reach canonical ownership");
    };
    // Build the receipts with the existing MWG5 qualification helper.
    // The retirement itself must run only after selecting the MWIL provider.
    let retained = |message| post(json!({"op":"phase3_retained_rehearsal","message":message}));
    let source = retained(json!({"action":"preflight"}));
    assert_eq!(retained(json!({"action":"import","sourceRevision":source["sourceRevision"],
        "sourceGeneration":source["sourceGeneration"]}))["imported"], true);

    let sweep = || post(json!({"op":"settle_due"}));
    let fault = || json!({"op":"phase2a_settle_due","fault":"before_head",
        "message":{"nowMs":marmot_worker_runtime::clock::unix_ms()}});
    stop_child(&mut server);
    copy_fixture(&persist.0, &source_case.0);
    profile_phase3_sqlite(&source_case.0, "source-archive-present", false);
    writeln!(fs::OpenOptions::new().append(true).open(worker.join(".dev.vars")).unwrap(),
        "MARMOT_RETIRE_MWG5_SOURCE_PROJECTS={project}").unwrap();
    server = start_phase2a(&worker, &source_case.0, false);
    guard.0 = server.id();
    let source_bytes = readiness()["storageCapacity"]["archivedMwg5SourceSealedBytes"].clone();
    assert!(source_bytes.as_u64().unwrap() > 0);
    assert_eq!(sweep()["retiredMwg5SourceBytes"], 0, "pending Welcome must take priority");
    let welcome_event = marmot_worker_runtime::Session::message_id_hex(
        &serde_json::from_value(welcome["welcomes"][0].clone()).unwrap());
    assert_eq!(receipt("welcome", "message", &json!(welcome_event), "welcome-accepted", "relay_accepted")["phase"], "relay_accepted");
    let image = |action| post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
        "message":{"action":action,"image":"source-retirement-state"}}));
    assert_eq!(image("capture_state")["captured"], true);
    let source_revision = readiness()["storageCapacity"]["committedRevision"].clone();
    let (status, error) = post_raw(standalone_port(), project, &serde_json::to_vec(&fault()).unwrap(), true);
    assert_eq!(status, 400, "{error}");
    assert!(error.contains("crash_injected:before_head"), "{error}");
    assert_eq!(readiness()["storageCapacity"]["committedRevision"], source_revision);
    assert_eq!(readiness()["storageCapacity"]["archivedMwg5SourceSealedBytes"], source_bytes);
    let source_retirement = sweep();
    assert_eq!(source_retirement["retiredMwg5SourceBytes"], source_bytes, "{source_retirement}");
    stop_child(&mut server);
    profile_phase3_sqlite(&source_case.0, "source-archive-retired", false);
    server = start_phase2a(&worker, &source_case.0, false);
    guard.0 = server.id();
    assert_eq!(readiness()["storageCapacity"]["mwg5SourceRetired"], true);
    assert_eq!(readiness()["storageCapacity"]["archivedMwg5SourceSealedBytes"], 0);
    assert_eq!(sweep()["retiredMwg5SourceBytes"], 0);
    assert_eq!(inspect()["evidence"], "relay_acknowledgement");
    assert_eq!(image("restore")["restored"], true);
    let candidate_budget = std::env::var("MARMOT_INTEROP_CAPACITY_BYTES")
        .map_or(96_000_000, |value| value.parse::<u64>().expect("capacity bytes"));
    assert!(matches!(candidate_budget, 96_000_000 | 1_000_000_000));
    if let Some(reader) = &capacity_reader {
        let fixture = TestDirectory::new();
        std::os::unix::fs::symlink(reader.join("build").canonicalize().unwrap(), fixture.0.join("build")).unwrap();
        std::os::unix::fs::symlink(worker.join("node_modules").canonicalize().unwrap(), fixture.0.join("node_modules")).unwrap();
        fs::copy(worker.join("wrangler.toml"), fixture.0.join("wrangler.toml")).unwrap();
        write_dev_vars(&fixture.0);
        let token = "47".repeat(32);
        let account = readiness()["pubkey"].as_str().unwrap().to_owned();
        let write_grant = |account_hex: &str| {
            let grant = json!({"token":token,"project":project,"budget":candidate_budget,
                "mayRaiseAdmissionBudget":true,"budgetAccountHex":account_hex});
            write_dev_vars(&fixture.0);
            writeln!(fs::OpenOptions::new().append(true).open(fixture.0.join(".dev.vars")).unwrap(),
                "MARMOT_PERSISTENCE_ACTIVATION_GRANT='{grant}'").unwrap();
        };
        write_grant(&"ab".repeat(32));
        stop_child(&mut server);
        server = start_phase2a(&fixture.0, &source_case.0, true);
        guard.0 = server.id();
        let candidate_readiness = || {
            let (code, response) = phase2a_https_for(project, json!({"op":"readiness"}));
            assert_eq!(code, 200, "{response}");
            response
        };
        let initial = candidate_readiness();
        let capacity = &initial["storageCapacity"];
        let revision = capacity["committedRevision"].as_u64().unwrap();
        let request = json!({"project":project,"accountHex":initial["pubkey"],"expectedGeneration":1,
            "expectedRevision":revision,"expectedAdmissionBudgetBytes":27_500_000,
            "source":"MWIL","target":"MWIL","action":"raise_admission_budget","approvalId":"synthetic-capacity-raise"});
        let call = |body: &Value, approval: &str| {
            let url = format!("https://127.0.0.1:{}/marmot/persistence-activation?sender={project}",standalone_port());
            let output = Command::new("curl").args(["-ksS","--max-time","10","-w","\n%{http_code}",
                "-H",&format!("Authorization: Bearer {TOKEN}"),
                "-H",&format!("X-Watchdog-Persistence-Authorization: Bearer {approval}"),
                "-H","content-type: application/json","--data-binary",&body.to_string(),&url]).output().unwrap();
            assert!(output.status.success());
            let response = std::str::from_utf8(&output.stdout).unwrap();
            let (body, code) = response.rsplit_once('\n').unwrap();
            (code.parse::<u16>().unwrap(), body.to_owned())
        };
        assert_eq!(call(&request, &token).0, 409);
        let unchanged = candidate_readiness();
        assert_eq!(unchanged["storageCapacity"]["committedRevision"], revision);
        assert_eq!(unchanged["storageCapacity"]["granularAdmissionBytes"]["limit"], 27_500_000);
        stop_child(&mut server);
        write_grant(&account);
        server = start_phase2a(&fixture.0, &source_case.0, true);
        guard.0 = server.id();
        assert_eq!(call(&request, &"52".repeat(32)).0, 403);
        let mut wrong_budget = request.clone();
        wrong_budget["expectedAdmissionBudgetBytes"] = json!(27_500_001);
        assert_eq!(call(&wrong_budget, &token).0, 409);
        assert_eq!(candidate_readiness()["storageCapacity"]["committedRevision"], revision);
        let (code, response) = call(&request, &token);
        assert_eq!(code, 200, "{response}");
        let response: Value = serde_json::from_str(&response).unwrap();
        assert_eq!(response["revision"], revision + 1);
        assert_eq!(response["admissionBudgetBytes"], candidate_budget);
        assert_eq!(response["settlementReserveBytes"], capacity["settlementReserveBytes"]);
        assert_eq!(call(&request, &token).0, 409);
        assert_eq!(candidate_readiness()["storageCapacity"]["granularAdmissionBytes"]["limit"],candidate_budget);
        stop_child(&mut server);
        server = start_phase2a(&worker, &source_case.0, false);
        guard.0 = server.id();
        assert_eq!(readiness()["storageCapacity"]["mwg5SourceRetired"], true);
        assert_eq!(inspect()["evidence"], "relay_acknowledgement");
        println!("phase4_capacity_raise {}", json!({"previous":27_500_000,"approved":candidate_budget,
            "revision":revision + 1,"reserve":response["settlementReserveBytes"],"replayRejected":true}));
        if let Ok(profile) = std::env::var("MARMOT_INTEROP_CAPACITY_PRESSURE") {
            assert!(matches!(profile.as_str(), "near" | "low"));
            let near = profile == "near";
            let mut pressure_relay = start_relay(&worker);
            let _pressure_relay_guard = KillProcess(pressure_relay.child.id());
            let native_group = group_from_hex(group);
            let mut registration = token_record(group, &peer_key, peer.own_leaf(&native_group).unwrap(),
                &peer_key, &pressure_relay.url, b"phase4-test", &notification_token);
            registration.owner_sig = push::sign_owner_proof(peer.keys(), &registration, false).unwrap();
            let gossip = json!({"v":"marmot-push-v1","tokens":[gossip_entry(&registration)]}).to_string();
            publish_gossip(&worker, &pressure_relay.url, &source_case.0, &peer, &native_group, 447, &gossip).await;
            wait_for_recipient_tokens(project, &pressure_relay.url, 1);
            let mut rows = 0;
            let mut allocated = readiness()["storageCapacity"]["sqliteDatabaseBytes"].as_u64().unwrap();
            // Populate real authenticated history and attempt families in the
            // isolated MWIL authority. Filler facts do not represent MLS traffic.
            while near && allocated < candidate_budget - 24_200_000 {
                let batch = post(json!({"op":"phase2a_history","text":"qualify_insert",
                    "message":{"index":rows,"records":128,"archive":rows % 512 == 0}}));
                rows += 128;
                assert!(rows <= 200_000, "fixture did not reach near-capacity allocation");
                allocated = batch["databaseBytes"].as_u64().unwrap();
            }
            let find = |index| post(json!({"op":"phase2a_history","text":"qualify_lookup","message":{"index":index}}));
            if near {
                for index in [0, rows / 2, rows - 1] {
                    assert_eq!(find(index)["present"], true);
                }
                assert_eq!(find(rows)["present"], false);
            }
            let late_operation = "capacity-late-receipt";
            let late_event = (candidate_budget == 1_000_000_000 && !near).then(|| {
                let prepared = prepare(late_operation);
                let event = prepared["messageEventId"].clone();
                assert_eq!(receipt(late_operation, "message", &event, "known-rejection", "rejected")["phase"], "rejected");
                assert_eq!(readiness()["storageCapacity"]["unresolvedJournal"]["used"], 0);
                event
            });
            let mut holds = Vec::new();
            let mut at_pressure = None;
            let mut preparation_samples = Vec::new();
            for i in 0..20 {
                let operation = format!("capacity-hold-{i}");
                let request = json!({"op":"send","operationId":operation,"groupIdHex":group,
                    "text":"retention qualification"});
                let before = readiness()["storageCapacity"].clone();
                let started = std::time::Instant::now();
                let (code, response) = post_raw(standalone_port(),project,&serde_json::to_vec(&request).unwrap(),true);
                if code == 400 {
                    assert!(response.contains("granular elective admission capacity exhausted")
                        || response.contains("storage_capacity_exhausted"), "{response}");
                    assert_eq!(readiness()["storageCapacity"]["committedRevision"],before["committedRevision"]);
                    at_pressure = Some(before);
                    break;
                }
                assert_eq!(code, 200, "{response}");
                let prepared: Value = serde_json::from_str(&response).unwrap();
                assert!(prepared["messageEventId"].is_string(), "{prepared}");
                if preparation_samples.len() < 3 {
                    preparation_samples.push(json!({"elapsedMs":started.elapsed().as_millis(),"trace":prepared["trace"]}));
                }
                holds.push((operation, prepared["messageEventId"].clone()));
            }
            let at_pressure = at_pressure.expect("expected elective refusal");
            let expected = if near {
                3..=4
            } else if candidate_budget == 1_000_000_000 {
                assert!(at_pressure["remainingElectiveBytes"].as_u64().unwrap() > 800_000_000,
                    "debt refusal must be independent of available space: {at_pressure}");
                assert_eq!(at_pressure["electivePublicationDebtLimit"], 19);
                19..=19
            } else {
                18..=19
            };
            assert!(expected.contains(&holds.len()), "{at_pressure}");
            assert_eq!(at_pressure["unresolvedJournal"]["used"], holds.len());
            assert_eq!(at_pressure["settlementReserveBytes"],3_808_192 + holds.len() as u64 * 4_761_530);
            let mut at_reopen = at_pressure.clone();
            if let Some(event) = late_event {
                let updated = receipt(late_operation, "message", &event, "late-exact-receipt", "completion_unknown");
                assert_eq!(updated["phase"], "completion_unknown");
                for field in ["protocolHydrations", "protocolSerializations", "protocolWrites"] {
                    assert_eq!(updated["trace"][field], 0, "{updated}");
                }
                at_reopen = readiness()["storageCapacity"].clone();
                assert_eq!(at_reopen["unresolvedJournal"]["used"], 20);
                assert_eq!(at_reopen["settlementReserveBytes"], 3_808_192 + 20 * 4_761_530);
                assert_eq!(at_reopen["settlementReserveDeficitBytes"], 0);
                holds.insert(0, (late_operation.into(), event));
                println!("phase4_capacity_late_receipt {}", json!({"debt":20,
                    "reserve":at_reopen["settlementReserveBytes"], "trace":updated["trace"]}));
            }
            if candidate_budget == 1_000_000_000 {
                let mut receipt_samples = Vec::new();
                for (operation, event) in holds.iter().take(3) {
                    let started = std::time::Instant::now();
                    let updated = receipt(operation, "message", event, "capacity-unknown-reply", "completion_unknown");
                    assert_eq!(updated["phase"], "completion_unknown");
                    for field in ["protocolHydrations", "protocolSerializations", "protocolWrites"] {
                        assert_eq!(updated["trace"][field], 0, "{updated}");
                    }
                    assert_eq!(updated["trace"]["readsByFamily"]["protocol"].as_u64().unwrap_or(0), 0);
                    receipt_samples.push(json!({"elapsedMs":started.elapsed().as_millis(),"trace":updated["trace"]}));
                }
                at_reopen = readiness()["storageCapacity"].clone();
                assert_eq!(at_reopen["unresolvedJournal"]["used"], holds.len());
                assert_eq!(at_reopen["settlementReserveDeficitBytes"], 0);
                println!("phase4_capacity_operation_cost {}", json!({"allocation":allocated,
                    "preparation":preparation_samples,"receiptOnly":receipt_samples}));
            }
            stop_child(&mut server);
            if let Some(reader) = &rollback {
                server = start_phase2a(&reader.0, &source_case.0, true);
                guard.0 = server.id();
                let (code, ready) = phase2a_https_for(project, json!({"op":"readiness"}));
                assert_eq!(code, 200, "{ready}");
                assert_eq!(ready["storageCapacity"]["unresolvedJournal"]["used"], holds.len());
                assert_eq!(ready["storageCapacity"]["settlementReserveBytes"], at_reopen["settlementReserveBytes"]);
                for (operation, event) in &holds {
                    let (code, retry) = phase2a_https_for(project, json!({"op":"publication","operationId":operation}));
                    assert_eq!(code, 200, "{retry}");
                    assert_eq!(retry["messageEventId"], *event);
                }
                stop_child(&mut server);
            }
            server = start_phase2a(&worker, &source_case.0, false);
            guard.0 = server.id();
            for (operation, event) in &holds {
                let exact = prepare(operation);
                assert_eq!(exact["messageEventId"], *event);
                let settled = post(json!({"op":"reconcile","operationId":operation,
                    "publish":true,"relays":[pressure_relay.url]}));
                assert_eq!(settled["messageEventId"], *event, "{settled}");
                assert_eq!(settled["messagePhase"], "relay_accepted", "{settled}");
                assert_eq!(settled["pushPhase"], "relay_accepted", "{settled}");
                let published = retrieve_public_event(&worker, &[&pressure_relay.url], json!({"ids":[event]}));
                assert_eq!(nostr_event(&exact["message"]), published);
                let native_message = serde_json::from_value(exact["message"].clone()).unwrap();
                assert_eq!(peer.ingest(native_message).await.unwrap(), ["retention qualification"]);
                let trigger = retrieve_public_event(&worker, &[&pressure_relay.url],
                    json!({"ids":[settled["pushEventId"]]}));
                let trigger = serde_json::from_value(trigger).unwrap();
                assert_eq!(UnwrappedGift::from_gift_wrap(peer.keys(), &trigger).unwrap().rumor.kind,
                    Kind::Custom(446));
            }
            stop_child(&mut pressure_relay.child);
            let after = readiness();
            assert_eq!(after["storageCapacity"]["unresolvedJournal"]["used"],0);
            assert_eq!(after["storageCapacity"]["settlementReserveDeficitBytes"],0);
            assert_eq!(after["storageCapacity"]["mwg5SourceRetired"],true);
            println!("phase4_capacity_pressure {}",json!({"profile":profile,"syntheticFacts":rows,"densityAllocation":allocated,
                "atRefusal":at_pressure,"afterExactSettlements":after["storageCapacity"]}));
        }
    }
    if let Some(reader) = &rollback {
        let revision = readiness()["storageCapacity"]["committedRevision"].clone();
        stop_child(&mut server);
        server = start_phase2a(&reader.0, &source_case.0, true);
        guard.0 = server.id();
        let (status, ready) = phase2a_https_for(project, json!({"op":"readiness"}));
        assert_eq!(status, 200, "{ready}");
        assert_eq!(ready["storageCapacity"]["committedRevision"], revision);
        if capacity_reader.is_some() {
            assert_eq!(ready["storageCapacity"]["granularAdmissionBytes"]["limit"],candidate_budget);
        }
        let (status, prepared) = phase2a_https_for(project, json!({"op":"send","groupIdHex":group,
            "operationId":"archive-free-compatible-reader","text":"distinct reader after source retirement"}));
        assert_eq!(status, 200, "{prepared}");
        assert!(prepared["messageEventId"].is_string(), "{prepared}");
        stop_child(&mut server);
        server = start_phase2a(&worker, &source_case.0, false);
        guard.0 = server.id();
        assert_eq!(readiness()["storageCapacity"]["mwg5SourceRetired"], true);
    }
    let inbound = peer.send_chat(&group_from_hex(group), "peer survives source retirement").await.unwrap();
    receive(&inbound);
    stop_child(&mut server);
    if capacity_reader.is_some() {
        return;
    }

    write_dev_vars(&worker);
    server = start_phase2a(&worker, &persist.0, false);
    guard.0 = server.id();
    // Unresolved fillers prevent retirement of the selected operation during
    // admission. The synthetic budget isolates journal pressure from the
    // separate, previously qualified SQLite settlement reserve case.
    for index in 0..66 {
        if readiness()["storageCapacity"]["activeJournal"]["used"].as_u64().unwrap() > 64 {
            break;
        }
        let other = format!("retention-filler-{index}");
        assert_eq!(prepare(&other)["messagePhase"], "accepted_pending");
    }
    assert_eq!(readiness()["storageCapacity"]["activeJournal"]["used"], 65);
    assert_eq!(inspect()["evidence"], "relay_acknowledgement");
    stop_child(&mut server);
    copy_fixture(&persist.0, &control.0);

    let archived_body = || json!({"op":"phase2a_settlement_evidence","operationId":operation});
    server = start_phase2a(&worker, &control.0, false);
    guard.0 = server.id();
    let baseline = sweep();
    assert_eq!(baseline["pressureRetired"], 1, "{baseline}");
    assert_eq!(post(archived_body())["message"], first["message"]);
    let retired = inspect();
    assert_eq!(retired["evidence"], "retired");
    stop_child(&mut server);
    profile_phase3_sqlite(&control.0, "settled-retirement-with-preparation", false);

    writeln!(fs::OpenOptions::new().append(true).open(worker.join(".dev.vars")).unwrap(),
        "MARMOT_COMPACT_SETTLED_CHAT_PROJECTS={project}").unwrap();
    server = start_phase2a(&worker, &persist.0, false);
    guard.0 = server.id();
    let revision = readiness()["storageCapacity"]["committedRevision"].clone();
    let (status, error) = post_raw(standalone_port(), project, &serde_json::to_vec(&fault()).unwrap(), true);
    assert_eq!(status, 400, "{error}");
    assert!(error.contains("crash_injected:before_head"), "{error}");
    assert_eq!(readiness()["storageCapacity"]["committedRevision"], revision);
    assert_eq!(inspect()["evidence"], "relay_acknowledgement");

    let compact = sweep();
    assert_eq!(compact["pressureRetired"], 1, "{compact}");
    assert!(compact["trace"]["writesByFamily"].get("retired_prepared").is_none(), "{compact}");
    let baseline_bytes = baseline["trace"]["writeBytesByFamily"]["retired_prepared"].as_u64().unwrap();
    assert!(baseline_bytes > 0);
    stop_child(&mut server);
    profile_phase3_sqlite(&persist.0, "settled-retirement-without-preparation", false);
    // Reopen with the feature disabled. Historical lookups use the same schema.
    write_dev_vars(&worker);
    server = start_phase2a(&worker, &persist.0, false);
    guard.0 = server.id();
    let after = inspect();
    for field in ["evidence", "messageEventId", "pushEventId", "messageState", "pushState", "disposition"] {
        assert_eq!(after[field], retired[field], "{field}");
    }
    assert_eq!(post(archived_body())["message"], Value::Null);
    let archive = post(json!({"op":"phase2a_history","text":"qualify_runtime_archive","message":{
        "operation":operation,"terminalEvent":trigger,
    }}));
    assert_eq!(archive["fact"]["message_event_id"], first["messageEventId"]);
    assert_eq!(archive["archive"]["records"][0]["attempt_id"], "unknown");
    assert_eq!(archive["archive"]["records"][2]["attempt_id"], "push-accepted");
    assert_eq!(archive["terminalOutcome"][0], "relay_accepted");
    assert_eq!(post(json!({"op":"reconcile","operationId":operation}))["resubmittable"], false);
    let revision = readiness()["storageCapacity"]["committedRevision"].clone();
    let late = json!({"op":"phase2a_receipt","operationId":operation,"message":{
        "eventId":trigger,"role":"push","attemptId":"push-accepted","relay":relay,"outcome":"relay_accepted"
    }});
    let (status, error) = post_raw(standalone_port(), project, &serde_json::to_vec(&late).unwrap(), true);
    assert_eq!(status, 400, "{error}");
    assert!(error.contains("publication is retired"), "{error}");
    assert_eq!(readiness()["storageCapacity"]["committedRevision"], revision);
    assert_eq!(sweep()["pressureRetired"], 0);
    let reply = peer.send_chat(&group_from_hex(group), "peer survives compaction").await.unwrap();
    receive(&reply);
    if let Some(reader) = &rollback {
        let revision = readiness()["storageCapacity"]["committedRevision"].clone();
        stop_child(&mut server);
        server = start_phase2a(&reader.0, &persist.0, true);
        guard.0 = server.id();
        let (status, ready) = phase2a_https_for(project, json!({"op":"readiness"}));
        assert_eq!(status, 200, "{ready}");
        assert_eq!(ready["storageCapacity"]["committedRevision"], revision);
        let (status, historical) = phase2a_https_for(project, json!({
            "op":"inspect_operation","operationId":operation
        }));
        assert_eq!(status, 200, "{historical}");
        assert_eq!(historical["evidence"], "retired");
        assert_eq!(historical["messageEventId"], first["messageEventId"]);
        let (status, conflict) = phase2a_https_for(project, json!({
            "op":"send","operationId":operation,"groupIdHex":group,"text":"conflicting reuse"
        }));
        assert!(status >= 400, "{conflict}");
        let (status, retry) = phase2a_https_for(project, json!({
            "op":"send","operationId":"retention-filler-0","groupIdHex":group,"text":"retention qualification"
        }));
        assert_eq!(status, 200, "{retry}");
        assert!(retry["messageEventId"].is_string());
    }

    println!("phase4_settled_chat_retirement {}", json!({"omittedSealedBytes":baseline_bytes,
        "archivedSourceBytesReclaimed":source_bytes,"distinctRollbackReader":rollback.is_some(),"baselineWrittenBytes":baseline["trace"]["payloadWritten"],"compactedWrittenBytes":compact["trace"]["payloadWritten"]}));
    stop_child(&mut server);
}

#[cfg(mdk_selected_queries)]
#[path = "fixtures/scheduled_replay.rs"]
mod scheduled_replay;

#[cfg(mdk_selected_queries)]
#[tokio::test]
#[ignore = "qualifies the existing ordinary founding envelope on the selected Worker"]
async fn scoped_founding_preserves_the_full_admitted_welcome_fanout() {
    let _standalone = choose_standalone_port();
    let worker_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    let persist = TestDirectory::new();
    write_dev_vars(&worker_dir);
    let mut server = start_phase2a(&worker_dir, &persist.0, false);
    let mut guard = KillProcess(server.id());
    let mut relays = [start_relay(&worker_dir), start_relay(&worker_dir)];
    let _relay_guards = relays.each_ref().map(|relay| KillProcess(relay.child.id()));
    let project = "phase3-founding";
    let profile = json!({"mode":"group","name":"Native scoped founding fanout"});
    let mut devices = Vec::new();
    for account_index in 0..8 {
        let account = OfficialRecipient::generate().unwrap();
        let mut account_devices = (1..5).map(|_| account.second_device().unwrap()).collect::<Vec<_>>();
        account_devices.insert(0, account);
        for (index, device) in account_devices.iter().enumerate() {
            publish_device_key_package(&worker_dir, &relays[account_index / 4].url, &persist.0, device,
                &format!("founding-device-{index}")).await;
        }
        devices.push(account_devices);
    }
    let roster = devices.iter().map(|account| account[0].public_key_hex()).collect::<Vec<_>>();
    let endpoints = relays.each_ref().map(|relay| relay.url.clone());
    let post = |body| post_to(project, body);
    assert_eq!(post(json!({"op":"onboard","generateTestIdentity":true,"operationId":"setup",
        "recipient":roster[0],"extraRecipients":roster[1..],"relays":endpoints,"conversation":profile}))["ok"], true);
    let migrate = |step| post(json!({"op":"phase2a_migration","text":step}));
    assert_eq!(migrate("stage")["staged"], true);
    assert!((0..96).any(|_| migrate("validate_history")["historyReady"] == true));
    assert_eq!(migrate("promote")["format"], "granular");
    assert!((0..96).any(|_| post(json!({"op":"phase2a_history","text":"stage"}))["ready"] == true));
    assert_eq!(post(json!({"op":"phase2a_history","text":"promote","message":{
        "segmentedAttempts":true,"indexedAttempts":true,"indexedOutcomes":true
    }}))["active"], true);
    let retained = |message| post(json!({"op":"phase3_retained_rehearsal","message":message}));
    let source = retained(json!({"action":"preflight"}));
    assert_eq!(retained(json!({"action":"import","sourceRevision":source["sourceRevision"],
        "sourceGeneration":source["sourceGeneration"]}))["imported"], true);

    let establish = |fault| post(json!({"op":"establish","operationId":"founding-fanout",
        "relays":endpoints,"conversation":profile,"fault":fault}));
    let started = Instant::now();
    let prepared = establish(Some("before_welcome_publish"));
    let original = prepared["welcomes"].as_array().expect("founding must durably prepare its Welcome fanout");
    assert_eq!(original.len(), 40);
    let active_group = prepared["groupIdHex"].as_str().unwrap();
    let inspect = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":active_group,
        "message":{"action":"inspect"}}));
    let prepared_revision = inspect()["revision"].as_u64().unwrap();
    for relay in &relays {
        assert!(query_relay(&worker_dir, &relay.url, &json!({"kinds":[1059]})).is_empty());
    }
    stop_child(&mut server);
    if let Some(bundle) = std::env::var_os("MARMOT_INTEROP_PRE_SEGMENT_BUNDLE") {
        let bundle = PathBuf::from(bundle).canonicalize().unwrap();
        let revision = fs::read_to_string(bundle.join("source-revision")).unwrap();
        assert_eq!(revision.trim(), "bda02e2a8672720308db8ea9cc63595784f3df47");
        let old_worker = TestDirectory::new();
        std::os::unix::fs::symlink(bundle, old_worker.0.join("build")).unwrap();
        std::os::unix::fs::symlink(worker_dir.join("node_modules").canonicalize().unwrap(),
            old_worker.0.join("node_modules")).unwrap();
        fs::copy(worker_dir.join("wrangler.toml"), old_worker.0.join("wrangler.toml")).unwrap();
        write_dev_vars(&old_worker.0);
        let mut old = start_phase2a(&old_worker.0, &persist.0, false);
        let (status, response) = post_raw(standalone_port(), project,
            &serde_json::to_vec(&json!({"op":"readiness","conversation":profile})).unwrap(), true);
        stop_child(&mut old);
        assert!((400..600).contains(&status), "older selected reader accepted the authority: {response}");
        println!("phase3_old_selected_refusal {}", json!({"oldRevision":revision.trim(),"httpStatus":status}));
    }
    server = start_phase2a(&worker_dir, &persist.0, false);
    guard.0 = server.id();
    assert_eq!(inspect()["revision"], prepared_revision);
    let qualify_partial = std::env::var("MARMOT_INTEROP_FOUNDING_PARTIAL").as_deref() == Ok("1");
    if qualify_partial {
        let last: TransportMessage = serde_json::from_value(original.last().unwrap().clone()).unwrap();
        let TransportEnvelope::Welcome { recipient } = last.envelope else { panic!("expected a Welcome") };
        let interrupted = hex::encode(recipient.as_slice());
        for relay in &relays {
            worker_json(&format!("{}/control", relay.http), Some(&json!({"interruptedRecipient":interrupted})));
        }
        let partial = establish(None);
        assert_eq!(partial["welcomes"].as_array(), Some(original));
        assert_eq!(partial["messagePhase"], "completion_unknown");
        let mut published = std::collections::BTreeSet::new();
        for relay in &relays {
            let blocked = query_relay(&worker_dir, &relay.url, &json!({"kinds":[1059],"#p":[interrupted]}));
            assert!(blocked.is_empty());
            for event in query_relay(&worker_dir, &relay.url, &json!({"kinds":[1059]})) {
                published.insert(event["id"].as_str().unwrap().to_owned());
            }
        }
        assert_eq!(published.len(), 35);
        stop_child(&mut server);
        for relay in &relays {
            worker_json(&format!("{}/control", relay.http), Some(&json!({"interruptedRecipient":""})));
        }
        server = start_phase2a(&worker_dir, &persist.0, false);
        guard.0 = server.id();
    }
    let retried = establish(None);
    assert_eq!(retried["welcomes"].as_array(), Some(original));
    assert_eq!(retried["messagePhase"], "relay_accepted");
    let group = group_from_hex(active_group);
    for (account, account_devices) in roster.iter().zip(&devices) {
        let published = query_relay(&worker_dir, &relays[0].url, &json!({"kinds":[1059],"#p":[account]}));
        assert_eq!(published.len(), account_devices.len());
        for device in account_devices {
            let mut joined = false;
            for welcome in &published {
                if device.join_welcome(retrieved_transport(welcome.clone())).await.is_ok_and(|id| id == group) {
                    joined = true;
                    break;
                }
            }
            assert!(joined, "a founding device received no usable Welcome");
        }
    }
    println!("phase3_scoped_founding_welcome_fanout {}", json!({"accounts":roster.len(),"welcomes":original.len(),
        "preparedJsonBytes":serde_json::to_vec(original).unwrap().len(),"elapsedMs":started.elapsed().as_millis(),
        "exactRetry":true,"allDevicesJoined":true,"partialPublicationRestart":qualify_partial}));
    stop_child(&mut server);
    profile_phase3_sqlite(&persist.0, "segmented-founding", false);
    for relay in &mut relays {
        stop_child(&mut relay.child);
    }
}

#[cfg(mdk_selected_queries)]
#[tokio::test]
#[ignore = "requires an optimized inactive Worker bundle and local workerd"]
async fn canonical_receipt_drains_large_buffered_backlog() {
    let rows = std::env::var("MARMOT_INTEROP_REPLAY_ROWS")
        .map_or(65, |value| value.parse().unwrap());
    assert!(rows > 0);
    scoped_retained_images_fixture(Some(rows)).await;
}

#[cfg(mdk_selected_queries)]
async fn staged_storage_migration_fixture(
    reader: &Path, persist: &Path, project: &str, group: &str, ids: &[String], peer: &OfficialRecipient, sender: &Keys,
    relay: &str,
) {
    let token = "39".repeat(32);
    write_dev_vars(reader);
    let grant = json!({"token":token,"project":project,"budget":27_500_000,"mayStageOrPromote":true});
    use std::io::Write as _;
    writeln!(fs::OpenOptions::new().append(true).open(reader.join(".dev.vars")).unwrap(),
        "MARMOT_PERSISTENCE_ACTIVATION_GRANT='{grant}'").unwrap();
    let mut server = start_phase2a(reader, persist, true);
    let mut guard = KillProcess(server.id());
    let api = |command: Value| {
        let (code, response) = phase2a_https_for(project, command.clone());
        assert_eq!(code, 200, "{}: {response}", command["op"]);
        response
    };
    let state = || api(json!({"op":"readiness"}));
    let revision = || state()["storageCapacity"]["committedRevision"].as_u64().unwrap();
    let capacity = |ready: &Value| ready["storageCapacity"]["sqliteDatabaseBytes"].as_u64().unwrap();
    let original = state();
    assert_eq!(original["storageFormat"], "granular_publications_v5_outcomes");
    let call = |action, source| {
        let request = json!({"project":project,"accountHex":original["pubkey"],"expectedGeneration":1,
            "expectedRevision":source,"source":"MWG5","target":"MWIL","action":action,"approvalId":"synthetic-storage-migration"});
        let address = format!("https://127.0.0.1:{}/marmot/persistence-activation?sender={project}", standalone_port());
        let output = Command::new("curl").args(["-ksS","--max-time","10","-w","\n%{http_code}",
            "-H",&format!("Authorization: Bearer {TOKEN}"),"-H",&format!("X-Watchdog-Persistence-Authorization: Bearer {token}"),
            "-H","content-type: application/json","--data-binary",&request.to_string(),&address]).output().unwrap();
        assert!(output.status.success());
        let response = std::str::from_utf8(&output.stdout).unwrap();
        let (body, code) = response.rsplit_once('\n').unwrap();
        (code.parse::<u16>().unwrap(), serde_json::from_str::<Value>(body).unwrap())
    };
    let started = Instant::now();
    let stale = revision();
    let before = call("preflight", stale);
    assert_eq!(before.0, 200, "{before:?}");
    assert!(before.1["liveMessageCount"].as_u64().unwrap() >= ids.len() as u64);
    let stage_attempts = |check: &Value| {
        let messages = check["liveMessageCount"].as_u64().unwrap();
        let processed = check["processedTransportCount"].as_u64().unwrap();
        // Every successful nonfinal step writes or verifies at least one row.
        2 * (messages + processed) + 1
    };
    if std::env::var_os("MARMOT_INTEROP_SQLITE_PROFILE").is_some() {
        stop_child(&mut server);
        profile_phase3_sqlite(persist, "mwg5-source-before-staging", false);
        server = start_phase2a(reader, persist, true);
        guard.0 = server.id();
        assert_eq!(revision(), stale);
    }
    let first = call("stage", stale);
    assert_eq!(first.0, 200, "{first:?}");
    assert_eq!(first.1["messages"], 16);
    assert_eq!(revision(), stale);
    assert_eq!(call("promote", stale).1["error"], "incomplete_stage");
    stop_child(&mut server);
    for family in ["mdk-message", "mdk-message-id"] {
        let damaged = TestDirectory::new();
        copy_fixture(persist, &damaged.0);
        let tamper = Command::new("python3").args(["-c", r#"
import pathlib, sqlite3, sys
for path in pathlib.Path(sys.argv[1], 'v3', 'do').rglob('*.sqlite'):
    with sqlite3.connect(path) as db:
        if not db.execute("SELECT 1 FROM sqlite_schema WHERE name='marmot_granular'").fetchone():
            continue
        changed = db.execute("DELETE FROM marmot_granular WHERE rowid=(SELECT rowid FROM marmot_granular WHERE family=? LIMIT 1)", (sys.argv[2],))
        if changed.rowcount == 1:
            break
else:
    raise SystemExit('expected inactive migration record')
"#]).arg(&damaged.0).arg(family).output().unwrap();
        assert!(tamper.status.success(), "{}", String::from_utf8_lossy(&tamper.stderr));
        server = start_phase2a(reader, &damaged.0, true);
        guard.0 = server.id();
        let mut rejected = false;
        for _ in 0..stage_attempts(&before.1) {
            let result = call("stage", stale);
            if result.0 == 409 {
                assert_eq!(result.1["error"], "integrity_or_storage_rejected");
                rejected = true;
                break;
            }
            assert_ne!(result.1["ready"], true);
        }
        assert!(rejected, "missing {family} did not block migration");
        assert_eq!(call("promote", stale).1["error"], "incomplete_stage");
        assert_eq!(state()["storageFormat"], "granular_publications_v5_outcomes");
        assert_eq!(revision(), stale);
        stop_child(&mut server);
    }
    server = start_phase2a(reader, persist, true);
    guard.0 = server.id();
    assert_eq!(call("preflight", stale).1["stagedMessages"], first.1["messages"]);
    let preparation = json!({"op":"send","operationId":"migration-source-pending","groupIdHex":group,
        "text":"pending exact publication during storage migration"});
    let pending = api(preparation.clone())["messageEventId"].clone();
    assert!(pending.is_string());
    let current = revision();
    assert!(current > stale);
    assert_eq!(call("stage", stale).1["error"], "source_drift");
    assert_eq!(call("preflight", current).1["stagingStale"], true);
    let mut aborted = 0;
    for _ in 0..8 {
        let result = call("abort", current);
        assert_eq!(result.0, 200, "{result:?}");
        aborted += result.1["deleted"].as_u64().unwrap_or_default();
        if result.1["abortPending"] == false { break; }
    }
    assert!(aborted > 0);
    let qualify_pending_output = std::env::var_os("MARMOT_PHASE3_MIGRATION_PENDING_OUTPUT").is_some();
    let fixture_worker = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    if qualify_pending_output {
        // Confirm after preparing the separate publication. An intervening send
        // eagerly acknowledges native outputs before migration can inspect them.
        stop_child(&mut server);
        server = start_phase2a(&fixture_worker, persist, false);
        guard.0 = server.id();
        let update = post_to(project, json!({"op":"self_update","operationId":"migration-output-update","groupIdHex":group}));
        let message: TransportMessage = serde_json::from_value(update["message"].clone()).unwrap();
        let event_id = marmot_worker_runtime::Session::message_id_hex(&message);
        let group_id = group_from_hex(group);
        let input = peer.send_chat(&group_id, "application retained for staged migration").await.unwrap();
        assert_eq!(post_to(project, json!({"op":"ingest","message":input}))["chats"], json!([]));
        let confirmed = post_to(project, json!({"op":"phase2a_receipt","operationId":"migration-output-update",
            "message":{"eventId":event_id,"role":"message","outcome":"relay_accepted",
                "attemptId":"migration-output-update","relay":relay}}));
        assert_eq!(confirmed["phase"], "relay_accepted");
        peer.ingest(message).await.unwrap();
        peer.settle(&group_id).await.unwrap();
        stop_child(&mut server);
        server = start_phase2a(reader, persist, true);
        guard.0 = server.id();
    }
    let current = revision();
    let source = call("preflight", current);
    assert_eq!(source.0, 200);
    assert_eq!(source.1["stagingPending"], false);
    let source_profile = source.1;
    let output_bytes = source_profile["pendingOutputSealedBytes"].as_u64().unwrap_or_default();
    if qualify_pending_output {
        assert!(output_bytes > 0, "confirmed MWG5 revision did not retain pending output");
    }
    let source_allocation = capacity(&state());
    let mut peak_allocation = source_allocation;
    let mut steps = 0;
    let mut largest_write = 0;
    let mut ready = false;
    for _ in 0..stage_attempts(&source_profile) {
        let result = call("stage", current);
        assert_eq!(result.0, 200, "{result:?}");
        steps += 1;
        largest_write = largest_write.max(result.1["trace"]["payloadWritten"].as_u64().unwrap());
        let current_state = state();
        assert_eq!(current_state["storageCapacity"]["committedRevision"], current);
        peak_allocation = peak_allocation.max(capacity(&current_state));
        ready = result.1["ready"] == true;
        if ready { break; }
    }
    assert!(ready, "bounded staging did not finish");
    if std::env::var_os("MARMOT_INTEROP_SQLITE_PROFILE").is_some() {
        stop_child(&mut server);
        profile_phase3_sqlite(persist, "mwg5-with-validated-stage", false);
        server = start_phase2a(reader, persist, true);
        guard.0 = server.id();
        assert_eq!(revision(), current);
    }
    let promoted = call("promote", current);
    assert_eq!(promoted.0, 200, "{promoted:?}");
    assert_eq!(promoted.1["revision"], current + 1);
    assert_eq!(
        promoted.1["trace"]["writeBytesByFamily"]["retained_live_output"].as_u64().unwrap_or_default(),
        output_bytes,
    );
    assert_eq!(call("promote", current).1["error"], "source_drift");
    assert!(steps > 1);
    peak_allocation = peak_allocation.max(capacity(&state()));
    stop_child(&mut server);
    server = start_phase2a(reader, persist, true);
    guard.0 = server.id();
    let reopened = state();
    assert_eq!(reopened["storageFormatVersion"], 5);
    assert_eq!(reopened["groupIdHex"], group);
    assert_eq!(reopened["pubkey"], original["pubkey"]);
    if qualify_pending_output {
        let recovery = || api(json!({"op":"recover_replay"}));
        let first = recovery();
        let second = recovery();
        let first = &first["recovery"];
        let second = &second["recovery"];
        // The imported output and the other group's replay can share a
        // revision. Recovery breaks that tie by group identity.
        let (output, other) = if first["outputPages"] == 1 { (first, second) } else { (second, first) };
        assert_eq!(output["chats"], 1, "{first} then {second}");
        assert_eq!(output["settled"], 1);
        assert_eq!(output["outputPages"], 1);
        assert_eq!(other["chats"].as_u64().unwrap_or_default(), 0);
        assert_eq!(other["outputPages"].as_u64().unwrap_or_default(), 0);
        if std::env::var_os("MARMOT_PHASE3_MIGRATION_SOURCE_BYTES").is_none() {
            assert_eq!(other["state"], "idle");
        } else {
            assert_eq!(other["state"], "advanced");
            assert_eq!(other["batches"], 1);
        }
        println!("phase3b_migrated_output_settlement {}", json!({
            "outputFirst":first["outputPages"] == 1,"settled":output["settled"],"otherState":other["state"]
        }));
    }
    let mut onboard = json!({"op":"onboard","operationId":"retained-onboard","recipient":peer.public_key_hex(),
        "senderSecretHex":Keys::generate().secret_key().to_secret_hex()});
    let prior = revision();
    assert_eq!(phase2a_https_for(project, onboard.clone()).0, 400);
    assert_eq!(revision(), prior);
    onboard["senderSecretHex"] = json!(sender.secret_key().to_secret_hex());
    let bound = api(onboard);
    assert_eq!(bound["reused"], true);
    assert_eq!(bound["pubkey"], original["pubkey"]);
    assert_eq!(state()["groupIdHex"], group);
    assert_eq!(api(preparation)["messageEventId"], pending);
    let incoming = peer.send_chat(&group_from_hex(group), "native ingress after staged storage migration").await.unwrap();
    assert_eq!(api(json!({"op":"ingest","message":incoming}))["custody"], "retained");
    let mut chats = 0;
    for _ in 0..8 {
        let recovery = api(json!({"op":"recover_replay"}));
        chats += recovery["recovery"]["chats"].as_u64().unwrap_or_default();
        if recovery["recovery"]["state"] == "idle" { break; }
    }
    assert_eq!(chats, 1);
    stop_child(&mut server);
    server = start_phase2a(&fixture_worker, persist, false);
    guard.0 = server.id();
    let mut last = 0;
    for id in ids {
        let row = post_to(project, json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
            "message":{"action":"fixture_message_arrival","id":id}}));
        assert_eq!(row["state"], "Processed");
        let ordinal = row["ordinal"].as_u64().unwrap();
        assert!(ordinal > last);
        last = ordinal;
    }
    println!("phase3b_staged_storage_migration {}", json!({"steps":steps,"abortedRows":aborted,
        "missingStagedBodyAndIndexRefused":true,
        "largestStagedWriteBytes":largest_write,"promotion":promoted.1["trace"],
        "preparationThroughRecoveryMs":started.elapsed().as_millis(),
        "databaseBytesAfterPromotion":reopened["storageCapacity"]["sqliteDatabaseBytes"],
        "sourceBytes":source_profile["sourceSealedBytes"],"orderedSignedMessages":ids.len(),
        "sourceReportedDatabaseBytes":source_allocation, "peakReportedDatabaseBytes":peak_allocation,
        "retainedImageBytes":source_profile["imageSealedBytes"],"pendingOutputBodyBytes":output_bytes}));
    stop_child(&mut server);
    profile_phase3_sqlite(persist, "mwil-after-staged-promotion", false);
}

// Only the rehearsal's frontend fetch maps this reserved test hostname to
// its exact loopback relay. The copied WASM and its runtime policy stay intact.
const ROLLBACK_RELAY: &str = "wss://marmot-qualification.invalid";

fn rollback_network_fixture(reader: &Path, relay: &Relay) -> TestDirectory {
    assert!(relay.http.starts_with("http://127.0.0.1:"));
    let fixture = TestDirectory::new();
    let bundle = fixture.0.join("build");
    fs::create_dir(&bundle).unwrap();
    copy_fixture(&reader.join("build"), &bundle);
    let config = fs::read_to_string(reader.join("wrangler.toml")).unwrap();
    let original = "main = \"build/worker/shim.mjs\"";
    assert!(config.contains(original));
    fs::write(fixture.0.join("wrangler.toml"), config.replace(original, "main = \"rollback-fixture.mjs\"")).unwrap();
    std::os::unix::fs::symlink(
        fs::canonicalize(reader.join("node_modules")).unwrap(),
        fixture.0.join("node_modules"),
    ).unwrap();
    fs::write(fixture.0.join("rollback-fixture.mjs"), format!(r#"
export * from './build/worker/shim.mjs';
export {{ default }} from './build/worker/shim.mjs';
const direct = globalThis.fetch.bind(globalThis);
globalThis.fetch = (input, init) => {{
  const request = new Request(input, init);
  if (request.url === 'https://marmot-qualification.invalid/' &&
      request.headers.get('upgrade')?.toLowerCase() === 'websocket') {{
    return direct(new Request({}, request));
  }}
  return direct(input, init);
}};
"#, json!(relay.http))).unwrap();
    fixture
}

async fn compatible_reader_fixture(
    writer: &Path, migrated: &Path, legacy_source: &Path, project: &str, group: &str,
    peer: &OfficialRecipient, relay: Option<&Relay>,
) {
    use sha2::{Digest, Sha256};
    let reader = PathBuf::from(std::env::var_os("MARMOT_PHASE3_ROLLBACK_READER").unwrap());
    let legacy = PathBuf::from(std::env::var_os("MARMOT_PHASE3_MWG5_READER").unwrap());
    let digest = |dir: &Path| hex::encode(Sha256::digest(fs::read(dir.join("build/index_bg.wasm")).unwrap()));
    let writer_digest = digest(writer);
    let reader_digest = digest(&reader);
    let legacy_digest = digest(&legacy);
    assert_ne!(writer_digest, reader_digest);
    assert_ne!(reader_digest, legacy_digest);
    assert_ne!(writer_digest, legacy_digest);
    let network = relay.map(|relay| rollback_network_fixture(&reader, relay));
    let reader = network.as_ref().map_or(reader.as_path(), |fixture| fixture.0.as_path());
    for dir in [writer, reader, &legacy] {
        write_dev_vars(dir);
    }
    let api = |command: Value| {
        let (status, response) = phase2a_https_for(project, command.clone());
        assert_eq!(status, 200, "{}: {response}", command["op"]);
        response
    };
    let readiness = || api(json!({"op":"readiness"}));
    let mut server = start_phase2a(writer, legacy_source, true);
    let mut guard = KillProcess(server.id());
    assert_eq!(readiness()["storageFormat"], "granular_publications_v5_outcomes");
    stop_child(&mut server);
    server = start_phase2a(writer, migrated, true);
    guard.0 = server.id();
    let initial = readiness();
    assert_eq!(initial["storageFormat"], "granular_live_v5_inactive");
    assert_eq!(initial["storageFormatVersion"], 5);
    assert_eq!(initial["groupIdHex"], group);
    let status = api(json!({"op":"status"}));
    assert_eq!(status["revision"], initial["storageCapacity"]["committedRevision"]);
    assert_eq!(status["groups"], 2);
    assert_eq!(status["storageFormatVersion"], 5);
    for request in [
        json!({"op":"phase3_retained_rehearsal","groupIdHex":group,"message":{"action":"inspect"}}),
        json!({"op":"phase2a_history","text":"stage"}),
        json!({"op":"status","fault":"before_head"}),
        json!({"op":"confirm_rejoin","groupIdHex":group,"fault":"before_head"}),
    ] {
        assert!(phase2a_https_for(project, request).0 >= 400);
    }
    let send = json!({"op":"send","groupIdHex":group,"operationId":"compatible-reader-publication","text":"current-state rollback fixture"});
    let prepared = api(send.clone());
    assert!(prepared["messageEventId"].is_string());
    let lookup = api(json!({"op":"publication","operationId":"compatible-reader-publication"}));
    assert_eq!(lookup["messageEventId"], prepared["messageEventId"]);
    let prepared_revision = readiness()["storageCapacity"]["committedRevision"].clone();
    let unrelated = Keys::generate().public_key().to_hex();
    for identity in ["senderPubkey", "recipient"] {
        let mut query = json!({"op":"publication","operationId":"compatible-reader-publication"});
        query[identity] = json!(unrelated);
        assert!(phase2a_https_for(project, query).0 >= 400);
    }
    assert_eq!(readiness()["storageCapacity"]["committedRevision"], prepared_revision);
    let incoming = peer.send_chat(&group_from_hex(group), "accepted by writer, recovered by compatible reader").await.unwrap();
    assert_eq!(api(json!({"op":"ingest","message":incoming}))["custody"], "retained");
    let pending = readiness();
    let revision = &pending["storageCapacity"]["committedRevision"];
    assert!(revision.as_u64().unwrap() > status["revision"].as_u64().unwrap());
    stop_child(&mut server);
    server = start_phase2a(&legacy, migrated, true);
    guard.0 = server.id();
    assert_eq!(phase2a_https_for(project, json!({"op":"readiness"})).0, 400);
    assert_eq!(phase2a_https_for(project, send.clone()).0, 400);
    stop_child(&mut server);
    server = start_phase2a(reader, migrated, true);
    guard.0 = server.id();
    let reopened = readiness();
    assert_eq!(reopened["pubkey"], pending["pubkey"]);
    for field in ["activeGeneration", "committedRevision", "unresolvedJournal"] {
        assert_eq!(reopened["storageCapacity"][field], pending["storageCapacity"][field]);
    }
    let retry = api(send.clone());
    assert_eq!(retry["messageEventId"], prepared["messageEventId"]);
    assert_eq!(readiness()["storageCapacity"]["committedRevision"], *revision);
    if relay.is_some() {
        let mut publish = send;
        publish["publish"] = json!(true);
        let settled = api(publish);
        assert_eq!(settled["messagePhase"], "relay_accepted", "{settled}");
        assert_eq!(settled["messageEventId"], retry["messageEventId"]);
        let journal = api(json!({"op":"inspect_operation","operationId":"compatible-reader-publication"}));
        assert_eq!(journal["messagePhase"], "relay_accepted");
    }
    let mut chats = 0;
    let mut idle = false;
    for _ in 0..8 {
        let result = api(json!({"op":"recover_replay"}));
        chats += result["recovery"]["chats"].as_u64().unwrap_or_default();
        if result["recovery"]["state"] == "idle" {
            idle = true;
            break;
        }
    }
    assert!(idle);
    assert_eq!(chats, 1);
    assert_eq!(api(json!({"op":"ingest","message":incoming}))["custody"], "canonical");
    let next = api(json!({"op":"send","groupIdHex":group,"operationId":"compatible-reader-next","text":"new traffic after compatible reopen"}));
    let recovered_revision = readiness()["storageCapacity"]["committedRevision"].clone();
    stop_child(&mut server);
    // The operator responses expose IDs only. Read the actual signed
    // preparations on the same state through the existing synthetic reader.
    let fixture_worker = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    if let Some(relay) = relay {
        let events = query_relay(&fixture_worker, &relay.url, &json!({"ids":[retry["messageEventId"]]}));
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["id"], retry["messageEventId"]);
    }
    server = start_phase2a(&fixture_worker, migrated, false);
    guard.0 = server.id();
    assert_eq!(post_to(project, json!({"op":"readiness"}))["storageCapacity"]["committedRevision"], recovered_revision);
    for (operation, text, event) in [
        ("compatible-reader-publication", "current-state rollback fixture", retry["messageEventId"].clone()),
        ("compatible-reader-next", "new traffic after compatible reopen", next["messageEventId"].clone()),
    ] {
        let exact = post_to(project, json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
            "operationId":operation,"text":text,"message":{"action":"chat"}}));
        assert_eq!(exact["retry"], true);
        assert_eq!(exact["messageEventId"], event);
        assert_eq!(exact["trace"]["recordsWritten"], 0);
        let received = peer.ingest(serde_json::from_value(exact["message"].clone()).unwrap()).await.unwrap();
        assert_eq!(received, [text]);
    }
    println!("phase3b_compatible_reader_reopened {}", json!({
        "writer":writer_digest,"reader":reader_digest,"legacy":legacy_digest,
        "writerRevision":revision,"recoveredRevision":recovered_revision,
        "signedRetry":true,"settledThroughNativePublication":relay.is_some(),"legacyRefused":true,"nativeIngressRecovered":true
    }));
    stop_child(&mut server);
}

async fn scoped_retained_images_fixture(replay_rows: Option<usize>) {
    let _standalone = choose_standalone_port();
    let worker_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    let project = "phase2b-history-scale";
    let post = |command| post_to(project, command);
    let post_status = |command: Value| {
        post_raw(standalone_port(), project, &serde_json::to_vec(&command).unwrap(), true)
    };
    let persist = TestDirectory::new();
    write_dev_vars(&worker_dir);
    let mut server = start_phase2a(&worker_dir, &persist.0, false);
    let mut guard = KillProcess(server.id());
    let mut relay = start_relay(&worker_dir);
    let _relay_guard = KillProcess(relay.child.id());
    let peer = OfficialRecipient::generate().unwrap();
    let package = peer.fresh_key_package().await.unwrap();
    #[cfg(mdk_selected_queries)]
    let migration_reader = std::env::var_os("MARMOT_PHASE3_MIGRATION_READER").map(PathBuf::from);
    #[cfg(mdk_selected_queries)]
    let migration_sender = migration_reader.as_ref().map(|_| Keys::generate());
    let configured_relay = if std::env::var_os("MARMOT_PHASE3_MIGRATION_READER").is_some()
        && std::env::var_os("MARMOT_PHASE3_ROLLBACK_READER").is_some() {
        ROLLBACK_RELAY
    } else {
        &relay.url
    };
    let onboard = json!({
        "op":"onboard","generateTestIdentity":true,"operationId":"retained-onboard",
        "recipient":peer.public_key_hex(),"relays":[configured_relay]
    });
    #[cfg(mdk_selected_queries)]
    let onboard = match &migration_sender {
        Some(sender) => {
            let mut onboard = onboard;
            onboard["generateTestIdentity"] = json!(false);
            onboard["senderSecretHex"] = json!(sender.secret_key().to_secret_hex());
            onboard
        }
        None => onboard,
    };
    let onboard = post(onboard);
    assert_eq!(onboard["ok"], true);
    let created = post(json!({
        "op":"create_group","operationId":"retained-welcome","relays":[configured_relay],
        "members":[{"bytesHex":hex::encode(package.bytes),"protocolProfile":"current","eventIdHex":"58".repeat(32)}]
    }));
    let group = created["groupIdHex"].as_str().unwrap();
    let welcome: TransportMessage = serde_json::from_value(created["welcomes"][0].clone()).unwrap();
    let welcome_event_id = marmot_worker_runtime::Session::message_id_hex(&welcome);
    assert_eq!(peer.join_welcome(welcome).await.unwrap(), group_from_hex(group));
    let history_rows = std::env::var("MARMOT_INTEROP_LIVE_HISTORY").ok().filter(|value| !value.is_empty()).map(|value| {
        if value == "1" { 65 } else { value.parse::<usize>().unwrap() }
    });
    let selected_history_rows = std::env::var("MARMOT_INTEROP_SELECTED_HISTORY")
        .map_or(0, |value| value.parse::<usize>().unwrap());
    let scale_history = history_rows.is_some() || selected_history_rows != 0;
    let native_branch = "selective-history-native-branch";
    let account_package = post(json!({"op":"key_package"}));
    for (operation, event_id) in [
        ("retained-welcome", welcome_event_id.as_str()),
        ("key-package", account_package["event"]["id"].as_str().unwrap()),
    ] {
        let settled = post(json!({"op":"phase2a_receipt","operationId":operation,"message":{
            "eventId":event_id,"role":"message","outcome":"relay_accepted","attemptId":operation,"relay":relay.url
        }}));
        assert_eq!(settled["phase"], "relay_accepted");
    }
    let identity = account_package["pubkey"].as_str().unwrap();
    let package = marmot_worker_runtime::Session::key_package_from_relay_event(&account_package["event"], identity).unwrap();
    let other_peer = marmot_worker_runtime::Session::generate().unwrap();
    other_peer.configure("retained-second-peer", identity, std::slice::from_ref(&relay.url), false).unwrap();
    let (other, mut welcomes) = other_peer.create_group(
        "retained-other-welcome", "second retained group", vec![package], vec![relay.url.clone()],
    ).await.unwrap();
    assert_eq!(post(json!({"op":"join_welcome","welcome":welcomes.remove(0)}))["joined"], true);
    let other_group = hex::encode(other.as_slice());
    assert_ne!(other_group, group);
    let incoming = other_peer.send_chat("retained-other-inbound", &other, "second group exchanges real MLS input").await.unwrap();
    assert_eq!(post(json!({"op":"ingest","message":incoming}))["chats"], json!(["second group exchanges real MLS input"]));
    let migrate = |step| post(json!({"op":"phase2a_migration","text":step}));
    assert_eq!(migrate("stage")["staged"], true);
    assert!((0..96).any(|_| migrate("validate_history")["historyReady"] == true));
    assert_eq!(migrate("promote")["format"], "granular");
    assert!((0..96).any(|_| post(json!({"op":"phase2a_history","text":"stage"}))["ready"] == true));
    let constrained = TestDirectory::new();
    stop_child(&mut server);
    copy_fixture(&persist.0, &constrained.0);
    server = start_phase2a(&worker_dir, &persist.0, false);
    guard.0 = server.id();
    let promote = |budget| post(json!({"op":"phase2a_history","text":"promote","message":{
        "segmentedAttempts":true,"indexedAttempts":true,"indexedOutcomes":true,"admissionBudgetBytes":budget
    }}));
    assert_eq!(promote(27_500_000)["active"], true);
    let inspect = || json!({"op":"phase3_retained_rehearsal","message":{"action":"inspect"},"groupIdHex":group});
    let chat = || json!({
        "op":"phase3_retained_rehearsal","groupIdHex":group,"operationId":"retained-atomic-chat",
        "text":"atomic retained chat","message":{"action":"chat","image":"retained-atomic-image"}
    });
    let acknowledgement = |operation, event: &Value, id| json!({
        "op":"phase3_retained_rehearsal","groupIdHex":group,"operationId":operation,
        "message":{"action":"ack","eventId":event,"attemptId":id,"relay":relay.url}
    });
    let preflight = || post(json!({"op":"phase3_retained_rehearsal","message":{"action":"preflight"}}));
    let import = |source: &Value| json!({
        "op":"phase3_retained_rehearsal","message":{
            "action":"import","sourceRevision":source["sourceRevision"],"sourceGeneration":source["sourceGeneration"]
        }
    });
    let stale = preflight();
    assert_eq!(stale["trace"]["recordsWritten"], 0);
    let used_and_reserve = |source: &Value| {
        source["sqliteDatabaseBytes"].as_u64().unwrap() + source["settlementReserveBytes"].as_u64().unwrap()
    };
    let constrained_budget = used_and_reserve(&stale) + 8_192;
    stop_child(&mut server);
    server = start_phase2a(&worker_dir, &constrained.0, false);
    guard.0 = server.id();
    assert_eq!(promote(constrained_budget)["active"], true);
    let limited = preflight();
    assert!(used_and_reserve(&limited) <= constrained_budget);
    let (status, error) = post_status(import(&limited));
    assert_eq!(status, 400);
    assert!(error.contains("granular elective admission capacity exhausted"), "{error}");
    let unchanged = post(json!({"op":"readiness"}));
    assert_eq!(unchanged["storageFormat"], "granular_publications_v5_outcomes");
    assert_eq!(unchanged["storageCapacity"]["committedRevision"], limited["sourceRevision"]);
    stop_child(&mut server);
    server = start_phase2a(&worker_dir, &persist.0, false);
    guard.0 = server.id();
    let source_change = peer.send_chat(&group_from_hex(group), "source changes after preflight").await.unwrap();
    assert_eq!(post(json!({"op":"ingest","message":source_change}))["chats"], json!(["source changes after preflight"]));
    if scale_history {
        cgka_traits::storage::MessageStorage::create_group_snapshot(
            peer.storage(), &group_from_hex(group), native_branch,
        ).unwrap();
    }
    let (status, error) = post_status(import(&stale));
    assert_eq!(status, 400);
    assert!(error.contains("retained image source revision or generation changed"), "{error}");
    let current = preflight();
    assert_eq!(current["groupCount"], 2);
    assert_eq!(current["trace"]["recordsWritten"], 0);
    assert!(current["sourceRevision"].as_u64().unwrap() > stale["sourceRevision"].as_u64().unwrap());
    let mut rejected_import = import(&current);
    rejected_import["fault"] = json!("before_head");
    assert_eq!(post_status(rejected_import).0, 400);
    let source = post(json!({"op":"readiness"}));
    assert_eq!(source["storageFormat"], "granular_publications_v5_outcomes");
    let source_capacity = &source["storageCapacity"];
    assert_eq!(source_capacity["committedRevision"], current["sourceRevision"]);
    #[cfg(mdk_selected_queries)]
    if let (Some(reader), Some(sender)) = (&migration_reader, &migration_sender) {
        let group_id = group_from_hex(group);
        let mut ids = Vec::new();
        let target = std::env::var("MARMOT_PHASE3_MIGRATION_SOURCE_BYTES").ok().map(|value| {
            let bytes = value.parse::<u64>().expect("migration source byte target");
            assert!((200_000..=1_750_000).contains(&bytes), "fixture needs headroom below the MWG5 record limit");
            bytes
        });
        let mut source_bytes = 0;
        for index in 0..if target.is_some() { 1_024 } else { 65 } {
            let mut text = format!("legacy signed history {index}");
            if target.is_some() {
                text.push_str(&" phase-3 migration fixture".repeat(100));
            }
            let message = peer.send_chat(&group_id, &text).await.unwrap();
            ids.push(scheduled_replay::native_output_id(peer.storage(), &message));
            assert_eq!(post(json!({"op":"ingest","message":message}))["chats"], json!([text]));
            if let Some(target) = target {
                source_bytes = post(json!({"op":"readiness"}))["storageCapacity"]["granularProtocolSealedBytes"]["used"]
                    .as_u64().expect("authenticated MWG5 protocol size");
                if source_bytes >= target { break; }
            }
        }
        let deferred = if let Some(target) = target {
            use cgka_traits::message::StoredMessagePayload;
            assert!(source_bytes >= target, "MWG5 fixture did not reach the requested source size");
            let (commit, _) = other_peer.self_update("migration-secondary-update", &other).await.unwrap();
            other_peer.confirm("migration-secondary-update").await.unwrap();
            let future = other_peer.send_chat("migration-secondary-future", &other, "deferred across migration").await.unwrap();
            let event_id = marmot_worker_runtime::Session::message_id_hex(&future);
            let charge = StoredMessagePayload::raw_transport(future.clone()).encode().unwrap().len();
            assert_eq!(post(json!({"op":"ingest","message":future}))["chats"], json!([]));
            Some((commit, future, event_id, charge))
        } else {
            None
        };
        stop_child(&mut server);
        let legacy_source = std::env::var_os("MARMOT_PHASE3_ROLLBACK_READER").map(|_| {
            let source = TestDirectory::new();
            copy_fixture(&persist.0, &source.0);
            source
        });
        staged_storage_migration_fixture(reader, &persist.0, project, group, &ids, &peer, sender, configured_relay).await;
        if let Some((commit, future, event_id, charge)) = deferred {
            let usage = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":other_group,
                "message":{"action":"fixture_deferred_usage"}}));
            let original_row = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":other_group,
                "message":{"action":"fixture_message_arrival","id":event_id}}));
            server = start_phase2a(&worker_dir, &persist.0, false);
            guard.0 = server.id();
            assert_eq!(usage()["rows"], 1);
            assert_eq!(usage()["bytes"], charge);
            let migrated = original_row();
            assert_eq!(migrated["state"], "PeelDeferred");
            stop_child(&mut server);
            server = start_phase2a(reader, &persist.0, true);
            guard.0 = server.id();
            let ingest = |message| {
                let (code, response) = phase2a_https_for(project, json!({"op":"ingest","message":message}));
                assert_eq!(code, 200);
                response
            };
            assert_eq!(ingest(commit)["custody"], "retained");
            stop_child(&mut server);
            server = start_phase2a(reader, &persist.0, true);
            guard.0 = server.id();
            let mut delivered = 0;
            let mut states = Vec::new();
            for _ in 0..16 {
                let (code, response) = phase2a_https_for(project, json!({"op":"recover_replay"}));
                assert_eq!(code, 200);
                let progress = &response["recovery"];
                delivered += progress["chats"].as_u64().unwrap_or_default();
                states.push(progress["state"].clone());
                if progress["state"] == "idle" { break; }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            assert_eq!(delivered, 1, "cold migrated recovery states: {states:?}");
            assert_eq!(states.last(), Some(&json!("idle")));
            assert_eq!(ingest(future)["custody"], "canonical");
            stop_child(&mut server);
            server = start_phase2a(&worker_dir, &persist.0, false);
            guard.0 = server.id();
            assert_eq!(usage()["rows"], 0);
            assert_eq!(usage()["bytes"], 0);
            assert_eq!(original_row()["ordinal"], migrated["ordinal"]);
            println!("phase3b_migrated_deferred_recovery {}", json!({"releasedBytes":charge,"nativeOutput":delivered,"originalOrdinal":true,"coldCustodyRecovery":true,"states":states}));
            stop_child(&mut server);
        }
        if let Some(source) = legacy_source {
            compatible_reader_fixture(reader, &persist.0, &source.0, project, group, &peer, Some(&relay)).await;
        }
        return;
    }
    let compatibility = TestDirectory::new();
    stop_child(&mut server);
    copy_fixture(&persist.0, &compatibility.0);
    server = start_phase2a(&worker_dir, &compatibility.0, false);
    guard.0 = server.id();
    let started = Instant::now();
    let compatible_chat = post(json!({
        "op":"send","groupIdHex":group,"operationId":"retained-atomic-chat","text":"atomic retained chat"
    }));
    assert_eq!(compatible_chat["trace"]["protocolHydrations"], 1);
    println!("phase3_mwg5_send {}", json!({"elapsedMs":started.elapsed().as_millis(),"trace":compatible_chat["trace"]}));
    stop_child(&mut server);
    server = start_phase2a(&worker_dir, &persist.0, false);
    guard.0 = server.id();
    if scale_history {
        // Both readers start with the same source and issue the same ordinary
        // chat. Keep these timing and I/O samples separate from image capture.
        stop_child(&mut server);
        let eager_worker = std::env::var_os("MARMOT_MWIL_V1_READER_WORKER").map(PathBuf::from);
        for (name, reader) in [("phase3_selective_small_chat", Some(worker_dir.clone())), ("phase3_eager_small_chat", eager_worker)] {
            let Some(reader) = reader else { continue };
            let fixture = TestDirectory::new();
            copy_fixture(&persist.0, &fixture.0);
            write_dev_vars(&reader);
            server = start_phase2a(&reader, &fixture.0, false);
            guard.0 = server.id();
            assert_eq!(post(import(&current))["imported"], true);
            stop_child(&mut server);
            server = start_phase2a(&reader, &fixture.0, false);
            guard.0 = server.id();
            let started = Instant::now();
            let chat = post(json!({
                "op":"phase3_retained_rehearsal","groupIdHex":group,"operationId":"retained-atomic-chat",
                "text":"atomic retained chat","message":{"action":"chat"}
            }));
            println!("{name} {}", json!({"elapsedMs":started.elapsed().as_millis(),"trace":chat["trace"],"databaseBytes":post(inspect())["databaseBytes"]}));
            stop_child(&mut server);
        }
        server = start_phase2a(&worker_dir, &persist.0, false);
        guard.0 = server.id();
    }
    let imported = post(import(&current));
    assert_eq!(imported["imported"], true);
    assert_eq!(imported["trace"]["writesByFamily"]["retained_directory_rehearsal"], 2);
    let before = post(inspect());
    assert_eq!(before["trace"]["readsByFamily"]["retained_directory_rehearsal"], 2);
    assert_eq!(before["archivedSourceBytes"], source_capacity["granularProtocolSealedBytes"]["used"]);
    assert_eq!(imported["trace"]["writesByFamily"]["retained_mwg5_source_rehearsal"], 1);
    if let Some(writer) = std::env::var_os("MARMOT_PHASE3_COMPATIBLE_WRITER").map(PathBuf::from) {
        stop_child(&mut server);
        compatible_reader_fixture(&writer, &persist.0, &compatibility.0, project, group, &peer, None).await;
        return;
    }
    if let Some(rows) = replay_rows {
        let group_id = group_from_hex(group);
        let content_bytes: usize = std::env::var("MARMOT_INTEROP_REPLAY_CONTENT_BYTES")
            .map_or(0, |value| value.parse().unwrap());
        let prepare = json!({
            "op":"phase3_retained_rehearsal","groupIdHex":group,
            "operationId":"buffered-batch-update","message":{"action":"self_update"}
        });
        let (status, response) = post_status(prepare.clone());
        assert_eq!(status, 200, "preparing replay update: {response}");
        let update: Value = serde_json::from_str(&response).unwrap();
        let receipt = acknowledgement("buffered-batch-update", &update["messageEventId"], "buffered-update-confirm");
        let texts = (0..rows).map(|i| format!("batched peer {i} {}", "b".repeat(content_bytes))).collect::<Vec<_>>();
        let mut signed_bytes = 0;
        let mut original = None;
        for (index, text) in texts.iter().enumerate() {
            let input = peer.send_chat(&group_id, text).await.unwrap();
            signed_bytes += input.payload.len();
            let command = json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
                "message":{"action":"ingest","transport":input,"deferProjection":true,"verifyReplayInput":true}});
            let (status, response) = post_status(command.clone());
            assert_eq!(status, 200, "admitting signed replay input {index}: {response}");
            let buffered: Value = serde_json::from_str(&response).unwrap();
            assert_eq!(buffered["chats"], json!([]), "{buffered}");
            assert_eq!(buffered["retainedRaw"], true, "{buffered}");
            if original.is_none() {
                original = Some(command);
            }
        }
        if content_bytes != 0 {
            assert!(signed_bytes > 512 * 1024, "{signed_bytes}");
        }
        let before = post(inspect());
        let mut interrupted = receipt.clone();
        interrupted["fault"] = json!("before_head");
        let (status, error) = post_status(interrupted);
        assert_eq!(status, 400, "{error}");
        assert!(error.contains("crash_injected:before_head"), "{error}");
        assert_eq!(post(inspect())["revision"], before["revision"]);
        assert_eq!(post(inspect())["epoch"], before["epoch"]);
        assert_eq!(post(inspect())["replay"], before["replay"]);
        assert_eq!(post(receipt)["phase"], "relay_accepted");
        let confirmed = post(inspect());
        assert_eq!(confirmed["epoch"].as_u64().unwrap(), before["epoch"].as_u64().unwrap() + 1);
        assert_eq!(confirmed["replay"]["after"], 0);
        assert_eq!(post(prepare.clone())["message"], update["message"]);
        peer.ingest(serde_json::from_value(update["message"].clone()).unwrap()).await.unwrap();
        peer.settle(&group_id).await.unwrap();
        let late_text = "signed ingress after receipt confirmation";
        let late = peer.send_chat(&group_id, late_text).await.unwrap();
        let late = json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
            "message":{"action":"ingest","transport":late}});

        let output = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,"message":{"action":"output_page"}}));
        let mut actual = Vec::new();
        let mut batches = 0;
        let mut maximum_output = 0;
        let mut maximum_read_bytes = 0;
        let mut largest_anchor_reads = 0;
        let mut largest_batch_ms = 0;
        while let Some(revision) = post(inspect())["replay"]["revision"].as_u64() {
            assert!(batches < rows + 8, "buffered replay did not complete");
            let command = json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
                "message":{"action":"replay_page","replayRevision":revision}});
            if batches == 0 {
                let mut interrupted = command.clone();
                interrupted["fault"] = json!("before_head");
                let before = post(inspect());
                let (status, error) = post_status(interrupted);
                assert_eq!(status, 400, "{error}");
                assert!(error.contains("crash_injected:before_head"), "{error}");
                assert_eq!(post(inspect())["revision"], before["revision"]);
                assert_eq!(post(inspect())["replay"], before["replay"]);
                assert_eq!(output()["events"], json!([]));
            }
            let started = Instant::now();
            let applied = post(command.clone());
            largest_batch_ms = largest_batch_ms.max(started.elapsed().as_millis());
            largest_anchor_reads = largest_anchor_reads.max(
                applied["trace"]["readsByFamily"]["retained_body_rehearsal"].as_u64().unwrap_or(0),
            );
            assert!(applied["committedRevision"].is_u64(), "{applied}");
            maximum_read_bytes = maximum_read_bytes.max(applied["trace"]["payloadRead"].as_u64().unwrap());
            batches += 1;
            if batches == 1 {
                stop_child(&mut server);
                server = start_phase2a(&worker_dir, &persist.0, false);
                guard.0 = server.id();
                let pending = post(command.clone());
                assert_eq!(pending["outputPending"], true);
                for family in ["retained_live_output", "retained_body_rehearsal", "retained_live_openmls"] {
                    assert!(pending["trace"]["readsByFamily"][family].is_null(), "{pending}");
                }
                let early = post(inspect());
                let (status, error) = post_status(late.clone());
                assert_eq!(status, 400, "{error}");
                assert!(error.contains("buffered replay pending for group"), "{error}");
                assert_eq!(post(inspect())["revision"], early["revision"]);
                assert_eq!(post(inspect())["replay"], early["replay"]);
                assert_eq!(post(prepare.clone())["message"], update["message"]);
                let other_event = other_peer.send_chat("unrelated-during-replay", &other, "unrelated group remains live").await.unwrap();
                let other_result = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":other_group,
                    "message":{"action":"ingest","transport":other_event}}));
                assert_eq!(other_result["chats"], json!(["unrelated group remains live"]));
            }
            let page = output();
            let events = page["events"].as_array().unwrap();
            maximum_output = maximum_output.max(events.len());
            assert!(!page["more"].as_bool().unwrap());
            for event in events {
                let event: cgka_traits::GroupEvent = serde_json::from_value(event.clone()).unwrap();
                if let cgka_traits::GroupEvent::MessageReceived {group_id: output_group, payload, ..} = event {
                    assert_eq!(output_group, group_id);
                    actual.push(cgka_traits::app_event::MarmotAppEvent::decode(&payload).unwrap().content);
                }
            }
            if !events.is_empty() {
                assert_eq!(post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
                    "message":{"action":"ack_output","events":events}}))["acknowledged"], true);
            }
            if post(inspect())["replay"].is_object() {
                assert_eq!(post_status(command).0, 400);
            }
        }
        assert_eq!(actual, texts);
        assert_eq!(output()["events"], json!([]));
        assert_eq!(post(late)["chats"], json!([late_text]));
        assert_eq!(post(original.unwrap())["chats"], json!([]));
        let continuation = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
            "operationId":"chat-after-replay","text":"after all canonical replay batches","message":{"action":"chat"}}));
        assert_eq!(peer.ingest(serde_json::from_value(continuation["message"].clone()).unwrap()).await.unwrap(),
            ["after all canonical replay batches"]);
        println!("phase3_live_canonical_replay {}", json!({"rows":rows,"signedBytes":signed_bytes,"batches":batches,
            "largestOutputPage":maximum_output,"maximumReadBytes":maximum_read_bytes,
            "largestAnchorReads":largest_anchor_reads,"largestBatchMs":largest_batch_ms}));
        stop_child(&mut server);
        stop_child(&mut relay.child);
        return;
    }

    let before_names = before["snapshots"].clone();
    let readiness = json!({"op":"readiness"});
    if cfg!(mdk_selected_queries) {
        let readiness = post(readiness);
        assert_eq!(readiness["storageFormat"], "granular_live_v5_inactive");
        assert_eq!(readiness["storageCapacity"]["committedRevision"], before["revision"]);
    } else {
        assert_eq!(post_status(readiness).0, 400);
    }
    for command in [
        json!({"op":"status"}),
        json!({"op":"phase2a_history","text":"stage"}),
        json!({"op":"phase2a_history","text":"qualify_insert","message":{"bucket":0,"records":1}}),
        json!({"op":"phase2a_integrity","operationId":"retained-welcome"}),
        json!({"op":"phase2a_settlement_evidence","operationId":"retained-welcome"}),
    ] {
        assert_eq!(post_status(command.clone()).0, 400, "{command}");
    }
    let unmodified = post(inspect());
    assert_eq!(unmodified["revision"], before["revision"]);
    assert_eq!(unmodified["snapshots"], before_names);

    for fault in ["before_head", "sqlite_full", "lose_history_cas"] {
        let mut failed = chat();
        failed["fault"] = json!(fault);
        assert_eq!(post_status(failed).0, 400, "{fault}");
        let still = post(inspect());
        assert_eq!(still["revision"], before["revision"]);
        assert_eq!(still["snapshots"], before_names);
    }

    let assert_granular = |trace: &Value| {
        assert_eq!(trace["protocolHydrations"], 0, "{trace}");
        assert_eq!(trace["readsByFamily"]["protocol"].as_u64().unwrap_or(0), 0, "{trace}");
        assert_eq!(trace["readsByFamily"]["retained_mwg5_source_rehearsal"].as_u64().unwrap_or(0), 0, "{trace}");
        assert!(trace["readsByFamily"]["retained_live_openmls"].as_u64().unwrap_or(0) > 0, "{trace}");
    };
    let output_page = || json!({
        "op":"phase3_retained_rehearsal","groupIdHex":other_group,"message":{"action":"output_page"}
    });
    let mut queued = None;
    if scale_history {
        assert_eq!(post(output_page())["events"], json!([]));
        for index in 0..35 {
            let incoming = other_peer.send_chat(
                &format!("live-output-{index}"), &other, &format!("durable output {index}"),
            ).await.unwrap();
            let staged = post(json!({
                "op":"phase3_retained_rehearsal","groupIdHex":other_group,
                "message":{"action":"ingest","transport":incoming,"deferProjection":true}
            }));
            assert_eq!(staged["chats"], json!([]));
            if index == 0 {
                assert_eq!(post(output_page())["events"].as_array().unwrap().len(), 1);
            }
        }
        let first = post(output_page());
        assert_eq!(first["more"], true);
        assert_eq!(first["events"].as_array().unwrap().len(), 32);
        queued = Some(first["events"].clone());
    }
    let started = Instant::now();
    let committed = post(chat());
    println!("phase3_live_send {}", json!({"elapsedMs":started.elapsed().as_millis(),"trace":committed["trace"]}));
    assert_granular(&committed["trace"]);
    assert_eq!(committed["trace"]["readsByFamily"]["retained_body_rehearsal"].as_u64().unwrap_or(0), 0);
    assert!(committed["trace"]["writesByFamily"]["mdk-message"].as_u64().unwrap_or(0) > 0);
    assert_eq!(committed["retry"], false);
    assert_eq!(committed["trace"]["writesByFamily"]["retained_body_rehearsal"], 1);
    assert_eq!(committed["trace"]["writesByFamily"]["prepared"], 1);
    assert!(post(inspect())["snapshots"].as_array().unwrap().iter().any(|name| name == "retained-atomic-image"));

    stop_child(&mut server);
    server = start_phase2a(&worker_dir, &persist.0, false);
    guard.0 = server.id();
    let retry = post(chat());
    assert_eq!(retry["retry"], true);
    assert_eq!(retry["message"], committed["message"]);
    assert_eq!(retry["trace"]["recordsWritten"], 0);
    assert_eq!(retry["trace"]["readsByFamily"]["retained_mwg5_source_rehearsal"].as_u64().unwrap_or(0), 0);
    let archive = post(json!({
        "op":"phase3_retained_rehearsal","groupIdHex":group,"message":{"action":"verify_source"}
    }));
    assert_eq!(archive["sourceBytes"], before["archivedSourceBytes"]);
    assert_eq!(archive["trace"]["readsByFamily"]["retained_mwg5_source_rehearsal"], 1);
    assert_eq!(peer.ingest(serde_json::from_value(retry["message"].clone()).unwrap()).await.unwrap(),
        ["atomic retained chat"]);
    assert_eq!(post(acknowledgement("retained-atomic-chat", &committed["messageEventId"], "retained-atomic-attempt"))["phase"], "relay_accepted");

    if let Some(first) = queued {
        assert_eq!(committed["trace"]["readsByFamily"]["retained_live_output"].as_u64().unwrap_or(0), 0);
        let second_retrieval = post(output_page());
        assert_eq!(second_retrieval["events"], first);
        let ack_page = |events: &Value| json!({
            "op":"phase3_retained_rehearsal","groupIdHex":other_group,
            "message":{"action":"ack_output","events":events}
        });
        let mut failed = ack_page(&first);
        failed["fault"] = json!("before_head");
        let prior = post(inspect())["revision"].clone();
        assert_eq!(post_status(failed).0, 400);
        assert_eq!(post(inspect())["revision"], prior);
        assert_eq!(post(output_page())["events"], first);
        assert_eq!(post(ack_page(&first))["acknowledged"], true);
        stop_child(&mut server);
        server = start_phase2a(&worker_dir, &persist.0, false);
        guard.0 = server.id();
        let tail = post(output_page());
        assert_eq!(tail["more"], false);
        let tail_events = tail["events"].as_array().unwrap();
        assert_eq!(tail_events.len(), 3);
        let mut ids = std::collections::HashSet::new();
        for (index, event) in first.as_array().unwrap().iter().chain(tail_events).enumerate() {
            let event: cgka_traits::GroupEvent = serde_json::from_value(event.clone()).unwrap();
            let cgka_traits::GroupEvent::MessageReceived { message_id, group_id, payload, .. } = event else {
                panic!("expected a committed chat output");
            };
            assert_eq!(group_id, other);
            assert!(ids.insert(message_id));
            assert_eq!(cgka_traits::app_event::MarmotAppEvent::decode(&payload).unwrap().content,
                format!("durable output {index}"));
        }
        assert_eq!(post_status(ack_page(&first)).0, 400);
        assert_eq!(post(ack_page(&tail["events"]))["acknowledged"], true);
        assert_eq!(post(output_page())["events"], json!([]));
        println!("phase3_live_output first=32 tail=3 unrelatedBodyReads=0");
    }

    let restored = post(json!({
        "op":"phase3_retained_rehearsal","groupIdHex":group,
        "message":{"action":"restore","image":"retained-atomic-image"}
    }));
    assert_eq!(restored["restored"], true);
    assert_eq!(restored["trace"]["readsByFamily"]["retained_body_rehearsal"], 1);
    let next = post(json!({
        "op":"phase3_retained_rehearsal","groupIdHex":group,"operationId":"retained-after-restore",
        "text":"peer exchange after retained restore","message":{"action":"chat"}
    }));
    assert_eq!(peer.ingest(serde_json::from_value(next["message"].clone()).unwrap()).await.unwrap(),
        ["peer exchange after retained restore"]);
    assert_eq!(post(acknowledgement("retained-after-restore", &next["messageEventId"], "retained-restored-attempt"))["phase"], "relay_accepted");
    for family in ["retained_root_rehearsal", "retained_directory_rehearsal", "retained_body_rehearsal"] {
        assert_eq!(next["trace"]["writesByFamily"][family].as_u64().unwrap_or(0), 0);
    }
    assert_eq!(next["trace"]["readsByFamily"]["retained_body_rehearsal"].as_u64().unwrap_or(0), 0);
    assert_eq!(next["trace"]["readsByFamily"]["retained_directory_rehearsal"], 2);
    let peer_message = peer.send_chat(&group_from_hex(group), "peer ingress after live activation").await.unwrap();
    let ingest = || json!({
        "op":"phase3_retained_rehearsal","groupIdHex":group,
        "message":{"action":"ingest","transport":peer_message}
    });
    let pre_ingress = post(inspect())["revision"].clone();
    let mut aborted_ingress = ingest();
    aborted_ingress["fault"] = json!("before_head");
    assert_eq!(post_status(aborted_ingress).0, 400);
    assert_eq!(post(inspect())["revision"], pre_ingress);
    let started = Instant::now();
    let received = post(ingest());
    assert_eq!(received["chats"], json!(["peer ingress after live activation"]));
    assert_granular(&received["trace"]);
    assert!(received["trace"]["writesByFamily"]["mdk-message"].as_u64().unwrap_or(0) > 0);
    println!("phase3_live_peer {}", json!({"elapsedMs":started.elapsed().as_millis(),"trace":received["trace"]}));
    stop_child(&mut server);
    server = start_phase2a(&worker_dir, &persist.0, false);
    guard.0 = server.id();
    assert_eq!(post(ingest())["chats"], json!([]));
    let other_images = post(json!({
        "op":"phase3_retained_rehearsal","groupIdHex":other_group,"message":{"action":"inspect"}
    }));
    assert!(!other_images["snapshots"].as_array().unwrap().iter().any(|name| name == "retained-atomic-image"));
    assert_eq!(other_images["trace"]["readsByFamily"]["retained_body_rehearsal"].as_u64().unwrap_or(0), 0);
    if cfg!(mdk_selected_queries) {
        let image_command = |action, image| json!({"op":"phase3_retained_rehearsal","groupIdHex":other_group,
            "message":{"action":action,"image":image}});
        let send = |transport| post(json!({"op":"phase3_retained_rehearsal","groupIdHex":other_group,
            "message":{"action":"ingest","transport":transport,"deferProjection":true}}));
        let capture_input_id = || {
            let page = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":other_group,
                "message":{"action":"output_page"}}));
            let (id, output) = page["events"].as_array().unwrap().iter().find_map(|value| {
                let event: cgka_traits::GroupEvent = serde_json::from_value(value.clone()).ok()?;
                if let cgka_traits::GroupEvent::MessageReceived {message_id, ..} = event {
                    Some((hex::encode(message_id.as_slice()), value.clone()))
                } else {
                    None
                }
            }).expect("a signed peer output");
            let ack = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":other_group,
                "message":{"action":"ack_output","events":[output]}}));
            assert_eq!(ack["acknowledged"], true, "{ack}");
            id
        };
        let arrival = |id: &str| post(json!({"op":"phase3_retained_rehearsal","groupIdHex":other_group,
            "message":{"action":"fixture_message_arrival","id":id}}))["ordinal"].clone();
        for index in 0..65 {
            let text = format!("retained image history {index}");
            let input = other_peer.send_chat(&format!("full-image-history-{index}"), &other, &text).await.unwrap();
            let received = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":other_group,
                "message":{"action":"ingest","transport":input}}));
            assert_eq!(received["chats"], json!([text]));
        }
        send(other_peer.send_chat("full-image-first", &other, "included in both images").await.unwrap());
        let first = capture_input_id();
        let first_arrival = arrival(&first);
        let revision = post(inspect())["revision"].clone();
        let (status, error) = post_status(image_command("capture_full", "openmls-apply-reserved"));
        assert_eq!(status, 400);
        assert!(error.contains("reserved for native apply recovery"), "{error}");
        assert_eq!(post(inspect())["revision"], revision);
        let first_image = post(image_command("capture_full", "retained-full-first"));
        assert_eq!(first_image["captured"], true);
        assert!(first_image["trace"]["selectedMessageReads"].as_u64().unwrap() >= 65);
        send(other_peer.send_chat("full-image-second", &other, "included in the later image").await.unwrap());
        let second = capture_input_id();
        let second_arrival = arrival(&second);
        assert!(first_arrival.as_u64().unwrap() < second_arrival.as_u64().unwrap());
        let second_image = post(image_command("capture_full", "retained-full-second"));
        assert_eq!(second_image["captured"], true);

        stop_child(&mut server);
        server = start_phase2a(&worker_dir, &persist.0, false);
        guard.0 = server.id();
        let before = post(inspect())["revision"].clone();
        let mut interrupted = image_command("restore_full", "retained-full-first");
        interrupted["fault"] = json!("before_head");
        assert_eq!(post_status(interrupted).0, 400);
        assert_eq!(post(inspect())["revision"], before);
        assert_eq!(arrival(&second), second_arrival);

        let earlier = post(image_command("restore_full", "retained-full-first"));
        assert_eq!(earlier["restored"], true);
        assert_eq!(arrival(&first), first_arrival);
        assert!(arrival(&second).is_null());
        let later = post(image_command("restore_full", "retained-full-second"));
        assert_eq!(later["restored"], true);
        assert_eq!(arrival(&second), second_arrival);
        assert_eq!(arrival(&first), first_arrival);
        stop_child(&mut server);
        server = start_phase2a(&worker_dir, &persist.0, false);
        guard.0 = server.id();
        assert_eq!(arrival(&second), second_arrival);
        let continued = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":other_group,
            "message":{"action":"ingest","transport":other_peer.send_chat(
                "post-full-image-restore",&other,"native peer after full-image restore").await.unwrap()}}));
        assert_eq!(continued["chats"], json!(["native peer after full-image restore"]));
        assert_eq!(post(chat())["message"], committed["message"]);
        println!("phase3_full_image {}", json!({"signedHistoryRows":65,"originalOrdinals":true,"rollback":true,"nativeIngress":true,
            "captureFirst":first_image["trace"],"captureSecond":second_image["trace"],
            "restoreFirst":earlier["trace"],"restoreSecond":later["trace"]}));
        if std::env::var("MARMOT_INTEROP_REPRO_LARGE_IMAGE_CAPTURE").as_deref() == Ok("1") {
            let mut selected_message_bytes = 0;
            for index in 0..44 {
                let operation = format!("full-image-capture-bytes-{index}");
                let text = format!("{operation} {}", "signed application content ".repeat(550));
                let message = other_peer.send_chat(&operation, &other, &text).await.unwrap();
                let message_id = marmot_worker_runtime::Session::message_id_hex(&message);
                let received = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":other_group,
                    "message":{"action":"ingest","transport":message}}));
                assert_eq!(received["chats"], json!([text]));
                selected_message_bytes += received["trace"]["writeBytesByFamily"]["mdk-message"].as_u64().unwrap();
                other_peer.note_message_outcome(&operation, "relay_accepted", &message_id, &relay.url,
                    &operation, "").await.unwrap();
                other_peer.storage().expire_operation_push(&operation, marmot_worker_runtime::clock::unix_ms()).unwrap();
            }
            assert!(selected_message_bytes > 512 * 1024);
            let inspect_other = || post(image_command("inspect", "unused"));
            let before = inspect_other();
            let (status, error) = post_status(image_command("capture_full", "retained-oversized-capture"));
            assert_eq!(status, 400, "{error}");
            assert!(error.contains("full image requires bounded staging"), "{error}");
            assert_eq!(inspect_other()["revision"], before["revision"]);
            assert_eq!(inspect_other()["snapshots"], before["snapshots"]);
            assert_eq!(arrival(&second), second_arrival);
            assert_eq!(post(chat())["message"], committed["message"]);
            println!("phase3_large_image_capture_boundary {}", json!({"additionalSignedMessages":44,
                "addedSealedMessageBytes":selected_message_bytes,"authorityUnchanged":true,
                "snapshotDirectoryUnchanged":true,"exactPublicationRetry":true}));
        }
        if std::env::var("MARMOT_INTEROP_REPRO_LARGE_IMAGE").as_deref() == Ok("1") {
            for index in 0..129 {
                let operation = format!("full-image-divergence-{index}");
                let message = other_peer.send_chat(&operation, &other, &operation).await.unwrap();
                let message_id = marmot_worker_runtime::Session::message_id_hex(&message);
                let received = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":other_group,
                    "message":{"action":"ingest","transport":message}}));
                assert_eq!(received["chats"], json!([operation]));
                other_peer.note_message_outcome(&operation, "relay_accepted", &message_id, &relay.url,
                    &operation, "").await.unwrap();
                other_peer.storage().expire_operation_push(&operation, marmot_worker_runtime::clock::unix_ms()).unwrap();
            }
            let before = post(inspect())["revision"].clone();
            let (status, error) = post_status(image_command("restore_full", "retained-full-first"));
            assert_eq!(status, 400, "{error}");
            assert!(error.contains("granular message delta exceeds its transaction envelope"), "{error}");
            assert_eq!(post(inspect())["revision"], before);
            assert_eq!(arrival(&second), second_arrival);
            assert_eq!(post(chat())["message"], committed["message"]);
            println!("phase3_large_image_restore_limit {}", json!({"additionalSignedMessages":129,
                "authorityUnchanged":true,"originalImageStillPresent":true,"exactPublicationRetry":true}));
        }
    } else {
        let before_full = post(inspect());
        let (status, error) = post_status(json!({
            "op":"phase3_retained_rehearsal","groupIdHex":group,"operationId":"retained-full-chat",
            "text":"full retained image","message":{"action":"chat","image":"retained-full-image","fullImage":true}
        }));
        assert_eq!(status, 400);
        assert!(error.contains("preserved message arrival ordinals"), "{error}");
        assert_eq!(post(inspect())["revision"], before_full["revision"]);
    }

    let update = post(json!({
        "op":"phase3_retained_rehearsal","groupIdHex":group,"operationId":"retained-mls-update",
        "message":{"action":"self_update"}
    }));
    let ack = || acknowledgement("retained-mls-update", &update["messageEventId"], "retained-update-attempt");
    let before_update = post(inspect());
    let mut wrong_group = ack();
    wrong_group["groupIdHex"] = json!(other_group);
    let (status, error) = post_status(wrong_group);
    assert_eq!(status, 400);
    assert!(error.contains("acknowledgement group does not match"), "{error}");
    assert_eq!(post(inspect())["revision"], before_update["revision"]);
    for fault in ["before_head", "sqlite_full", "lose_history_cas"] {
        let mut interrupted = ack();
        interrupted["fault"] = json!(fault);
        assert_eq!(post_status(interrupted).0, 400, "{fault}");
        let after = post(inspect());
        for field in ["revision", "epoch", "checkpoints"] {
            assert_eq!(after[field], before_update[field], "{fault} {field}");
        }
    }
    let started = Instant::now();
    let updated = post(ack());
    assert_granular(&updated["trace"]);
    println!("phase3_live_confirm {}", json!({"elapsedMs":started.elapsed().as_millis(),"trace":updated["trace"]}));
    assert_eq!(updated["phase"], "relay_accepted");
    assert_eq!(updated["trace"]["protocolWrites"], 1);
    let after_update = post(inspect());
    assert_eq!(after_update["epoch"].as_u64().unwrap(), before_update["epoch"].as_u64().unwrap() + 1);
    let checkpoints = after_update["checkpoints"].as_array().unwrap();
    let latest = checkpoints.iter().find(|checkpoint| checkpoint["resulting_epoch"] == after_update["epoch"]).unwrap();
    let checkpoint = post(json!({
        "op":"phase3_retained_rehearsal","groupIdHex":group,
        "message":{"action":"restore_checkpoint","image":latest["id"]}
    }));
    assert_eq!(checkpoint["trace"]["readsByFamily"]["retained_body_rehearsal"], 1);
    let group_id = group_from_hex(group);
    peer.ingest(serde_json::from_value(update["message"].clone()).unwrap()).await.unwrap();
    peer.settle(&group_id).await.unwrap();
    assert_eq!(peer.epoch(&group_id).unwrap(), after_update["epoch"].as_u64().unwrap());
    let ordinary = post(json!({
        "op":"phase3_retained_rehearsal","groupIdHex":group,"operationId":"retained-ordinary-chat",
        "text":"ordinary chat for receipt-only settlement","message":{"action":"chat"}
    }));
    let acknowledgement_only = post(acknowledgement("retained-ordinary-chat", &ordinary["messageEventId"], "retained-chat-attempt"));
    assert_eq!(acknowledgement_only["phase"], "relay_accepted");
    for field in ["protocolHydrations", "protocolSerializations", "protocolWrites"] {
        assert_eq!(acknowledgement_only["trace"][field], 0, "{field}");
    }
    // Create a guard after preparing the chat. The next engine open,
    // from readiness projection inside commit, must recover and release it.
    let guard_name = "peel-restore-retained-readiness";
    println!("phase3_live_receipt {}", acknowledgement_only["trace"]);
    for family in ["mdk-message", "retained_live_openmls", "retained_metadata"] {
        assert_eq!(acknowledgement_only["trace"]["readsByFamily"][family].as_u64().unwrap_or(0), 0);
    }
    let after_checkpoint = post(json!({
        "op":"phase3_retained_rehearsal","groupIdHex":group,"operationId":"retained-checkpoint-peer",
        "text":"peer exchange after checkpoint restore","message":{"action":"chat","image":guard_name}
    }));
    assert_eq!(peer.ingest(serde_json::from_value(after_checkpoint["message"].clone()).unwrap()).await.unwrap(),
        ["peer exchange after checkpoint restore"]);
    assert!(!post(inspect())["snapshots"].as_array().unwrap().iter().any(|name| name == guard_name));

    for reader_env in ["MARMOT_HISTORY_READER_WORKER", "MARMOT_MWIR_READER_WORKER", "MARMOT_MWIL_V1_READER_WORKER", "MARMOT_MWIL_V2_READER_WORKER"] {
        let Some(reader) = std::env::var_os(reader_env).map(PathBuf::from) else { continue };
        assert_ne!(reader.canonicalize().unwrap(), worker_dir.canonicalize().unwrap());
        let before_rollback = post(inspect());
        stop_child(&mut server);
        write_dev_vars(&reader);
        let loopback_rehearsal = reader_env != "MARMOT_HISTORY_READER_WORKER";
        server = start_phase2a(&reader, &persist.0, !loopback_rehearsal);
        guard.0 = server.id();
        let incoming = peer.send_chat(&group_from_hex(group), "peer after old reader refusal").await.unwrap();
        for command in [
            json!({"op":"status"}),
            json!({"op":"readiness"}),
            json!({"op":"init"}),
            json!({"op":"send","operationId":"incompatible-write","groupIdHex":group,"text":"must refuse"}),
            json!({"op":"ingest","message":incoming}),
            json!({"op":"maintain"}),
        ] {
            let status = if loopback_rehearsal {
                post_status(command.clone()).0
            } else {
                phase2a_https_for(project, command.clone()).0
            };
            assert_eq!(status, 400, "{reader_env} {command}");
        }
        if loopback_rehearsal {
            let (status, error) = post_status(acknowledgement(
                "retained-checkpoint-peer", &after_checkpoint["messageEventId"], "incompatible-receipt",
            ));
            assert_eq!(status, 400);
            let expected = if matches!(reader_env, "MARMOT_MWIR_READER_WORKER" | "MARMOT_MWIL_V2_READER_WORKER") {
                "retained image rehearsal is inactive"
            } else {
                "integrity"
            };
            assert!(error.contains(expected), "{error}");
        }
        stop_child(&mut server);
        server = start_phase2a(&worker_dir, &persist.0, false);
        guard.0 = server.id();
        let after_rollback = post(inspect());
        assert_eq!(after_rollback["revision"], before_rollback["revision"]);
        assert_eq!(after_rollback["snapshots"], before_rollback["snapshots"]);
        assert_eq!(post(chat())["message"], committed["message"]);
        println!("phase3_incompatible_reader_refused {reader_env}");
    }
    if scale_history {
        let surviving = TestDirectory::new();
        if cfg!(mdk_selected_queries) {
            let (status, error) = post_status(json!({
                "op":"phase3_retained_rehearsal","groupIdHex":group,"message":{"action":"forget_local"}
            }));
            assert_eq!(status, 400);
            assert!(error.contains("unsettled publication"), "{error}");
        }
        assert_eq!(post(acknowledgement("retained-checkpoint-peer", &after_checkpoint["messageEventId"],
            "retained-checkpoint-terminal-fence"))["phase"], "relay_accepted");
        stop_child(&mut server);
        copy_fixture(&persist.0, &surviving.0);
        server = start_phase2a(&worker_dir, &surviving.0, false);
        guard.0 = server.id();
        if cfg!(mdk_selected_queries) {
            // The raw receipt fixture never runs push delivery. Advance only
            // this isolated copy through the existing push settlement window.
            let settle_push = || {
                let now = marmot_worker_runtime::clock::unix_ms() + 910_000;
                for _ in 0..8 {
                    let settlement = post(json!({"op":"phase2a_settle_due","message":{"nowMs":now}}));
                    if settlement["moreDue"] != true && settlement["pushExpired"] == 0 {
                        break;
                    }
                }
            };
            settle_push();
            let chat = json!({"op":"send","groupIdHex":group,"operationId":"terminal-ordinary-chat",
                "text":"ordinary publication pending at terminal transition"});
            let prepared = post(chat.clone());
            let revision = post(inspect())["revision"].clone();
            let (status, error) = post_status(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
                "message":{"action":"forget_local"}}));
            assert_eq!(status, 400);
            assert!(error.contains("unsettled publication"), "{error}");
            assert_eq!(post(inspect())["revision"], revision);
            stop_child(&mut server);
            server = start_phase2a(&worker_dir, &surviving.0, false);
            guard.0 = server.id();
            let retry = post(chat);
            assert_eq!(retry["messageEventId"], prepared["messageEventId"]);
            assert_eq!(retry["message"], prepared["message"]);
            let receipt = post(acknowledgement("terminal-ordinary-chat", &prepared["messageEventId"], "terminal-chat-accepted"));
            assert_eq!(receipt["phase"], "relay_accepted");
            assert_eq!(receipt["trace"]["protocolHydrations"], 0);
            assert_eq!(receipt["trace"]["protocolWrites"], 0);
            settle_push();
            println!("phase3_terminal_chat_fence {{\"preservedRevision\":true,\"exactRetryAfterRestart\":true,\"receiptProtocolIO\":0}}");
        }
        assert_eq!(post(json!({
            "op":"phase3_retained_rehearsal","groupIdHex":group,"message":{"action":"forget_local"}
        }))["forgotten"], true);
        stop_child(&mut server);
        server = start_phase2a(&worker_dir, &surviving.0, false);
        guard.0 = server.id();
        let incoming = other_peer.send_chat("retained-surviving-group", &other, "after forgetting the bound group").await.unwrap();
        assert_eq!(post(json!({
            "op":"phase3_retained_rehearsal","groupIdHex":other_group,
            "message":{"action":"ingest","transport":incoming}
        }))["chats"], json!(["after forgetting the bound group"]));
        stop_child(&mut server);
        server = start_phase2a(&worker_dir, &persist.0, false);
        guard.0 = server.id();
    }
    let owned_body_rows = || {
        let output = Command::new("python3").args(["-c", r#"
import pathlib, sqlite3, sys
for path in pathlib.Path(sys.argv[1], 'v3', 'do').rglob('*.sqlite'):
    with sqlite3.connect(path.resolve().as_uri() + '?mode=ro', uri=True) as db:
        if not db.execute("SELECT 1 FROM sqlite_schema WHERE name='marmot_granular'").fetchone():
            continue
        for (name,) in db.execute("SELECT name FROM marmot_granular WHERE family='retained_body_rehearsal'"):
            print(name)
        break
else:
    raise SystemExit('synthetic granular database not found')
"#]).arg(&persist.0).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap().lines().map(str::to_owned)
            .collect::<std::collections::BTreeSet<_>>()
    };
    let bodies_before_capture = owned_body_rows();
    let captured = post(json!({
        "op":"phase3_retained_rehearsal","groupIdHex":other_group,
        "message":{"action":"capture_state","image":"retained-other-forget"}
    }));
    assert_eq!(captured["captured"], true);
    let bodies_before_forget = owned_body_rows();
    let new_body = bodies_before_forget.difference(&bodies_before_capture).collect::<Vec<_>>();
    assert_eq!(new_body.len(), 1);
    let forget = || json!({
        "op":"phase3_retained_rehearsal","groupIdHex":other_group,
        "message":{"action":"forget_local"}
    });
    let before_forget = post(inspect());
    let mut interrupted = forget();
    interrupted["fault"] = json!("before_head");
    assert_eq!(post_status(interrupted).0, 400);
    assert_eq!(post(inspect())["revision"], before_forget["revision"]);
    assert_eq!(owned_body_rows(), bodies_before_forget);
    assert_eq!(post(forget())["forgotten"], true);
    stop_child(&mut server);
    server = start_phase2a(&worker_dir, &persist.0, false);
    guard.0 = server.id();
    let after_forget = post(inspect());
    assert_eq!(after_forget["trace"]["readsByFamily"]["retained_directory_rehearsal"], 1);
    assert_eq!(after_forget["epoch"], before_forget["epoch"]);
    assert_eq!(after_forget["snapshots"], before_forget["snapshots"]);
    assert!(!owned_body_rows().contains(new_body[0]));
    assert_eq!(post(chat())["message"], committed["message"]);
    println!("retained-sqlite source={} imported={} archived={}",
        source_capacity["sqliteDatabaseBytes"], before["databaseBytes"], before["archivedSourceBytes"]);
    println!("retained-authority import={} combined={} reopen={} restore={}",
        imported["trace"]["payloadWritten"], committed["trace"]["payloadWritten"],
        retry["trace"]["payloadRead"], restored["trace"]["payloadRead"]);
    stop_child(&mut server);
    if scale_history {
        // This fork is the same MWG5 source as the small measurement.
        server = start_phase2a(&worker_dir, &compatibility.0, false);
        guard.0 = server.id();
        cgka_traits::storage::MessageStorage::rollback_group_to_snapshot(
            peer.storage(), &group_from_hex(group), native_branch,
        ).unwrap();
        let mut original_selected = None;
        for index in 0..selected_history_rows {
            let text = format!("selected terminal history {index}");
            let incoming = peer.send_chat(&group_from_hex(group), &text).await.unwrap();
            if index == 0 {
                original_selected = Some(incoming.clone());
            }
            assert_eq!(post(json!({"op":"ingest","message":incoming}))["chats"], json!([text]));
        }
        let unrelated_rows = history_rows.unwrap_or_default();
        for index in 0..unrelated_rows {
            let text = format!("terminal history {index}");
            let operation = format!("live-history-{index}");
            let incoming = other_peer.send_chat(&operation, &other, &text).await.unwrap();
            assert_eq!(post(json!({"op":"ingest","message":incoming}))["chats"], json!([text]));
            other_peer.note_publication(&operation, true).await.unwrap();
            other_peer.note_push(&operation, "not_required", None).unwrap();
        }
        let comparison_text = "cold chat after peer history";
        let history_source = preflight();
        let profile_tag = format!("selected={selected_history_rows},unrelated={unrelated_rows}");
        profile_phase3_sqlite(&compatibility.0, &format!("{profile_tag},mwg5-source"), false);
        let history_compatibility = TestDirectory::new();
        stop_child(&mut server);
        if let Some(reader) = std::env::var_os("MARMOT_MWIL_V1_READER_WORKER").map(PathBuf::from) {
            let eager = TestDirectory::new();
            copy_fixture(&compatibility.0, &eager.0);
            server = start_phase2a(&reader, &eager.0, false);
            guard.0 = server.id();
            assert_eq!(post(import(&history_source))["imported"], true);
            let revision = post(inspect())["revision"].clone();
            stop_child(&mut server);
            server = start_phase2a(&reader, &eager.0, false);
            guard.0 = server.id();
            let (status, error) = post_status(json!({
                "op":"phase3_retained_rehearsal","groupIdHex":group,"operationId":"history-cold-chat",
                "text":comparison_text,"message":{"action":"chat"}
            }));
            assert_eq!(status, 400);
            assert!(error.contains("message ledger scope failed"), "{error}");
            assert_eq!(post(inspect())["revision"], revision);
            println!("phase3_eager_history_refused selected={selected_history_rows} unrelated={unrelated_rows} {error}");
            stop_child(&mut server);
        }

        copy_fixture(&compatibility.0, &history_compatibility.0);
        server = start_phase2a(&worker_dir, &history_compatibility.0, false);
        guard.0 = server.id();
        let started = Instant::now();
        let compatible = post(json!({
            "op":"send","groupIdHex":group,"operationId":"history-cold-chat","text":comparison_text
        }));
        assert_eq!(compatible["trace"]["protocolHydrations"], 1);
        let elapsed = started.elapsed().as_millis();
        profile_phase3_sqlite(&history_compatibility.0, &format!("{profile_tag},mwg5-steady"), false);
        println!("phase3_mwg5_history selected={selected_history_rows} unrelated={unrelated_rows} {}", json!({
            "elapsedMs":elapsed,"trace":compatible["trace"],"databaseBytes":preflight()["sqliteDatabaseBytes"]
        }));
        stop_child(&mut server);
        server = start_phase2a(&worker_dir, &compatibility.0, false);
        guard.0 = server.id();
        assert_eq!(post(import(&history_source))["imported"], true);
        profile_phase3_sqlite(&compatibility.0, &format!("{profile_tag},granular-import"), false);
        stop_child(&mut server);
        server = start_phase2a(&worker_dir, &compatibility.0, false);
        guard.0 = server.id();
        let live_chat = || json!({
            "op":"phase3_retained_rehearsal","groupIdHex":group,"operationId":"history-cold-chat",
            "text":comparison_text,"message":{"action":"chat"}
        });
        if std::env::var_os("MARMOT_INTEROP_EXPECT_SELECTED_REFUSAL").is_some() {
            let revision = post(inspect())["revision"].clone();
            let (status, error) = post_status(live_chat());
            assert_eq!(status, 400);
            assert!(error.contains("engine: unknown group"), "{error}");
            assert_eq!(post(inspect())["revision"], revision);
            println!("phase3_selected_history_refused selected={selected_history_rows} unrelated={unrelated_rows} {error}");
            stop_child(&mut server);
            stop_child(&mut relay.child);
            return;
        }
        let started = Instant::now();
        let live = post(live_chat());
        assert_granular(&live["trace"]);
        assert_eq!(live["trace"]["unrelatedMessageReads"], 0);
        assert_eq!(live["trace"]["unrelatedOpenmlsReads"], 0);
        assert!(live["trace"]["selectedOpenmlsReads"].as_u64().unwrap() > 0);
        assert!(live["trace"]["readsByFamily"]["retained_live_openmls_directory"].as_u64().unwrap() <= 2);
        assert_eq!(live["trace"]["readsByFamily"]["retained_body_rehearsal"].as_u64().unwrap_or(0), 0);
        assert_eq!(live["trace"]["writesByFamily"]["retained_body_rehearsal"].as_u64().unwrap_or(0), 0);
        let elapsed = started.elapsed().as_millis();
        assert_eq!(live["trace"]["readsByFamily"]["retained_live_processed_transport"].as_u64().unwrap_or(0), 0);
        assert_eq!(live["trace"]["writesByFamily"]["retained_live_processed_transport"].as_u64().unwrap_or(0), 0);
        profile_phase3_sqlite(&compatibility.0, &format!("{profile_tag},granular-steady"), true);
        println!("phase3_live_history selected={selected_history_rows} unrelated={unrelated_rows} {}", json!({
            "elapsedMs":elapsed,"trace":live["trace"],"databaseBytes":post(inspect())["databaseBytes"]
        }));
        assert_eq!(peer.ingest(serde_json::from_value(live["message"].clone()).unwrap()).await.unwrap(), [comparison_text]);
        stop_child(&mut server);
        server = start_phase2a(&worker_dir, &compatibility.0, false);
        guard.0 = server.id();
        let retry = post(live_chat());
        assert_eq!(retry["retry"], true);
        assert_eq!(retry["message"], live["message"]);
        assert_eq!(retry["trace"]["recordsWritten"], 0);
        if let Some(original) = original_selected {
            let staged_ingress = |incoming: &TransportMessage| json!({
                "op":"phase3_retained_rehearsal","groupIdHex":group,
                "message":{"action":"ingest","transport":incoming}
            });
            let duplicate = post(staged_ingress(&original));
            assert_eq!(duplicate["chats"], json!([]));
            assert!(duplicate["trace"]["readsByFamily"]["retained_live_processed_transport"].as_u64().unwrap_or(0) > 0);
            assert_eq!(duplicate["trace"]["writesByFamily"]["retained_live_processed_transport"].as_u64().unwrap_or(0), 0);
            let group_id = group_from_hex(group);
            let incoming = peer.send_chat(&group_id, "peer after selected history").await.unwrap();
            let mut failed = staged_ingress(&incoming);
            failed["fault"] = json!("before_head");
            let revision = post(inspect())["revision"].clone();
            assert_eq!(post_status(failed).0, 400);
            assert_eq!(post(inspect())["revision"], revision);
            let applied = post(staged_ingress(&incoming));
            assert_eq!(applied["chats"], json!(["peer after selected history"]));
            assert!(applied["trace"]["writesByFamily"]["retained_live_processed_transport"].as_u64().unwrap_or(0) > 0);
            stop_child(&mut server);
            server = start_phase2a(&worker_dir, &compatibility.0, false);
            guard.0 = server.id();
            assert_eq!(post(staged_ingress(&incoming))["chats"], json!([]));
            let update = post(json!({
                "op":"phase3_retained_rehearsal","groupIdHex":group,
                "operationId":"history-mls-update","message":{"action":"self_update"}
            }));
            let epoch = post(inspect())["epoch"].as_u64().unwrap();
            let confirmed = post(acknowledgement("history-mls-update", &update["messageEventId"], "history-confirm"));
            assert_eq!(confirmed["phase"], "relay_accepted");
            peer.ingest(serde_json::from_value(update["message"].clone()).unwrap()).await.unwrap();
            peer.settle(&group_id).await.unwrap();
            assert_eq!(peer.epoch(&group_id).unwrap(), epoch + 1);
            assert_eq!(post(inspect())["epoch"], epoch + 1);
            println!("phase3_selected_history_peer_and_confirm selected={selected_history_rows} unrelated={unrelated_rows} {}",
                json!({"duplicate":duplicate["trace"],"ingress":applied["trace"],"confirmation":confirmed["trace"]}));
            if std::env::var_os("MARMOT_INTEROP_SELECTOR_COLLISION").is_some() {
                // The native receipt now filters ordinary Sent transports.
                // Use legacy Welcome candidates at the two nonmatching
                // epochs so this still exercises proof and restart.
                let mut candidate = incoming.clone();
                candidate.envelope = cgka_traits::TransportEnvelope::Welcome {
                    recipient: cgka_traits::MemberId::new(hex::decode(identity).unwrap()),
                };
                let seed = |start, count| json!({
                    "op":"phase3_retained_rehearsal","groupIdHex":group,
                    "message":{"action":"fixture_selector_history","start":start,"count":count,"transport":candidate}
                });
                for start in (0_u64..192).step_by(32) {
                    post(seed(start, 32));
                }
                let mut preparation = json!({
                    "op":"phase3_retained_rehearsal","groupIdHex":group,
                    "operationId":"collision-mls-update","message":{"action":"self_update"}
                });
                let before_preparation = post(inspect())["revision"].clone();
                let mut update = post(preparation.clone());
                for _ in 0..8 {
                    if update["selectorPending"] != true {
                        break;
                    }
                    assert!(update["messageEventId"].is_null());
                    assert_eq!(post(inspect())["revision"], before_preparation);
                    preparation["message"]["selectorContinuation"] = update["selectorContinuation"].clone();
                    update = post(preparation.clone());
                }
                assert!(update["messageEventId"].is_string(), "{update}");
                let mut receipt = acknowledgement("collision-mls-update", &update["messageEventId"], "collision-confirm");
                let sealing_epoch = post(inspect())["epoch"].clone();
                let revision = post(inspect())["revision"].as_u64().unwrap();
                let mut examined = 0;
                let mut completed = false;
                let mut proved_rollback = false;
                for step in 0..8 {
                    let result = if proved_rollback {
                        post(receipt.clone())
                    } else {
                        // The last proof page can enter the canonical commit
                        // in the same request. Arm the fault before that page.
                        let mut interrupted = receipt.clone();
                        interrupted["fault"] = json!("before_head");
                        let (status, body) = post_status(interrupted);
                        if status == 400 {
                            assert!(body.contains("crash_injected:before_head"), "{body}");
                            assert_eq!(post(inspect())["revision"], revision);
                            assert_eq!(post(inspect())["epoch"], sealing_epoch);
                            proved_rollback = true;
                            println!("phase3_canonical_receipt_rollback step={step} revision={revision}");
                            post(receipt.clone())
                        } else {
                            assert_eq!(status, 200, "{body}");
                            serde_json::from_str(&body).unwrap()
                        }
                    };
                    if result["selectorPending"] != true {
                        assert_eq!(result["phase"], "relay_accepted", "{result}");
                        assert_eq!(post(inspect())["revision"], revision + 1);
                        completed = true;
                        break;
                    }
                    assert!(result["phase"].is_null(), "{result}");
                    assert_eq!(post(inspect())["revision"], revision);
                    assert_eq!(post(inspect())["epoch"], sealing_epoch);
                    let position = result["examinedThrough"].as_u64().unwrap();
                    assert!(position > examined, "{result}");
                    examined = position;
                    assert!(result["selectorNodes"].as_u64().unwrap() <= 256, "{result}");
                    println!("phase3_canonical_receipt_continuation step={step} {}", json!({
                        "through":position,"nodes":result["selectorNodes"],"proofComplete":result["proofComplete"],"trace":result["selectorTrace"]
                    }));
                    receipt["message"]["selectorContinuation"] = result["selectorContinuation"].clone();
                    if step == 0 {
                        stop_child(&mut server);
                        server = start_phase2a(&worker_dir, &compatibility.0, false);
                        guard.0 = server.id();
                        assert_eq!(post(inspect())["revision"], revision);
                        let retry = post(preparation.clone());
                        assert_eq!(retry["message"], update["message"]);
                        assert_eq!(retry["messageEventId"], update["messageEventId"]);
                        assert_eq!(post(inspect())["revision"], revision);
                    }
                }
                assert!(completed && examined > 0 && proved_rollback);
                peer.ingest(serde_json::from_value(update["message"].clone()).unwrap()).await.unwrap();
                peer.settle(&group_id).await.unwrap();
                let settled_epoch = post(inspect())["epoch"].as_u64().unwrap();
                assert_eq!(peer.epoch(&group_id).unwrap(), settled_epoch);
                assert_eq!(settled_epoch, sealing_epoch.as_u64().unwrap() + 1);
                assert_eq!(post(receipt)["phase"], "relay_accepted");
                assert_eq!(post(inspect())["revision"], revision + 1);
            }
            if std::env::var_os("MARMOT_INTEROP_INGRESS_FIFO").is_some() {
                let markers = |start, count, probes: &[u64]| json!({
                    "op":"phase3_retained_rehearsal","groupIdHex":group,
                    "message":{"action":"fixture_ingress_markers","start":start,"count":count,"probes":probes}
                });
                for start in (0_u64..4096).step_by(64) {
                    post(markers(start, 64, &[]));
                }
                let duplicate = post(markers(0, 1, &[0, 1, 4096]));
                assert_eq!(duplicate["markers"], json!([true, true, false]));
                assert_eq!(duplicate["trace"]["writesByFamily"]["retained_live_ingress_queue"].as_u64().unwrap_or(0), 0);
                let before = post(inspect())["revision"].clone();
                let mut failed = markers(4096, 1, &[0, 4096]);
                failed["fault"] = json!("before_head");
                assert_eq!(post_status(failed).0, 400);
                assert_eq!(post(inspect())["revision"], before);
                stop_child(&mut server);
                server = start_phase2a(&worker_dir, &compatibility.0, false);
                guard.0 = server.id();
                assert_eq!(post(markers(0, 0, &[0, 4096]))["markers"], json!([true, false]));
                assert_eq!(post(markers(4096, 1, &[0, 1, 4096]))["markers"], json!([false, true, true]));
                stop_child(&mut server);
                server = start_phase2a(&worker_dir, &compatibility.0, false);
                guard.0 = server.id();
                assert_eq!(post(markers(0, 0, &[0, 1, 4096]))["markers"], json!([false, true, true]));
                assert_eq!(post(staged_ingress(&original))["chats"], json!([]));
                println!("phase3_ingress_fifo_preserves_order_and_rollback");
            }
        }
        stop_child(&mut server);
    }
    stop_child(&mut relay.child);
}
