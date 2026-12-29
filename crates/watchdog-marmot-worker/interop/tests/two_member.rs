use cgka_traits::{EpochId, GroupId, KeyPackageSource, MessageId};
use cgka_traits::storage::{GroupStateCheckpointRef, MessageStorage, StorageError, StorageProvider};
use marmot_worker_interop::OfficialRecipient;
use marmot_worker_runtime::{
    RecordCipher, RecordCommitment, RetainedImageAuthority, RetainedImageBase, RetainedImageDirectory, RetainedImageEdit, RetainedImageKind, RetainedImageMember,
    RetainedImageRecord, SealBinding, Session,
};
use storage_sqlite::SqliteAccountStorage;

#[tokio::test]
async fn cloud_sender_exchanges_marmot_chats_with_official_sqlite_mdk() {
    let key = [11u8; 32];
    let cloud = Session::generate().expect("cloud account");
    let native = OfficialRecipient::generate().expect("official recipient");
    assert_sqlite(native.storage());

    let mut package = native
        .fresh_key_package()
        .await
        .expect("recipient key package");
    assert_eq!(
        package.protocol_profile,
        cgka_traits::group::ProtocolProfile::Current
    );
    package.source = Some(KeyPackageSource {
        event_id: MessageId::new(vec![0x44; 32]),
    });
    cloud
        .configure("watchdog", &native.public_key_hex(), &[], false)
        .expect("bind recipient");
    let (group_id, welcomes) = cloud
        .create_group(
            "create-1",
            "watchdog",
            vec![package],
            vec!["wss://relay.example".into()],
        )
        .await
        .expect("create group");
    assert_eq!(welcomes.len(), 1);
    native
        .join_welcome(welcomes[0].clone())
        .await
        .expect("process welcome");

    let first = cloud
        .send_chat("alert-1", &group_id, "relay down")
        .await
        .expect("first alert");
    let stored = cloud.storage().publication("alert-1").unwrap().unwrap();
    assert_eq!(stored.message_phase, "accepted_pending");
    assert!(!stored.confirmed);
    assert!(cloud.stage_push("alert-1", b"trigger-bytes").is_err());
    assert!(cloud
        .send_chat(
            "alert-1",
            &cgka_traits::GroupId::new(vec![9; 16]),
            "relay down"
        )
        .await
        .is_err());
    cloud
        .note_publication("alert-1", true)
        .await
        .expect("record message acceptance");
    let staged = cloud.stage_push("alert-1", b"trigger-bytes").unwrap();
    cloud.note_push("alert-1", "rejected", None).unwrap();
    assert_eq!(
        cloud.stage_push("alert-1", b"other-trigger").unwrap(),
        staged
    );
    assert_eq!(
        native.ingest(first.clone()).await.expect("decrypt first"),
        vec!["relay down".to_owned()]
    );

    let reply = native
        .send_chat(&group_id, "ack")
        .await
        .expect("native reply");
    assert_eq!(
        cloud.ingest(reply).await.expect("decrypt reply"),
        vec!["ack".to_owned()]
    );

    let account = cloud.public_key_hex();
    let sealed = cloud.seal(&key, "watchdog").expect("seal");
    drop(cloud);
    let cloud = Session::open(&key, "watchdog", &account, &sealed).expect("restore");
    let second = cloud
        .send_chat("alert-2", &group_id, "after restart")
        .await
        .expect("send after restore");
    assert_eq!(
        native
            .ingest(second.clone())
            .await
            .expect("decrypt restored"),
        vec!["after restart".to_owned()]
    );
    let repeated = cloud
        .send_chat("alert-2", &group_id, "after restart")
        .await
        .expect("retry");
    assert_eq!(repeated, second);
    assert!(cloud
        .send_chat("alert-2", &group_id, "different")
        .await
        .is_err());

    let before = cloud.epoch(&group_id).expect("epoch");
    let (commit, pending) = cloud
        .self_update("rotate-1", &group_id)
        .await
        .expect("stage update");
    let account = cloud.public_key_hex();
    let sealed = cloud.seal(&key, "watchdog").expect("seal staged update");
    drop(cloud);
    let cloud = Session::open(&key, "watchdog", &account, &sealed).expect("restore staged update");
    let (again, again_pending) = cloud
        .self_update("rotate-1", &group_id)
        .await
        .expect("reuse staged update");
    assert_eq!(again, commit);
    assert_eq!(again_pending, pending);
    cloud.confirm("rotate-1").await.expect("confirm update");
    assert!(cloud.epoch(&group_id).expect("new epoch") > before);
    let recipient_before = native.epoch(&group_id).expect("recipient epoch");
    native.ingest(commit).await.expect("accept remote commit");
    native.settle(&group_id).await.expect("apply remote commit");
    assert!(native.epoch(&group_id).expect("recipient epoch") > recipient_before);
    let third = cloud
        .send_chat("alert-3", &group_id, "new epoch")
        .await
        .expect("send in new epoch");
    assert_eq!(
        native.ingest(third).await.expect("decrypt new epoch"),
        vec!["new epoch".to_owned()]
    );
}

#[tokio::test]
async fn recipient_token_gossip_is_admitted_for_the_sender() {
    use marmot_worker_runtime::push::{self, Platform, TokenRecord};
    use nostr::key::{Keys, SecretKey};
    let cloud = Session::generate().expect("cloud");
    let native = OfficialRecipient::generate().expect("native");
    let mut package = native.fresh_key_package().await.expect("package");
    package.source = Some(KeyPackageSource {
        event_id: MessageId::new(vec![0x45; 32]),
    });
    cloud
        .configure(
            "watchdog",
            &native.public_key_hex(),
            &["wss://relay.example".into()],
            false,
        )
        .unwrap();
    let (group_id, welcomes) = cloud
        .create_group(
            "create-1",
            "watchdog",
            vec![package],
            vec!["wss://relay.example".into()],
        )
        .await
        .unwrap();
    native.join_welcome(welcomes[0].clone()).await.unwrap();
    let leaf = native.own_leaf(&group_id).unwrap();
    let server = Keys::new(SecretKey::from_slice(&[9u8; 32]).unwrap());
    let server_hex = hex::encode(server.public_key().to_bytes());
    let encrypted = push::encrypt_token(Platform::Fcm, b"fcm-device-token", &server_hex).unwrap();
    let mut record = TokenRecord {
        group_id_hex: hex::encode(group_id.as_slice()),
        member_id_hex: native.public_key_hex(),
        leaf_index: leaf,
        platform: Platform::Fcm,
        token_fingerprint: push::token_fingerprint(Platform::Fcm, b"fcm-device-token"),
        server_pubkey_hex: server_hex,
        relay_hint: Some("wss://relay.example".into()),
        owner_ts: 10,
        encrypted_token: encrypted,
        owner_sig: String::new(),
        removed: false,
    };
    record.owner_sig = push::sign_owner_proof(native.keys(), &record, false).unwrap();
    let content = serde_json::json!({
        "v": "marmot-push-v1",
        "tokens": [{
            "member_id_hex": record.member_id_hex,
            "leaf_index": record.leaf_index,
            "platform": "fcm",
            "token_fingerprint": record.token_fingerprint,
            "server_pubkey_hex": record.server_pubkey_hex,
            "relay_hint": record.relay_hint,
            "encrypted_token": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &record.encrypted_token),
            "owner_ts": record.owner_ts,
            "owner_sig": record.owner_sig
        }]
    })
    .to_string();
    let message = native.send_app(&group_id, 447, &content).await.unwrap();
    cloud.ingest(message).await.unwrap();
    let wakes = cloud.storage().wakes().unwrap();
    let selected = cloud.select_push_tokens(&group_id).unwrap();
    assert!(
        !selected.is_empty(),
        "leaf={leaf} wakes={} selected={}",
        wakes.len(),
        selected.len()
    );
    assert!(selected.iter().all(|wake| wake.leaf_index == leaf));

    // An ordinary MLS epoch change leaves the recipient's canonical leaf
    // intact. The sender can still use the authenticated capability after
    // reopening its sealed snapshot, without asking the phone for new gossip.
    let before = cloud.epoch(&group_id).unwrap();
    let (commit, _) = cloud.self_update("advance-epoch", &group_id).await.unwrap();
    cloud.confirm("advance-epoch").await.unwrap();
    assert!(cloud.epoch(&group_id).unwrap() > before);
    native.ingest(commit).await.unwrap();
    native.settle(&group_id).await.unwrap();
    let sealing_key = [22u8; 32];
    let sealed = cloud.seal(&sealing_key, "watchdog").unwrap();
    let restarted =
        Session::open(&sealing_key, "watchdog", &cloud.public_key_hex(), &sealed).unwrap();
    assert_eq!(restarted.select_push_tokens(&group_id).unwrap(), selected);
}

#[tokio::test]
async fn a_noncanonical_leaf_is_not_authorized_and_a_second_device_is_not_a_new_account() {
    use marmot_worker_runtime::push::{self, Platform, TokenRecord};
    use nostr::key::{Keys, SecretKey};
    let cloud = Session::generate().unwrap();
    let native = OfficialRecipient::generate().unwrap();
    let sibling = native.second_device().unwrap();
    let mut package = native.fresh_key_package().await.unwrap();
    package.source = Some(KeyPackageSource {
        event_id: MessageId::new(vec![0x46; 32]),
    });
    let mut sibling_package = sibling.fresh_key_package().await.unwrap();
    sibling_package.source = Some(KeyPackageSource {
        event_id: MessageId::new(vec![0x47; 32]),
    });
    cloud
        .configure(
            "watchdog",
            &native.public_key_hex(),
            &["wss://relay.example".into()],
            false,
        )
        .unwrap();
    let (group_id, welcomes) = cloud
        .create_group(
            "create-1",
            "watchdog",
            vec![package, sibling_package],
            vec!["wss://relay.example".into()],
        )
        .await
        .unwrap();
    native.join_welcome(welcomes[0].clone()).await.unwrap();
    sibling.join_welcome(welcomes[1].clone()).await.unwrap();
    let leaf = native.own_leaf(&group_id).unwrap();
    let sibling_leaf = sibling.own_leaf(&group_id).unwrap();
    assert_ne!(leaf, sibling_leaf);
    let members = cloud
        .member_ids(&group_id)
        .unwrap()
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(members.len(), 2);
    assert_eq!(cloud.conversation_membership(&group_id).unwrap(), Some(2));
    let server = Keys::new(SecretKey::from_slice(&[8u8; 32]).unwrap());
    let server_hex = hex::encode(server.public_key().to_bytes());
    let mut records = Vec::new();
    for (index, token) in [(leaf, &b"device-a"[..]), (leaf + 9, &b"device-b"[..])] {
        let encrypted = push::encrypt_token(Platform::Fcm, token, &server_hex).unwrap();
        let mut record = TokenRecord {
            group_id_hex: hex::encode(group_id.as_slice()),
            member_id_hex: native.public_key_hex(),
            leaf_index: index,
            platform: Platform::Fcm,
            token_fingerprint: push::token_fingerprint(Platform::Fcm, token),
            server_pubkey_hex: server_hex.clone(),
            relay_hint: Some("wss://relay.example".into()),
            owner_ts: 11,
            encrypted_token: encrypted,
            owner_sig: String::new(),
            removed: false,
        };
        record.owner_sig = push::sign_owner_proof(native.keys(), &record, false).unwrap();
        records.push(record);
    }
    let content = serde_json::json!({
        "v": "marmot-push-v1",
        "tokens": records.iter().map(|record| serde_json::json!({
            "member_id_hex": record.member_id_hex,
            "leaf_index": record.leaf_index,
            "platform": "fcm",
            "token_fingerprint": record.token_fingerprint,
            "server_pubkey_hex": record.server_pubkey_hex,
            "relay_hint": record.relay_hint,
            "encrypted_token": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &record.encrypted_token),
            "owner_ts": record.owner_ts,
            "owner_sig": record.owner_sig
        })).collect::<Vec<_>>()
    })
    .to_string();
    cloud
        .ingest(native.send_app(&group_id, 447, &content).await.unwrap())
        .await
        .unwrap();
    let selected = cloud.select_push_tokens(&group_id).unwrap();
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].leaf_index, leaf);
    cloud
        .storage()
        .observe_leaf(
            &hex::encode(group_id.as_slice()),
            &native.public_key_hex(),
            leaf + 9,
            cloud.epoch(&group_id).unwrap(),
        )
        .unwrap();
    let second_content = |record: &TokenRecord| {
        serde_json::json!({
        "v": "marmot-push-v1",
        "tokens": [{
            "member_id_hex": record.member_id_hex,
            "leaf_index": record.leaf_index,
            "platform": "fcm",
            "token_fingerprint": record.token_fingerprint,
            "server_pubkey_hex": record.server_pubkey_hex,
            "relay_hint": record.relay_hint,
            "encrypted_token": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &record.encrypted_token),
            "owner_ts": record.owner_ts,
            "owner_sig": record.owner_sig
        }]
    }).to_string()
    };
    let mut second = records[1].clone();
    second.leaf_index = sibling_leaf;
    second.owner_ts = 12;
    second.owner_sig = push::sign_owner_proof(sibling.keys(), &second, false).unwrap();
    cloud
        .ingest(
            sibling
                .send_app(&group_id, 447, &second_content(&second))
                .await
                .unwrap(),
        )
        .await
        .unwrap();
    let selected = cloud.select_push_tokens(&group_id).unwrap();
    assert_eq!(selected.len(), 2);
    assert!(selected.iter().any(|wake| wake.leaf_index == sibling_leaf));
    assert!(selected
        .iter()
        .all(|wake| wake.member_id_hex == native.public_key_hex()));
    assert_eq!(cloud.conversation_membership(&group_id).unwrap(), Some(2));
    cloud
        .storage()
        .retire_leaf(
            &hex::encode(group_id.as_slice()),
            &native.public_key_hex(),
            leaf,
        )
        .unwrap();
    let replay = native
        .send_app(&group_id, 448, &second_content(&records[0]))
        .await
        .unwrap();
    cloud.ingest(replay).await.unwrap();
    let selected = cloud.select_push_tokens(&group_id).unwrap();
    assert!(selected.iter().all(|wake| wake.leaf_index != leaf));
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].leaf_index, sibling_leaf);

    let mut renewed = records[0].clone();
    renewed.owner_ts += 1;
    renewed.owner_sig = push::sign_owner_proof(native.keys(), &renewed, false).unwrap();
    let echoed = sibling
        .send_app(&group_id, 448, &second_content(&renewed))
        .await
        .unwrap();
    cloud.ingest(echoed).await.unwrap();
    assert_eq!(cloud.select_push_tokens(&group_id).unwrap().len(), 1);
    let renewed_by_owner = native
        .send_app(&group_id, 447, &second_content(&renewed))
        .await
        .unwrap();
    cloud.ingest(renewed_by_owner).await.unwrap();
    assert_eq!(cloud.select_push_tokens(&group_id).unwrap().len(), 2);
}

#[tokio::test]
async fn a_persisted_group_is_not_onboarded_until_the_welcome_is_accepted() {
    let key = [12u8; 32];
    let cloud = Session::generate().unwrap();
    let native = OfficialRecipient::generate().unwrap();
    let mut package = native.fresh_key_package().await.unwrap();
    package.source = Some(KeyPackageSource {
        event_id: MessageId::new(vec![0x47; 32]),
    });
    let replacement = native.fresh_key_package().await.unwrap();
    cloud
        .configure(
            "watchdog",
            &native.public_key_hex(),
            &["wss://relay.example".into()],
            false,
        )
        .unwrap();
    let (_group, welcomes) = cloud
        .create_group(
            "onboard-1",
            "watchdog",
            vec![package],
            vec!["wss://relay.example".into()],
        )
        .await
        .unwrap();
    let pending = cloud.onboarding_view().unwrap();
    assert_eq!(pending["groupPersisted"], true);
    assert_eq!(pending["welcomePublicationPending"], true);
    assert_eq!(pending["welcomeAccepted"], false);
    assert_eq!(pending["conversationReady"], false);
    assert_eq!(pending["completion"], "pending");
    let account = cloud.public_key_hex();
    let sealed = cloud.seal(&key, "watchdog").unwrap();
    drop(cloud);
    let cloud = Session::open(&key, "watchdog", &account, &sealed).unwrap();
    let stored = cloud.storage().welcome_publication().unwrap().unwrap();
    assert_eq!(stored.welcomes[0], welcomes[0]);
    assert_eq!(stored.message_phase, "accepted_pending");
    let again = cloud
        .create_group(
            "onboard-2",
            "watchdog",
            vec![replacement],
            vec!["wss://other.example".into()],
        )
        .await
        .expect_err("a new operation must not replace the group");
    assert!(
        again.to_string().contains("conversation already exists"),
        "{again}"
    );
    assert_eq!(
        cloud
            .storage()
            .welcome_publication()
            .unwrap()
            .unwrap()
            .welcomes[0],
        welcomes[0]
    );
    let event_id = marmot_worker_runtime::Session::transport_json(&welcomes[0]).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    cloud
        .note_message_outcome(
            "onboard-1",
            "rejected",
            &event_id,
            "wss://relay.example",
            "attempt-1",
            "relay_rejected",
        )
        .await
        .unwrap();
    assert_eq!(
        cloud
            .storage()
            .welcome_publication()
            .unwrap()
            .unwrap()
            .message_phase,
        "rejected"
    );
    assert_eq!(cloud.onboarding_view().unwrap()["welcomeAccepted"], false);
    cloud
        .note_message_outcome(
            "onboard-1",
            "relay_accepted",
            &event_id,
            "wss://relay.example",
            "attempt-2",
            "",
        )
        .await
        .unwrap();
    let ready = cloud.onboarding_view().unwrap();
    assert_eq!(ready["welcomeAccepted"], true);
    assert_eq!(ready["recipientParticipationObserved"], false);
    assert_eq!(ready["conversationReady"], false);
    let other = Session::generate().unwrap();
    assert!(Session::open(&key, "watchdog", &other.public_key_hex(), &sealed).is_err());
}

#[tokio::test]
async fn an_explicit_group_invites_each_account_and_keeps_the_original_binding() {
    use marmot_worker_runtime::push::{self, Platform, TokenRecord};
    use nostr::key::{Keys, SecretKey};
    let relay = "wss://relay.example".to_owned();
    let cloud = Session::generate().unwrap();
    let first = OfficialRecipient::generate().unwrap();
    let second = OfficialRecipient::generate().unwrap();
    let mut first_package = first.fresh_key_package().await.unwrap();
    first_package.source = Some(KeyPackageSource {
        event_id: MessageId::new(vec![0x61; 32]),
    });
    let mut second_package = second.fresh_key_package().await.unwrap();
    second_package.source = Some(KeyPackageSource {
        event_id: MessageId::new(vec![0x62; 32]),
    });
    cloud
        .configure(
            "watchdog",
            &first.public_key_hex(),
            std::slice::from_ref(&relay),
            false,
        )
        .unwrap();
    let (unbound, welcomes) = cloud
        .create_group(
            "create-unbound",
            "Alerts",
            vec![first_package.clone(), second_package.clone()],
            vec![relay.clone()],
        )
        .await
        .unwrap();
    assert_eq!(welcomes.len(), 2);
    assert!(cloud.conversation_membership(&unbound).unwrap().is_none());
    assert!(cloud
        .note_explicit_members(&[second.public_key_hex()])
        .is_err());

    let grouped = Session::generate().unwrap();
    grouped
        .configure(
            "watchdog",
            &first.public_key_hex(),
            std::slice::from_ref(&relay),
            false,
        )
        .unwrap();
    grouped
        .note_explicit_members(&[second.public_key_hex()])
        .unwrap();
    let (group, welcomes) = grouped
        .create_group(
            "create-group",
            "Alerts",
            vec![first_package, second_package],
            vec![relay],
        )
        .await
        .unwrap();
    assert_eq!(welcomes.len(), 2);
    first.join_welcome(welcomes[0].clone()).await.unwrap();
    second.join_welcome(welcomes[1].clone()).await.unwrap();
    assert!(grouped.conversation_membership(&group).unwrap().unwrap() >= 2);
    assert_eq!(
        grouped.conversation_profile(&group).unwrap().unwrap().mode,
        marmot_worker_runtime::MarmotConversationMode::Group
    );
    let message = grouped
        .send_chat("alert-group", &group, "group alert")
        .await
        .unwrap();
    assert_eq!(
        first.ingest(message.clone()).await.unwrap(),
        vec!["group alert"]
    );
    assert_eq!(second.ingest(message).await.unwrap(), vec!["group alert"]);
    let stored = grouped
        .storage()
        .publication("alert-group")
        .unwrap()
        .unwrap();
    assert_eq!(stored.recipient_hex, first.public_key_hex());
    assert!(grouped
        .note_explicit_members(&["dd".repeat(32)])
        .unwrap_err()
        .to_string()
        .contains("stored operation"));
    assert_eq!(
        grouped.binding().unwrap().extra_recipients,
        vec![second.public_key_hex()]
    );

    let server = Keys::new(SecretKey::from_slice(&[8u8; 32]).unwrap());
    let server_hex = hex::encode(server.public_key().to_bytes());
    let group_hex = hex::encode(group.as_slice());
    for (recipient, token) in [(&first, &b"device-a"[..]), (&second, &b"device-b"[..])] {
        let leaf = recipient.own_leaf(&group).unwrap();
        let encrypted = push::encrypt_token(Platform::Fcm, token, &server_hex).unwrap();
        let mut record = TokenRecord {
            group_id_hex: group_hex.clone(),
            member_id_hex: recipient.public_key_hex(),
            leaf_index: leaf,
            platform: Platform::Fcm,
            token_fingerprint: push::token_fingerprint(Platform::Fcm, token),
            server_pubkey_hex: server_hex.clone(),
            relay_hint: Some("wss://relay.example".into()),
            owner_ts: 11,
            encrypted_token: encrypted,
            owner_sig: String::new(),
            removed: false,
        };
        record.owner_sig = push::sign_owner_proof(recipient.keys(), &record, false).unwrap();
        let content = serde_json::json!({
            "v": "marmot-push-v1",
            "tokens": [{
                "member_id_hex": record.member_id_hex,
                "leaf_index": record.leaf_index,
                "platform": "fcm",
                "token_fingerprint": record.token_fingerprint,
                "server_pubkey_hex": record.server_pubkey_hex,
                "relay_hint": record.relay_hint,
                "encrypted_token": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &record.encrypted_token),
                "owner_ts": record.owner_ts,
                "owner_sig": record.owner_sig
            }]
        })
        .to_string();
        grouped
            .ingest(recipient.send_app(&group, 447, &content).await.unwrap())
            .await
            .unwrap();
    }
    let selected = grouped.select_push_tokens(&group).unwrap();
    assert_eq!(selected.len(), 2);
    assert!(selected
        .iter()
        .any(|wake| wake.member_id_hex == first.public_key_hex()));
    assert!(selected
        .iter()
        .any(|wake| wake.member_id_hex == second.public_key_hex()));
    let evidence = grouped.recipient_notification_evidence(&group).unwrap();
    assert_eq!(evidence.len(), 2);
    assert!(evidence
        .iter()
        .all(|row| row["tokens"] == 1 && row["devices"].as_u64().unwrap() >= 1));
    let retired = first.own_leaf(&group).unwrap();
    grouped
        .storage()
        .retire_leaf(&group_hex, &first.public_key_hex(), retired)
        .unwrap();
    let remaining = grouped.select_push_tokens(&group).unwrap();
    assert!(remaining
        .iter()
        .all(|wake| wake.member_id_hex == second.public_key_hex()));
    assert_eq!(remaining.len(), 1);

    let key = [19u8; 32];
    let sealed = grouped.seal(&key, "watchdog").unwrap();
    let restarted = Session::open(&key, "watchdog", &grouped.public_key_hex(), &sealed).unwrap();
    assert_eq!(
        restarted.binding().unwrap().recipient_hex,
        first.public_key_hex()
    );
    assert_eq!(
        restarted.binding().unwrap().extra_recipients,
        vec![second.public_key_hex()]
    );
    assert_eq!(restarted.select_push_tokens(&group).unwrap(), remaining);
    assert_eq!(
        restarted
            .storage()
            .publication("alert-group")
            .unwrap()
            .unwrap()
            .recipient_hex,
        first.public_key_hex()
    );
}

fn assert_sqlite(storage: &SqliteAccountStorage) {
    let _ = storage;
}

async fn packaged(recipient: &OfficialRecipient, mark: u8) -> cgka_traits::KeyPackage {
    let mut package = recipient.fresh_key_package().await.expect("key package");
    package.source = Some(KeyPackageSource {
        event_id: MessageId::new(vec![mark; 32]),
    });
    package
}

fn sorted(mut ids: Vec<String>) -> Vec<String> {
    ids.sort();
    ids
}

fn did_not_decrypt(result: Result<Vec<String>, String>, secret: &str) {
    match result {
        Ok(chats) => assert!(
            !chats.iter().any(|chat| chat.contains(secret)),
            "unexpected plaintext {chats:?}"
        ),
        Err(_) => {}
    }
}

#[tokio::test]
async fn an_explicit_group_changes_roster_without_widening_old_alerts() {
    let relay = "wss://relay.example".to_string();
    let cloud = Session::generate().unwrap();
    let first = OfficialRecipient::generate().unwrap();
    let second = OfficialRecipient::generate().unwrap();
    let third = OfficialRecipient::generate().unwrap();
    cloud
        .configure(
            "watchdog",
            &first.public_key_hex(),
            std::slice::from_ref(&relay),
            false,
        )
        .unwrap();
    cloud
        .note_explicit_members(&[second.public_key_hex()])
        .unwrap();
    let (group, welcomes) = cloud
        .create_group(
            "create-roster",
            "Alerts",
            vec![packaged(&first, 0x21).await, packaged(&second, 0x22).await],
            vec![relay.clone()],
        )
        .await
        .unwrap();
    assert_eq!(welcomes.len(), 2);
    first.join_welcome(welcomes[0].clone()).await.unwrap();
    second.join_welcome(welcomes[1].clone()).await.unwrap();
    let old = cloud
        .send_chat("alert-old", &group, "old roster")
        .await
        .unwrap();
    let stored = cloud.storage().publication("alert-old").unwrap().unwrap();
    assert_eq!(
        sorted(stored.authorized_recipients.clone()),
        sorted(vec![first.public_key_hex(), second.public_key_hex()])
    );
    assert_ne!(
        stored.authorized_recipients,
        vec![stored.recipient_hex.clone()]
    );
    assert!(stored.membership_generation >= 1);
    assert!(stored.device_authorization.len() >= 2);
    assert_eq!(
        first.ingest(old.clone()).await.unwrap(),
        vec!["old roster".to_string()]
    );
    assert_eq!(
        second.ingest(old.clone()).await.unwrap(),
        vec!["old roster".to_string()]
    );
    did_not_decrypt(third.ingest(old.clone()).await, "old roster");

    cloud
        .intend_chat("alert-held", &group, "not encrypted")
        .unwrap();
    let (target, welcomes) = cloud
        .prepare_roster_transition(
            "roster-1",
            "Alerts",
            &[first.public_key_hex(), third.public_key_hex()],
            vec![packaged(&first, 0x31).await, packaged(&third, 0x33).await],
            vec![relay],
        )
        .await
        .unwrap();
    assert_ne!(target, group);
    assert_eq!(
        cloud.binding().unwrap().group_id_hex.unwrap(),
        hex::encode(group.as_slice())
    );
    assert_eq!(
        cloud.binding().unwrap().extra_recipients,
        vec![second.public_key_hex()]
    );
    assert!(cloud
        .send_chat("alert-held", &group, "not encrypted")
        .await
        .unwrap_err()
        .to_string()
        .contains("withheld"));
    assert!(cloud.storage().publication("alert-held").unwrap().is_none());
    did_not_decrypt(third.ingest(old.clone()).await, "old roster");
    assert!(cloud
        .send_chat("alert-during", &group, "still old")
        .await
        .unwrap_err()
        .to_string()
        .contains("pending"));

    assert_eq!(welcomes.len(), 2);
    first.join_welcome(welcomes[0].clone()).await.unwrap();
    third.join_welcome(welcomes[1].clone()).await.unwrap();
    let proof = cloud
        .send_roster_test("roster-1", "roster qualification")
        .await
        .unwrap();
    assert_eq!(
        third.ingest(proof.clone()).await.unwrap(),
        vec!["roster qualification".to_string()]
    );
    did_not_decrypt(second.ingest(proof).await, "roster qualification");
    cloud.commit_roster_transition("roster-1").unwrap();
    let binding = cloud.binding().unwrap();
    assert_eq!(binding.membership_generation, 2);
    assert_eq!(
        binding.group_id_hex.as_deref(),
        Some(hex::encode(target.as_slice()).as_str())
    );
    assert_eq!(
        sorted(
            std::iter::once(binding.recipient_hex.clone())
                .chain(binding.extra_recipients)
                .collect()
        ),
        sorted(vec![first.public_key_hex(), third.public_key_hex()])
    );
    assert!(second.project_chat(&group).is_ok());
    did_not_decrypt(third.ingest(old.clone()).await, "old roster");
    let renewed = cloud
        .send_chat("alert-new", &target, "new roster")
        .await
        .unwrap();
    assert_eq!(
        third.ingest(renewed.clone()).await.unwrap(),
        vec!["new roster".to_string()]
    );
    did_not_decrypt(second.ingest(renewed).await, "new roster");
    assert!(cloud
        .send_chat("alert-removed", &group, "after removal")
        .await
        .unwrap_err()
        .to_string()
        .contains("removed"));
    let kept = cloud.storage().publication("alert-old").unwrap().unwrap();
    assert_eq!(kept.group_id, group);
    assert_eq!(kept.authorized_recipients, stored.authorized_recipients);
    assert_eq!(kept.message, old);

    let key = [23u8; 32];
    let sealed = cloud.seal(&key, "watchdog").unwrap();
    let restarted = Session::open(&key, "watchdog", &cloud.public_key_hex(), &sealed).unwrap();
    assert_eq!(restarted.binding().unwrap().membership_generation, 2);
    assert_eq!(
        restarted
            .send_chat("alert-old", &group, "old roster")
            .await
            .unwrap(),
        old
    );
    assert!(restarted
        .send_chat("alert-held", &group, "not encrypted")
        .await
        .unwrap_err()
        .to_string()
        .contains("withheld"));
}

#[tokio::test]
async fn a_direct_conversation_refuses_a_roster_transition() {
    let cloud = Session::generate().unwrap();
    let first = OfficialRecipient::generate().unwrap();
    let second = OfficialRecipient::generate().unwrap();
    let relay = "wss://relay.example".to_string();
    cloud
        .configure(
            "watchdog",
            &first.public_key_hex(),
            std::slice::from_ref(&relay),
            false,
        )
        .unwrap();
    cloud
        .create_group(
            "create-direct",
            "",
            vec![packaged(&first, 0x41).await],
            vec![relay.clone()],
        )
        .await
        .unwrap();
    let error = cloud
        .prepare_roster_transition(
            "roster-direct",
            "",
            &[first.public_key_hex(), second.public_key_hex()],
            vec![packaged(&first, 0x42).await, packaged(&second, 0x43).await],
            vec![relay],
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("direct_conversation_roster_fixed"),
        "{error}"
    );
}

#[tokio::test]
async fn retained_image_scope_reopens_two_real_groups_and_only_loads_selected_images() {
    use cgka_traits::{
        GroupEvent,
        message::{MessageRecord, MessageState},
    };
    let welcome_source = |group: &GroupId, id| MessageRecord {
        id: MessageId::new(vec![id; 32]),
        group_id: group.clone(),
        epoch: EpochId(0),
        state: MessageState::Processed,
        payload: vec![id],
        deferred_peel: None,
    };
    let join_output = |row: &MessageRecord| GroupEvent::GroupJoined {
        group_id: row.group_id.clone(),
        via_welcome: row.id.clone(),
        welcomer: None,
        explicitly_confirmed: false,
        forwarded: Default::default(),
    };

    let owner = Session::generate().unwrap();
    let peer = OfficialRecipient::generate().unwrap();
    let peer_hex = peer.public_key_hex();
    let relays = vec!["wss://relay.example".to_owned()];
    owner
        .configure("image-fixture", &peer_hex, &relays, false)
        .unwrap();
    let mut groups = Vec::new();
    for index in 0..2 {
        let mut package = peer.fresh_key_package().await.unwrap();
        package.source = Some(cgka_traits::KeyPackageSource {
            event_id: cgka_traits::MessageId::new(vec![index; 32]),
        });
        let source = groups
            .first()
            .map(|group: &GroupId| hex::encode(group.as_slice()));
        let migration = source
            .as_deref()
            .map(|source| ("fixture-second-group", source));
        let (group, mut offer) = owner
            .create_conversation(
                &format!("welcome-{index}"),
                "fixture",
                vec![package],
                relays.clone(),
                migration,
            )
            .await
            .unwrap();
        assert_eq!(
            peer.join_welcome(offer.pop().unwrap()).await.unwrap(),
            group
        );
        let chat = peer.send_chat(&group, "message before image import").await.unwrap();
        assert_eq!(owner.ingest(chat).await.unwrap(), ["message before image import"]);
        let store = owner.storage();
        store
            .put_message(&welcome_source(&group, 90 + index))
            .unwrap();
        peer.storage()
            .put_message(&welcome_source(&group, 90 + index))
            .unwrap();
        peer.storage()
            .create_group_snapshot(&group, "native-full")
            .unwrap();
        store.create_group_snapshot(&group, "full").unwrap();
        store.create_group_state_snapshot(&group, "state").unwrap();
        store
            .create_group_state_checkpoint(
                &group,
                &GroupStateCheckpointRef {
                    id: "named-checkpoint".into(),
                    resulting_epoch: EpochId(owner.epoch(&group).unwrap()),
                },
            )
            .unwrap();
        groups.push(group);
    }

    let source_journal = owner.storage().publications().unwrap();
    let account = owner.public_key_hex();
    let master = [87; 32];
    let binding = SealBinding {
        project_id: "image-fixture",
        account_hex: &account,
    };
    let cipher = RecordCipher::new(&master, binding).unwrap();
    let sealed = owner
        .seal_protocol_state(&master, binding.project_id)
        .unwrap();
    let (base, records) = Session::split_retained_image_source(&master, binding, &sealed).unwrap();
    for group in &groups {
        for name in ["full", "state", "named-checkpoint"] {
            assert!(
                records
                    .iter()
                    .any(|record| record.entry.id.group == *group && record.entry.id.name == name)
            );
        }
    }
    let mut encoded = std::collections::HashMap::new();
    for image in &records {
        let bytes = image.seal(&cipher, 1, 7).unwrap();
        encoded.insert(image.entry.id.clone(), bytes);
    }
    let directory = |group: &GroupId| RetainedImageDirectory {
        group: group.clone(),
        entries: records
            .iter()
            .filter(|row| &row.entry.id.group == group)
            .map(|row| RetainedImageMember {
                entry: row.entry.clone(),
                pointer: RecordCommitment::from_sealed(7, &encoded[&row.entry.id]),
                messages: None,
            })
            .collect(),
    };
    let authority = RetainedImageAuthority::new(&cipher, 1, 7);
    let next_authority = RetainedImageAuthority::new(&cipher, 1, 8);
    let open_directory = |directory: RetainedImageDirectory, revision, view| {
        let bytes = directory.seal(&cipher, 1, revision).unwrap();
        let pointer = RecordCommitment::from_sealed(revision, &bytes);
        RetainedImageDirectory::open(view, &directory.group, &pointer, &bytes).unwrap()
    };
    let base_plain = serde_json::to_vec(&base).unwrap().len();
    let base = base.seal(&cipher, 1, 7).unwrap();
    let base_pointer = RecordCommitment::from_sealed(7, &base);
    let reopen_base = || RetainedImageBase::open(authority, &base_pointer, &base).unwrap();

    let selected = &groups[0];
    let other = &groups[1];
    let complete = directory(selected).seal(&cipher, 1, 7).unwrap();
    let pointer = RecordCommitment::from_sealed(7, &complete);
    let mut omitted = directory(selected);
    omitted.entries.pop().unwrap();
    let partial = omitted.seal(&cipher, 1, 7).unwrap();
    assert!(RetainedImageDirectory::open(authority, selected, &pointer, &partial).is_err());
    assert!(RetainedImageDirectory::open(authority, other, &pointer, &complete).is_err());
    let foreign_binding = SealBinding {
        project_id: binding.project_id,
        account_hex: &peer_hex,
    };
    let foreign_cipher = RecordCipher::new(&master, foreign_binding).unwrap();
    let foreign_bytes = directory(selected).seal(&foreign_cipher, 1, 7).unwrap();
    let foreign_pointer = RecordCommitment::from_sealed(7, &foreign_bytes);
    let foreign_directory = RetainedImageDirectory::open(
        RetainedImageAuthority::new(&foreign_cipher, 1, 7),
        selected,
        &foreign_pointer,
        &foreign_bytes,
    )
    .unwrap();
    assert!(
        Session::open_retained_image_view(
            &account,
            authority,
            reopen_base(),
            vec![foreign_directory],
            Vec::new(),
            Vec::new(),
        )
        .is_err()
    );
    assert!(Session::open_retained_image_view(
        &account, next_authority, reopen_base(),
        vec![open_directory(directory(selected), 7, next_authority)],
        Vec::new(), Vec::new(),
    ).is_err());
    let older_proof = open_directory(directory(selected), 7, authority);
    assert!(Session::open_retained_image_view(
        &account, next_authority, RetainedImageBase::open(next_authority, &base_pointer, &base).unwrap(),
        vec![older_proof], Vec::new(), Vec::new(),
    ).is_err());
    let missing = Session::open_retained_image_view(
        &account,
        authority,
        reopen_base(),
        vec![open_directory(directory(selected), 7, authority)],
        Vec::new(),
        Vec::new(),
    )
    .unwrap();
    let processed = [MessageState::Processed];
    let all = missing.storage().list_messages_in_states(selected, &processed, EpochId(0)).unwrap();
    let remaining = missing.storage().list_openmls_messages_in_states(
        selected, &processed, EpochId(0),
        cgka_traits::storage::OpenMlsContentFilter::WithoutProcessedApplications,
    ).unwrap();
    // The classified application can be skipped. The undecodable historical
    // row must still reach the engine for canonical interpretation.
    assert_eq!(all.len(), 2);
    assert_eq!(remaining, [welcome_source(selected, 90)]);
    let names = |session: &Session, group: &GroupId| {
        session
            .storage()
            .list_group_snapshots(group)
            .unwrap()
            .into_iter()
            .filter(|name| matches!(name.as_str(), "full" | "state"))
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&missing, selected), ["full", "state"]);
    assert!(
        missing
            .storage()
            .list_group_state_checkpoints(selected)
            .unwrap()
            .iter()
            .any(|entry| entry.id == "named-checkpoint")
    );
    assert!(matches!(
        missing
            .storage()
            .rollback_group_to_snapshot(selected, "absent"),
        Err(StorageError::SnapshotMissing(_))
    ));
    assert!(
        missing
            .storage()
            .retained_image_commit()
            .unwrap()
            .edits
            .is_empty()
    );
    let caught: Result<(), StorageError> = missing.storage().with_transaction(|store| {
        let _caught = store
            .rollback_group_to_snapshot(selected, "full")
            .unwrap_err();
        Ok(())
    });
    caught.unwrap();
    assert!(missing.storage().retained_image_commit().is_err());

    let foreign = directory(other).entries.pop().unwrap();
    let foreign_body =
        RetainedImageRecord::open(authority, &foreign, &encoded[&foreign.entry.id]).unwrap();
    assert!(
        Session::open_retained_image_view(
            &account,
            authority,
            reopen_base(),
            vec![open_directory(directory(selected), 7, authority)],
            vec![foreign_body],
            Vec::new(),
        )
        .is_err()
    );
    let unchecked_scope = Session::open_retained_image_view(
        &account,
        authority,
        reopen_base(),
        vec![open_directory(directory(selected), 7, authority)],
        Vec::new(),
        Vec::new(),
    )
    .unwrap();
    assert!(
        unchecked_scope
            .storage()
            .list_group_snapshots(other)
            .is_err()
    );
    assert!(unchecked_scope.storage().retained_image_commit().is_err());

    let selected_records = directory(selected)
        .entries
        .into_iter()
        .map(|member| {
            let bytes = &encoded[&member.entry.id];
            let same_scope = records
                .iter()
                .find(|row| row.entry.id == member.entry.id)
                .unwrap()
                .seal(&cipher, 1, 7)
                .unwrap();
            assert!(RetainedImageRecord::open(authority, &member, &same_scope).is_err());
            if let Some(wrong_group) = directory(other)
                .entries
                .into_iter()
                .find(|other| other.entry.id.name == member.entry.id.name)
            {
                assert!(RetainedImageRecord::open(authority, &wrong_group, bytes).is_err());
            }
            let mut stale = member.clone();
            stale.pointer.revision += 1;
            assert!(RetainedImageRecord::open(authority, &stale, bytes).is_err());
            RetainedImageRecord::open(authority, &member, bytes).unwrap()
        })
        .collect();
    let view = Session::open_retained_image_view(
        &account,
        authority,
        reopen_base(),
        vec![
            open_directory(directory(selected), 7, authority),
            open_directory(directory(other), 7, authority),
        ],
        selected_records,
        source_journal.clone(),
    )
    .unwrap();
    let store = view.storage();
    let failed: Result<(), StorageError> = store.with_transaction(|store| {
        store.release_group_snapshot(selected, "state")?;
        assert_eq!(names(&view, selected), ["full"]);
        Err(StorageError::Backend("fixture abort".into()))
    });
    assert!(failed.is_err());
    assert_eq!(names(&view, selected), ["full", "state"]);
    // A real authenticated message changes the receive ratchet and leaves a
    // canonical message record. State-only restore preserves that record.
    let old_messages = store.list_messages(selected, EpochId(0)).unwrap();
    let inbound = peer
        .send_chat(selected, "state-only restore keeps history")
        .await
        .unwrap();
    assert_eq!(
        view.ingest(inbound).await.unwrap(),
        ["state-only restore keeps history"]
    );
    let after_input = store.list_messages(selected, EpochId(0)).unwrap();
    assert!(after_input.len() > old_messages.len());
    let ids = |messages: &[cgka_traits::message::MessageRecord]| {
        messages
            .iter()
            .map(|message| message.id.clone())
            .collect::<Vec<_>>()
    };
    store
        .rollback_group_state_keeping_live_records(selected, "state")
        .unwrap();
    assert_eq!(
        ids(&store.list_messages(selected, EpochId(0)).unwrap()),
        ids(&after_input)
    );
    store
        .restore_group_state_checkpoint(selected, "named-checkpoint")
        .unwrap();
    assert_eq!(
        ids(&store.list_messages(selected, EpochId(0)).unwrap()),
        ids(&after_input)
    );
    let keep = welcome_source(selected, 90);
    let unrelated = welcome_source(other, 91);
    let discard = welcome_source(selected, 92);
    for backend in [
        store as &dyn MessageStorage,
        peer.storage() as &dyn MessageStorage,
    ] {
        backend.put_message(&discard).unwrap();
        for row in [&keep, &unrelated, &discard] {
            backend
                .put_pending_application_event(&join_output(row))
                .unwrap();
        }
    }
    store.rollback_group_to_snapshot(selected, "full").unwrap();
    assert_eq!(
        ids(&store.list_messages(selected, EpochId(0)).unwrap()),
        ids(&old_messages)
    );
    peer.storage()
        .rollback_group_to_snapshot(selected, "native-full")
        .unwrap();
    let pending = |backend: &dyn MessageStorage| {
        backend
            .list_pending_application_events()
            .unwrap()
            .into_iter()
            .filter_map(|event| match event {
                GroupEvent::GroupJoined { via_welcome, .. } => Some(via_welcome),
                _ => None,
            })
            .filter(|id| id == &keep.id || id == &unrelated.id || id == &discard.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(pending(store), vec![keep.id.clone(), unrelated.id.clone()]);
    assert_eq!(pending(store), pending(peer.storage()));
    assert!(
        view.seal_protocol_state(&master, binding.project_id)
            .is_err()
    );
    assert!(store.retained_image_commit().unwrap().edits.is_empty());

    let event = view
        .send_chat("after-image-restore", selected, "restored peer exchange")
        .await
        .unwrap();
    assert!(store.retained_image_commit().unwrap().edits.is_empty());
    store.release_group_snapshot(selected, "state").unwrap();
    store
        .create_group_state_snapshot(selected, "new-image")
        .unwrap();
    let mut commit = store.retained_image_commit().unwrap();
    assert_eq!(commit.edits.len(), 2);
    let mut selected_directory = directory(selected);
    let mut wrote = false;
    let mut deleted = false;
    for edit in commit.edits {
        match edit {
            RetainedImageEdit::Delete(id) => {
                assert_eq!(id.kind, RetainedImageKind::Snapshot);
                assert_eq!(id.name, "state");
                assert_eq!(&id.group, selected);
                selected_directory
                    .entries
                    .retain(|entry| entry.entry.id != id);
                deleted = true;
            }
            RetainedImageEdit::Put(image) => {
                assert_eq!(image.entry.id.name, "new-image");
                assert_eq!(&image.entry.id.group, selected);
                let bytes = image.seal(&cipher, 1, 8).unwrap();
                selected_directory.entries.push(RetainedImageMember {
                    entry: image.entry.clone(),
                    pointer: RecordCommitment::from_sealed(8, &bytes),
                    messages: None,
                });
                wrote = true;
            }
        }
    }
    assert!(wrote && deleted);
    assert_eq!(commit.publications.edited.len(), 1);
    let mut journal = source_journal
        .into_iter()
        .map(|row| (row.alert_id.clone(), row))
        .collect::<std::collections::HashMap<_, _>>();
    journal.extend(std::mem::take(&mut commit.publications.edited));
    let journal = commit
        .publications
        .order
        .iter()
        .map(|id| journal.remove(id).unwrap())
        .collect();
    let updated_base = commit.base.seal(&cipher, 1, 8).unwrap();
    let updated_pointer = RecordCommitment::from_sealed(8, &updated_base);
    assert!(RetainedImageBase::open(next_authority, &updated_pointer, &base).is_err());
    let reopened = Session::open_retained_image_view(
        &account,
        next_authority,
        RetainedImageBase::open(next_authority, &updated_pointer, &updated_base).unwrap(),
        vec![
            open_directory(selected_directory, 8, next_authority),
            open_directory(directory(other), 7, next_authority),
        ],
        Vec::new(),
        journal,
    )
    .unwrap();
    let retry = reopened
        .send_chat("after-image-restore", selected, "restored peer exchange")
        .await
        .unwrap();
    assert_eq!(retry, event);
    assert_eq!(
        peer.ingest(retry).await.unwrap(),
        ["restored peer exchange"]
    );
    assert!(
        reopened
            .storage()
            .list_group_snapshots(selected)
            .unwrap()
            .iter()
            .any(|name| name == "new-image")
    );
    assert_eq!(names(&reopened, selected), ["full"]);
    assert_eq!(names(&reopened, other), ["full", "state"]);
    println!(
        "retained images: groups={} records={} legacy_sealed_bytes={} sealed_image_bytes={} scoped_base_json_bytes={} directory_json_bytes={} explicit_bodies={} ordinary_image_writes=0",
        groups.len(),
        records.len(),
        sealed.len(),
        encoded.values().map(Vec::len).sum::<usize>(),
        base_plain,
        serde_json::to_vec(&directory(selected)).unwrap().len(),
        directory(selected).entries.len()
    );
    let next = reopened
        .send_chat("after-image-reopen", selected, "latest peer exchange")
        .await
        .unwrap();
    assert_eq!(peer.ingest(next).await.unwrap(), ["latest peer exchange"]);
    assert!(
        reopened
            .storage()
            .retained_image_commit()
            .unwrap()
            .edits
            .is_empty()
    );
}
