//! Typed ownership of the exact key bytes in a deployed memory-storage image.
use cgka_traits::storage::{StorageError, StorageResult};
use openmls::group::GroupId;
use openmls_traits::storage::CURRENT_VERSION;
use serde_json::Value;

#[derive(Debug, PartialEq, Eq)]
pub enum KeyOwner {
    Account,
    Group(Vec<u8>),
}

#[derive(Debug, PartialEq, Eq)]
pub enum KeyKind<'a> {
    Entity,
    Proposal,
    EpochTuple { epoch: u64, leaf: u32 },
    EpochLegacy { exact_suffix: &'a [u8] },
}

#[derive(Debug, PartialEq, Eq)]
pub struct KeyIdentity<'a> {
    pub label: &'static str,
    pub owner: KeyOwner,
    pub kind: KeyKind<'a>,
    pub exact_key: &'a [u8],
}

const ACCOUNT: &[&str] = &["KeyPackage", "Psk", "EncryptionKeyPair", "SignatureKeyPair"];
const GROUP: &[&str] = &[
    "Tree",
    "GroupContext",
    "ApplicationExportTree",
    "InterimTranscriptHash",
    "ConfirmationTag",
    "MlsGroupJoinConfig",
    "OwnLeafNodes",
    "GroupState",
    "ProposalQueueRefs",
    "OwnLeafNodeIndex",
    "EpochSecrets",
    "ResumptionPsk",
    "MessageSecrets",
];

fn invalid() -> StorageError {
    StorageError::Serialization("unsupported or malformed pinned OpenMLS storage key".into())
}

pub fn identify(exact_key: &[u8]) -> StorageResult<KeyIdentity<'_>> {
    let encoded = exact_key
        .strip_suffix(&CURRENT_VERSION.to_be_bytes())
        .ok_or_else(invalid)?;
    let (label, key) = ACCOUNT
        .iter()
        .chain(GROUP)
        .copied()
        .chain(["QueuedProposal", "EpochKeyPairs"])
        .find_map(|label| {
            encoded
                .strip_prefix(label.as_bytes())
                .map(|key| (label, key))
        })
        .ok_or_else(invalid)?;
    let decode_group = |bytes| serde_json::from_slice::<GroupId>(bytes).map_err(|_| invalid());
    let (owner, kind) = match label {
        "QueuedProposal" => {
            let (group, _reference): (GroupId, Value) =
                serde_json::from_slice(key).map_err(|_| invalid())?;
            (KeyOwner::Group(group.to_vec()), KeyKind::Proposal)
        }
        "EpochKeyPairs" if key.starts_with(b"[") => {
            let (group, epoch, leaf): (GroupId, u64, u32) =
                serde_json::from_slice(key).map_err(|_| invalid())?;
            (
                KeyOwner::Group(group.to_vec()),
                KeyKind::EpochTuple { epoch, leaf },
            )
        }
        "EpochKeyPairs" => {
            let mut prefix = serde_json::Deserializer::from_slice(key).into_iter::<GroupId>();
            let group = prefix
                .next()
                .transpose()
                .map_err(|_| invalid())?
                .ok_or_else(invalid)?;
            let exact_suffix = &key[prefix.byte_offset()..];
            if !(2..=30).contains(&exact_suffix.len())
                || !exact_suffix.iter().all(u8::is_ascii_digit)
            {
                return Err(invalid());
            }
            (
                KeyOwner::Group(group.to_vec()),
                KeyKind::EpochLegacy { exact_suffix },
            )
        }
        label if GROUP.contains(&label) => (
            KeyOwner::Group(decode_group(key)?.to_vec()),
            KeyKind::Entity,
        ),
        _ => {
            // These key families belong to the account regardless of whether an
            // encoded reference happens to contain serialized group bytes.
            serde_json::from_slice::<Value>(key).map_err(|_| invalid())?;
            (KeyOwner::Account, KeyKind::Entity)
        }
    };
    Ok(KeyIdentity {
        label,
        owner,
        kind,
        exact_key,
    })
}

pub(super) fn group_owns(key: &[u8], group: &cgka_traits::GroupId) -> StorageResult<bool> {
    Ok(matches!(identify(key)?.owner, KeyOwner::Group(owner) if owner == group.as_slice()))
}
