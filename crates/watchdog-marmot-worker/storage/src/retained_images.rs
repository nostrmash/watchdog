//! Operation-local retained-image state for a scoped protocol provider.
//!
//! The host supplies complete authenticated directories for the groups the
//! operation may touch and only the bodies it needs. Missing bodies and missing
//! directories are execution errors. A loaded directory can prove absence.
use std::collections::{HashMap, HashSet};

use cgka_traits::{EpochId, GroupId, MessageId};
use serde::{Deserialize, Serialize};

use super::{Document, MemoryMdkStorage, PersistError, StorageError, StorageResult};
use crate::state::{GroupImage, ImageSlot, MAX_SNAPSHOTS_PER_GROUP, SavedImage, SnapKey, State};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetainedImageKind {
    Snapshot,
    Checkpoint,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
pub struct RetainedImageId {
    pub kind: RetainedImageKind,
    pub group: GroupId,
    pub name: String,
}

impl RetainedImageId {
    fn identity(&self) -> Result<String, PersistError> {
        serde_json::to_string(self).map_err(|_| PersistError::Corrupt)
    }

    fn key(&self) -> SnapKey {
        SnapKey {
            group: self.group.clone(),
            name: self.name.clone(),
        }
    }
}

/// A distinct component of the inactive storage model. Only the legacy
/// importer and a successful scoped transaction can construct a base.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetainedImageBase {
    binding: [u8; 32],
    protocol_without_retained_images: Document,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RetainedImageEntry {
    pub id: RetainedImageId,
    pub checkpoint_epoch: Option<EpochId>,
}

/// An exact image identity and corresponding legacy image payload. Old
/// OpenMLS key encodings are preserved byte for byte inside the payload.
#[derive(Serialize, Deserialize)]
pub struct RetainedImageRecord {
    pub entry: RetainedImageEntry,
    image: SavedImage,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RetainedImageMember {
    pub entry: RetainedImageEntry,
    pub pointer: crate::RecordCommitment,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub messages: Option<crate::RecordCommitment>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct RetainedImageDirectory {
    pub group: GroupId,
    pub entries: Vec<RetainedImageMember>,
}

/// The host supplies the account revision that authenticated the root
/// pointers. Its cipher is shared by every verified input to the operation.
#[derive(Clone, Copy)]
pub struct RetainedImageAuthority<'a> {
    cipher: &'a crate::RecordCipher,
    generation: u64,
    revision: u64,
}

impl<'a> RetainedImageAuthority<'a> {
    pub fn new(cipher: &'a crate::RecordCipher, generation: u64, revision: u64) -> Self {
        Self {
            cipher,
            generation,
            revision,
        }
    }

    fn same_view(self, other: Self) -> bool {
        std::ptr::eq(self.cipher, other.cipher)
            && self.generation == other.generation
            && self.revision == other.revision
    }
}

pub struct VerifiedRetainedImageBase<'a> {
    authority: RetainedImageAuthority<'a>,
    base: RetainedImageBase,
}

impl<'a> VerifiedRetainedImageBase<'a> {
    pub fn empty_new_group(&self, group: &GroupId) -> Result<VerifiedRetainedImageDirectory<'a>, PersistError> {
        if self.groups().any(|known| known == group) {
            return Err(PersistError::Corrupt);
        }
        Ok(VerifiedRetainedImageDirectory {
            authority:self.authority,
            directory:RetainedImageDirectory {group:group.clone(), entries:Vec::new()},
        })
    }

    pub fn groups(&self) -> impl Iterator<Item = &GroupId> {
        self.base.groups()
    }

    pub fn account_binding(&self) -> &crate::AccountBinding {
        &self.base.protocol_without_retained_images.state.binding
    }

    pub fn sync_cursors(&self) -> &[crate::SyncCursor] {
        &self.base.protocol_without_retained_images.state.sync_cursors
    }

    pub fn installed_welcome_routes(&self) -> impl Iterator<Item = (&GroupId, &MessageId, &[u8])> {
        let state = &self.base.protocol_without_retained_images.state;
        state.groups.iter().filter_map(|group| {
            if group.removed || group.unrecoverable || group.disbanded.is_some() {
                return None;
            }
            let welcome = state.admissions.iter().find(|admission| admission.group_id == group.id)?
                .via_welcome.as_ref()?;
            let matching = state.routes.iter().filter(|route| route.group_id == group.id);
            let route = if let Some(route) = matching.clone().find(|route| route.current && route.source_epoch == group.epoch) {
                route
            } else {
                // Predecessor fixtures do not have a current-route annotation.
                let mut same_epoch = matching.filter(|route| route.source_epoch == group.epoch);
                let route = same_epoch.next()?;
                if same_epoch.next().is_some() {
                    return None;
                }
                route
            };
            Some((&group.id, welcome, route.transport_group_id.as_slice()))
        })
    }

    #[cfg(mdk_selected_queries)]
    pub fn removed_copies(&self) -> impl Iterator<Item = &GroupId> {
        self.base.protocol_without_retained_images.state.groups.iter()
            .filter(|group| group.removed && group.disbanded.is_none()).map(|group| &group.id)
    }

    pub fn readiness_groups(&self) -> impl Iterator<Item = &str> {
        let binding = &self.base.protocol_without_retained_images.state.binding;
        binding.group_id_hex.as_deref().into_iter().chain(binding.migrations.values()
            .find(|migration| migration.pending()).map(|migration| migration.target_group.as_str()))
    }
}

/// A live OpenMLS record keyed by the exact upstream storage bytes.
/// Hex encoding preserves opaque legacy epoch keys without reinterpretation.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveOpenMlsRecord {
    pub key_hex: String,
    value_hex: String,
}

impl LiveOpenMlsRecord {
    #[cfg(mdk_selected_queries)]
    pub fn seal_scoped(
        &self, cipher: &crate::RecordCipher, scope: crate::RecordScope<'_>, limit: usize,
    ) -> Result<(Vec<u8>, bool), PersistError> {
        let plain = zeroize::Zeroizing::new(serde_json::to_vec(self).map_err(|_| PersistError::Corrupt)?);
        if plain.len() <= limit {
            return Ok((cipher.seal_record_bytes(scope, &plain, limit)?, false));
        }
        // Keep the existing JSON encoding for historical records. An oversized
        // value can fit as exact bytes under the same authenticated body limit.
        self.classify()?;
        let raw_len = self.value_hex.len() / 2;
        let start = 2 + self.key_hex.len();
        if start + raw_len > limit {
            return Err(PersistError::Capacity);
        }
        let mut compact = zeroize::Zeroizing::new(vec![0; start + raw_len]);
        compact[1..start - 1].copy_from_slice(self.key_hex.as_bytes());
        hex::decode_to_slice(&self.value_hex, &mut compact[start..]).map_err(|_| PersistError::Corrupt)?;
        Ok((cipher.seal_record_bytes(scope, &compact, limit)?, true))
    }

    #[cfg(mdk_selected_queries)]
    pub fn open_scoped(
        cipher: &crate::RecordCipher, scope: crate::RecordScope<'_>, sealed: &[u8], limit: usize,
        allow_compact: bool,
    ) -> Result<Self, PersistError> {
        let plain = cipher.open_record_bytes(scope, sealed, limit)?;
        let Some(compact) = plain.strip_prefix(&[0]) else {
            return serde_json::from_slice(&plain).map_err(|_| PersistError::Corrupt);
        };
        if !allow_compact {
            return Err(PersistError::Corrupt);
        }
        let mut parts = compact.splitn(2, |byte| *byte == 0);
        let key = parts.next().ok_or(PersistError::Corrupt)?;
        let value = parts.next().ok_or(PersistError::Corrupt)?;
        let key_hex = std::str::from_utf8(key).map_err(|_| PersistError::Corrupt)?.to_owned();
        Ok(Self { key_hex, value_hex: hex::encode(value) })
    }

    pub fn classify(&self) -> Result<(String, Option<GroupId>), PersistError> {
        let key = hex::decode(&self.key_hex).map_err(|_| PersistError::Corrupt)?;
        if hex::encode(&key) != self.key_hex {
            return Err(PersistError::Corrupt);
        }
        let typed = crate::openmls_keys::identify(&key).map_err(|_| PersistError::Corrupt)?;
        let group = match typed.owner {
            crate::openmls_keys::KeyOwner::Account => None,
            crate::openmls_keys::KeyOwner::Group(bytes) => Some(GroupId::new(bytes)),
        };
        Ok((typed.label.to_owned(), group))
    }

    fn decode(self) -> Result<(Vec<u8>, Vec<u8>), PersistError> {
        self.classify()?;
        Ok((
            hex::decode(self.key_hex).map_err(|_| PersistError::Corrupt)?,
            hex::decode(self.value_hex).map_err(|_| PersistError::Corrupt)?,
        ))
    }
}

pub struct LiveProtocolRecords {
    pub messages: Vec<cgka_traits::message::MessageRecord>,
    pub openmls: Vec<LiveOpenMlsRecord>,
    pub outputs: Vec<cgka_traits::engine::GroupEvent>,
    pub processed: Vec<(cgka_traits::MessageId, GroupId)>,
    pub ingress: Vec<cgka_traits::MessageId>,
}

fn take_processed(state: &mut crate::state::SavedState) -> Vec<(cgka_traits::MessageId, GroupId)> {
    std::mem::take(&mut state.processed)
        .into_iter()
        .map(|row| (row.message_id, row.group_id))
        .collect()
}

pub struct LiveProtocolView {
    pub last_arrival: u64,
    pub group_counts: std::collections::BTreeMap<String, usize>,
    pub openmls: Vec<LiveOpenMlsRecord>,
    pub open_groups: HashSet<GroupId>,
    pub output_group: GroupId,
    pub outputs: Vec<cgka_traits::engine::GroupEvent>,
}

impl RetainedImageBase {
    pub fn groups(&self) -> impl Iterator<Item = &GroupId> {
        self.protocol_without_retained_images
            .state
            .groups
            .iter()
            .map(|group| &group.id)
    }

    pub fn detach_live_records(&mut self) -> LiveProtocolRecords {
        let state = &mut self.protocol_without_retained_images.state;
        LiveProtocolRecords {
            messages: std::mem::take(&mut state.messages),
            outputs: std::mem::take(&mut state.pending_events),
            processed: take_processed(state),
            ingress: std::mem::take(&mut state.ingress),
            openmls: std::mem::take(&mut state.mls).into_iter().map(|row| LiveOpenMlsRecord {
                key_hex: row.key_hex,
                value_hex: row.value_hex,
            }).collect(),
        }
    }

    fn scope(generation: u64, revision: u64) -> crate::RecordScope<'static> {
        crate::RecordScope {
            generation,
            revision,
            identity: "account",
            family: "protocol_retained_base_v1",
        }
    }

    pub fn seal(
        &self,
        cipher: &crate::RecordCipher,
        generation: u64,
        revision: u64,
    ) -> Result<Vec<u8>, PersistError> {
        if self.binding != cipher.binding() {
            return Err(PersistError::Corrupt);
        }
        cipher.seal_compressed(
            Self::scope(generation, revision),
            self,
            crate::MAX_DOCUMENT_BYTES,
        )
    }

    /// The expected pointer must come from the current authenticated DO
    /// root. A previously verified base cannot cross into another view.
    pub fn open<'a>(
        authority: RetainedImageAuthority<'a>,
        expected: &crate::RecordCommitment,
        bytes: &[u8],
    ) -> Result<VerifiedRetainedImageBase<'a>, PersistError> {
        if expected.revision > authority.revision
            || bytes.len() > crate::MAX_DOCUMENT_BYTES + 30
            || !expected.matches(expected.revision, bytes)
        {
            return Err(PersistError::Corrupt);
        }
        let base: Self = authority.cipher.open_compressed(
            Self::scope(authority.generation, expected.revision),
            bytes,
            crate::MAX_DOCUMENT_BYTES,
        )?;
        if base.binding != authority.cipher.binding() {
            return Err(PersistError::Corrupt);
        }
        Ok(VerifiedRetainedImageBase { authority, base })
    }
}

pub struct VerifiedRetainedImageDirectory<'a> {
    authority: RetainedImageAuthority<'a>,
    directory: RetainedImageDirectory,
}
pub struct VerifiedRetainedImageRecord<'a> {
    authority: RetainedImageAuthority<'a>,
    member: RetainedImageMember,
    record: RetainedImageRecord,
}

#[cfg(mdk_selected_queries)]
impl VerifiedRetainedImageRecord<'_> {
    pub fn record(&self) -> &RetainedImageRecord {
        &self.record
    }
}

impl VerifiedRetainedImageDirectory<'_> {
    pub fn directory(&self) -> &RetainedImageDirectory {
        &self.directory
    }
}

impl RetainedImageDirectory {
    // At most the existing per-group snapshot and checkpoint inventories,
    // with an explicit byte cap for the encrypted directory record.
    const MAX_BYTES: usize = 32 * 1024;

    fn scope<'a>(generation: u64, revision: u64, identity: &'a str) -> crate::RecordScope<'a> {
        crate::RecordScope {
            generation,
            revision,
            identity,
            family: "protocol_retained_directory_v1",
        }
    }

    pub fn seal(
        &self,
        cipher: &crate::RecordCipher,
        generation: u64,
        revision: u64,
    ) -> Result<Vec<u8>, PersistError> {
        self.validate()?;
        let identity = hex::encode(self.group.as_slice());
        cipher.seal(
            Self::scope(generation, revision, &identity),
            self,
            Self::MAX_BYTES,
        )
    }

    /// The caller obtains this group pointer from the current authenticated
    /// DO authority. A SQL row alone is insufficient to attest completeness.
    pub fn open<'a>(
        authority: RetainedImageAuthority<'a>,
        group: &GroupId,
        expected: &crate::RecordCommitment,
        bytes: &[u8],
    ) -> Result<VerifiedRetainedImageDirectory<'a>, PersistError> {
        if expected.revision > authority.revision
            || bytes.len() > Self::MAX_BYTES + 30
            || !expected.matches(expected.revision, bytes)
        {
            return Err(PersistError::Corrupt);
        }
        let identity = hex::encode(group.as_slice());
        let directory: Self = authority.cipher.open(
            Self::scope(authority.generation, expected.revision, &identity),
            bytes,
            Self::MAX_BYTES,
        )?;
        if directory.group != *group
            || directory
                .entries
                .iter()
                .any(|entry| entry.pointer.revision > expected.revision
                    || entry.messages.as_ref().is_some_and(|point| point.revision > expected.revision))
        {
            return Err(PersistError::Corrupt);
        }
        directory.validate()?;
        Ok(VerifiedRetainedImageDirectory {
            authority,
            directory,
        })
    }

    fn validate(&self) -> Result<(), PersistError> {
        let mut count = [0; 2];
        let mut seen = HashSet::new();
        for RetainedImageMember { entry, messages, .. } in &self.entries {
            let is_checkpoint = entry.id.kind == RetainedImageKind::Checkpoint;
            let count = &mut count[usize::from(is_checkpoint)];
            *count += 1;
            if *count > MAX_SNAPSHOTS_PER_GROUP
                || entry.id.group != self.group
                || entry.checkpoint_epoch.is_some() != is_checkpoint
                || (messages.is_some() && is_checkpoint)
                || !seen.insert(&entry.id)
            {
                return Err(PersistError::Corrupt);
            }
        }
        Ok(())
    }
}

pub enum RetainedImageEdit {
    Put(Box<RetainedImageRecord>),
    Delete(RetainedImageId),
}

/// The host must commit these changes together with the protocol base.
pub struct RetainedImageCommit {
    pub publications: crate::PublicationChanges,
    pub base: RetainedImageBase,
    pub live_openmls: Option<Vec<LiveOpenMlsRecord>>,
    pub live_outputs: Vec<cgka_traits::engine::GroupEvent>,
    pub live_processed: Vec<(cgka_traits::MessageId, GroupId)>,
    pub live_ingress: Vec<cgka_traits::MessageId>,
    pub processed_wipes: HashSet<GroupId>,
    pub edits: Vec<RetainedImageEdit>,
}

#[derive(Clone, Default)]
pub(crate) struct Overlay {
    binding: [u8; 32],
    scopes: HashSet<GroupId>,
    live_groups: Option<HashSet<GroupId>>,
    output_group: Option<GroupId>,
    edits: HashSet<RetainedImageId>,
    pub(crate) processed_wipes: HashSet<GroupId>,
}

impl Overlay {
    pub(crate) fn has_live_transport(&self) -> bool {
        self.live_groups.is_some()
    }
}

impl Document {
    /// Split the already authenticated and bounded legacy source. The
    /// resulting base has no public path back to a legacy snapshot writer.
    pub fn split_retained_images(
        mut self,
        binding: crate::SealBinding<'_>,
    ) -> Result<(RetainedImageBase, Vec<RetainedImageRecord>), PersistError> {
        if !self.state.journal.is_empty() {
            return Err(PersistError::Corrupt);
        }
        let mut records = Vec::new();
        let mut seen = HashSet::new();
        for (kind, images) in [
            (
                RetainedImageKind::Snapshot,
                std::mem::take(&mut self.state.snapshots),
            ),
            (
                RetainedImageKind::Checkpoint,
                std::mem::take(&mut self.state.checkpoints),
            ),
        ] {
            for saved in images {
                let id = RetainedImageId {
                    kind,
                    group: saved.group_id.clone(),
                    name: saved.name.clone(),
                };
                if !seen.insert(id.clone()) {
                    return Err(PersistError::Corrupt);
                }
                let (_, image) = saved.load()?;
                records.push(RetainedImageRecord::new(id, &image)?);
            }
        }
        Ok((
            RetainedImageBase {
                binding: crate::persist::record_binding(binding)?,
                protocol_without_retained_images: self,
            },
            records,
        ))
    }
}

impl RetainedImageRecord {
    #[cfg(mdk_selected_queries)]
    pub fn inline_message_page(&self, after: u64, limit: usize) -> StorageResult<(Vec<crate::OrderedMessage>, bool)> {
        let rows = self.image.messages.as_ref().and_then(serde_json::Value::as_array)
            .ok_or_else(|| StorageError::Corruption("inline snapshot messages are missing".into()))?;
        let positions = self.image.arrival_ordinals.as_ref()
            .ok_or_else(|| StorageError::Corruption("inline snapshot arrival ordinals are missing".into()))?;
        if positions.len() != rows.len() || positions.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Err(StorageError::Corruption("invalid inline snapshot arrival sequence".into()));
        }
        let start = positions.partition_point(|ordinal| *ordinal <= after);
        let end = positions.len().min(start.saturating_add(limit));
        let page = positions[start..end].iter().copied().zip(&rows[start..end]).map(|(ordinal, row)| {
            Ok((ordinal, serde_json::from_value(row.clone()).map_err(|error| StorageError::Corruption(error.to_string()))?))
        }).collect::<StorageResult<_>>()?;
        Ok((page, end == positions.len()))
    }

    pub fn seal(
        &self,
        cipher: &crate::RecordCipher,
        generation: u64,
        revision: u64,
    ) -> Result<Vec<u8>, PersistError> {
        let identity = self.entry.id.identity()?;
        cipher.seal_compressed(
            image_scope(generation, revision, &identity),
            self,
            crate::MAX_DOCUMENT_BYTES,
        )
    }

    pub fn open<'a>(
        authority: RetainedImageAuthority<'a>,
        expected: &RetainedImageMember,
        bytes: &[u8],
    ) -> Result<VerifiedRetainedImageRecord<'a>, PersistError> {
        let point = &expected.pointer;
        if point.revision > authority.revision
            || bytes.len() > crate::MAX_DOCUMENT_BYTES + 30
            || !point.matches(point.revision, bytes)
        {
            return Err(PersistError::Corrupt);
        }
        let identity = expected.entry.id.identity()?;
        let record: Self = authority.cipher.open_compressed(
            image_scope(authority.generation, point.revision, &identity),
            bytes,
            crate::MAX_DOCUMENT_BYTES,
        )?;
        if record.entry != expected.entry
            || (record.image.full_messages && record.image.messages.is_none()) != expected.messages.is_some()
        {
            return Err(PersistError::Corrupt);
        }
        Ok(VerifiedRetainedImageRecord {
            authority,
            member: expected.clone(),
            record,
        })
    }

    fn new(id: RetainedImageId, image: &GroupImage) -> Result<Self, PersistError> {
        let entry = RetainedImageEntry {
            checkpoint_epoch: match id.kind {
                RetainedImageKind::Snapshot => None,
                RetainedImageKind::Checkpoint => {
                    Some(image.checkpoint_epoch.unwrap_or(image.group.epoch))
                }
            },
            id,
        };
        let record = Self {
            image: image.save(&entry.id.group, &entry.id.name)?,
            entry,
        };
        validate(&record.entry, image)?;
        Ok(record)
    }

    fn decode(self) -> Result<(RetainedImageId, GroupImage), PersistError> {
        let (key, mut image) = self.image.load()?;
        if key != self.entry.id.key() {
            return Err(PersistError::Corrupt);
        }
        validate(&self.entry, &image)?;
        image.mls.sort_by(|left, right| left.0.cmp(&right.0));
        Ok((self.entry.id, image))
    }
}

fn image_scope(generation: u64, revision: u64, identity: &str) -> crate::RecordScope<'_> {
    crate::RecordScope {
        generation,
        revision,
        identity,
        family: "protocol_retained_image_v1",
    }
}

fn validate(entry: &RetainedImageEntry, image: &GroupImage) -> Result<(), PersistError> {
    let id = &entry.id;
    let valid_kind = match id.kind {
        RetainedImageKind::Snapshot => {
            entry.checkpoint_epoch.is_none() && image.checkpoint_epoch.is_none()
        }
        RetainedImageKind::Checkpoint => {
            !image.full_messages
                && entry.checkpoint_epoch
                    == Some(image.checkpoint_epoch.unwrap_or(image.group.epoch))
        }
    };
    if id.group != image.group.id
        || !valid_kind
        || (!image.full_messages && image.messages.is_some())
        || (!cfg!(mdk_selected_queries) && image.full_messages && image.messages.is_none())
        || image.full_messages != image.queued.is_some()
        || image.arrival_ordinals.as_ref().is_some_and(|positions| {
            image.messages.as_ref().is_none_or(|rows| positions.len() != rows.len())
                || positions.first() == Some(&0)
                || positions.windows(2).any(|pair| pair[0] >= pair[1])
        })
        || image
            .messages
            .iter()
            .flatten()
            .any(|message| message.group_id != id.group)
        || image
            .queued
            .iter()
            .flatten()
            .any(|intent| intent.group_id != id.group)
    {
        return Err(PersistError::Corrupt);
    }
    let mut messages = HashSet::new();
    if image
        .messages
        .iter()
        .flatten()
        .any(|row| !messages.insert(&row.id))
    {
        return Err(PersistError::Corrupt);
    }
    let mut queued = HashSet::new();
    if image
        .queued
        .iter()
        .flatten()
        .any(|row| !queued.insert(&row.id))
    {
        return Err(PersistError::Corrupt);
    }
    let mut keys = HashSet::new();
    for (key, _) in &image.mls {
        if !keys.insert(key)
            || !crate::openmls_keys::group_owns(key, &id.group)
                .map_err(|_| PersistError::Corrupt)?
        {
            return Err(PersistError::Corrupt);
        }
    }
    Ok(())
}

impl MemoryMdkStorage {
    #[cfg(mdk_selected_queries)]
    pub fn capture_partitioned_image(&self, group: &GroupId, name: &str) -> StorageResult<RetainedImageRecord> {
        let mut bag = self.lock()?;
        bag.require_image_scope(group)?;
        if bag.state.message_overlay.is_none() {
            return Err(StorageError::Backend("partitioned image requires a scoped message view".into()));
        }
        let key = SnapKey { group: group.clone(), name: name.into() };
        if !bag.state.snapshots.contains_key(&key)
            && bag.state.snapshots.keys().filter(|item| item.group == *group).count() >= MAX_SNAPSHOTS_PER_GROUP
        {
            return Err(StorageError::Capacity("group snapshot limit reached".into()));
        }
        let mut image = bag.state.capture_image(&self.shared.mls, group, true, true)?;
        image.messages = None;
        RetainedImageRecord::new(RetainedImageId {
            kind: RetainedImageKind::Snapshot,
            group: group.clone(),
            name: name.to_owned(),
        }, &image).map_err(|error| StorageError::Corruption(error.to_string()))
    }

    #[cfg(mdk_selected_queries)]
    pub fn validate_partitioned_image_installation(&self, group: &GroupId, name: &str) -> StorageResult<()> {
        let bag = self.lock()?;
        let key = SnapKey { group: group.clone(), name: name.into() };
        let image = bag.state.snapshots.get(&key)
            .ok_or_else(|| StorageError::SnapshotMissing(name.into()))?.image.as_ref()
            .ok_or_else(|| StorageError::Corruption("snapshot body is missing".into()))?;
        if !image.full_messages || image.installation.is_none() {
            return Err(StorageError::Backend("partitioned rollback requires an image bound to the current installation".into()));
        }
        bag.state.validate_image_installation(group, image)
    }

    #[cfg(mdk_selected_queries)]
    pub fn restore_partitioned_image(
        &self, group: &GroupId, name: &str, messages: usize,
        mut contains: impl FnMut(&MessageId) -> StorageResult<bool>,
    ) -> StorageResult<()> {
        use cgka_traits::storage::StorageProvider;
        self.with_transaction(|store| {
            store.validate_partitioned_image_installation(group, name)?;
            store.project_partitioned_message_count(group, messages)?;
            let mut bag = store.lock()?;
            bag.require_image_scope(group)?;
            let key = SnapKey { group: group.clone(), name: name.into() };
            let slot = bag.state.snapshots.get(&key)
                .ok_or_else(|| StorageError::SnapshotMissing(name.into()))?;
            let image = slot.image.clone().ok_or_else(|| StorageError::Corruption("snapshot body is missing".into()))?;
            let mut restored = (*image).clone();
            restored.messages = None;
            restored.arrival_ordinals = None;
            let mut keep = HashSet::new();
            for entry in bag.state.authorities.iter().filter(|entry| &entry.group_id == group) {
                if contains(&entry.message_id)? {
                    keep.insert(entry.message_id.clone());
                }
            }
            bag.state.authorities.retain(|entry| &entry.group_id != group || keep.contains(&entry.message_id));
            bag.state.restore_image(&store.shared.mls, group, &restored, true)
        })
    }

    /// Open an owned operation view. The authenticated directory and supplied
    /// bodies must be read from the same authority revision by the host.
    pub fn from_retained_image_base(
        authority: RetainedImageAuthority<'_>,
        base: VerifiedRetainedImageBase<'_>,
        directories: Vec<VerifiedRetainedImageDirectory<'_>>,
        records: Vec<VerifiedRetainedImageRecord<'_>>,
        journal: Vec<crate::PreparedPublication>,
    ) -> Result<Self, PersistError> {
        Self::open_retained_scope(authority, base, directories, records, journal, None)
    }

    pub fn open_retained_scope(
        authority: RetainedImageAuthority<'_>,
        base: VerifiedRetainedImageBase<'_>,
        directories: Vec<VerifiedRetainedImageDirectory<'_>>,
        records: Vec<VerifiedRetainedImageRecord<'_>>,
        journal: Vec<crate::PreparedPublication>,
        live: Option<LiveProtocolView>,
    ) -> Result<Self, PersistError> {
        if !base.authority.same_view(authority) {
            return Err(PersistError::Corrupt);
        }
        let base = base.base;
        let mut document = base.protocol_without_retained_images;
        if !document.state.snapshots.is_empty()
            || !document.state.checkpoints.is_empty()
            || !document.state.journal.is_empty()
        {
            return Err(PersistError::Corrupt);
        }
        if live.is_some() && (!document.state.messages.is_empty() || !document.state.mls.is_empty()
            || !document.state.pending_events.is_empty() || !document.state.processed.is_empty()
            || !document.state.ingress.is_empty()) {
            return Err(PersistError::Corrupt);
        }
        document.set_publications(journal);
        let storage = Self::from_document(document)?;
        let live_scopes = if let Some(live) = live {
            let groups = {
                let bag = storage.lock().map_err(|_| PersistError::Busy)?;
                bag.state.groups.keys().cloned().collect::<HashSet<_>>()
            };
            let mut keys = HashSet::new();
            let rows = live.openmls.into_iter().map(|row| {
                let (_, owner) = row.classify()?;
                if !keys.insert(row.key_hex.clone()) || owner.is_some_and(|group| !live.open_groups.contains(&group)) {
                    return Err(PersistError::Corrupt);
                }
                row.decode()
            }).collect::<Result<Vec<_>, _>>()?;
            crate::import_mls(&storage.shared.mls, rows).map_err(|_| PersistError::Corrupt)?;
            let mut groups = groups;
            groups.extend(live.open_groups.iter().cloned());
            let scopes = groups.into_iter().map(|group| {
                let count = live.group_counts.get(&hex::encode(group.as_slice())).copied().unwrap_or(0);
                (group, count)
            });
            storage.bind_live_message_ledger(scopes, live.last_arrival).map_err(|_| PersistError::Corrupt)?;
            let mut ids = HashSet::new();
            for event in &live.outputs {
                let (group, id) = crate::state::event_ids(event).map_err(|_| PersistError::Corrupt)?;
                if group != live.output_group || !ids.insert(id) {
                    return Err(PersistError::Corrupt);
                }
            }
            storage.lock().map_err(|_| PersistError::Busy)?.state.pending_events = live.outputs;
            Some((live.open_groups, live.output_group))
        } else {
            None
        };
        {
            let mut bag = storage.lock().map_err(|_| PersistError::Busy)?;
            let mut overlay = Overlay::default();
            overlay.binding = base.binding;
            if let Some((groups, output_group)) = live_scopes {
                overlay.live_groups = Some(groups);
                overlay.output_group = Some(output_group);
            }
            let mut committed_images = HashMap::new();
            for VerifiedRetainedImageDirectory {
                authority: directory_authority,
                directory: RetainedImageDirectory { group, entries },
            } in directories
            {
                if !directory_authority.same_view(authority) || !overlay.scopes.insert(group) {
                    return Err(PersistError::Corrupt);
                }
                for member in entries {
                    let entry = &member.entry;
                    slots_mut(&mut bag.state, entry.id.kind).insert(
                        entry.id.key(),
                        ImageSlot {
                            checkpoint_epoch: entry.checkpoint_epoch,
                            image: None,
                        },
                    );
                    committed_images.insert(entry.id.clone(), member);
                }
            }
            for VerifiedRetainedImageRecord {
                authority: body_authority,
                member,
                record,
            } in records
            {
                if !body_authority.same_view(authority) {
                    return Err(PersistError::Corrupt);
                }
                let epoch = record.entry.checkpoint_epoch;
                let (id, image) = record.decode()?;
                if committed_images.remove(&id).as_ref() != Some(&member) {
                    return Err(PersistError::Corrupt);
                }
                let slot = slots_mut(&mut bag.state, id.kind)
                    .get_mut(&id.key())
                    .ok_or(PersistError::Corrupt)?;
                if slot.checkpoint_epoch != epoch || slot.image.is_some() {
                    return Err(PersistError::Corrupt);
                }
                slot.image = Some(std::sync::Arc::new(image));
            }
            bag.state.edited_publications = Some(Default::default());
            bag.state.retained = Some(overlay);
        }
        Ok(storage)
    }

    pub fn require_live_group(&self, group: &GroupId) -> StorageResult<()> {
        let bag = self.lock()?;
        if !bag.state.groups.contains_key(group) {
            return Err(StorageError::NotFound);
        }
        if bag.state.retained.as_ref().and_then(|overlay| overlay.live_groups.as_ref())
            .is_some_and(|groups| !groups.contains(group))
        {
            return self.refuse_message_operation("group is outside the live protocol view");
        }
        Ok(())
    }

    #[cfg(mdk_selected_queries)]
    pub fn require_provisional_live_group(&self, group: &GroupId) -> StorageResult<()> {
        let bag = self.lock()?;
        let admitted = bag.state.retained.as_ref().is_some_and(|view| {
            view.output_group.as_ref() == Some(group)
                && view.scopes.contains(group)
                && view.live_groups.as_ref().is_some_and(|groups| groups.contains(group))
        });
        if !admitted || bag.state.message_overlay.is_none() || bag.state.groups.contains_key(group) {
            return Err(StorageError::Backend("creation requires a provisional group scope".into()));
        }
        Ok(())
    }

    pub fn require_live_output_group(&self, group: &GroupId) -> StorageResult<()> {
        if self.lock()?.state.retained.as_ref().and_then(|overlay| overlay.output_group.as_ref())
            .is_some_and(|selected| selected != group)
        {
            return self.refuse_message_operation("output is outside the live protocol view");
        }
        Ok(())
    }

    pub fn needs_retained_image(&self) -> StorageResult<bool> {
        Ok(self.lock()?.retained_read_failed)
    }

    #[cfg(mdk_selected_queries)]
    pub fn requested_welcome_target(&self) -> StorageResult<Option<GroupId>> {
        Ok(self.lock()?.welcome_target.clone())
    }

    #[cfg(mdk_selected_queries)]
    pub(crate) fn require_scoped_welcome_target(&self, id: &GroupId) -> StorageResult<()> {
        let mut bag = self.lock()?;
        if bag.state.retained.as_ref().and_then(|view| view.output_group.as_ref()).is_some_and(|group| group != id) {
            // Routing evidence survives the native rollback but is never committed.
            bag.welcome_target = Some(id.clone());
            return Err(StorageError::Backend("Welcome requires its selected group scope".into()));
        }
        Ok(())
    }

    pub fn retained_image_commit(&self) -> Result<RetainedImageCommit, PersistError> {
        let bag = self.lock().map_err(|_| PersistError::Busy)?;
        if !bag.frames.is_empty() || bag.retained_read_failed {
            return Err(PersistError::Busy);
        }
        let overlay = bag.state.retained.as_ref().ok_or(PersistError::Corrupt)?;
        let mut edits = Vec::with_capacity(overlay.edits.len());
        for id in &overlay.edits {
            let edit = match slots(&bag.state, id.kind).get(&id.key()) {
                Some(slot) => RetainedImageEdit::Put(Box::new(RetainedImageRecord::new(
                    id.clone(),
                    slot.image.as_deref().ok_or(PersistError::Corrupt)?,
                )?)),
                None => RetainedImageEdit::Delete(id.clone()),
            };
            edits.push(edit);
        }
        let mls = crate::export_mls(&self.shared.mls).map_err(|_| PersistError::Capacity)?;
        let publications =
            crate::PublicationChanges::capture(&bag.state).ok_or(PersistError::Corrupt)?;
        let bound = bag.state.message_overlay.is_some();
        if bound && !bag.state.messages.is_empty() {
            return Err(PersistError::Corrupt);
        }
        let live_openmls = bound.then(|| mls.iter().map(|(key, value)| LiveOpenMlsRecord {
            key_hex: hex::encode(key),
            value_hex: hex::encode(value),
        }).collect());
        let mut state = bag.state.save_inner(if bound { &[] } else { &mls }, false, false)?;
        let live_outputs = if bound { std::mem::take(&mut state.pending_events) } else { Vec::new() };
        Ok(RetainedImageCommit {
            publications,
            live_openmls,
            live_outputs,
            live_processed: if bound { take_processed(&mut state) } else { Vec::new() },
            live_ingress: if bound { std::mem::take(&mut state.ingress) } else { Vec::new() },
            processed_wipes: overlay.processed_wipes.clone(),
            base: RetainedImageBase {
                binding: overlay.binding,
                protocol_without_retained_images: Document {
                    format: crate::persist::FORMAT_VERSION,
                    state,
                },
            },
            edits,
        })
    }
}

pub(crate) fn slots(state: &State, kind: RetainedImageKind) -> &HashMap<SnapKey, ImageSlot> {
    match kind {
        RetainedImageKind::Snapshot => &state.snapshots,
        RetainedImageKind::Checkpoint => &state.checkpoints,
    }
}

pub(crate) fn slots_mut(
    state: &mut State,
    kind: RetainedImageKind,
) -> &mut HashMap<SnapKey, ImageSlot> {
    match kind {
        RetainedImageKind::Snapshot => &mut state.snapshots,
        RetainedImageKind::Checkpoint => &mut state.checkpoints,
    }
}

impl super::Bag {
    pub(crate) fn require_image_scope(&mut self, group: &GroupId) -> StorageResult<()> {
        if self
            .state
            .retained
            .as_ref()
            .is_some_and(|overlay| !overlay.scopes.contains(group))
        {
            return Err(self.unloaded_image());
        }
        Ok(())
    }

    pub(crate) fn unloaded_image(&mut self) -> StorageError {
        // This bit is deliberately outside State and cannot be undone by an
        // engine savepoint or swallowed by an engine recovery branch.
        self.retained_read_failed = true;
        StorageError::Backend("retained image dependency was not loaded".into())
    }

    pub(crate) fn record_image_edit(&mut self, kind: RetainedImageKind, key: SnapKey) {
        if let Some(overlay) = &mut self.state.retained {
            overlay.edits.insert(RetainedImageId {
                kind,
                group: key.group,
                name: key.name,
            });
        }
    }

    pub(crate) fn release_group_images(&mut self, group: &GroupId) -> StorageResult<()> {
        self.require_image_scope(group)?;
        if self.state.retained.is_some() {
            for kind in [RetainedImageKind::Snapshot, RetainedImageKind::Checkpoint] {
                let keys: Vec<_> = slots(&self.state, kind)
                    .keys()
                    .filter(|key| &key.group == group)
                    .cloned()
                    .collect();
                for key in keys {
                    self.record_image_edit(kind, key);
                }
            }
        }
        Ok(())
    }
}
