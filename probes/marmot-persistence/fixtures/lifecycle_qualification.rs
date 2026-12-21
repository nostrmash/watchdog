use super::*;

use cgka_traits::app_components::{encode_nostr_routing_v1, AppComponentData, NostrRoutingV1};
use cgka_traits::{CreateGroupRequest, KeyPackageSource};
use marmot_worker_runtime::Session;

const PROJECT: &str = "lifecycle-fixture";
const KEY: [u8; 32] = [41; 32];
const RELAY: &str = "wss://relay.example";

async fn package(peer: &OfficialRecipient, index: u8) -> KeyPackage {
    let mut package = peer.fresh_key_package().await.expect("native KeyPackage");
    package.source = Some(KeyPackageSource {
        event_id: MessageId::new(vec![index; 32]),
    });
    package
}

fn reopen(session: Session) -> Session {
    let account = session.public_key_hex();
    let sealed = session.seal(&KEY, PROJECT).expect("seal fixture");
    drop(session);
    Session::open(&KEY, PROJECT, &account, &sealed).expect("reopen fixture")
}

#[tokio::test]
async fn lossless_single_welcome_representation_preserves_native_join_after_restart() {
    let source = Session::generate().unwrap();
    let peer = OfficialRecipient::generate().unwrap();
    source
        .configure(PROJECT, &peer.public_key_hex(), &[RELAY.into()], false)
        .unwrap();
    let (group, original) = source
        .create_group(
            "founding",
            "single Welcome",
            vec![package(&peer, 1).await],
            vec![RELAY.into()],
        )
        .await
        .unwrap();
    let public = source.public_key_hex();
    let saved = source.seal(&KEY, PROJECT).unwrap();
    let baseline = Session::open(&KEY, PROJECT, &public, &saved).unwrap();
    let compact = Session::open(&KEY, PROJECT, &public, &saved).unwrap();
    let mut row = compact.storage().publication("founding").unwrap().unwrap();
    assert_eq!(row.welcomes.as_slice(), std::slice::from_ref(&row.message));
    row.welcomes.clear();
    compact.storage().put_publication(row).unwrap();
    let compact = reopen(compact);
    let retrieve = |session: Session| async move {
        session
            .create_group("founding", "single Welcome", Vec::new(), vec![RELAY.into()])
            .await
            .unwrap()
            .1
    };
    let expected = retrieve(baseline).await;
    let actual = retrieve(compact).await;
    assert_eq!(actual, expected);
    assert_eq!(actual, original);
    assert_eq!(peer.join_welcome(actual[0].clone()).await.unwrap(), group);
    let text = "same native conversation after representation change";
    let encrypted = source.send_chat("post-join", &group, text).await.unwrap();
    assert_eq!(peer.ingest(encrypted).await.unwrap(), vec![text]);
}

#[tokio::test]
async fn native_welcome_row_is_not_replaceable_by_a_missing_row() {
    let native = OfficialRecipient::generate().unwrap();
    let peer = OfficialRecipient::generate().unwrap();
    let mut engine = native.engine().unwrap();
    let route = NostrRoutingV1::new([24; 32], vec![RELAY.into()]).unwrap();
    let (_, created) = engine
        .create_group(CreateGroupRequest {
            name: "native Welcome retention".into(),
            description: String::new(),
            members: vec![package(&peer, 24).await],
            required_features: vec![],
            app_components: vec![AppComponentData {
                component_id: NOSTR_ROUTING_COMPONENT_ID,
                data: encode_nostr_routing_v1(&route).unwrap(),
            }],
            initial_admins: vec![],
        })
        .await
        .unwrap();
    let SendResult::FoundingGroupCreated { welcomes } = created else {
        panic!("current profile should create an immediately canonical founding group")
    };
    let id = &welcomes[0].id;
    let saved = native.storage().get_message(id).unwrap();
    assert_eq!(saved.state, cgka_traits::MessageState::Sent);
    let before = native
        .engine()
        .unwrap()
        .outbound_welcome_audit_facts(id)
        .unwrap();
    assert!(before.is_some());
    // This is a throwaway native database. Compare the loss of audit and delivery facts.
    native.storage().delete_message(id).unwrap();
    assert!(native
        .engine()
        .unwrap()
        .outbound_welcome_audit_facts(id)
        .unwrap()
        .is_none());
    assert!(native
        .engine()
        .unwrap()
        .stored_message_state(id)
        .unwrap()
        .is_none());
    native.storage().put_message(&saved).unwrap();
    let reader = native.engine().unwrap();
    reader.mark_sent_welcome_delivered(id).unwrap();
    let delivered = native.storage().get_message(id).unwrap();
    assert_eq!(delivered.state, cgka_traits::MessageState::Processed);
    let at = cgka_traits::Timestamp(unix_now());
    let delivered_status = reader.stored_outbound_welcome_status(id, at).unwrap();
    native.storage().delete_message(id).unwrap();
    assert_ne!(
        reader.stored_outbound_welcome_status(id, at).unwrap(),
        delivered_status
    );
    native.storage().put_message(&delivered).unwrap();
    assert!(native
        .engine()
        .unwrap()
        .outbound_welcome_audit_facts(id)
        .unwrap()
        .is_some());
    assert_eq!(
        peer.join_welcome(welcomes[0].clone()).await.unwrap(),
        saved.group_id
    );
}

#[tokio::test]
async fn mixed_traffic_over_2048_exchanges_with_native_peers() {
    for pair in 0..4 {
        let mut sender = Session::generate().unwrap();
        let peer = OfficialRecipient::generate().unwrap();
        sender
            .configure(PROJECT, &peer.public_key_hex(), &[RELAY.into()], false)
            .unwrap();
        let (group, welcomes) = sender
            .create_group(
                "initial",
                "sustained fixture",
                vec![package(&peer, pair + 1).await],
                vec![RELAY.into()],
            )
            .await
            .unwrap();
        assert_eq!(peer.join_welcome(welcomes[0].clone()).await.unwrap(), group);

        for epoch in 0..4 {
            for exchange in 0..64 {
                let id = format!("chat-{epoch}-{exchange}");
                let text = format!("fixture {pair} {epoch} {exchange}");
                let sent = sender.send_chat(&id, &group, &text).await.unwrap();
                assert_eq!(peer.ingest(sent.clone()).await.unwrap(), vec![text.clone()]);
                sender.note_publication(&id, true).await.unwrap();
                sender.note_push(&id, "not_required", None).unwrap();

                if exchange % 16 == 0 {
                    sender = reopen(sender);
                    assert_eq!(sender.send_chat(&id, &group, &text).await.unwrap(), sent);
                }
                // The native peer prepares two messages without a receiver. Deliver
                // the later one first, within the pinned sender-ratchet window.
                if exchange % 2 == 0 {
                    let first = peer.send_chat(&group, "queued first").await.unwrap();
                    let second = peer.send_chat(&group, "queued second").await.unwrap();
                    assert_eq!(sender.ingest(second).await.unwrap(), vec!["queued second"]);
                    assert_eq!(
                        sender.ingest(first.clone()).await.unwrap(),
                        vec!["queued first"]
                    );
                    assert!(sender.ingest(first).await.unwrap().is_empty());
                }
            }

            // Hold one event on the previous epoch while both peers advance.
            let late = peer
                .send_chat(&group, "delayed across one update")
                .await
                .unwrap();
            let id = format!("update-{epoch}");
            let (commit, _) = sender.self_update(&id, &group).await.unwrap();
            sender = reopen(sender);
            assert_eq!(sender.self_update(&id, &group).await.unwrap().0, commit);
            sender.confirm(&id).await.unwrap();
            peer.ingest(commit).await.unwrap();
            peer.settle(&group).await.unwrap();
            assert_eq!(sender.epoch(&group).unwrap(), peer.epoch(&group).unwrap());
            assert_eq!(
                sender.ingest(late).await.unwrap(),
                vec!["delayed across one update"]
            );
        }
    }
}

#[tokio::test]
async fn delayed_native_transport_stops_at_the_pinned_past_epoch_boundary() {
    let mut sender = Session::generate().unwrap();
    let peer = OfficialRecipient::generate().unwrap();
    sender
        .configure(PROJECT, &peer.public_key_hex(), &[RELAY.into()], false)
        .unwrap();
    let (group, welcomes) = sender
        .create_group(
            "initial",
            "epoch boundary",
            vec![package(&peer, 40).await],
            vec![RELAY.into()],
        )
        .await
        .unwrap();
    peer.join_welcome(welcomes[0].clone()).await.unwrap();
    let last_eligible = peer.send_chat(&group, "fifth past epoch").await.unwrap();
    let outside = peer.send_chat(&group, "sixth past epoch").await.unwrap();

    let window = cgka_engine::DEFAULT_MAX_PAST_EPOCHS;
    for offset in 1..=window + 1 {
        let operation = format!("epoch-boundary-{offset}");
        let (commit, _) = sender.self_update(&operation, &group).await.unwrap();
        sender.confirm(&operation).await.unwrap();
        peer.ingest(commit).await.unwrap();
        peer.settle(&group).await.unwrap();
        sender = reopen(sender);
        if offset == window {
            assert_eq!(
                sender.ingest(last_eligible.clone()).await.unwrap(),
                vec!["fifth past epoch"]
            );
        }
    }

    let results = sender.ingest(outside).await;
    assert!(!results.is_ok_and(|messages| !messages.is_empty()));
    let current = peer
        .send_chat(&group, "current epoch remains live")
        .await
        .unwrap();
    assert_eq!(
        sender.ingest(current).await.unwrap(),
        vec!["current epoch remains live"]
    );
}

#[tokio::test]
async fn arrival_listing_matches_native_across_rollback_update_restart_and_release() {
    use cgka_traits::storage::StorageProvider;
    use cgka_traits::{EpochId, MessageRecord, MessageState, StorageError, StorageResult};

    fn exercise<S: StorageProvider>(store: &S, group: &GroupId) -> Vec<MessageId> {
        let row = |id, epoch| MessageRecord {
            id: MessageId::new(vec![id; 32]),
            group_id: group.clone(),
            epoch: EpochId(epoch),
            state: MessageState::Retryable,
            payload: vec![id],
            deferred_peel: None,
        };
        let (first, second, aborted, redelivery) = (row(92, 3), row(91, 1), row(93, 2), row(90, 1));
        let states = [MessageState::Retryable, MessageState::Processed];
        let ids = |store: &S| {
            let mut ids = Vec::new();
            store
                .visit_messages_in_states(group, &states, EpochId(0), &mut |row| {
                    ids.push(row.id);
                    true
                })
                .unwrap();
            ids.into_iter()
                .filter(|id| {
                    id.as_slice()[0] >= 90
                        && id.as_slice()[0] <= 93
                        && id.as_slice().iter().all(|byte| *byte == id.as_slice()[0])
                })
                .collect::<Vec<_>>()
        };
        store
            .with_transaction(|store| -> StorageResult<()> {
                store.put_message(&first)?;
                let discard: StorageResult<()> =
                    store.with_group_savepoint(group, "arrival", |store| {
                        store.put_message(&aborted)?;
                        Err(StorageError::Backend("fixture rollback".into()))
                    });
                assert!(discard.is_err());
                store.put_message(&second)?;
                store.update_message_state(&first.id, MessageState::Processed)?;
                Ok(())
            })
            .unwrap();
        assert_eq!(ids(store), [first.id.clone(), second.id.clone()]);
        store.put_message(&redelivery).unwrap();
        store
            .release_message_for_replay_without_stall_evidence(&second)
            .unwrap();
        assert!(store.get_message(&second.id).is_err());
        assert_eq!(ids(store), [first.id.clone(), redelivery.id.clone()]);
        store.put_message(&second).unwrap();
        let expected = vec![first.id, redelivery.id, second.id];
        assert_eq!(ids(store), expected);
        assert_eq!(
            store
                .list_messages_in_states(group, &states, EpochId(0))
                .unwrap()
                .into_iter()
                .map(|row| row.id)
                .filter(|id| expected.contains(id))
                .collect::<Vec<_>>(),
            expected
        );
        expected
    }

    let sender = Session::generate().unwrap();
    let peer = OfficialRecipient::generate().unwrap();
    sender
        .configure(PROJECT, &peer.public_key_hex(), &[RELAY.into()], false)
        .unwrap();
    let (group, welcome) = sender
        .create_group(
            "arrival-welcome",
            "arrival ordering",
            vec![package(&peer, 25).await],
            vec![RELAY.into()],
        )
        .await
        .unwrap();
    assert_eq!(peer.join_welcome(welcome[0].clone()).await.unwrap(), group);
    let reference = exercise(peer.storage(), &group);
    assert_eq!(exercise(sender.storage(), &group), reference);
    let sender = reopen(sender);
    assert_eq!(
        sender
            .storage()
            .list_messages(&group, EpochId(0))
            .unwrap()
            .into_iter()
            .map(|row| row.id)
            .filter(|id| reference.contains(id))
            .collect::<Vec<_>>(),
        reference
    );
}
