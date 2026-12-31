// Appended to the pinned publish_lifecycle fixture only in a scratch archive.
fn phase3_replay_reference(
    storage: SqliteAccountStorage,
    fault: ConfirmationFault,
) -> cgka_engine::Engine<FaultStorage> {
    EngineBuilder::new(FaultStorage {
        inner: storage,
        message_rows: Arc::default(),
        fault: ProcessedFault::default(),
        lifecycle_fault: ProcessedFault::default(),
        disband_request_fault: ProcessedFault::default(),
        queued_intent_list_fault: ProcessedFault::default(),
        confirmation_fault: fault,
    })
    .legacy_compatibility_profile()
    .identity(pad32(b"paged-replay-alice"))
    .account_identity_proof_signer(proof_signer(b"paged-replay-alice"))
    .feature_registry(registry_with_reactions())
    .peeler(Box::new(MockPeeler))
    .build()
    .unwrap()
}

#[tokio::test]
async fn phase3_canonical_buffered_replay_pages_resume_after_native_reopen() {
    use cgka_traits::engine::GroupEvent;
    use cgka_traits::storage::{BufferedReplayProgress, BufferedReplayWindow};

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("buffered-replay.db");
    let key = storage_sqlite::SqlCipherKey::raw([41; 32]);
    let open = || SqliteAccountStorage::open_encrypted(&path, &key).unwrap();
    let fault = ConfirmationFault::default();
    let build_alice = |storage| phase3_replay_reference(storage, fault.clone());
    let storage = open();
    let mut alice = build_alice(storage.clone());
    let mut bob = build(b"paged-replay-bob");
    let group = group_with_bob(&mut alice, &mut bob).await;
    alice.drain_events();
    let SendResult::GroupEvolution { pending, .. } = alice
        .send(SendIntent::UpdateGroupData {
            group_id: group.clone(),
            name: Some("bounded replay qualification".into()),
            description: None,
        })
        .await
        .unwrap()
    else {
        panic!("expected real MLS commit")
    };

    let mut expected = Vec::new();
    let mut retained = Vec::new();
    for index in 0..7 {
        let payload = app_payload_for(&bob, &format!("buffered {index}"));
        expected.push(cgka_traits::app_event::MarmotAppEvent::decode(&payload).unwrap());
        let SendResult::ApplicationMessage { mut msg, .. } = bob
            .send(SendIntent::AppMessage {
                group_id: group.clone(),
                payload,
                expected_epoch: None,
                only_to_members: None,
            })
            .await
            .unwrap()
        else {
            panic!("expected real native message")
        };
        msg.envelope = TransportEnvelope::GroupMessage {
            transport_group_id: group.as_slice().to_vec(),
        };
        assert!(matches!(
            alice.ingest(msg.clone()).await.unwrap(),
            IngestOutcome::Buffered { .. }
        ));
        retained.push(msg);
    }
    alice.drain_events();
    fault.replay.arm(1);
    alice.confirm_published(pending).await.unwrap();
    let window = BufferedReplayWindow {
        after: 0,
        through: i64::MAX as u64,
        rows: 2,
        bytes: 256 * 1024,
    };
    let committed = storage.buffered_replay_page(&group, window).unwrap();
    assert!(committed.more);
    assert_eq!(committed.records.len(), 2);
    let first = alice
        .advance_buffered_replay_page(&group, window)
        .await
        .unwrap();
    let BufferedReplayProgress::More { after } = first else {
        panic!("the first page must leave work in the native ledger")
    };
    assert_eq!(after, committed.records[1].0);
    // Keep the committed app output unacknowledged during the cold reopen.
    drop(alice);
    drop(storage);

    let storage = open();
    assert!(
        !storage
            .list_pending_application_events()
            .unwrap()
            .is_empty()
    );
    let mut window = BufferedReplayWindow { after, ..window };
    let ready = storage.get_group(&group).unwrap();
    let mut halted = ready.clone();
    halted.unrecoverable = true;
    storage.put_group(&halted).unwrap();
    let mut halted_engine = build_alice(storage.clone());
    assert_eq!(
        halted_engine
            .advance_buffered_replay_page(&group, window)
            .await
            .unwrap(),
        BufferedReplayProgress::Parked {
            after,
            forked: false
        }
    );
    drop(halted_engine);
    storage.put_group(&ready).unwrap();
    let mut alice = build_alice(storage.clone());
    let mut outputs = alice.drain_events();
    let mut resumed = 0;
    loop {
        resumed += 1;
        assert!(resumed <= 4);
        match alice
            .advance_buffered_replay_page(&group, window)
            .await
            .unwrap()
        {
            BufferedReplayProgress::More { after } => {
                assert!(after > window.after);
                window.after = after;
            }
            BufferedReplayProgress::Complete => break,
            BufferedReplayProgress::Parked { .. } => panic!("confirmed group is ready"),
        }
        outputs.extend(alice.drain_events());
    }
    outputs.extend(alice.drain_events());
    let applied = outputs
        .into_iter()
        .filter_map(|event| {
            if let GroupEvent::MessageReceived { payload, .. } = event {
                Some(cgka_traits::app_event::MarmotAppEvent::decode(&payload).unwrap())
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(applied, expected);
    for msg in retained {
        assert!(matches!(
            alice.ingest(msg).await.unwrap(),
            IngestOutcome::Ignored {
                category: cgka_traits::ingest::InputRejectionCategory::Duplicate,
            }
        ));
    }
    println!(
        "phase3_canonical_replay {{\"inputs\":7,\"rowsPerPage\":2,\"resumedPages\":{resumed}}}"
    );
}

#[tokio::test]
async fn phase3_paged_removal_preserves_the_applied_row_and_retained_suffix() {
    use cgka_traits::storage::{BufferedReplayProgress, BufferedReplayWindow};

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("buffered-removal.db");
    let key = storage_sqlite::SqlCipherKey::raw([61; 32]);
    let open = || SqliteAccountStorage::open_encrypted(&path, &key).unwrap();
    let storage = open();
    let fault = ConfirmationFault::default();
    let mut target = phase3_replay_reference(storage.clone(), fault.clone());
    target
        .set_convergence_policy(cgka_engine::canonicalization::CanonicalizationPolicy {
            settlement_quiescence_ms: 0,
            ..cgka_engine::canonicalization::CanonicalizationPolicy::default()
        })
        .unwrap();
    let mut owner = build(b"paged-removal-owner");
    let group = group_with_bob(&mut owner, &mut target).await;
    let SendResult::GroupEvolution { pending: local, .. } = target
        .send(SendIntent::SelfUpdate {
            group_id: group.clone(),
        })
        .await
        .unwrap()
    else {
        panic!("self-update must stage");
    };
    let SendResult::GroupEvolution {
        mut msg, pending, ..
    } = owner
        .send(SendIntent::RemoveMembers {
            group_id: group.clone(),
            members: vec![target.self_id()],
        })
        .await
        .unwrap()
    else {
        panic!("removal must stage");
    };
    owner.confirm_published(pending).await.unwrap();
    msg.envelope = TransportEnvelope::GroupMessage {
        transport_group_id: group.as_slice().to_vec(),
    };
    let removal = msg.id.clone();
    assert!(matches!(
        target.ingest(msg).await.unwrap(),
        IngestOutcome::Buffered { .. }
    ));

    let SendResult::ApplicationMessage { mut msg, .. } = owner
        .send(SendIntent::AppMessage {
            group_id: group.clone(),
            payload: app_payload_for(&owner, "retained behind removal"),
            expected_epoch: None,
            only_to_members: None,
        })
        .await
        .unwrap()
    else {
        panic!("expected application after removal");
    };
    msg.envelope = TransportEnvelope::GroupMessage {
        transport_group_id: group.as_slice().to_vec(),
    };
    let later = msg.id.clone();
    assert!(matches!(
        target.ingest(msg).await.unwrap(),
        IngestOutcome::Buffered { .. }
    ));
    fault.replay.arm(1);
    // The pinned rollback commits before its synchronous replay read fails.
    assert!(target.publish_failed(local).await.is_err());
    assert!(!storage.get_group(&group).unwrap().removed);
    let window = BufferedReplayWindow {
        after: 0,
        through: i64::MAX as u64,
        rows: 2,
        bytes: 256 * 1024,
    };
    let page = storage.buffered_replay_page(&group, window).unwrap();
    assert_eq!(page.records.len(), 2);
    assert_eq!(page.records[0].1.id, removal);
    assert_eq!(page.records[1].1.id, later);
    assert_eq!(
        target
            .advance_buffered_replay_page(&group, window)
            .await
            .unwrap(),
        BufferedReplayProgress::Parked {
            after: page.records[0].0,
            forked: false
        }
    );
    drop(target);
    drop(storage);
    let reopened = open();
    assert!(reopened.get_group(&group).unwrap().removed);
    assert_eq!(
        reopened.get_message(&removal).unwrap().state,
        MessageState::Processed
    );
    assert_eq!(
        reopened.get_message(&later).unwrap().state,
        MessageState::Retryable
    );
}
