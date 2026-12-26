// Appended to the pinned two_phase_hydration fixture only in a scratch archive.
#[tokio::test]
async fn phase3_legacy_epoch_keys_survive_native_reopen_savepoint_and_images() {
    use openmls::group::{GroupEpoch, GroupId as MlsGroupId};
    use openmls_memory_storage::MemoryStorage;
    use openmls_traits::storage::{CURRENT_VERSION, Entity, StorageProvider as MlsStorage};

    #[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
    struct TestPair(u8);
    impl Entity<CURRENT_VERSION> for TestPair {}
    impl openmls_traits::storage::traits::HpkeKeyPair<CURRENT_VERSION> for TestPair {}

    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("phase3-epoch-keys.db");
    let key = storage_sqlite::SqlCipherKey::raw([0x3a; 32]);
    let mut store = SqliteAccountStorage::open_encrypted(&path, &key).unwrap();
    let mut engine = build_routed_engine(store.clone());
    let group = create_confirmed_group(&mut engine, true).await;
    let mls_group = MlsGroupId::from_slice(group.as_slice());
    let group_key = serde_json::to_vec(&mls_group).unwrap();
    let one = GroupEpoch::from(3);
    let two = GroupEpoch::from(34);

    // Obtain the exact old key and value from the actual pinned memory codec.
    let memory = MemoryStorage::default();
    memory
        .write_encryption_epoch_key_pairs(&mls_group, &one, 45, &[TestPair(7)])
        .unwrap();
    let (legacy_key, legacy_value) = memory
        .values
        .into_inner()
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    assert!(legacy_key.starts_with(b"EpochKeyPairs"));
    // Import one legacy row in its original group scope, without assigning a tuple.
    let observer = rusqlite::Connection::open(&path).unwrap();
    storage_sqlite::open_hardened_sqlcipher(
        &observer,
        &key,
        storage_sqlite::SqlCipherHardening::live_cache(),
    )
    .unwrap();
    observer
        .execute(
            "INSERT INTO openmls_values (provider_version, label, storage_key, group_key, value)
         VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![
                CURRENT_VERSION,
                b"EpochKeyPairs".as_slice(),
                &legacy_key,
                &group_key,
                &legacy_value
            ],
        )
        .unwrap();
    drop(observer);
    let read = |s: &SqliteAccountStorage, e: &GroupEpoch, leaf| {
        s.mls_storage()
            .encryption_epoch_key_pairs::<_, _, TestPair>(&mls_group, e, leaf)
            .unwrap()
    };
    assert_eq!(read(&store, &one, 45), [TestPair(7)]);
    assert_eq!(read(&store, &two, 5), [TestPair(7)]);
    assert!(
        store
            .mls_storage()
            .encryption_epoch_key_pairs::<_, _, TestPair>(
                &MlsGroupId::from_slice(b"unrelated"),
                &one,
                45
            )
            .unwrap()
            .is_empty()
    );

    store
        .create_group_state_snapshot(&group, "legacy-state")
        .unwrap();
    store.create_group_snapshot(&group, "legacy-full").unwrap();
    let checkpoint = cgka_traits::storage::GroupStateCheckpointRef {
        id: "legacy-checkpoint".into(),
        resulting_epoch: store.get_group(&group).unwrap().epoch,
    };
    store
        .create_group_state_checkpoint(&group, &checkpoint)
        .unwrap();

    store
        .mls_storage()
        .write_encryption_epoch_key_pairs(&mls_group, &one, 45, &[TestPair(8)])
        .unwrap();
    store
        .mls_storage()
        .write_encryption_epoch_key_pairs(&mls_group, &two, 5, &[TestPair(9)])
        .unwrap();
    assert_eq!(read(&store, &one, 45), [TestPair(8)]);
    assert_eq!(read(&store, &two, 5), [TestPair(9)]);
    let outer: cgka_traits::storage::StorageResult<()> = store.with_transaction(|tx| {
        let failed: cgka_traits::storage::StorageResult<()> =
            tx.with_group_savepoint(&group, "epoch-key-failure", |inner| {
                inner
                    .mls_storage()
                    .delete_encryption_epoch_key_pairs(&mls_group, &one, 45)
                    .unwrap();
                assert!(read(inner, &one, 45).is_empty());
                assert_eq!(read(inner, &two, 5), [TestPair(9)]);
                Err(StorageError::Backend("fixture rollback".into()))
            });
        assert!(failed.is_err());
        assert_eq!(read(tx, &one, 45), [TestPair(8)]);
        assert_eq!(read(tx, &two, 5), [TestPair(9)]);
        Ok(())
    });
    outer.unwrap();
    drop(engine);
    drop(store);
    store = SqliteAccountStorage::open_encrypted(&path, &key).unwrap();
    assert_eq!(read(&store, &one, 45), [TestPair(8)]);
    assert_eq!(read(&store, &two, 5), [TestPair(9)]);

    store
        .mls_storage()
        .delete_encryption_epoch_key_pairs(&mls_group, &one, 45)
        .unwrap();
    assert!(read(&store, &one, 45).is_empty());
    assert_eq!(read(&store, &two, 5), [TestPair(9)]);
    for (name, state_only) in [("legacy-state", true), ("legacy-full", false)] {
        if state_only {
            store
                .rollback_group_state_to_snapshot(&group, name)
                .unwrap();
        } else {
            store.rollback_group_to_snapshot(&group, name).unwrap();
        }
        assert_eq!(read(&store, &one, 45), [TestPair(7)]);
        assert_eq!(read(&store, &two, 5), [TestPair(7)]);
        store
            .mls_storage()
            .delete_encryption_epoch_key_pairs(&mls_group, &one, 45)
            .unwrap();
        assert!(read(&store, &one, 45).is_empty());
    }
    store
        .restore_group_state_checkpoint(&group, &checkpoint.id)
        .unwrap();
    assert_eq!(read(&store, &one, 45), [TestPair(7)]);
    assert_eq!(read(&store, &two, 5), [TestPair(7)]);
    let mut reopened = build_routed_engine(store);
    reopened.hydrate_all_stored_groups().unwrap();
    assert_eq!(reopened.members(&group).unwrap().len(), 1);
}
