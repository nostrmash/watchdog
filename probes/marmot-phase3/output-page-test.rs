// Appended to the pinned two_phase_hydration fixture only in a scratch archive.
#[cfg(feature = "phase3-query-patch")]
#[tokio::test]
async fn phase3_pending_output_pages_preserve_ack_and_older_eligibility() {
    use cgka_traits::message::{MessageRecord, MessageState};

    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("phase3-pending-output.db");
    let key = storage_sqlite::SqlCipherKey::raw([0x61; 32]);
    let mut store = SqliteAccountStorage::open_encrypted(&path, &key).unwrap();
    let mut engine = build_routed_engine(store.clone());
    let group = create_confirmed_group(&mut engine, true).await;
    assert!(store.list_pending_application_events().unwrap().is_empty());
    let as_output = |id: &MessageId| GroupEvent::GroupJoined {
        group_id: group.clone(),
        via_welcome: id.clone(),
        forwarded: Default::default(),
        explicitly_confirmed: false,
        welcomer: None,
    };
    let ids = [9u8, 2, 1, 3].map(|first| MessageId::new([first; 32]));
    for id in &ids {
        store
            .put_message(&MessageRecord {
                id: id.clone(),
                group_id: group.clone(),
                epoch: EpochId(1),
                state: MessageState::Processed,
                payload: vec![0],
                deferred_peel: None,
            })
            .unwrap();
    }
    for id in &ids[1..] {
        store.put_pending_application_event(&as_output(id)).unwrap();
    }
    fn page_ids(store: &SqliteAccountStorage, limit: usize) -> Vec<MessageId> {
        store
            .pending_application_events_page(limit)
            .unwrap()
            .into_iter()
            .map(|event| match event {
                GroupEvent::GroupJoined { via_welcome, .. } => via_welcome,
                _ => panic!("expected a queued Welcome projection"),
            })
            .collect()
    }
    assert!(page_ids(&store, 0).is_empty());
    assert_eq!(page_ids(&store, 2), ids[1..3]);
    let aborted: cgka_traits::storage::StorageResult<()> = store.with_transaction(|tx| {
        tx.delete_pending_application_events(&ids[1..3])?;
        Err(StorageError::Backend("fixture projection abort".into()))
    });
    assert!(aborted.is_err());
    drop(engine);
    drop(store);
    store = SqliteAccountStorage::open_encrypted(&path, &key).unwrap();
    assert_eq!(page_ids(&store, 2), ids[1..3]);
    // An older stored input becomes eligible after the page was presented.
    // Acknowledge only the committed IDs. This input cannot be skipped by an
    // earlier continuation or acknowledged by a range deletion.
    store
        .put_pending_application_event(&as_output(&ids[0]))
        .unwrap();
    store.delete_pending_application_events(&ids[1..3]).unwrap();
    assert_eq!(page_ids(&store, 2), [ids[0].clone(), ids[3].clone()]);
    store
        .delete_pending_application_events(&[ids[0].clone(), ids[3].clone()])
        .unwrap();
    assert!(page_ids(&store, 2).is_empty());

    use cgka_traits::app_event::{
        AppMessageAuthority, MARMOT_APP_EVENT_KIND_REVIEW, MarmotAppEvent,
    };
    let author = pad32(b"alice-two-phase");
    let event = MarmotAppEvent::new(
        hex::encode(&author),
        1,
        MARMOT_APP_EVENT_KIND_REVIEW,
        vec![],
        "fixture review",
    );
    let output = |authority| GroupEvent::MessageReceived {
        group_id: group.clone(),
        message_id: ids[0].clone(),
        sender: MemberId::new(author.clone()),
        sender_leaf_index: None,
        epoch: EpochId(1),
        payload: event.encode().unwrap(),
        retention: None,
        authority,
        encrypted_media_secret: None,
    };
    store.put_pending_application_event(&output(None)).unwrap();
    let observed = store
        .pending_application_events_page(1)
        .unwrap()
        .pop()
        .unwrap();
    let upgraded = output(Some(AppMessageAuthority {
        source_context: [1; 32],
        moderation_grant: true,
    }));
    store.put_pending_application_event(&upgraded).unwrap();
    let exact_ack = |expected| {
        store.with_transaction(|tx| -> cgka_traits::storage::StorageResult<()> {
            let current = tx.pending_application_events_page(1)?.pop();
            if current.as_ref() != Some(expected) {
                return Err(StorageError::Backend("stale output projection".into()));
            }
            tx.delete_pending_application_events(&[ids[0].clone()])
        })
    };
    assert!(exact_ack(&observed).is_err());
    assert_eq!(
        store.pending_application_events_page(1).unwrap(),
        [upgraded.clone()]
    );
    exact_ack(&upgraded).unwrap();
    assert!(store.pending_application_events_page(1).unwrap().is_empty());
}
