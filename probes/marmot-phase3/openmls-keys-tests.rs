#[cfg(test)]
mod tests {
    use super::*;
    use openmls::group::GroupEpoch;
    use openmls_memory_storage::MemoryStorage;
    use openmls_traits::storage::{Entity, StorageProvider};

    #[derive(serde::Serialize, serde::Deserialize)]
    struct SamplePair(u8);
    impl Entity<CURRENT_VERSION> for SamplePair {}
    impl openmls_traits::storage::traits::HpkeKeyPair<CURRENT_VERSION> for SamplePair {}

    #[test]
    fn exact_typed_openmls_ownership_from_memory_encoding() {
        let group = GroupId::from_slice(b"typed-owner");
        let storage = MemoryStorage::default();
        let key =
            |label: &[u8], json: &[u8]| [label, json, &CURRENT_VERSION.to_be_bytes()].concat();
        // Exact pre-tuple encoding from the pinned MemoryStorage implementation.
        let serialized_group = serde_json::to_vec(&group).unwrap();
        let legacy = key(
            b"EpochKeyPairs",
            &[serialized_group.as_slice(), b"345"].concat(),
        );
        storage.values.write().unwrap().insert(
            legacy.clone(),
            serde_json::to_vec(&[SamplePair(7)]).unwrap(),
        );
        let one = GroupEpoch::from(3);
        let two = GroupEpoch::from(34);
        let read = |epoch, leaf| {
            storage
                .encryption_epoch_key_pairs::<_, _, SamplePair>(&group, epoch, leaf)
                .unwrap()
        };
        assert_eq!(read(&one, 45)[0].0, 7);
        assert_eq!(read(&two, 5)[0].0, 7);
        let kind = identify(&legacy).unwrap();
        assert_eq!(
            kind.kind,
            KeyKind::EpochLegacy {
                exact_suffix: b"345"
            }
        );
        assert_eq!(kind.owner, KeyOwner::Group(group.to_vec()));
        assert_eq!(kind.exact_key, legacy);

        storage
            .write_encryption_epoch_key_pairs(&group, &one, 45, &[SamplePair(8)])
            .unwrap();
        storage
            .write_encryption_epoch_key_pairs(&group, &two, 5, &[SamplePair(9)])
            .unwrap();
        let modern_a = key(
            b"EpochKeyPairs",
            &serde_json::to_vec(&(&group, 3u64, 45u32)).unwrap(),
        );
        let modern_b = key(
            b"EpochKeyPairs",
            &serde_json::to_vec(&(&group, 34u64, 5u32)).unwrap(),
        );
        assert_ne!(modern_a, modern_b);
        assert_eq!(storage.values.read().unwrap().len(), 3);
        assert_eq!(read(&one, 45)[0].0, 8);
        assert_eq!(read(&two, 5)[0].0, 9);
        assert!(matches!(
            identify(&modern_a).unwrap().kind,
            KeyKind::EpochTuple { epoch: 3, leaf: 45 }
        ));
        storage
            .delete_encryption_epoch_key_pairs(&group, &one, 45)
            .unwrap();
        assert!(read(&one, 45).is_empty());
        assert_eq!(read(&two, 5)[0].0, 9);
        let embedded_group_reference = key(b"KeyPackage", &serialized_group);
        assert_eq!(
            identify(&embedded_group_reference).unwrap().owner,
            KeyOwner::Account
        );
        assert!(!group_owns(
            &embedded_group_reference,
            &cgka_traits::GroupId::new(group.to_vec())
        )
        .unwrap());
        assert!(identify(&key(b"UnknownGroupRecord", &serialized_group)).is_err());

        let mut malformed = legacy.clone();
        let index = malformed.len() - 3;
        malformed[index] = b'-';
        assert!(identify(&malformed).is_err());
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct ImageFixturePair(u8);

impl openmls_traits::storage::Entity<CURRENT_VERSION> for ImageFixturePair {}
impl openmls_traits::storage::traits::HpkeKeyPair<CURRENT_VERSION> for ImageFixturePair {}

impl super::MemoryMdkStorage {
    pub fn probe_seed_typed_images(&self, group: &cgka_traits::GroupId) -> StorageResult<()> {
        use cgka_traits::storage::{
            GroupStateCheckpointRef, GroupStorage, MessageStorage, StorageProvider,
        };
        use openmls::group::GroupEpoch;
        use openmls_traits::storage::StorageProvider as _;

        let mls_group = GroupId::from_slice(group.as_slice());
        let serialized = serde_json::to_vec(&mls_group).map_err(|_| invalid())?;
        let key = [
            b"EpochKeyPairs",
            serialized.as_slice(),
            b"345",
            &CURRENT_VERSION.to_be_bytes(),
        ]
        .concat();
        let data = serde_json::to_vec(&[ImageFixturePair(7)]).map_err(|_| invalid())?;
        self.mls_storage()
            .values
            .write()
            .map_err(|_| invalid())?
            .insert(key, data);
        self.create_group_state_snapshot(group, "legacy-epoch-state")?;
        self.create_group_snapshot(group, "legacy-epoch-full")?;
        self.create_group_state_checkpoint(
            group,
            &GroupStateCheckpointRef {
                id: "legacy-epoch-checkpoint".into(),
                resulting_epoch: self.get_group(group)?.epoch,
            },
        )?;
        let keys = self.mls_storage();
        keys.write_encryption_epoch_key_pairs(
            &mls_group,
            &GroupEpoch::from(3),
            45,
            &[ImageFixturePair(8)],
        )
        .map_err(|_| invalid())?;
        keys.write_encryption_epoch_key_pairs(
            &mls_group,
            &GroupEpoch::from(34),
            5,
            &[ImageFixturePair(9)],
        )
        .map_err(|_| invalid())?;
        Ok(())
    }

    pub fn probe_restore_typed_images(&self, group: &cgka_traits::GroupId) -> StorageResult<()> {
        use cgka_traits::storage::{MessageStorage, StorageProvider};
        use openmls::group::GroupEpoch;
        use openmls_traits::storage::StorageProvider as _;

        let mls_group = GroupId::from_slice(group.as_slice());
        let first = GroupEpoch::from(3);
        let second = GroupEpoch::from(34);
        let pair = |store: &Self, epoch, leaf| {
            store
                .mls_storage()
                .encryption_epoch_key_pairs::<_, _, ImageFixturePair>(&mls_group, epoch, leaf)
                .map(|values| values.first().map(|value| value.0))
                .map_err(|_| invalid())
        };
        let remove = |store: &Self| {
            store
                .mls_storage()
                .delete_encryption_epoch_key_pairs(&mls_group, &first, 45)
                .map_err(|_| invalid())
        };
        let check = |store: &Self, expected| {
            if (pair(store, &first, 45)?, pair(store, &second, 5)?) != expected {
                return Err(StorageError::Backend(
                    "typed or legacy epoch identity differs after reopen".into(),
                ));
            }
            Ok(())
        };
        check(self, (Some(8), Some(9)))?;
        self.with_transaction(|outer| {
            let mut attempted = false;
            let failure: StorageResult<()> = outer.with_group_savepoint(group, "unused", |inner| {
                remove(inner)?;
                check(inner, (None, Some(9)))?;
                attempted = true;
                Err(StorageError::Backend(
                    "injected nested image rollback".into(),
                ))
            });
            if !attempted || failure.is_ok() {
                return Err(StorageError::Backend(
                    "typed image rollback was not exercised".into(),
                ));
            }
            check(outer, (Some(8), Some(9)))
        })?;
        remove(self)?;
        check(self, (None, Some(9)))?;
        self.rollback_group_state_to_snapshot(group, "legacy-epoch-state")?;
        check(self, (Some(7), Some(7)))?;
        remove(self)?;
        check(self, (None, None))?;
        self.rollback_group_to_snapshot(group, "legacy-epoch-full")?;
        check(self, (Some(7), Some(7)))?;
        remove(self)?;
        self.restore_group_state_checkpoint(group, "legacy-epoch-checkpoint")?;
        check(self, (Some(7), Some(7)))
    }
}
