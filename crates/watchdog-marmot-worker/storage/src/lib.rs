//! In-memory [`cgka_traits::StorageProvider`] with a sealed snapshot.
//!
//! Official MDK storage is SQLCipher. That stack does not build for
//! `wasm32-unknown-unknown`. This provider implements the same synchronous
//! contract in memory. A Durable Object commits the sealed snapshot only after
//! an operation returns, and only before the ciphertext is published.
//!
//! `StorageProvider::backend` returns [`cgka_traits::Backend::Sqlite`] because
//! that enum has no other variant. The engine does not choose behavior from it.
//! This store is not SQLCipher.

mod openmls_keys;
mod persist;
mod message_query;
mod message_overlay;
pub use message_overlay::{MessageMutation, MessageRead, MessageReadResult, OrderedMessage, SupersessionDraft, with_message_reader};
pub use message_query::{MessageContent, MessageQuery, MessageSelection, message_content};
mod retained_images;
mod state;
pub use state::MAX_INGRESS_MARKERS;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

use cgka_traits::app_event::PendingAppMessageAuthority;
use cgka_traits::convergence_pass::DurableConvergencePass;
use cgka_traits::engine::GroupEvent;
use cgka_traits::group::{DisbandTombstone, Group, InvitationAdmission};
use cgka_traits::maintenance::{
    DurableGroupEvolution, DurableTransportFanout, GroupMaintenanceState, KeyPackageLifecycleState,
    MaintenanceObligation, PeriodicMaintenancePolicy,
};
use cgka_traits::message::{DeferredMessageMetadata, MessageRecord, MessageState};
use cgka_traits::storage::{
    AccountDeviceHistoryKey, AccountDeviceSignerBinding, ChangeNotDelivered, CommittedMembers,
    CommittedRoster, CommittedRosterStorage, CommittedRosterWrite, ConvergencePassStorage,
    ConvergencePolicyStorage, DeferredPeelGeneration, DeferredPeelGenerationStorage,
    DeviceGroupWelcomeExpectation, DeviceGroupWelcomeStorage, DisbandCandidate,
    DisbandCandidateStorage, DisbandRequest, DisbandRequestStorage, DisbandTombstoneStorage,
    GroupStateCheckpointRef, GroupStorage, KeyPackageBundleStorage, LeaveRequest,
    LeaveRequestStorage, MaintenanceStorage, MemberValidationCacheStorage, MessageStorage,
    OpenMlsContentFilter, OutboundFanoutStorage, OutboundIntentStorage, OwnCommitIntent,
    QueuedOutboundIntent, StorageError, StorageProvider, StorageResult, StoredKeyPackageBundle,
    TransportGroupRoute, WelcomeStorage,
};
use cgka_traits::welcome::PendingWelcome;
use cgka_traits::{Backend, CapabilityRequirement, EpochId, Feature, GroupId, MemberId, MessageId};
use openmls_memory_storage::MemoryStorage;
use openmls_traits::storage::CURRENT_VERSION;
use openmls_traits::storage::StorageProvider as OpenMlsStorageProvider;
use zeroize::Zeroizing;

pub use persist::{Document, RecordCipher, RecordCommitment, RecordScope, MAX_DOCUMENT_BYTES, PersistError, SealBinding, open_sealed, open_sealed_with_size, seal, split_sealed, verify_split_protocol};

use state::{
    Forgotten, GroupImage, ImageSlot, SnapKey, State, export_mls, import_mls, is_key_package_storage_key,
};

pub use retained_images::{
    LiveOpenMlsRecord, LiveProtocolRecords, LiveProtocolView,
    RetainedImageAuthority, RetainedImageBase, RetainedImageCommit, RetainedImageDirectory, RetainedImageEdit,
    RetainedImageEntry, RetainedImageId, RetainedImageKind, RetainedImageMember, RetainedImageRecord,
    VerifiedRetainedImageBase, VerifiedRetainedImageDirectory, VerifiedRetainedImageRecord,
};

pub use state::event_ids as pending_output_identity;
pub use state::{
    HistoryManifest,
    AccountBinding, ConversationMigration, MembershipIntent, ObservedLeaf, OperationTombstone, PreparedPublication, PublicationRecord, is_terminal_push_target,
    RosterTransition, ServerRelays, StoredWake, SyncCursor,
};

pub const KEY_PACKAGE_OPERATION: &str = "key-package";
pub const KEY_PACKAGE_RECOVERY: &str = "key-package:recovery";

const KEY_PACKAGE_LABEL: &[u8] = b"KeyPackage";

struct Frame {
    state: State,
    mls: Vec<(Vec<u8>, Vec<u8>)>,
    hooks_len: usize,
}

struct Bag {
    state: State,
    frames: Vec<Frame>,
    retained_read_failed: bool,
    #[cfg(mdk_selected_queries)]
    welcome_target: Option<GroupId>,
    hooks: Vec<Box<dyn FnOnce() + Send + 'static>>,
}

struct Shared {
    bag: Mutex<Bag>,
    mls: MemoryStorage,
    message_read_failed: std::sync::atomic::AtomicBool,
}

/// Account-device store shared by an engine and the code that seals it.
#[derive(Clone)]
pub struct MemoryMdkStorage {
    shared: Arc<Shared>,
    startup_outputs: Option<StartupOutputs>,
    #[cfg(mdk_selected_queries)]
    startup_group: Option<GroupId>,
    #[cfg(mdk_selected_queries)]
    replay_slices: bool,
}

/// The canonical engine is opened either without prior output, or with
/// one explicit group page that the host owns until exact acknowledgement.
#[derive(Clone)]
enum StartupOutputs {
    Skip,
    Group(GroupId, usize),
}

pub const STARTUP_OUTPUT_PAGE: usize = 32;

#[derive(Clone, Copy, serde::Serialize)]
pub struct CapacityReading {
    pub used: usize,
    pub limit: usize,
}

impl CapacityReading {
    pub fn new(used: usize, limit: usize) -> Self {
        Self { used, limit }
    }

    pub fn approaching_limit(self) -> bool {
        self.used.saturating_mul(5) >= self.limit.saturating_mul(4)
    }
}

#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicationDebt {
    pub unresolved_bytes: usize,
    pub oldest_unresolved_age_ms: Option<u64>,
    pub welcome_operations: usize,
    pub welcome_records: usize,
    pub welcome_operation_bytes: usize,
}

/// Application journal after a scoped commit. Only edited publications carry
/// bodies. Ordered identities describe the authoritative inventory.
pub struct PublicationChanges {
    pub order: Vec<String>,
    pub edited: HashMap<String, PreparedPublication>,
    pub unresolved: usize,
    pub retirable: usize,
}

impl PublicationChanges {
    fn capture(state: &State) -> Option<Self> {
        state.edited_publications.as_ref().map(|edited| {
            let mut changes = PublicationChanges {
                order: Vec::with_capacity(state.journal.len()),
                edited: HashMap::new(),
                unresolved: 0,
                retirable: 0,
            };
            for row in &state.journal {
                changes.order.push(row.alert_id.clone());
                if edited.contains(&row.alert_id) {
                    changes.edited.insert(row.alert_id.clone(), row.clone());
                }
                if !row.settled() {
                    changes.unresolved += 1;
                } else if row.operation_kind != "welcome" {
                    changes.retirable += 1;
                }
            }
            changes
        })
    }

    pub fn all(rows: Vec<PreparedPublication>) -> Self {
        let unresolved = rows.iter().filter(|row| !row.settled()).count();
        let retirable = rows.iter().filter(|row| row.operation_kind != "welcome" && row.settled()).count();
        Self {
            order: rows.iter().map(|row| row.alert_id.clone()).collect(),
            edited: rows.into_iter().map(|row| (row.alert_id.clone(), row)).collect(),
            unresolved,
            retirable,
        }
    }
}

#[derive(Default)]
struct ByteCount(usize);

impl std::io::Write for ByteCount {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 += bytes.len();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn peak_per_group<'a>(groups: impl Iterator<Item = &'a GroupId>) -> usize {
    let mut counts = HashMap::new();
    for group in groups {
        *counts.entry(group).or_insert(0) += 1;
    }
    counts.into_values().max().unwrap_or(0)
}

impl MemoryMdkStorage {
    pub fn empty() -> Self {
        Self {
            shared: Arc::new(Shared {
                bag: Mutex::new(Bag {
                    state: State::new(),
                    frames: Vec::new(),
                    retained_read_failed: false,
                    #[cfg(mdk_selected_queries)]
                    welcome_target: None,
                    hooks: Vec::new(),
                }),
                mls: MemoryStorage::default(),
                message_read_failed: Default::default(),
            }),
            startup_outputs: None,
            #[cfg(mdk_selected_queries)]
            startup_group: None,
            #[cfg(mdk_selected_queries)]
            replay_slices: false,
        }
    }

    pub fn scoped_startup(&self, output_group: Option<(&GroupId, usize)>) -> Self {
        let mut storage = self.clone();
        storage.startup_outputs = Some(output_group.map_or(StartupOutputs::Skip, |(group, count)| {
            StartupOutputs::Group(group.clone(), count.min(STARTUP_OUTPUT_PAGE))
        }));
        storage
    }

    #[cfg(mdk_selected_queries)]
    pub fn scoped_group_startup(&self, group: &GroupId) -> Self {
        let mut storage = self.scoped_startup(None);
        storage.startup_group = Some(group.clone());
        storage
    }

    #[cfg(mdk_selected_queries)]
    pub fn scoped_replay_slices(mut self) -> Self {
        self.replay_slices = true;
        self
    }

    pub fn owns_pending_output(&self, event: &GroupEvent) -> StorageResult<bool> {
        Ok(self.lock()?.state.pending_events.contains(event))
    }

    pub fn has_pending_group_output(&self, group: &GroupId) -> StorageResult<bool> {
        Ok(self.lock()?.state.pending_events.iter().any(|event| {
            state::event_ids(event).is_ok_and(|(owner, _)| &owner == group)
        }))
    }

    pub fn scoped_output_page(&self, group: &GroupId) -> StorageResult<(Vec<GroupEvent>, bool)> {
        self.output_prefix(group, STARTUP_OUTPUT_PAGE)
    }

    fn output_prefix(&self, group: &GroupId, count: usize) -> StorageResult<(Vec<GroupEvent>, bool)> {
        let bag = self.lock()?;
        let mut events = bag.state.pending_events.iter().filter(|event| {
            state::event_ids(event).is_ok_and(|(owner, _)| &owner == group)
        });
        let page = events.by_ref().take(count).cloned().collect();
        Ok((page, events.next().is_some()))
    }

    pub fn from_document(document: Document) -> Result<Self, PersistError> {
        let (state, mls) = State::load(document.state)?;
        let storage = Self::empty();
        {
            let mut bag = storage.lock().map_err(|_| PersistError::Busy)?;
            bag.state = state;
        }
        import_mls(&storage.shared.mls, mls).map_err(|_| PersistError::Corrupt)?;
        Ok(storage)
    }

    pub fn to_document(&self) -> Result<Document, PersistError> {
        self.document(true)
    }

    pub fn to_protocol_document(&self) -> Result<Document, PersistError> {
        self.document(false)
    }

    /// Consume only the versions the host projected in this transaction.
    /// The engine can upgrade a pending event after the host reads it.
    pub fn acknowledge_projected_application_events(
        &self,
        events: &[GroupEvent],
    ) -> StorageResult<()> {
        let mut projected = HashMap::<_, Vec<_>>::new();
        for (id, event) in events.iter().filter_map(|event| pending_event_id(event).map(|id| (id, event))) {
            projected.entry(id).or_default().push(event);
        }
        if projected.is_empty() {
            return Ok(());
        }
        self.mutate(|state| {
            state.pending_events.retain(|pending| {
                !pending_event_id(pending)
                    .and_then(|id| projected.get(id))
                    .is_some_and(|versions| versions.contains(&pending))
            });
            Ok(())
        })
    }

    fn document(&self, include_journal: bool) -> Result<Document, PersistError> {
        let bag = self.lock().map_err(|_| PersistError::Busy)?;
        if !bag.frames.is_empty() {
            return Err(PersistError::Busy);
        }
        let mls = export_mls(&self.shared.mls).map_err(|_| PersistError::Capacity)?;
        Ok(Document {
            format: persist::FORMAT_VERSION,
            state: bag.state.save(&mls, include_journal)?,
        })
    }

    pub fn capacity_usage(&self) -> StorageResult<[(&'static str, CapacityReading); 8]> {
        let bag = self.lock()?;
        let state = &bag.state;
        let mls = self.shared.mls.values.read()
            .map_err(|_| StorageError::Backend("openmls storage lock failed".into()))?;
        let reading = CapacityReading::new;
        Ok([
            ("groups", reading(state.groups.len(), state::MAX_GROUPS)),
            ("messagesPerGroup", reading(
                state.message_overlay.as_ref().map_or_else(
                    || peak_per_group(state.messages.iter().map(|item| &item.group_id)),
                    |overlay| overlay.groups.values().copied().max().unwrap_or(0),
                ),
                if state.message_overlay.is_some() { usize::MAX } else { state::MAX_MESSAGES_PER_GROUP },
            )),
            (if state.message_overlay.is_some() { "openedMlsEntries" } else { "mlsEntries" },
                reading(mls.len(), state::MAX_MLS_ENTRIES)),
            ("snapshotsPerGroup", reading(
                peak_per_group(state.snapshots.keys().map(|key| &key.group)),
                state::MAX_SNAPSHOTS_PER_GROUP,
            )),
            ("checkpointsPerGroup", reading(
                peak_per_group(state.checkpoints.keys().map(|key| &key.group)),
                state::MAX_SNAPSHOTS_PER_GROUP,
            )),
            ("activeJournal", reading(state.journal.len(), state::MAX_ACTIVE_JOURNAL)),
            ("unresolvedJournal", reading(
                state.journal.iter().filter(|row| !row.settled()).count(),
                state::MAX_ACTIVE_JOURNAL,
            )),
            ("targetJournal", reading(state.journal.len(), state::MAX_JOURNAL)),
        ])
    }

    /// Sample only the bounded active journal. Count the uncompressed JSON
    /// row encoding without retaining or returning any serialized material.
    pub fn publication_debt(&self, now_ms: u64) -> StorageResult<PublicationDebt> {
        let bag = self.lock()?;
        let mut result = PublicationDebt::default();
        for row in &bag.state.journal {
            let unresolved = !row.settled();
            let welcome = row.operation_kind == "welcome";
            if !unresolved && !welcome {
                continue;
            }
            let mut size = ByteCount::default();
            serde_json::to_writer(&mut size, row)
                .map_err(|_| StorageError::Backend("publication size sampling failed".into()))?;
            if unresolved {
                result.unresolved_bytes += size.0;
                if row.started_at_ms != 0 {
                    result.oldest_unresolved_age_ms = result.oldest_unresolved_age_ms.max(
                        Some(now_ms.saturating_sub(row.started_at_ms)),
                    );
                }
            }
            if welcome {
                result.welcome_operations += 1;
                result.welcome_records += row.welcomes.len().max(1);
                result.welcome_operation_bytes += size.0;
            }
        }
        Ok(result)
    }

    pub fn account_secret(&self) -> Option<[u8; 32]> {
        self.lock().ok().and_then(|bag| {
            bag.state.account_secret.as_ref().and_then(|secret| {
                secret.as_slice().try_into().ok()
            })
        })
    }

    pub fn set_account_secret(&self, secret: &[u8; 32]) -> StorageResult<()> {
        self.mutate(|state| {
            if let Some(existing) = &state.account_secret {
                if existing.as_slice() != secret {
                    return Err(StorageError::Backend(
                        "account secret is already bound".into(),
                    ));
                }
                return Ok(());
            }
            state.account_secret = Some(Zeroizing::new(secret.to_vec()));
            Ok(())
        })
    }

    pub fn revision(&self) -> StorageResult<u64> {
        Ok(self.lock()?.state.revision)
    }

    pub fn revision_after(&self, floor: u64) -> StorageResult<u64> {
        self.mutate(|state| {
            if state.revision <= floor {
                state.revision = floor.checked_add(1)
                    .ok_or_else(|| StorageError::Backend("account revision exhausted".into()))?;
            }
            Ok(state.revision)
        })
    }

    pub fn bump_revision(&self) -> StorageResult<u64> {
        self.mutate(|state| {
            state.revision = state.revision.saturating_add(1);
            Ok(state.revision)
        })
    }

    pub fn publications(&self) -> StorageResult<Vec<PreparedPublication>> {
        Ok(self.lock()?.state.journal.clone())
    }

    pub fn journal_len(&self) -> StorageResult<usize> {
        Ok(self.lock()?.state.journal.len())
    }

    pub fn publication(&self, alert_id: &str) -> StorageResult<Option<PreparedPublication>> {
        Ok(self
            .lock()?
            .state
            .journal
            .iter()
            .find(|row| row.alert_id == alert_id)
            .cloned())
    }

    pub fn put_publication(&self, mut publication: PreparedPublication) -> StorageResult<()> {
        self.mutate(|state| {
            if !state.tombstones_indexed
                && state.tombstone_high_water > state.operation_tombstones.len() as u64
            {
                return Err(StorageError::Backend(
                    "deduplication state is not loaded".into(),
                ));
            }
            if let Some(existing) = state
                .operation_tombstones
                .iter()
                .find(|row| row.alert_id == publication.alert_id)
            {
                if existing.payload_sha256 != publication.payload_sha256
                    || existing.group_id != publication.group_id
                    || existing.operation_kind != publication.operation_kind
                {
                    return Err(StorageError::Backend(
                        "operation id is already bound to a different group, payload, or ciphertext"
                            .into(),
                    ));
                }
                return Err(StorageError::Backend(
                    "operation is retired and cannot be encrypted again".into(),
                ));
            }
            let in_journal = state
                .journal
                .iter()
                .any(|row| row.alert_id == publication.alert_id);
            if !in_journal
                && matches!(publication.alert_id.as_str(), KEY_PACKAGE_OPERATION | KEY_PACKAGE_RECOVERY)
                && publication.operation_kind != "key_package"
            {
                return Err(StorageError::Backend(
                    "operation id is reserved for KeyPackage maintenance".into(),
                ));
            }
            let consulted = state
                .history_consulted
                .iter()
                .any(|id| id == &publication.alert_id);
            if state.tombstones_indexed && !in_journal && !consulted {
                return Err(StorageError::Backend(
                    "deduplication state was not consulted".into(),
                ));
            }
            if let Some(existing) = state
                .journal
                .iter()
                .find(|row| row.alert_id == publication.alert_id)
            {
                if existing.payload_sha256 != publication.payload_sha256
                    || existing.group_id != publication.group_id
                    || existing.operation_kind != publication.operation_kind
                    || existing.message != publication.message
                {
                    return Err(StorageError::Backend(
                        "operation id is already bound to a different group, payload, or ciphertext"
                            .into(),
                    ));
                }
            }
            if publication.recipient_hex.is_empty() {
                publication.recipient_hex = state.binding.recipient_hex.clone();
            }
            let protected = publication.alert_id.clone();
            if let Some(edited) = &mut state.edited_publications {
                edited.insert(protected.clone());
            }
            upsert_alert(&mut state.journal, publication);
            trim_journal(state, &protected)?;
            Ok(())
        })
    }

    pub fn tombstone(&self, alert_id: &str) -> StorageResult<Option<OperationTombstone>> {
        Ok(self
            .lock()?
            .state
            .operation_tombstones
            .iter()
            .find(|row| row.alert_id == alert_id)
            .cloned())
    }

    pub fn welcome_publication(&self) -> StorageResult<Option<PreparedPublication>> {
        let binding = self.binding()?;
        match binding.group_id_hex {
            Some(group) => self.welcome_publication_for_group(&group),
            None => Ok(None),
        }
    }

    pub fn welcome_publication_for_group(&self, group: &str) -> StorageResult<Option<PreparedPublication>> {
        Ok(self
            .lock()?
            .state
            .journal
            .iter()
            .find(|row| row.operation_kind == "welcome" && hex::encode(row.group_id.as_slice()) == group)
            .cloned())
    }

    pub fn group_has_unsettled_publications(&self, group: &str) -> StorageResult<bool> {
        Ok(self.lock()?.state.journal.iter().any(|row| {
            hex::encode(row.group_id.as_slice()) == group && !row.settled()
        }))
    }

    pub fn export_tombstones(&self) -> StorageResult<Vec<OperationTombstone>> {
        Ok(self.lock()?.state.operation_tombstones.clone())
    }

    /// Load the SQL operation index and keep it out of the next sealed snapshot.
    /// Fewer rows than the snapshot high-water mark fails closed.
    pub fn install_indexed_tombstones(
        &self,
        rows: Vec<OperationTombstone>,
    ) -> StorageResult<()> {
        self.mutate(|state| {
            let mut merged = rows;
            for existing in std::mem::take(&mut state.operation_tombstones) {
                if !merged.iter().any(|row| row.alert_id == existing.alert_id) {
                    merged.push(existing);
                }
            }
            if (merged.len() as u64) < state.tombstone_high_water {
                return Err(StorageError::Backend(
                    "deduplication state is incomplete".into(),
                ));
            }
            state.tombstone_high_water = merged.len() as u64;
            state.operation_tombstones = merged;
            state.tombstones_indexed = true;
            for row in &state.operation_tombstones {
                if !state.history_consulted.iter().any(|id| id == &row.alert_id) {
                    state.history_consulted.push(row.alert_id.clone());
                }
            }
            Ok(())
        })
    }

    /// Use per-operation lookups. Existing snapshot tombstones are staged once.
    pub fn enable_incremental_history(&self) -> StorageResult<()> {
        self.mutate(|state| {
            if state.tombstones_indexed {
                return Ok(());
            }
            state.pending_tombstones = state.operation_tombstones.clone();
            state.tombstones_indexed = true;
            Ok(())
        })
    }

    /// Require an authenticated indexed lookup before preparing a new operation.
    pub fn require_history_consulted(&self, operation: &str) -> StorageResult<()> {
        let bag = self.lock()?;
        let state = &bag.state;
        if state.tombstones_indexed && !state.history_consulted.iter().any(|id| id == operation) {
            return Err(StorageError::Backend("deduplication state was not consulted".into()));
        }
        Ok(())
    }

    /// Record the result of one indexed lookup. `None` means the id is absent.
    pub fn consult_history(
        &self,
        alert_id: &str,
        found: Option<OperationTombstone>,
    ) -> StorageResult<()> {
        self.mutate(|state| {
            if !state.history_consulted.iter().any(|id| id == alert_id) {
                state.history_consulted.push(alert_id.to_owned());
            }
            let Some(found) = found else {
                return Ok(());
            };
            if found.alert_id != alert_id {
                return Err(StorageError::Backend(
                    "historical record does not match the requested operation".into(),
                ));
            }
            if let Some(existing) = state
                .operation_tombstones
                .iter()
                .find(|row| row.alert_id == alert_id)
            {
                if existing.payload_sha256 != found.payload_sha256
                    || existing.group_id != found.group_id
                    || existing.operation_kind != found.operation_kind
                {
                    return Err(StorageError::Backend(
                        "conflicting historical record".into(),
                    ));
                }
                return Ok(());
            }
            state.operation_tombstones.push(found);
            Ok(())
        })
    }

    /// Import the transport's current in-flight operations into this session.
    /// The caller holds the account gate for the lifetime of the mutation.
    pub fn protect_in_flight_publications(
        &self, operations: impl IntoIterator<Item = String>,
    ) -> StorageResult<()> {
        self.mutate(|state| {
            state.in_flight_publications = operations.into_iter().collect();
            Ok(())
        })
    }

    pub fn expire_overdue_pushes(&self, now: u64, max_age_ms: u64) -> StorageResult<()> {
        self.mutate(|state| {
            for row in &mut state.journal {
                if row.operation_kind == "chat"
                    && row.message_phase == "relay_accepted"
                    && now.saturating_sub(row.started_at_ms) >= max_age_ms
                    && !state.in_flight_publications.contains(&row.alert_id)
                    && !row.settled()
                {
                    row.expire_push(now);
                    if let Some(edited) = &mut state.edited_publications {
                        edited.insert(row.alert_id.clone());
                    }
                }
            }
            Ok(())
        })
    }

    pub fn expire_operation_push(&self, operation_id: &str, now: u64) -> StorageResult<()> {
        self.mutate(|state| {
            let row = state.journal.iter_mut().find(|row| row.alert_id == operation_id)
                .ok_or_else(|| StorageError::Backend("operation is missing".into()))?;
            row.expire_push(now);
            if let Some(edited) = &mut state.edited_publications {
                edited.insert(row.alert_id.clone());
            }
            Ok(())
        })
    }

    pub fn history_manifest(&self) -> StorageResult<Option<HistoryManifest>> {
        Ok(self.lock()?.state.history_manifest.clone())
    }

    pub fn set_history_manifest(&self, manifest: HistoryManifest) -> StorageResult<()> {
        self.mutate(|state| {
            state.history_manifest = Some(manifest);
            Ok(())
        })
    }

    pub fn take_pending_tombstones(&self) -> StorageResult<Vec<OperationTombstone>> {
        self.mutate(|state| Ok(std::mem::take(&mut state.pending_tombstones)))
    }

    pub fn capture_retired_attempts(&self) -> StorageResult<()> {
        self.mutate(|state| {
            state.pending_attempt_archives.get_or_insert_with(HashMap::new);
            Ok(())
        })
    }

    pub fn track_publication_changes(&self) -> StorageResult<()> {
        self.mutate(|state| {
            state.edited_publications.get_or_insert_with(Default::default);
            Ok(())
        })
    }

    pub fn publication_changes(&self) -> StorageResult<Option<PublicationChanges>> {
        Ok(PublicationChanges::capture(&self.lock()?.state))
    }

    pub fn take_retired_attempts(&self) -> StorageResult<HashMap<String, Vec<PublicationRecord>>> {
        self.mutate(|state| {
            Ok(state.pending_attempt_archives.as_mut().map(std::mem::take).unwrap_or_default())
        })
    }

    pub fn tombstone_status(&self) -> StorageResult<(u64, Option<u64>)> {
        let bag = self.lock()?;
        let used = bag.state.operation_tombstones.len() as u64;
        let remaining = if bag.state.tombstones_indexed {
            None
        } else {
            Some((state::SNAPSHOT_TOMBSTONE_LIMIT as u64).saturating_sub(used))
        };
        Ok((used, remaining))
    }

    pub fn observed_leaves(&self) -> StorageResult<Vec<state::ObservedLeaf>> {
        Ok(self.lock()?.state.observed_leaves.clone())
    }

    pub fn observe_leaf(
        &self,
        group_id_hex: &str,
        member_id_hex: &str,
        leaf_index: u32,
        epoch: u64,
    ) -> StorageResult<()> {
        self.mutate(|state| {
            if state.observed_leaves.len() > 1_024 {
                return Err(StorageError::Backend(
                    "observed leaf table exceeded its bound".into(),
                ));
            }
            for existing in state.observed_leaves.iter_mut() {
                if existing.group_id_hex == group_id_hex
                    && existing.leaf_index == leaf_index
                    && existing.member_id_hex != member_id_hex
                    && epoch >= existing.epoch
                {
                    existing.removed = true;
                }
            }
            if let Some(existing) = state.observed_leaves.iter_mut().find(|leaf| {
                leaf.group_id_hex == group_id_hex
                    && leaf.member_id_hex == member_id_hex
                    && leaf.leaf_index == leaf_index
            }) {
                if epoch >= existing.epoch {
                    existing.epoch = epoch;
                    existing.removed = false;
                }
                return Ok(());
            }
            state.observed_leaves.push(state::ObservedLeaf {
                group_id_hex: group_id_hex.to_owned(),
                member_id_hex: member_id_hex.to_owned(),
                leaf_index,
                epoch,
                removed: false,
            });
            Ok(())
        })
    }

    pub fn retire_leaf(
        &self,
        group_id_hex: &str,
        member_id_hex: &str,
        leaf_index: u32,
    ) -> StorageResult<()> {
        self.mutate(|state| {
            for leaf in state.observed_leaves.iter_mut() {
                if leaf.group_id_hex == group_id_hex
                    && leaf.member_id_hex == member_id_hex
                    && leaf.leaf_index == leaf_index
                {
                    leaf.removed = true;
                }
            }
            for wake in &mut state.wakes {
                if wake.group_id_hex == group_id_hex
                    && wake.member_id_hex == member_id_hex
                    && wake.leaf_index == leaf_index
                {
                    wake.leaf_retired = true;
                }
            }
            Ok(())
        })
    }

    pub fn sync_cursors(&self) -> StorageResult<Vec<state::SyncCursor>> {
        Ok(self.lock()?.state.sync_cursors.clone())
    }

    pub fn put_sync_cursor(&self, cursor: state::SyncCursor) -> StorageResult<()> {
        self.mutate(|state| {
            if let Some((owner, _)) = cursor.stream.strip_prefix("joined:").and_then(|stream| stream.rsplit_once(':')) {
                // A new installation or routing ID starts a fresh window in
                // the same group-local slot. Only cursor bookkeeping retires.
                state.sync_cursors.retain(|known| {
                    let prior = known.stream.strip_prefix("joined:").and_then(|stream| stream.rsplit_once(':'));
                    prior.is_none_or(|(prefix, _)| prefix != owner) || known.stream == cursor.stream
                });
            }
            if let Some(existing) = state
                .sync_cursors
                .iter_mut()
                .find(|item| item.stream == cursor.stream)
            {
                *existing = cursor;
            } else if state.sync_cursors.len() >= 2 * state::MAX_GROUPS + 3 {
                return Err(StorageError::Backend("sync cursor table is full".into()));
            } else {
                state.sync_cursors.push(cursor);
            }
            Ok(())
        })
    }

    pub fn wakes(&self) -> StorageResult<Vec<StoredWake>> {
        Ok(self.lock()?.state.wakes.clone())
    }

    pub fn put_wakes(&self, wakes: Vec<StoredWake>) -> StorageResult<()> {
        if wakes.len() > 256 {
            return Err(StorageError::Backend("wake directory is full".into()));
        }
        self.mutate(|state| {
            state.wakes = wakes;
            Ok(())
        })
    }

    pub fn server_relays(&self) -> StorageResult<Vec<ServerRelays>> {
        Ok(self.lock()?.state.server_relays.clone())
    }

    pub fn put_server_relays(&self, relays: Vec<ServerRelays>) -> StorageResult<()> {
        self.mutate(|state| {
            state.server_relays = relays;
            Ok(())
        })
    }

    pub fn binding(&self) -> StorageResult<AccountBinding> {
        Ok(self.lock()?.state.binding.clone())
    }

    pub fn set_binding(&self, binding: AccountBinding, replace: bool) -> StorageResult<()> {
        if binding.project_id.is_empty() || binding.recipient_hex.len() != 64 {
            return Err(StorageError::Backend(
                "project and recipient are required".into(),
            ));
        }
        self.mutate(|state| {
            if !state.binding.project_id.is_empty()
                && state.binding.project_id != binding.project_id
            {
                return Err(StorageError::Backend(
                    "project id does not match the stored account".into(),
                ));
            }
            if !state.binding.recipient_hex.is_empty()
                && state.binding.recipient_hex != binding.recipient_hex
                && !replace
            {
                return Err(StorageError::Backend(
                    "operation identity does not match the stored recipient".into(),
                ));
            }
            if replace && !state.groups.is_empty() && state.binding.recipient_hex != binding.recipient_hex
            {
                return Err(StorageError::Backend(
                    "recipient replacement requires a new sender object once a group exists".into(),
                ));
            }
            if !state.groups.is_empty()
                && state.binding.extra_recipients != binding.extra_recipients
            {
                return Err(StorageError::Backend(
                    "explicit group membership does not match the stored operation".into(),
                ));
            }
            state.binding = binding;
            Ok(())
        })
    }

    /// Records a committed roster generation without deleting MLS groups.
    ///
    /// `set_binding` refuses a roster edit once a group exists. This is the
    /// only writer that may replace the active roster, and only with the
    /// binding the session already checked against a qualified transition.
    pub fn commit_membership(&self, binding: AccountBinding) -> StorageResult<()> {
        if binding.project_id.is_empty() || binding.recipient_hex.len() != 64 {
            return Err(StorageError::Backend(
                "project and recipient are required".into(),
            ));
        }
        self.mutate(|state| {
            if state.groups.is_empty() {
                return Err(StorageError::Backend(
                    "roster transition requires the existing conversation".into(),
                ));
            }
            if !state.binding.project_id.is_empty()
                && state.binding.project_id != binding.project_id
            {
                return Err(StorageError::Backend(
                    "project id does not match the stored account".into(),
                ));
            }
            state.binding = binding;
            Ok(())
        })
    }

    pub fn note_group_route(
        &self,
        group_id_hex: &str,
        nostr_group_hex: &str,
        relays: &[String],
    ) -> StorageResult<()> {
        self.mutate(|state| {
            state.binding.group_id_hex = Some(group_id_hex.to_owned());
            state.binding.nostr_group_hex = Some(nostr_group_hex.to_owned());
            if !relays.is_empty() {
                state.binding.relays = relays.to_vec();
            }
            Ok(())
        })
    }

    pub fn note_epoch(&self, group_id: &GroupId, epoch: u64) -> StorageResult<()> {
        self.mutate(|state| {
            let floor = state.floors.get(group_id).copied().unwrap_or(0);
            if epoch < floor {
                return Err(StorageError::Backend(
                    "refusing to persist an earlier MLS epoch".into(),
                ));
            }
            state.floors.insert(group_id.clone(), epoch);
            Ok(())
        })
    }

    /// Install the floor for the exact copy accepted by the pinned join.
    /// The native transaction must already have staged its replacement boundary.
    #[cfg(mdk_selected_queries)]
    pub fn note_welcome_replacement(&self, group_id: &GroupId, welcome: &MessageId, explicit_consent: bool) -> StorageResult<()> {
        self.mutate(|state| {
            let group = state.groups.get(group_id).ok_or(StorageError::NotFound)?;
            let admission = state.admissions.get(group_id).ok_or(StorageError::NotFound)?;
            let cutover = state.message_overlay.as_ref().and_then(|overlay| overlay.live_cutover());
            if group.removed || group.unrecoverable || group.epoch != group.local_copy_install_epoch
                || admission.via_welcome.as_ref() != Some(welcome)
                || !cutover.is_some_and(|draft| {
                    draft.discard_fork == explicit_consent
                        && (explicit_consent || draft.before_epoch == group.epoch.0)
                        && draft.group.as_ref() == Some(group_id) && &draft.welcome == welcome
                })
            {
                return Err(StorageError::Backend("epoch floor change lacks native replacement evidence".into()));
            }
            state.floors.insert(group_id.clone(), group.epoch.0);
            let tag = hex::encode(group_id.as_slice());
            // Cursor ownership changes with the accepted installation, even
            // when the relay subscription keeps the same routing address.
            let binding = &state.binding;
            state.sync_cursors.retain(|cursor| {
                for prefix in ["group-445", "group-gossip"] {
                    if binding.group_id_hex.as_ref() == Some(&tag)
                        && (cursor.stream == prefix || binding.nostr_group_hex.as_ref()
                            .is_some_and(|route| cursor.stream == format!("{prefix}:{route}")))
                    {
                        return false;
                    }
                    if binding.migrations.values().any(|migration| migration.target_group == tag
                        && cursor.stream == format!("{prefix}:{}", migration.target_route))
                    {
                        return false;
                    }
                }
                true
            });
            Ok(())
        })
    }

    pub fn epoch_floor(&self, group_id: &GroupId) -> StorageResult<u64> {
        Ok(self
            .lock()?
            .state
            .floors
            .get(group_id)
            .copied()
            .unwrap_or(0))
    }

    /// Audit callbacks queued by MDK. Run them only after the sealed snapshot
    /// is durable. Dropping them drops the callback without running it.
    pub fn drain_commit_hooks(&self) -> Vec<Box<dyn FnOnce() + Send + 'static>> {
        self.lock()
            .map(|mut bag| std::mem::take(&mut bag.hooks))
            .unwrap_or_default()
    }

    fn lock(&self) -> StorageResult<MutexGuard<'_, Bag>> {
        self.shared
            .bag
            .lock()
            .map_err(|_| StorageError::Backend("storage lock poisoned".into()))
    }

    fn begin(&self) -> StorageResult<()> {
        let mls = export_mls(&self.shared.mls)?;
        let mut bag = self.lock()?;
        let hooks_len = bag.hooks.len();
        let state = bag.state.clone();
        bag.frames.push(Frame {
            state,
            mls,
            hooks_len,
        });
        Ok(())
    }

    fn commit_frame(&self) -> StorageResult<()> {
        let mut bag = self.lock()?;
        bag.frames
            .pop()
            .ok_or_else(|| StorageError::Backend("no storage transaction is open".into()))?;
        Ok(())
    }

    fn rollback_frame(&self) -> StorageResult<()> {
        let mut bag = self.lock()?;
        let frame = bag
            .frames
            .pop()
            .ok_or_else(|| StorageError::Backend("no storage transaction is open".into()))?;
        let high_water = bag.state.pending_high_water.max(frame.state.pending_high_water);
        let roster_next = bag.state.roster_next.max(frame.state.roster_next);
        bag.hooks.truncate(frame.hooks_len);
        bag.state = frame.state;
        bag.state.pending_high_water = high_water;
        bag.state.roster_next = roster_next;
        let mls = frame.mls;
        drop(bag);
        import_mls(&self.shared.mls, mls)
    }

    fn mutate<T>(&self, f: impl FnOnce(&mut State) -> StorageResult<T>) -> StorageResult<T> {
        let mut bag = self.lock()?;
        f(&mut bag.state)
    }
}

impl GroupStorage for MemoryMdkStorage {
    #[cfg(mdk_selected_queries)]
    fn require_welcome_target(&self, id: &GroupId) -> StorageResult<()> {
        self.require_scoped_welcome_target(id)
    }

    fn invitation_admission(&self, id: &GroupId) -> StorageResult<Option<InvitationAdmission>> {
        Ok(self.lock()?.state.admissions.get(id).cloned())
    }

    fn put_invitation_admission(
        &self,
        id: &GroupId,
        admission: Option<&InvitationAdmission>,
    ) -> StorageResult<()> {
        self.mutate(|state| {
            match admission {
                Some(admission) => {
                    state.admissions.insert(id.clone(), admission.clone());
                }
                None => {
                    state.admissions.remove(id);
                }
            }
            Ok(())
        })
    }

    fn put_group_with_roster(
        &self,
        group: &Group,
        committed: &CommittedMembers,
    ) -> StorageResult<()> {
        self.mutate(|state| state.put_group_with_roster(group, committed))
    }

    fn put_group_keeping_roster(&self, group: &Group) -> StorageResult<()> {
        self.mutate(|state| {
            state.ensure_group_capacity(&group.id)?;
            state.groups.insert(group.id.clone(), group.clone());
            Ok(())
        })
    }

    fn get_group(&self, id: &GroupId) -> StorageResult<Group> {
        self.lock()?
            .state
            .groups
            .get(id)
            .cloned()
            .ok_or(StorageError::NotFound)
    }

    fn delete_group(&self, id: &GroupId) -> StorageResult<()> {
        if self.message_ledger_bound()? {
            return self.with_transaction(|store| {
                store.clear_scoped_group_messages(id)?;
                store.delete_group_state(id)
            });
        }
        self.delete_group_state(id)
    }

    fn forget_group_local(&self, id: &GroupId, at: cgka_traits::Timestamp) -> StorageResult<bool> {
        if self.message_ledger_bound()? {
            return self.with_transaction(|store| {
                if store.is_group_forgotten(id)? {
                    return Ok(false);
                }
                store.clear_scoped_group_messages(id)?;
                store.forget_group_state(id, at)
            });
        }
        self.forget_group_state(id, at)
    }


    fn is_group_forgotten(&self, id: &GroupId) -> StorageResult<bool> {
        Ok(self
            .lock()?
            .state
            .forgotten
            .get(id)
            .is_some_and(|row| row.awaiting))
    }

    fn group_local_reset_cutoff(
        &self,
        id: &GroupId,
    ) -> StorageResult<Option<cgka_traits::Timestamp>> {
        Ok(self.lock()?.state.forgotten.get(id).map(|row| row.at))
    }

    fn complete_group_local_reset(&self, id: &GroupId) -> StorageResult<()> {
        self.mutate(|state| {
            if let Some(row) = state.forgotten.get_mut(id) {
                row.awaiting = false;
            }
            Ok(())
        })
    }

    fn list_groups(&self) -> StorageResult<Vec<GroupId>> {
        let mut ids: Vec<_> = self.lock()?.state.groups.keys().cloned().collect();
        ids.sort_by(|left, right| left.as_slice().cmp(right.as_slice()));
        Ok(ids)
    }

    fn put_transport_group_route(
        &self,
        transport_group_id: &[u8],
        group_id: &GroupId,
        source_epoch: EpochId,
    ) -> StorageResult<()> {
        self.mutate(|state| {
            if state.retained.is_some() && state.groups.get(group_id).is_some_and(|group| group.epoch == source_epoch) {
                state.current_routes.retain(|owner, route| owner == group_id || route != transport_group_id);
                state.current_routes.insert(group_id.clone(), transport_group_id.to_vec());
            }
            state.routes.insert(
                transport_group_id.to_vec(),
                TransportGroupRoute {
                    transport_group_id: transport_group_id.to_vec(),
                    group_id: group_id.clone(),
                    source_epoch,
                },
            );
            Ok(())
        })
    }

    fn list_transport_group_routes(&self) -> StorageResult<Vec<TransportGroupRoute>> {
        Ok(self.lock()?.state.routes.values().cloned().collect())
    }

    fn delete_transport_group_route(&self, transport_group_id: &[u8]) -> StorageResult<()> {
        self.mutate(|state| {
            state.routes.remove(transport_group_id);
            state.current_routes.retain(|_, route| route != transport_group_id);
            Ok(())
        })
    }

    fn delete_transport_group_routes_below_epoch(
        &self,
        group_id: &GroupId,
        cutoff: EpochId,
    ) -> StorageResult<()> {
        self.mutate(|state| {
            state.routes.retain(|_, route| {
                &route.group_id != group_id || route.source_epoch >= cutoff
            });
            if state.current_routes.get(group_id).is_some_and(|route| !state.routes.contains_key(route)) {
                state.current_routes.remove(group_id);
            }
            Ok(())
        })
    }

    fn delete_transport_group_routes_for_group(&self, group_id: &GroupId) -> StorageResult<()> {
        self.mutate(|state| {
            state.routes.retain(|_, route| &route.group_id != group_id);
            state.current_routes.remove(group_id);
            Ok(())
        })
    }
}

impl CommittedRosterStorage for MemoryMdkStorage {
    fn committed_roster(&self, group_id: &GroupId) -> StorageResult<Option<CommittedRoster>> {
        Ok(self.lock()?.state.rosters.get(group_id).cloned())
    }

    fn committed_roster_revision(
        &self,
        group_id: &GroupId,
    ) -> StorageResult<Option<cgka_traits::storage::RosterRevision>> {
        Ok(self
            .lock()?
            .state
            .rosters
            .get(group_id)
            .map(|roster| roster.revision))
    }

    fn put_committed_roster(
        &self,
        group_id: &GroupId,
        members: &CommittedMembers,
    ) -> StorageResult<CommittedRosterWrite> {
        self.mutate(|state| state.put_committed_roster(group_id, members))
    }
}

impl MessageStorage for MemoryMdkStorage {
    #[cfg(mdk_selected_queries)]
    fn removed_ring_eviction(&self, group: &GroupId, capacity: usize) -> StorageResult<Option<Option<MessageRecord>>> {
        if self.message_ledger_bound()? {
            self.live_removed_ring_eviction(group, capacity).map(Some)
        } else {
            Ok(None)
        }
    }

    #[cfg(mdk_selected_queries)]
    fn owned_transport_group(&self, id: &MessageId) -> StorageResult<Option<GroupId>> {
        self.live_owned_transport_group(id)
    }

    #[cfg(mdk_selected_queries)]
    fn stage_refused_repair_wake(&self, group: &GroupId, floor: EpochId) -> StorageResult<bool> {
        self.stage_live_refused_repair(group, floor)
    }

    #[cfg(mdk_selected_queries)]
    fn refused_raw_repair_page(
        &self, group: &GroupId, window: cgka_traits::storage::RefusedRepairWindow,
    ) -> StorageResult<cgka_traits::storage::RefusedRepairPage> {
        self.live_refused_page(group, window)
    }

    #[cfg(mdk_selected_queries)]
    fn release_message_for_replay(&self, record: &MessageRecord) -> StorageResult<()> {
        if self.message_ledger_bound()? {
            self.retain_live_release(record)
        } else {
            self.delete_message(&record.id)
        }
    }

    #[cfg(mdk_selected_queries)]
    fn stage_replacement_supersession(
        &self, group: &GroupId, welcome: &MessageId, before_epoch: u64, discard_fork: bool,
    ) -> StorageResult<bool> {
        self.stage_live_supersession(group, welcome, before_epoch, discard_fork)
    }

    #[cfg(mdk_selected_queries)]
    fn stage_buffered_replay_wake(&self, group: &GroupId) -> StorageResult<bool> {
        self.stage_live_buffered_replay(group)
    }

    #[cfg(mdk_selected_queries)]
    fn buffered_replay_page(&self, group: &GroupId, window: cgka_traits::storage::BufferedReplayWindow)
        -> StorageResult<cgka_traits::storage::BufferedReplayPage>
    {
        self.live_buffered_replay_page(group, window)
    }

    fn put_message(&self, record: &MessageRecord) -> StorageResult<()> {
        if self.message_ledger_bound()? {
            return self.scoped_message_write(&record.id, Some(record));
        }
        self.mutate(|state| state.put_message(record))
    }

    fn get_message(&self, id: &MessageId) -> StorageResult<MessageRecord> {
        if self.message_ledger_bound()? {
            return self.scoped_message_point(id)?.map(|(_, row)| row).ok_or(StorageError::NotFound);
        }
        self.lock()?
            .state
            .messages
            .iter()
            .find(|record| &record.id == id)
            .cloned()
            .ok_or(StorageError::NotFound)
    }

    fn delete_message(&self, id: &MessageId) -> StorageResult<()> {
        if self.message_ledger_bound()? {
            return self.remove_scoped_message(id);
        }
        self.mutate(|state| {
            let before = state.messages.len();
            state.messages.retain(|record| &record.id != id);
            if state.messages.len() == before {
                return Err(StorageError::NotFound);
            }
            state.pending_events.retain(|event| !event_matches(event, std::slice::from_ref(id)));
            state.authorities.retain(|request| &request.message_id != id);
            Ok(())
        })
    }

    fn update_message_state(&self, id: &MessageId, new_state: MessageState) -> StorageResult<()> {
        if self.message_ledger_bound()? {
            let mut row = self.get_message(id)?;
            row.state = new_state;
            if new_state != MessageState::PeelDeferred {
                row.deferred_peel = None;
            }
            return self.scoped_message_write(id, Some(&row));
        }
        self.mutate(|state| {
            let record = state
                .messages
                .iter_mut()
                .find(|record| &record.id == id)
                .ok_or(StorageError::NotFound)?;
            record.state = new_state;
            Ok(())
        })
    }

    fn list_messages(
        &self,
        group_id: &GroupId,
        at_or_after_epoch: EpochId,
    ) -> StorageResult<Vec<MessageRecord>> {
        if self.message_ledger_bound()? {
            return self.scoped_message_select(MessageQuery {
                group: group_id.clone(), states: Vec::new(), after_epoch: at_or_after_epoch,
                through_epoch: None, content: None,
            });
        }
        Ok(self
            .lock()?
            .state
            .messages_for(group_id, at_or_after_epoch))
    }

    fn list_messages_in_states(
        &self, group: &GroupId, states: &[MessageState], from: EpochId,
    ) -> StorageResult<Vec<MessageRecord>> {
        if states.is_empty() {
            return Ok(Vec::new());
        }
        if self.message_ledger_bound()? {
            return self.scoped_message_select(MessageQuery {
                group: group.clone(), states: states.to_vec(), after_epoch: from,
                through_epoch: None, content: None,
            });
        }
        Ok(self.list_messages(group, from)?.into_iter().filter(|row| states.contains(&row.state)).collect())
    }

    #[cfg(mdk_selected_queries)]
    fn list_messages_in_states_at_epoch(
        &self,
        group: &GroupId,
        states: &[MessageState],
        epoch: EpochId,
    ) -> StorageResult<Vec<MessageRecord>> {
        if states.is_empty() {
            return Ok(Vec::new());
        }
        if self.message_ledger_bound()? {
            return self.scoped_message_select(MessageQuery {
                group: group.clone(),
                states: states.to_vec(),
                after_epoch: epoch,
                through_epoch: Some(epoch),
                content: None,
            });
        }
        Ok(self.list_messages_in_states(group, states, epoch)?
            .into_iter()
            .filter(|row| row.epoch == epoch)
            .collect())
    }

    fn has_messages_in_states(&self, group: &GroupId, states: &[MessageState], from: EpochId) -> StorageResult<bool> {
        if states.is_empty() {
            return Ok(false);
        }
        if self.message_ledger_bound()? {
            return self.scoped_message_exists(MessageQuery {
                group: group.clone(), states: states.to_vec(), after_epoch: from,
                through_epoch: None, content: None,
            });
        }
        Ok(!self.list_messages_in_states(group, states, from)?.is_empty())
    }

    #[cfg(mdk_selected_queries)]
    fn visit_application_replay_candidates(
        &self,
        group: &GroupId,
        states: &[MessageState],
        tip: EpochId,
        visitor: &mut dyn FnMut(MessageRecord) -> bool,
    ) -> StorageResult<()> {
        if !self.message_ledger_bound()? {
            return self.visit_messages_in_states(group, states, EpochId(0), visitor);
        }
        if states.is_empty() {
            return Ok(());
        }
        let query = MessageQuery {
            group: group.clone(), states: states.to_vec(), after_epoch: EpochId(0),
            through_epoch: None, content: Some(MessageSelection::ApplicationDrain(tip)),
        };
        for row in self.scoped_message_select(query)? {
            if !visitor(row) {
                break;
            }
        }
        Ok(())
    }

    #[cfg(mdk_selected_queries)]
    fn list_staged_welcome_candidates(&self, group: &GroupId, epoch: EpochId) -> StorageResult<Vec<MessageRecord>> {
        if self.message_ledger_bound()? {
            return self.scoped_message_select(MessageQuery {
                group: group.clone(), states: vec![MessageState::Sent], after_epoch: epoch,
                through_epoch: Some(epoch), content: Some(MessageSelection::StagedWelcome),
            });
        }
        Ok(self.list_messages_in_states_at_epoch(group, &[MessageState::Sent], epoch)?
            .into_iter().filter(cgka_traits::storage::staged_welcome_candidate).collect())
    }

    #[cfg(mdk_selected_queries)]
    fn stage_welcome_transition(&self, transition: &cgka_traits::storage::StagedWelcomeTransition) -> StorageResult<bool> {
        self.stage_live_welcome_transition(transition)
    }

    #[cfg(mdk_selected_queries)]
    fn stage_terminal_deferred_retirement(
        &self, group: &GroupId, retired: &[cgka_traits::message::DeferredMessageMetadata],
    ) -> StorageResult<bool> {
        self.stage_live_deferred_retirement(group, retired)
    }

    fn list_openmls_messages_in_states(
        &self,
        group_id: &GroupId,
        states: &[MessageState],
        at_or_after_epoch: EpochId,
        filter: OpenMlsContentFilter,
    ) -> StorageResult<Vec<MessageRecord>> {
        if self.message_ledger_bound()? {
            if states.is_empty() {
                return Ok(Vec::new());
            }
            return self.scoped_message_select(MessageQuery {
                group: group_id.clone(), states: states.to_vec(), after_epoch: at_or_after_epoch,
                through_epoch: None, content: Some(filter.into()),
            });
        }
        let bag = self.lock()?;
        if bag.state.retained.is_none() {
            drop(bag);
            return self.list_messages_in_states(group_id, states, at_or_after_epoch);
        }
        if states.is_empty() {
            return Ok(Vec::new());
        }
        let query = MessageQuery {
            group: group_id.clone(),
            states: states.to_vec(),
            after_epoch: at_or_after_epoch,
            through_epoch: None,
            content: Some(filter.into()),
        };
        Ok(bag
            .state
            .messages
            .iter()
            .filter(|row| query.matches(row))
            .cloned()
            .collect())
    }

    #[cfg(mdk_selected_queries)]
    fn project_convergence_seed(
        &self,
        group: &GroupId,
        states: &[MessageState],
        floor: EpochId,
        filter: OpenMlsContentFilter,
        classify: message_overlay::ConvergenceSeedClassifier,
    ) -> StorageResult<Vec<cgka_traits::convergence_pass::ConvergenceSeedInput>> {
        if self.message_ledger_bound()? {
            return self.scoped_convergence_seed(MessageQuery {
                group: group.clone(), states: states.to_vec(), after_epoch: floor,
                through_epoch: None, content: Some(filter.into()),
            }, classify);
        }
        self.list_openmls_messages_in_states(group, states, floor, filter)?
            .iter().filter_map(|row| classify(row).transpose()).collect()
    }

    #[cfg(mdk_selected_queries)]
    fn projected_deferred_message_usage(&self, group: &GroupId) -> StorageResult<Option<(usize, usize)>> {
        if self.message_ledger_bound()? {
            return self.scoped_deferred_usage(group).map(Some);
        }
        Ok(None)
    }

    fn list_deferred_message_metadata(
        &self,
        group_id: &GroupId,
    ) -> StorageResult<Vec<DeferredMessageMetadata>> {
        if self.message_ledger_bound()? {
            return self.scoped_deferred_metadata(group_id);
        }
        let bag = self.lock()?;
        Ok(bag
            .state
            .messages
            .iter()
            .filter(|row| row.group_id == *group_id && row.state == MessageState::PeelDeferred)
            .map(|row| DeferredMessageMetadata {
                id: row.id.clone(),
                group_id: row.group_id.clone(),
                epoch: row.epoch,
                payload_len: row.payload.len(),
                deferred_peel: row.deferred_peel.clone(),
            })
            .collect())
    }

    fn put_pending_application_event(&self, event: &GroupEvent) -> StorageResult<()> {
        let known = if self.message_ledger_bound()? {
            let (group, id) = state::event_ids(event)?;
            self.require_live_output_group(&group)?;
            Some(self.scoped_message_point(&id)?.is_some_and(|(_, row)| row.group_id == group))
        } else {
            None
        };
        self.mutate(|state| state.put_pending_event(event, known))
    }

    fn list_pending_application_events(&self) -> StorageResult<Vec<GroupEvent>> {
        match &self.startup_outputs {
            Some(StartupOutputs::Skip) => Ok(Vec::new()),
            Some(StartupOutputs::Group(group, count)) => self.output_prefix(group, *count).map(|(page, _)| page),
            None => Ok(self.lock()?.state.pending_events.clone()),
        }
    }

    fn pending_application_authority_batch(
        &self,
        after: Option<&MessageId>,
        limit: usize,
    ) -> StorageResult<Vec<PendingAppMessageAuthority>> {
        let bag = self.lock()?;
        let mut rows = bag.state.authorities.iter().cloned();
        if let Some(after) = after {
            rows.find(|item| &item.message_id == after);
        }
        Ok(rows.take(limit).collect())
    }

    fn delete_pending_application_events(&self, ids: &[MessageId]) -> StorageResult<()> {
        self.mutate(|state| {
            state
                .pending_events
                .retain(|event| !event_matches(event, ids));
            Ok(())
        })
    }

    fn put_ingress_dedup_marker(&self, id: &MessageId) -> StorageResult<()> {
        if self.has_ingress_dedup_marker(id)? {
            return Ok(());
        }
        self.mutate(|state| {
            if state.ingress.iter().any(|existing| existing == id) {
                return Ok(());
            }
            state.ingress.push_back(id.clone());
            while state.ingress.len() > state::MAX_INGRESS_MARKERS {
                state.ingress.pop_front();
            }
            Ok(())
        })
    }

    fn has_ingress_dedup_marker(&self, id: &MessageId) -> StorageResult<bool> {
        self.has_recorded_ingress(id)
    }

    fn put_processed_transport_id(
        &self,
        group_id: &GroupId,
        transport_id: &MessageId,
    ) -> StorageResult<()> {
        if let Some(existing) = self.processed_transport_owner(transport_id)? {
            return if existing == *group_id {
                Ok(())
            } else {
                Err(StorageError::Backend(
                    "processed transport id is already assigned to another group".into(),
                ))
            };
        }
        self.mutate(|state| {
            if state.processed.get(transport_id).is_some_and(|existing| existing != group_id) {
                return Err(StorageError::Backend(
                    "processed transport id is already assigned to another group".into(),
                ));
            }
            state.processed.insert(transport_id.clone(), group_id.clone());
            Ok(())
        })
    }

    fn has_processed_transport_id(&self, transport_id: &MessageId) -> StorageResult<bool> {
        Ok(self.processed_transport_owner(transport_id)?.is_some())
    }

    fn create_group_snapshot(&self, group_id: &GroupId, name: &str) -> StorageResult<()> {
        self.store_image(group_id, name, true, true, false)
    }

    fn create_group_state_snapshot(&self, group_id: &GroupId, name: &str) -> StorageResult<()> {
        self.store_image(group_id, name, false, true, false)
    }

    fn list_group_snapshots(&self, group_id: &GroupId) -> StorageResult<Vec<String>> {
        let mut bag = self.lock()?;
        bag.require_image_scope(group_id)?;
        let mut names: Vec<_> = bag.state.snapshots.keys()
            .filter(|key| &key.group == group_id)
            .map(|key| key.name.clone())
            .collect();
        names.sort();
        Ok(names)
    }

    fn rollback_group_to_snapshot(&self, group_id: &GroupId, name: &str) -> StorageResult<()> {
        self.restore_named(group_id, name, true, false)
    }

    fn rollback_group_state_to_snapshot(
        &self,
        group_id: &GroupId,
        name: &str,
    ) -> StorageResult<()> {
        self.restore_named(group_id, name, false, false)
    }

    fn release_group_snapshot(&self, group_id: &GroupId, name: &str) -> StorageResult<()> {
        self.release_image(group_id, name, RetainedImageKind::Snapshot)
    }

    fn create_group_state_checkpoint(
        &self,
        group_id: &GroupId,
        checkpoint: &GroupStateCheckpointRef,
    ) -> StorageResult<()> {
        let mut bag = self.lock()?;
        bag.require_image_scope(group_id)?;
        let key = SnapKey { group: group_id.clone(), name: checkpoint.id.clone() };
        let mut image = bag.state.capture_image(&self.shared.mls, group_id, false, false)?;
        image.checkpoint_epoch = Some(checkpoint.resulting_epoch);
        if let Some(existing) = bag.state.checkpoints.get(&key) {
            let Some(existing) = existing.image.as_ref() else { return Err(bag.unloaded_image()); };
            if !checkpoint_same(existing, &image) {
                return Err(StorageError::AlreadyExists);
            }
            return Ok(());
        }
        let count = bag.state.checkpoints.keys().filter(|item| item.group == key.group).count();
        if count >= state::MAX_SNAPSHOTS_PER_GROUP {
            return Err(StorageError::Capacity("group checkpoint limit reached".into()));
        }
        bag.state.checkpoints.insert(key.clone(), ImageSlot::loaded(image));
        bag.record_image_edit(RetainedImageKind::Checkpoint, key);
        Ok(())
    }

    fn restore_group_state_checkpoint(
        &self,
        group_id: &GroupId,
        checkpoint_id: &str,
    ) -> StorageResult<()> {
        self.restore_named(group_id, checkpoint_id, false, true)
    }

    fn list_group_state_checkpoints(
        &self,
        group_id: &GroupId,
    ) -> StorageResult<Vec<GroupStateCheckpointRef>> {
        let mut bag = self.lock()?;
        bag.require_image_scope(group_id)?;
        bag.state.checkpoints.iter()
            .filter(|(key, _)| &key.group == group_id)
            .map(|(key, slot)| {
                let epoch = slot.checkpoint_epoch.or_else(|| slot.image.as_ref().map(|image| image.group.epoch))
                    .ok_or_else(|| StorageError::Corruption("checkpoint has no resulting epoch".into()))?;
                Ok(GroupStateCheckpointRef { id: key.name.clone(), resulting_epoch: epoch })
            })
            .collect()
    }

    fn release_group_state_checkpoint(
        &self,
        group_id: &GroupId,
        checkpoint_id: &str,
    ) -> StorageResult<()> {
        self.release_image(group_id, checkpoint_id, RetainedImageKind::Checkpoint)
    }
}

impl MemoryMdkStorage {
    fn store_image(
        &self,
        group_id: &GroupId,
        name: &str,
        full_messages: bool,
        include_policy: bool,
        _checkpoint: bool,
    ) -> StorageResult<()> {
        #[cfg(mdk_selected_queries)]
        let selected = if full_messages && self.message_ledger_bound()? {
            // MDK treats this namespace as interrupted canonical apply work.
            if name.starts_with("openmls-apply-") {
                return Err(StorageError::Backend("full image name is reserved for native apply recovery".into()));
            }
            Some(self.scoped_image_messages(group_id)?)
        } else {
            None
        };
        #[cfg(not(mdk_selected_queries))]
        if full_messages && self.message_ledger_bound()? {
            return self.refuse_message_operation("live full-image capture requires preserved message arrival ordinals");
        }
        let mut bag = self.lock()?;
        bag.require_image_scope(group_id)?;
        let key = SnapKey { group: group_id.clone(), name: name.to_owned() };
        if !bag.state.snapshots.contains_key(&key)
            && bag.state.snapshots.keys().filter(|item| item.group == key.group).count() >= state::MAX_SNAPSHOTS_PER_GROUP
        {
            return Err(StorageError::Capacity("group snapshot limit reached".into()));
        }
        let image = bag.state.capture_image(&self.shared.mls, group_id, full_messages, include_policy)?;
        #[cfg(mdk_selected_queries)]
        let image = if let Some(selected) = selected {
            let (positions, rows) = selected.into_iter().unzip();
            state::GroupImage {arrival_ordinals: Some(positions), messages: Some(rows), ..image}
        } else {
            image
        };
        bag.state.snapshots.insert(key.clone(), ImageSlot::loaded(image));
        bag.record_image_edit(RetainedImageKind::Snapshot, key);
        Ok(())
    }

    fn release_image(&self, group: &GroupId, name: &str, kind: RetainedImageKind) -> StorageResult<()> {
        let mut bag = self.lock()?;
        bag.require_image_scope(group)?;
        let key = SnapKey { group: group.clone(), name: name.to_owned() };
        if retained_images::slots_mut(&mut bag.state, kind).remove(&key).is_some() {
            bag.record_image_edit(kind, key);
        }
        Ok(())
    }

    fn restore_named(
        &self,
        group_id: &GroupId,
        name: &str,
        messages: bool,
        checkpoint: bool,
    ) -> StorageResult<()> {
        let key = SnapKey {
            group: group_id.clone(),
            name: name.to_owned(),
        };
        let mut bag = self.lock()?;
        bag.require_image_scope(group_id)?;
        let kind = if checkpoint { RetainedImageKind::Checkpoint } else { RetainedImageKind::Snapshot };
        let slot = retained_images::slots(&bag.state, kind).get(&key)
            .ok_or_else(|| StorageError::SnapshotMissing(name.to_owned()))?;
        let Some(image) = slot.image.clone() else { return Err(bag.unloaded_image()); };
        if image.full_messages && image.messages.is_none() {
            return Err(StorageError::Backend("partitioned image requires an authoritative message switch".into()));
        }
        if image.installation.is_some() {
            bag.state.validate_image_installation(group_id, &image)?;
        }
        if messages && image.full_messages && bag.state.message_overlay.is_some() {
            #[cfg(mdk_selected_queries)]
            {
                drop(bag);
                let positions = image.arrival_ordinals.as_deref().ok_or_else(||
                    StorageError::Backend("live full-image restore requires preserved message arrival ordinals".into()))?;
                let rows = image.messages.as_deref().ok_or_else(||
                    StorageError::Corruption("full retained image has no messages".into()))?;
                return self.with_transaction(|store| {
                    store.restore_scoped_message_image(group_id, rows, positions)?;
                    store.lock()?.state.restore_image(&store.shared.mls, group_id, &image, true)
                });
            }
            #[cfg(not(mdk_selected_queries))]
            return self.refuse_message_operation("live full-image restore requires preserved message arrival ordinals");
        }
        bag.state.restore_image(&self.shared.mls, group_id, &image, messages)
    }
}

impl MemoryMdkStorage {
    fn clear_scoped_group_messages(&self, group: &GroupId) -> StorageResult<()> {
        #[cfg(mdk_selected_queries)]
        return self.detach_scoped_messages(group);
        #[cfg(not(mdk_selected_queries))]
        {
            for row in self.list_messages(group, EpochId(0))? {
                self.scoped_message_write(&row.id, None)?;
            }
            Ok(())
        }
    }

    fn delete_group_state(&self, id: &GroupId) -> StorageResult<()> {
        let mut bag = self.lock()?;
        if !bag.state.groups.contains_key(id) {
            return Err(StorageError::NotFound);
        }
        bag.release_group_images(id)?;
        bag.state.wipe_group(&self.shared.mls, id)
    }

    fn forget_group_state(&self, id: &GroupId, at: cgka_traits::Timestamp) -> StorageResult<bool> {
        let mut bag = self.lock()?;
        if bag
            .state
            .forgotten
            .get(id)
            .is_some_and(|row| row.awaiting)
        {
            return Ok(false);
        }
        let at = bag
            .state
            .forgotten
            .get(id)
            .map(|row| row.at.max(at))
            .unwrap_or(at);
        bag.release_group_images(id)?;
        bag.state.wipe_group(&self.shared.mls, id)?;
        bag.state.forgotten.insert(
            id.clone(),
            Forgotten {
                at,
                awaiting: true,
            },
        );
        Ok(true)
    }

}

impl OutboundIntentStorage for MemoryMdkStorage {
    fn put_queued_outbound_intent(&self, record: &QueuedOutboundIntent) -> StorageResult<()> {
        self.mutate(|state| {
            upsert(&mut state.queued, &record.id, record.clone(), |item| &item.id);
            Ok(())
        })
    }

    fn list_queued_outbound_intents(
        &self,
        group_id: &GroupId,
    ) -> StorageResult<Vec<QueuedOutboundIntent>> {
        Ok(self
            .lock()?
            .state
            .queued
            .iter()
            .filter(|item| &item.group_id == group_id)
            .cloned()
            .collect())
    }

    fn delete_queued_outbound_intent(&self, id: &MessageId) -> StorageResult<()> {
        self.mutate(|state| {
            state.queued.retain(|item| &item.id != id);
            Ok(())
        })
    }

    fn put_own_commit_intent(&self, record: &OwnCommitIntent) -> StorageResult<()> {
        self.mutate(|state| {
            upsert(
                &mut state.own_commits,
                &record.commit_id,
                record.clone(),
                |item| &item.commit_id,
            );
            Ok(())
        })
    }

    fn own_commit_intent(&self, commit_id: &MessageId) -> StorageResult<Option<OwnCommitIntent>> {
        Ok(self
            .lock()?
            .state
            .own_commits
            .iter()
            .find(|item| &item.commit_id == commit_id)
            .cloned())
    }

    fn list_own_commit_intents(
        &self,
        group_id: Option<&GroupId>,
    ) -> StorageResult<Vec<OwnCommitIntent>> {
        Ok(self
            .lock()?
            .state
            .own_commits
            .iter()
            .filter(|item| group_id.is_none_or(|id| &item.group_id == id))
            .cloned()
            .collect())
    }

    fn delete_own_commit_intent(&self, commit_id: &MessageId) -> StorageResult<()> {
        self.mutate(|state| {
            state
                .own_commits
                .retain(|item| &item.commit_id != commit_id);
            Ok(())
        })
    }

    fn put_change_not_delivered(&self, record: &ChangeNotDelivered) -> StorageResult<()> {
        self.mutate(|state| {
            if state.changes.iter().any(|item| {
                item.group_id == record.group_id && item.commit_id == record.commit_id
            }) {
                return Ok(());
            }
            state.changes.push(record.clone());
            Ok(())
        })
    }

    fn changes_not_delivered(&self, group_id: &GroupId) -> StorageResult<Vec<ChangeNotDelivered>> {
        Ok(self
            .lock()?
            .state
            .changes
            .iter()
            .filter(|item| &item.group_id == group_id)
            .cloned()
            .collect())
    }

    fn delete_change_not_delivered(
        &self,
        group_id: &GroupId,
        commit_id: &MessageId,
    ) -> StorageResult<bool> {
        self.mutate(|state| {
            let before = state.changes.len();
            state
                .changes
                .retain(|item| &item.group_id != group_id || &item.commit_id != commit_id);
            Ok(state.changes.len() != before)
        })
    }
}

impl OutboundFanoutStorage for MemoryMdkStorage {
    fn put_outbound_fanout(&self, fanout: &cgka_traits::OutboundFanout) -> StorageResult<()> {
        self.mutate(|state| {
            if let Some(previous) = state
                .fanouts
                .iter()
                .find(|item| item.message_id() == fanout.message_id())
            {
                fanout.validate_successor_of(previous).map_err(|_| {
                    StorageError::Backend(
                        "outbound fanout update would alter or regress durable state".into(),
                    )
                })?;
            }
            if let Some(pending) = fanout.pending_ref() {
                state.raise_high_water(pending.as_u64());
            }
            upsert(
                &mut state.fanouts,
                fanout.message_id(),
                fanout.clone(),
                |item| item.message_id(),
            );
            Ok(())
        })
    }

    fn outbound_fanout(
        &self,
        message_id: &MessageId,
    ) -> StorageResult<Option<cgka_traits::OutboundFanout>> {
        Ok(self
            .lock()?
            .state
            .fanouts
            .iter()
            .find(|item| item.message_id() == message_id)
            .cloned())
    }

    fn list_outbound_fanouts(&self) -> StorageResult<Vec<cgka_traits::OutboundFanout>> {
        Ok(self.lock()?.state.fanouts.clone())
    }

    fn list_outbound_fanouts_for_group(
        &self,
        group_id: &GroupId,
    ) -> StorageResult<Vec<cgka_traits::OutboundFanout>> {
        Ok(self
            .lock()?
            .state
            .fanouts
            .iter()
            .filter(|item| item.group_id() == Some(group_id))
            .cloned()
            .collect())
    }

    fn delete_outbound_fanout(&self, message_id: &MessageId) -> StorageResult<()> {
        self.mutate(|state| {
            state
                .fanouts
                .retain(|item| item.message_id() != message_id);
            Ok(())
        })
    }
}

impl LeaveRequestStorage for MemoryMdkStorage {
    fn put_leave_request(&self, request: &LeaveRequest) -> StorageResult<()> {
        self.mutate(|state| {
            state
                .leaves
                .insert(request.group_id.clone(), request.clone());
            Ok(())
        })
    }

    fn leave_request(&self, group_id: &GroupId) -> StorageResult<Option<LeaveRequest>> {
        Ok(self.lock()?.state.leaves.get(group_id).cloned())
    }

    fn clear_leave_request(&self, group_id: &GroupId) -> StorageResult<()> {
        self.mutate(|state| {
            state.leaves.remove(group_id);
            Ok(())
        })
    }
}

impl DisbandRequestStorage for MemoryMdkStorage {
    fn put_disband_request(&self, request: &DisbandRequest) -> StorageResult<()> {
        self.mutate(|state| {
            state
                .disband_requests
                .insert(request.group_id.clone(), request.clone());
            Ok(())
        })
    }

    fn disband_request(&self, group_id: &GroupId) -> StorageResult<Option<DisbandRequest>> {
        Ok(self.lock()?.state.disband_requests.get(group_id).cloned())
    }

    fn clear_disband_request(&self, group_id: &GroupId) -> StorageResult<()> {
        self.mutate(|state| {
            state.disband_requests.remove(group_id);
            Ok(())
        })
    }
}

impl DisbandCandidateStorage for MemoryMdkStorage {
    fn put_disband_candidate(&self, candidate: &DisbandCandidate) -> StorageResult<()> {
        self.mutate(|state| {
            if let Some(slot) = state.disband_candidates.iter_mut().find(|item| {
                item.group_id == candidate.group_id && item.commit_id == candidate.commit_id
            }) {
                *slot = candidate.clone();
            } else {
                state.disband_candidates.push(candidate.clone());
            }
            Ok(())
        })
    }

    fn disband_candidate(
        &self,
        group_id: &GroupId,
        commit_id: &MessageId,
    ) -> StorageResult<Option<DisbandCandidate>> {
        Ok(self
            .lock()?
            .state
            .disband_candidates
            .iter()
            .find(|item| &item.group_id == group_id && &item.commit_id == commit_id)
            .cloned())
    }

    fn list_disband_candidates(&self, group_id: &GroupId) -> StorageResult<Vec<DisbandCandidate>> {
        Ok(self
            .lock()?
            .state
            .disband_candidates
            .iter()
            .filter(|item| &item.group_id == group_id)
            .cloned()
            .collect())
    }

    fn clear_disband_candidates(&self, group_id: &GroupId) -> StorageResult<()> {
        self.mutate(|state| {
            state
                .disband_candidates
                .retain(|item| &item.group_id != group_id);
            Ok(())
        })
    }
}

impl DisbandTombstoneStorage for MemoryMdkStorage {
    fn put_disband_tombstone(
        &self,
        group_id: &GroupId,
        tombstone: &DisbandTombstone,
    ) -> StorageResult<()> {
        self.mutate(|state| {
            let mut stored = tombstone.clone();
            if state
                .tombstones
                .get(group_id)
                .is_some_and(|existing| existing.announced)
            {
                stored.announced = true;
            }
            state.tombstones.insert(group_id.clone(), stored);
            Ok(())
        })
    }

    fn disband_tombstone(
        &self,
        group_id: &GroupId,
    ) -> StorageResult<Option<DisbandTombstone>> {
        Ok(self.lock()?.state.tombstones.get(group_id).cloned())
    }

    fn list_disband_tombstones(&self) -> StorageResult<Vec<(GroupId, DisbandTombstone)>> {
        Ok(self
            .lock()?
            .state
            .tombstones
            .iter()
            .map(|(id, tombstone)| (id.clone(), tombstone.clone()))
            .collect())
    }

    fn mark_disband_tombstone_announced(&self, group_id: &GroupId) -> StorageResult<()> {
        self.mutate(|state| {
            if let Some(tombstone) = state.tombstones.get_mut(group_id) {
                tombstone.announced = true;
            }
            Ok(())
        })
    }
}

impl WelcomeStorage for MemoryMdkStorage {
    fn put_welcome(&self, welcome: &PendingWelcome) -> StorageResult<()> {
        self.mutate(|state| {
            upsert(
                &mut state.welcomes,
                &welcome.message_id,
                welcome.clone(),
                |item| &item.message_id,
            );
            Ok(())
        })
    }

    fn take_welcome(&self, id: &MessageId) -> StorageResult<PendingWelcome> {
        self.mutate(|state| {
            let index = state
                .welcomes
                .iter()
                .position(|item| &item.message_id == id)
                .ok_or(StorageError::NotFound)?;
            Ok(state.welcomes.remove(index))
        })
    }

    fn list_welcomes(&self) -> StorageResult<Vec<PendingWelcome>> {
        Ok(self.lock()?.state.welcomes.clone())
    }
}

impl cgka_traits::storage::CapabilityStorage for MemoryMdkStorage {
    fn register_feature(
        &self,
        feature: Feature,
        requirement: CapabilityRequirement,
    ) -> StorageResult<()> {
        self.mutate(|state| {
            state.features.insert(feature.0.to_owned(), requirement);
            Ok(())
        })
    }

    fn feature_requirement(
        &self,
        feature: &Feature,
    ) -> StorageResult<Option<CapabilityRequirement>> {
        Ok(self.lock()?.state.features.get(feature.0).cloned())
    }
}

impl ConvergencePolicyStorage for MemoryMdkStorage {
    fn put_convergence_policy(&self, group_id: &GroupId, policy: &[u8]) -> StorageResult<()> {
        self.mutate(|state| {
            state.policies.insert(group_id.clone(), policy.to_vec());
            Ok(())
        })
    }

    fn convergence_policy(&self, group_id: &GroupId) -> StorageResult<Option<Vec<u8>>> {
        Ok(self.lock()?.state.policies.get(group_id).cloned())
    }
}

impl MemberValidationCacheStorage for MemoryMdkStorage {
    fn put_validated_tree_marker(&self, group_id: &GroupId, marker: &[u8]) -> StorageResult<()> {
        self.mutate(|state| {
            state.markers.insert(group_id.clone(), marker.to_vec());
            Ok(())
        })
    }

    fn validated_tree_marker(&self, group_id: &GroupId) -> StorageResult<Option<Vec<u8>>> {
        Ok(self.lock()?.state.markers.get(group_id).cloned())
    }
}

impl cgka_traits::storage::AccountDeviceSignerStorage for MemoryMdkStorage {
    fn put_account_device_signer(&self, binding: &AccountDeviceSignerBinding) -> StorageResult<()> {
        self.mutate(|state| {
            state
                .signers
                .insert(binding.marmot_identity.clone(), binding.clone());
            Ok(())
        })
    }

    fn account_device_signer(
        &self,
        marmot_identity: &MemberId,
    ) -> StorageResult<Option<AccountDeviceSignerBinding>> {
        Ok(self.lock()?.state.signers.get(marmot_identity).cloned())
    }
}

impl cgka_traits::storage::AccountDeviceHistoryKeyStorage for MemoryMdkStorage {
    fn put_account_device_history_key_if_absent(
        &self,
        key: &AccountDeviceHistoryKey,
    ) -> StorageResult<AccountDeviceHistoryKey> {
        self.mutate(|state| {
            if let Some(existing) = state.history_keys.get(&key.marmot_identity) {
                return Ok(existing.clone());
            }
            state
                .history_keys
                .insert(key.marmot_identity.clone(), key.clone());
            Ok(key.clone())
        })
    }

    fn account_device_history_key(
        &self,
        marmot_identity: &MemberId,
    ) -> StorageResult<Option<AccountDeviceHistoryKey>> {
        Ok(self
            .lock()?
            .state
            .history_keys
            .get(marmot_identity)
            .cloned())
    }
}

impl DeviceGroupWelcomeStorage for MemoryMdkStorage {
    fn put_device_group_welcome_expectation(
        &self,
        expectation: &DeviceGroupWelcomeExpectation,
    ) -> StorageResult<()> {
        self.mutate(|state| {
            state
                .expectations
                .insert(expectation.group_id.clone(), expectation.clone());
            Ok(())
        })
    }

    fn device_group_welcome_expectation(
        &self,
        group_id: &GroupId,
    ) -> StorageResult<Option<DeviceGroupWelcomeExpectation>> {
        Ok(self.lock()?.state.expectations.get(group_id).cloned())
    }

    fn device_group_welcome_expectations(
        &self,
    ) -> StorageResult<Vec<DeviceGroupWelcomeExpectation>> {
        Ok(self.lock()?.state.expectations.values().cloned().collect())
    }

    fn delete_device_group_welcome_expectation(&self, group_id: &GroupId) -> StorageResult<bool> {
        self.mutate(|state| Ok(state.expectations.remove(group_id).is_some()))
    }
}

impl KeyPackageBundleStorage for MemoryMdkStorage {
    fn stored_key_package_bundles(&self) -> StorageResult<Vec<StoredKeyPackageBundle>> {
        let guard = self
            .shared
            .mls
            .values
            .read()
            .map_err(|_| StorageError::Backend("openmls storage lock failed".into()))?;
        let mut rows: Vec<_> = guard
            .iter()
            .filter(|(key, _)| is_key_package_storage_key(key))
            .map(|(key, value)| StoredKeyPackageBundle {
                storage_key: key.clone(),
                value: Zeroizing::new(value.clone()),
            })
            .collect();
        rows.sort_by(|left, right| left.storage_key.cmp(&right.storage_key));
        let _ = (CURRENT_VERSION, KEY_PACKAGE_LABEL);
        Ok(rows)
    }

    fn delete_stored_key_package_bundle(&self, storage_key: &[u8]) -> StorageResult<()> {
        if !is_key_package_storage_key(storage_key) {
            return Err(StorageError::Backend(
                "refusing to delete a non-key-package OpenMLS row".into(),
            ));
        }
        let mut guard = self
            .shared
            .mls
            .values
            .write()
            .map_err(|_| StorageError::Backend("openmls storage lock failed".into()))?;
        guard.remove(storage_key);
        Ok(())
    }
}

impl ConvergencePassStorage for MemoryMdkStorage {
    fn convergence_pass(
        &self,
        group_id: &GroupId,
    ) -> StorageResult<Option<DurableConvergencePass>> {
        Ok(self.lock()?.state.passes.get(group_id).cloned())
    }

    fn put_convergence_pass(&self, pass: &DurableConvergencePass) -> StorageResult<()> {
        self.mutate(|state| {
            state.passes.insert(pass.group_id.clone(), pass.clone());
            Ok(())
        })
    }

    fn list_convergence_passes(&self) -> StorageResult<Vec<DurableConvergencePass>> {
        Ok(self.lock()?.state.passes.values().cloned().collect())
    }

    fn delete_convergence_pass(&self, group_id: &GroupId) -> StorageResult<()> {
        self.mutate(|state| {
            state.passes.remove(group_id);
            Ok(())
        })
    }
}

impl DeferredPeelGenerationStorage for MemoryMdkStorage {
    fn deferred_peel_generation(
        &self,
        group_id: &GroupId,
    ) -> StorageResult<Option<DeferredPeelGeneration>> {
        Ok(self.lock()?.state.deferred.get(group_id).cloned())
    }

    fn put_deferred_peel_generation(
        &self,
        generation: &DeferredPeelGeneration,
    ) -> StorageResult<()> {
        self.mutate(|state| {
            state
                .deferred
                .insert(generation.group_id.clone(), generation.clone());
            Ok(())
        })
    }

    fn delete_deferred_peel_generation(&self, group_id: &GroupId) -> StorageResult<()> {
        self.mutate(|state| {
            state.deferred.remove(group_id);
            Ok(())
        })
    }
}

impl MaintenanceStorage for MemoryMdkStorage {
    fn key_package_lifecycle(&self) -> StorageResult<Option<KeyPackageLifecycleState>> {
        Ok(self.lock()?.state.key_package_lifecycle.clone())
    }

    fn put_key_package_lifecycle(&self, lifecycle: &KeyPackageLifecycleState) -> StorageResult<()> {
        self.mutate(|state| {
            state.key_package_lifecycle = Some(lifecycle.clone());
            Ok(())
        })
    }

    fn group_maintenance(
        &self,
        group_id: &GroupId,
    ) -> StorageResult<Option<GroupMaintenanceState>> {
        Ok(self.lock()?.state.group_maintenance.get(group_id).cloned())
    }

    fn put_group_maintenance(&self, maintenance: &GroupMaintenanceState) -> StorageResult<()> {
        self.mutate(|state| {
            state
                .group_maintenance
                .insert(maintenance.group_id.clone(), maintenance.clone());
            Ok(())
        })
    }

    fn delete_group_maintenance(&self, group_id: &GroupId) -> StorageResult<()> {
        self.mutate(|state| {
            state.group_maintenance.remove(group_id);
            Ok(())
        })
    }

    fn put_maintenance_obligation(&self, record: &MaintenanceObligation) -> StorageResult<()> {
        self.mutate(|state| {
            upsert(
                &mut state.obligations,
                &record.id,
                record.clone(),
                |item| &item.id,
            );
            Ok(())
        })
    }

    fn maintenance_obligation(
        &self,
        id: &MessageId,
    ) -> StorageResult<Option<MaintenanceObligation>> {
        Ok(self
            .lock()?
            .state
            .obligations
            .iter()
            .find(|item| &item.id == id)
            .cloned())
    }

    fn list_maintenance_obligations(&self) -> StorageResult<Vec<MaintenanceObligation>> {
        Ok(self.lock()?.state.obligations.clone())
    }

    fn list_maintenance_obligations_for_group(
        &self,
        group_id: &GroupId,
    ) -> StorageResult<Vec<MaintenanceObligation>> {
        Ok(self
            .lock()?
            .state
            .obligations
            .iter()
            .filter(|item| &item.group_id == group_id)
            .cloned()
            .collect())
    }

    fn delete_maintenance_obligation(&self, id: &MessageId) -> StorageResult<()> {
        self.mutate(|state| {
            state.obligations.retain(|item| &item.id != id);
            Ok(())
        })
    }

    fn put_group_evolution(&self, record: &DurableGroupEvolution) -> StorageResult<()> {
        self.mutate(|state| {
            if let Some(pending) = record.pending_ref {
                state.raise_high_water(pending.as_u64());
            }
            upsert(
                &mut state.evolutions,
                &record.id,
                record.clone(),
                |item| &item.id,
            );
            Ok(())
        })
    }

    fn group_evolution(&self, id: &MessageId) -> StorageResult<Option<DurableGroupEvolution>> {
        Ok(self
            .lock()?
            .state
            .evolutions
            .iter()
            .find(|item| &item.id == id)
            .cloned())
    }

    fn list_group_evolutions(&self) -> StorageResult<Vec<DurableGroupEvolution>> {
        Ok(self.lock()?.state.evolutions.clone())
    }

    fn list_group_evolutions_for_group(
        &self,
        group_id: &GroupId,
    ) -> StorageResult<Vec<DurableGroupEvolution>> {
        Ok(self
            .lock()?
            .state
            .evolutions
            .iter()
            .filter(|item| &item.group_id == group_id)
            .cloned()
            .collect())
    }

    fn delete_group_evolution(&self, id: &MessageId) -> StorageResult<()> {
        self.mutate(|state| {
            state.evolutions.retain(|item| &item.id != id);
            Ok(())
        })
    }

    fn put_transport_fanout(&self, record: &DurableTransportFanout) -> StorageResult<()> {
        self.mutate(|state| {
            upsert(
                &mut state.transport_fanouts,
                &record.id,
                record.clone(),
                |item| &item.id,
            );
            Ok(())
        })
    }

    fn transport_fanout(
        &self,
        id: &MessageId,
    ) -> StorageResult<Option<DurableTransportFanout>> {
        Ok(self
            .lock()?
            .state
            .transport_fanouts
            .iter()
            .find(|item| &item.id == id)
            .cloned())
    }

    fn list_transport_fanouts(&self) -> StorageResult<Vec<DurableTransportFanout>> {
        Ok(self.lock()?.state.transport_fanouts.clone())
    }

    fn delete_transport_fanout(&self, id: &MessageId) -> StorageResult<()> {
        self.mutate(|state| {
            state.transport_fanouts.retain(|item| &item.id != id);
            Ok(())
        })
    }

    fn periodic_maintenance_policy(&self) -> StorageResult<PeriodicMaintenancePolicy> {
        Ok(self.lock()?.state.periodic)
    }

    fn put_periodic_maintenance_policy(
        &self,
        policy: PeriodicMaintenancePolicy,
    ) -> StorageResult<()> {
        self.mutate(|state| {
            state.periodic = policy;
            Ok(())
        })
    }
}

impl StorageProvider for MemoryMdkStorage {
    type Mls = MemoryStorage;

    fn mls_storage(&self) -> &Self::Mls {
        &self.shared.mls
    }

    #[cfg(mdk_selected_queries)]
    fn supports_replay_slices(&self) -> bool {
        self.replay_slices && self.startup_group.is_some()
    }

    #[cfg(mdk_selected_queries)]
    fn group_replay_state_fingerprint(&self, group: &GroupId) -> StorageResult<Option<[u8; 32]>> {
        if !self.replay_slices || self.startup_group.as_ref() != Some(group) {
            return Ok(None);
        }
        self.lock()?.state.replay_fingerprint(&self.shared.mls, group).map(Some)
    }

    fn pending_ref_high_water(&self) -> StorageResult<u64> {
        Ok(self.lock()?.state.pending_high_water)
    }

    fn maintenance_storage(&self) -> Option<&dyn MaintenanceStorage> {
        Some(self)
    }

    fn with_transaction<T, E, F>(&self, f: F) -> Result<T, E>
    where
        E: From<StorageError>,
        F: FnOnce(&Self) -> Result<T, E>,
    {
        self.begin().map_err(E::from)?;
        match f(self) {
            Ok(value) => {
                self.commit_frame().map_err(E::from)?;
                Ok(value)
            }
            Err(error) => {
                let _ = self.rollback_frame();
                Err(error)
            }
        }
    }

    fn after_commit(&self, callback: Box<dyn FnOnce() + Send + 'static>) {
        if let Ok(mut bag) = self.lock() {
            bag.hooks.push(callback);
        }
    }

    fn with_group_savepoint<T, E, F>(
        &self,
        _group_id: &GroupId,
        _fallback_snapshot: &str,
        f: F,
    ) -> Result<T, E>
    where
        E: From<StorageError>,
        F: FnOnce(&Self) -> Result<T, E>,
    {
        self.with_transaction(f)
    }

    fn rollback_group_state_keeping_live_records(
        &self, group_id: &GroupId, name: &str,
    ) -> StorageResult<()> {
        if self.lock()?.state.retained.is_some() {
            return self.restore_named(group_id, name, false, false);
        }
        cgka_traits::storage::rollback_group_state_and_put_back_live_records(self, group_id, name)
    }

    fn with_read_snapshot<T, E, F>(&self, f: F) -> Result<T, E>
    where E: From<StorageError>, F: FnOnce(&Self) -> Result<T, E> {
        if self.message_ledger_bound().map_err(E::from)? {
            return self.with_scoped_message_snapshot(f);
        }
        self.with_transaction(f)
    }

    fn has_atomic_group_savepoints(&self) -> bool {
        true
    }

    fn backend(&self) -> Backend {
        Backend::Sqlite
    }
}

fn trim_journal(state: &mut state::State, protected: &str) -> StorageResult<()> {
    if state.journal.len() <= state::MAX_JOURNAL {
        return Ok(());
    }
    let mut index = 0;
    while state.journal.len() > state::MAX_JOURNAL && index < state.journal.len() {
        let row = &state.journal[index];
        if row.alert_id != protected
            && !state.in_flight_publications.contains(&row.alert_id)
            && !matches!(row.operation_kind.as_str(), "welcome" | "key_package")
            && row.settled()
        {
            let row = state.journal.remove(index);
            remember_tombstone(state, &row);
            if let Some(archives) = &mut state.pending_attempt_archives {
                archives.insert(row.alert_id, row.publications);
            }
        } else {
            index += 1;
        }
    }
    if state.journal.len() > state::MAX_ACTIVE_JOURNAL {
        return Err(StorageError::Backend(
            "publication journal exceeded its bound".into(),
        ));
    }
    if !state.tombstones_indexed
        && state.operation_tombstones.len() > state::SNAPSHOT_TOMBSTONE_LIMIT
    {
        return Err(StorageError::Backend(
            "operation identity table exceeded its bound".into(),
        ));
    }
    Ok(())
}

/// Authenticate a versioned record after binding it to its committing snapshot.
pub fn stamp_tombstone(
    mut stone: OperationTombstone,
    storage_key: &[u8; 32],
    project_id: &str,
    account_hex: &str,
    revision: u64,
    writer: &str,
) -> StorageResult<OperationTombstone> {
    stone.version = 2;
    stone.project_id = project_id.to_owned();
    stone.account_hex = account_hex.to_owned();
    stone.bound_revision = revision;
    stone.bound_writer = writer.to_owned();
    stone.authenticator = hex::encode(tombstone_mac(&stone, storage_key)?.finalize().into_bytes());
    Ok(stone)
}

/// The authenticated index proves this record was included in a commit.
/// This check authenticates the record and its identity and revision metadata.
pub fn verify_tombstone(
    stone: &OperationTombstone,
    storage_key: &[u8; 32],
    project_id: &str,
    account_hex: &str,
    manifest: &HistoryManifest,
) -> StorageResult<()> {
    let invalid = || StorageError::Backend("corrupted historical record".into());
    if stone.version != 2
        || stone.project_id != project_id
        || stone.account_hex != account_hex
        || stone.bound_revision == 0
        || stone.bound_revision > manifest.revision
        || (stone.bound_revision == manifest.revision && stone.bound_writer != manifest.writer)
    {
        return Err(invalid());
    }
    let tag = hex::decode(&stone.authenticator).map_err(|_| invalid())?;
    tombstone_mac(stone, storage_key)?.verify_slice(&tag).map_err(|_| invalid())
}

fn tombstone_mac(stone: &OperationTombstone, storage_key: &[u8; 32]) -> StorageResult<Hmac<Sha256>> {
    let mut key = zeroize::Zeroizing::new([0; 32]);
    hkdf::Hkdf::<Sha256>::new(Some(b"watchdog-marmot-history-v2"), storage_key)
        .expand(b"operation-record-authentication", &mut *key)
        .map_err(|_| StorageError::Backend("historical key derivation failed".into()))?;
    let mut mac = Hmac::<Sha256>::new_from_slice(&*key)
        .map_err(|_| StorageError::Backend("historical authentication failed".into()))?;
    let mut canonical = stone.clone();
    canonical.authenticator.clear();
    // All nested structures are ordered, and JSON provides framing for all fields.
    let encoded = serde_json::to_vec(&canonical)
        .map_err(|_| StorageError::Backend("historical encoding failed".into()))?;
    mac.update(&encoded);
    Ok(mac)
}

pub fn publication_tombstone(row: &PreparedPublication, project_id: &str) -> OperationTombstone {
    OperationTombstone {
        alert_id: row.alert_id.clone(),
        operation_kind: row.operation_kind.clone(),
        payload_sha256: row.payload_sha256,
        group_id: row.group_id.clone(),
        message_phase: row.message_phase.clone(),
        message_event_id: hex::encode(row.message.id.as_slice()),
        push_phase: row.push_phase.clone(),
        push_event_id: row.push_event_id.clone(),
        started_at_ms: row.started_at_ms,
        updated_at_ms: row.updated_at_ms,
        message_attempts: row.message_attempts,
        message_publication_attempts: row.message_publication_attempts,
        message_reconcile_attempts: row.message_reconcile_attempts,
        unknown_attempts: row.unknown_attempts,
        token_wait_attempts: row.token_wait_attempts,
        push_publication_attempts: row.push_publication_attempts,
        unobservable_attempts: row.unobservable_attempts,
        push_attempts: row.push_attempts,
        project_id: project_id.to_owned(),
        account_hex: String::new(),
        bound_revision: 0,
        bound_writer: String::new(),
        authenticator: String::new(),
        version: 0,
        recipient_hex: row.recipient_hex.clone(),
        terminal_pushes: row.terminal_push_records().unwrap_or_default(),
    }
}

fn remember_tombstone(state: &mut state::State, row: &PreparedPublication) {
    let tombstone = publication_tombstone(row, &state.binding.project_id);
    if state.tombstones_indexed {
        if let Some(existing) = state
            .pending_tombstones
            .iter_mut()
            .find(|item| item.alert_id == tombstone.alert_id)
        {
            *existing = tombstone.clone();
        } else {
            state.pending_tombstones.push(tombstone.clone());
        }
    }
    if let Some(existing) = state
        .operation_tombstones
        .iter_mut()
        .find(|item| item.alert_id == tombstone.alert_id)
    {
        *existing = tombstone;
    } else {
        state.operation_tombstones.push(tombstone);
    }
}

fn upsert_alert(rows: &mut Vec<PreparedPublication>, row: PreparedPublication) {
    if let Some(slot) = rows.iter_mut().find(|item| item.alert_id == row.alert_id) {
        *slot = row;
    } else {
        rows.push(row);
    }
}

fn upsert<T>(rows: &mut Vec<T>, id: &MessageId, row: T, id_of: impl Fn(&T) -> &MessageId) {
    if let Some(slot) = rows.iter_mut().find(|item| id_of(item) == id) {
        *slot = row;
    } else {
        rows.push(row);
    }
}

fn pending_event_id(event: &GroupEvent) -> Option<&MessageId> {
    match event {
        GroupEvent::MessageReceived { message_id, .. } => Some(message_id),
        GroupEvent::GroupJoined { via_welcome, .. } => Some(via_welcome),
        _ => None,
    }
}

fn event_matches(event: &GroupEvent, ids: &[MessageId]) -> bool {
    pending_event_id(event).is_some_and(|id| ids.contains(id))
}

fn checkpoint_same(left: &GroupImage, right: &GroupImage) -> bool {
    left.group == right.group
        && left.marker == right.marker
        && left.mls == right.mls
        && left.checkpoint_epoch.unwrap_or(left.group.epoch) == right.checkpoint_epoch.unwrap_or(right.group.epoch)
}

#[allow(dead_code)]
fn _assert_openmls_provider(storage: &MemoryStorage) {
    fn assert_provider<T: OpenMlsStorageProvider<CURRENT_VERSION>>() {}
    assert_provider::<MemoryStorage>();
    let _ = storage;
}

#[allow(dead_code)]
fn _hashmap_anchor<T>(value: HashMap<u8, T>) -> usize {
    value.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cgka_traits::message::MessageState;

    fn message(id: u8, epoch: u64) -> MessageRecord {
        MessageRecord {
            id: MessageId::new(vec![id]),
            group_id: GroupId::new(vec![9, 9]),
            epoch: EpochId(epoch),
            state: MessageState::Created,
            payload: vec![id],
            deferred_peel: None,
        }
    }

    #[test]
    fn deferred_metadata_preserves_payload_length_arrival_and_rollback() {
        let store = MemoryMdkStorage::empty();
        let mut first = message(7, 4);
        first.state = MessageState::PeelDeferred;
        first.payload = vec![1; 1025];
        let mut last = message(8, 2);
        last.state = MessageState::PeelDeferred;
        last.payload = vec![2; 27];
        let mut foreign = message(9, 3);
        foreign.state = MessageState::PeelDeferred;
        foreign.group_id = GroupId::new(vec![8, 8]);
        for row in [&first, &foreign, &message(10, 4), &last] {
            store.put_message(row).unwrap();
        }
        let metadata = || store.list_deferred_message_metadata(&first.group_id).unwrap();
        let expected = vec![
            DeferredMessageMetadata::from(first.clone()),
            DeferredMessageMetadata::from(last.clone()),
        ];
        assert_eq!(metadata(), expected);
        let aborted: StorageResult<()> = store.with_transaction(|tx| {
            tx.update_message_state(&first.id, MessageState::Processed)?;
            assert_eq!(metadata(), [DeferredMessageMetadata::from(last)]);
            Err(StorageError::Backend("injected abort".into()))
        });
        assert!(aborted.is_err());
        assert_eq!(metadata(), expected);
    }

    #[test]
    fn output_acknowledgement_keeps_authority_retry_until_resolution_or_source_deletion() {
        use cgka_traits::app_event::{AppMessageAuthority, MARMOT_APP_EVENT_KIND_REVIEW, MarmotAppEvent};

        let store = MemoryMdkStorage::empty();
        let source = message(7, 1);
        let actor = vec![1; 32];
        let payload = MarmotAppEvent::new(hex::encode(&actor), 1, MARMOT_APP_EVENT_KIND_REVIEW, vec![], "review")
            .encode().unwrap();
        let output = |authority| GroupEvent::MessageReceived {
            group_id: source.group_id.clone(),
            message_id: source.id.clone(),
            sender: cgka_traits::MemberId::new(actor.clone()),
            sender_leaf_index: None,
            epoch: source.epoch,
            payload: payload.clone(),
            retention: None,
            authority,
            encrypted_media_secret: None,
        };
        let requests = || store.pending_application_authority_batch(None, 4).unwrap();
        assert!(matches!(store.put_pending_application_event(&output(None)), Err(StorageError::NotFound)));
        assert!(requests().is_empty());
        store.put_message(&source).unwrap();
        store.put_pending_application_event(&output(None)).unwrap();
        assert_eq!(requests()[0].message_id, source.id);
        store.delete_pending_application_events(std::slice::from_ref(&source.id)).unwrap();
        assert!(store.list_pending_application_events().unwrap().is_empty());
        assert_eq!(requests()[0].message_id, source.id);
        let account_hex = "11".repeat(32);
        let binding = SealBinding { project_id: "authority-retry", account_hex: &account_hex };
        let key = [5; 32];
        let sealed = seal(&key, binding, &store.to_document().unwrap()).unwrap();
        let document = open_sealed(&key, binding, &sealed).unwrap();
        let reopened = MemoryMdkStorage::from_document(document).unwrap();
        let requests = || reopened.pending_application_authority_batch(None, 4).unwrap();
        assert_eq!(requests()[0].message_id, source.id);
        let resolved = output(Some(AppMessageAuthority { source_context: [3; 32], moderation_grant: true }));
        reopened.put_pending_application_event(&resolved).unwrap();
        assert!(requests().is_empty());
        reopened.acknowledge_projected_application_events(&[output(None)]).unwrap();
        assert_eq!(reopened.list_pending_application_events().unwrap(), [resolved.clone()]);
        let result = reopened.with_transaction(|store| {
            store.acknowledge_projected_application_events(std::slice::from_ref(&resolved))?;
            assert!(store.list_pending_application_events()?.is_empty());
            Err::<(), _>(StorageError::NotFound)
        });
        assert!(result.is_err());
        assert_eq!(reopened.list_pending_application_events().unwrap(), [resolved.clone()]);
        reopened.acknowledge_projected_application_events(&[resolved]).unwrap();
        assert!(reopened.list_pending_application_events().unwrap().is_empty());
        reopened.put_pending_application_event(&output(None)).unwrap();
        reopened.delete_message(&source.id).unwrap();
        assert!(requests().is_empty());
        assert!(reopened.list_pending_application_events().unwrap().is_empty());
    }

    #[test]
    fn a_failed_transaction_restores_records_and_keeps_the_high_water() {
        let storage = MemoryMdkStorage::empty();
        storage.put_message(&message(1, 0)).unwrap();
        storage
            .mutate(|state| {
                state.raise_high_water(4);
                Ok(())
            })
            .unwrap();
        let result: Result<(), StorageError> = storage.with_transaction(|storage| {
            storage.put_message(&message(2, 1))?;
            storage.mutate(|state| {
                state.raise_high_water(9);
                Ok(())
            })?;
            Err(StorageError::Backend("boom".into()))
        });
        assert!(result.is_err());
        assert!(storage.get_message(&MessageId::new(vec![2])).is_err());
        assert!(storage.get_message(&MessageId::new(vec![1])).is_ok());
        assert_eq!(storage.pending_ref_high_water().unwrap(), 9);
    }

    #[test]
    fn a_sealed_snapshot_round_trips_and_rejects_tampering() {
        let storage = MemoryMdkStorage::empty();
        storage.put_message(&message(7, 3)).unwrap();
        let document = storage.to_document().unwrap();
        let key = [7u8; 32];
        let binding = SealBinding {
            project_id: "smartflowsocial",
            account_hex: &"ab".repeat(32),
        };
        let sealed = seal(&key, binding, &document).unwrap();
        let opened =
            MemoryMdkStorage::from_document(open_sealed(&key, binding, &sealed).unwrap()).unwrap();
        let restored = opened.get_message(&MessageId::new(vec![7])).unwrap();
        assert_eq!(restored.epoch, EpochId(3));
        let mut tampered = sealed.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0xff;
        assert!(open_sealed(&key, binding, &tampered).is_err());
        assert!(open_sealed(&[8u8; 32], binding, &sealed).is_err());
        let other = SealBinding {
            project_id: "other-project",
            account_hex: binding.account_hex,
        };
        assert!(open_sealed(&key, other, &sealed).is_err());
    }

    #[test]
    fn a_rolled_back_commit_callback_is_not_kept() {
        use cgka_traits::StorageProvider;
        let storage = MemoryMdkStorage::empty();
        let failed: Result<(), StorageError> = storage.with_transaction(|storage| {
            storage.after_commit(Box::new(|| {}));
            Err(StorageError::Backend("boom".into()))
        });
        assert!(failed.is_err());
        assert!(storage.drain_commit_hooks().is_empty());
        storage
            .with_transaction(|storage| {
                storage.after_commit(Box::new(|| {}));
                Ok::<(), StorageError>(())
            })
            .unwrap();
        assert_eq!(storage.drain_commit_hooks().len(), 1);
    }

    #[test]
    fn terminal_rows_leave_tombstones_and_cannot_be_encrypted_again() {
        let storage = MemoryMdkStorage::empty();
        let mut held = sample_publication(0);
        held.push_phase = "prepared".into();
        storage.put_publication(held).unwrap();
        for id in 1..80 {
            storage.put_publication(sample_publication(id)).unwrap();
        }
        assert!(storage.publication("alert-0").unwrap().is_some());
        assert!(storage.tombstone("alert-1").unwrap().is_some());
        assert!(storage.journal_len().unwrap() <= state::MAX_JOURNAL);
        let mut again = sample_publication(1);
        again.message.payload = vec![9];
        assert!(storage.put_publication(again).is_err());
    }

    #[test]
    fn more_than_4096_identities_stay_out_of_the_snapshot_and_block_reencryption() {
        let mut live = state::State::new();
        live.tombstones_indexed = true;
        for id in 0..4_100u32 {
            remember_tombstone(&mut live, &wide_publication(id));
        }
        assert_eq!(live.operation_tombstones.len(), 4_100);
        let exported = live.operation_tombstones.clone();
        let saved = live.save(&[], true).expect("save indexed snapshot");
        assert!(saved.operation_tombstones.is_empty());
        assert_eq!(saved.tombstone_high_water, 4_100);
        let document = Document {
            format: persist::FORMAT_VERSION,
            state: saved,
        };
        let restored = MemoryMdkStorage::from_document(document).expect("reload");
        restored.enable_incremental_history().unwrap();
        let error = restored
            .put_publication(wide_publication(9_999))
            .expect_err("a new id without a lookup fails closed");
        assert!(error.to_string().contains("not consulted"), "{error}");
        restored
            .consult_history("alert-1", Some(exported[1].clone()))
            .unwrap();
        let retired = restored
            .put_publication(wide_publication(1))
            .expect_err("retired identity");
        assert!(retired.to_string().contains("retired"), "{retired}");
        restored.consult_history("alert-9999", None).unwrap();
        restored
            .put_publication(wide_publication(9_999))
            .expect("a looked-up new operation is admitted");
        let again = MemoryMdkStorage::from_document(restored.to_document().unwrap()).unwrap();
        again.enable_incremental_history().unwrap();
        let missing = again
            .put_publication(wide_publication(1))
            .expect_err("a restart without the lookup fails closed");
        assert!(missing.to_string().contains("not consulted"), "{missing}");
    }

    #[test]
    fn historical_record_authenticates_lifecycle_and_identity() {
        let key = [17; 32];
        let manifest = HistoryManifest { revision: 6, writer: "writer-a".into(), ..Default::default() };
        let stone = stamp_tombstone(remember_sample(), &key, "project", "aa", 6, "writer-a").unwrap();
        verify_tombstone(&stone, &key, "project", "aa", &manifest).unwrap();
        for updated in [
            OperationTombstone { push_phase: "rejected".into(), ..stone.clone() },
            OperationTombstone { recipient_hex: "other".into(), ..stone.clone() },
            OperationTombstone { message_event_id: "other".into(), ..stone.clone() },
            OperationTombstone { bound_revision: 5, ..stone.clone() },
        ] {
            assert!(verify_tombstone(&updated, &key, "project", "aa", &manifest).is_err());
        }
        assert!(verify_tombstone(&stone, &[18; 32], "project", "aa", &manifest).is_err());
        assert!(verify_tombstone(&stone, &key, "other", "aa", &manifest).is_err());
    }

    #[test]
    fn in_flight_relay_work_survives_generic_journal_pressure() {
        let storage = MemoryMdkStorage::empty();
        let original = sample_publication(1);
        storage.put_publication(original.clone()).unwrap();
        storage.protect_in_flight_publications([original.alert_id.clone()]).unwrap();
        for id in 2..=state::MAX_JOURNAL as u32 + 1 {
            storage.put_publication(wide_publication(id)).unwrap();
        }
        let retained = storage.publication(&original.alert_id).unwrap().unwrap();
        assert_eq!(retained.message, original.message);
        assert!(storage.tombstone(&original.alert_id).unwrap().is_none());
        assert!(storage.tombstone("alert-2").unwrap().is_some());

        storage.protect_in_flight_publications([]).unwrap();
        storage.put_publication(wide_publication(10_000)).unwrap();
        assert!(storage.publication(&original.alert_id).unwrap().is_none());
        assert!(storage.tombstone(&original.alert_id).unwrap().is_some());
    }

    #[test]
    fn retryable_unobservable_push_remains_in_the_journal() {
        let storage = MemoryMdkStorage::empty();
        let mut pending = sample_publication(1);
        pending.push_phase = "unobservable".into();
        pending.publications.push(PublicationRecord {
            attempt_id: "attempt-a".into(),
            event_id: "trigger-a".into(),
            role: "push".into(),
            destination: String::new(), phase: "unobservable".into(), server: String::new(),
            reason: "publication_timeout".into(), started_at_ms: 0, finished_at_ms: 1,
        });
        storage.put_publication(pending).unwrap();
        for id in 2..=state::MAX_JOURNAL as u32 + 2 {
            storage.put_publication(wide_publication(id)).unwrap();
        }
        assert!(storage.publication("alert-1").unwrap().is_some());
        assert!(storage.tombstone("alert-1").unwrap().is_none());
        let started = storage.publication("alert-1").unwrap().unwrap().started_at_ms;
        storage.expire_overdue_pushes(started + 899_999, 900_000).unwrap();
        assert!(!storage.publication("alert-1").unwrap().unwrap().settled());
        storage.expire_overdue_pushes(started + 900_000, 900_000).unwrap();
        storage.put_publication(wide_publication(10_000)).unwrap();
        let retired = storage.tombstone("alert-1").unwrap().unwrap();
        assert_eq!(retired.message_phase, "relay_accepted");
        assert_eq!(retired.push_phase, "expired");

    }

    #[test]
    fn retired_attempt_capture_contains_the_final_ordered_receipts_and_rolls_back() {
        let storage = MemoryMdkStorage::empty();
        storage.enable_incremental_history().unwrap();
        storage.capture_retired_attempts().unwrap();
        for id in 1..=state::MAX_JOURNAL as u32 {
            let mut row = wide_publication(id);
            row.message_phase = "publication_attempted".into();
            storage.consult_history(&row.alert_id, None).unwrap();
            storage.put_publication(row).unwrap();
        }
        let mut row = storage.publication("alert-1").unwrap().unwrap();
        let mut attempt = PublicationRecord {
            attempt_id: "attempt-a".into(), event_id: "event".into(), role: "message".into(),
            destination: "fixture".into(), phase: "completion_unknown".into(), server: String::new(),
            reason: "relay_disconnected".into(), started_at_ms: 1, finished_at_ms: 2,
        };
        row.publications.push(attempt.clone());
        storage.put_publication(row.clone()).unwrap();
        attempt.attempt_id = "attempt-b".into();
        attempt.phase = "relay_accepted".into();
        row.publications[0].phase = "rejected".into();
        row.publications.push(attempt);
        row.message_phase = "relay_accepted".into();
        let mut fresh = wide_publication(9_000);
        fresh.message_phase = "publication_attempted".into();
        storage.consult_history(&fresh.alert_id, None).unwrap();
        let retire = |storage: &MemoryMdkStorage| -> StorageResult<()> {
            storage.put_publication(row.clone())?;
            storage.put_publication(fresh.clone())
        };
        let result: StorageResult<()> = storage.with_transaction(|storage| {
            retire(storage)?;
            Err(StorageError::Backend("fixture rollback".into()))
        });
        assert!(result.is_err());
        assert!(storage.take_retired_attempts().unwrap().is_empty());
        assert!(storage.take_pending_tombstones().unwrap().is_empty());
        assert_eq!(storage.publication("alert-1").unwrap().unwrap().publications[0].phase, "completion_unknown");
        storage.with_transaction(retire).unwrap();
        let archived = storage.take_retired_attempts().unwrap();
        assert_eq!(archived.len(), 1);
        assert_eq!(archived["alert-1"], row.publications);
        let facts = storage.take_pending_tombstones().unwrap();
        assert_eq!(facts.len(), 1);
        assert_eq!(facts[0].alert_id, "alert-1");
        assert_eq!(facts[0].message_phase, "relay_accepted");
    }

    #[test]
    fn ordinary_admission_does_not_scan_the_historical_index() {
        let storage = MemoryMdkStorage::empty();
        storage.enable_incremental_history().unwrap();
        let mut external = Vec::new();
        let mut previous = 1u128;
        for history in [100usize, 1_000, 10_000] {
            while external.len() < history {
                external.push(format!("old-{}", external.len()));
            }
            let started = std::time::Instant::now();
            for index in 0..40 {
                let id = format!("fresh-{history}-{index}");
                storage.consult_history(&id, None).unwrap();
                let mut row = wide_publication(index as u32);
                row.alert_id = id;
                storage.put_publication(row).unwrap();
            }
            let elapsed = started.elapsed().as_micros();
            let scan_started = std::time::Instant::now();
            for _ in 0..40 {
                let _ = external.iter().find(|item| item.as_str() == "missing");
            }
            let scan = scan_started.elapsed().as_micros();
            eprintln!("history={history} admission_us={elapsed} full_scan_us={scan}");
            assert!(elapsed < previous.saturating_mul(8).max(20_000), "{elapsed} after {history}");
            previous = elapsed.max(1);
        }
        assert_eq!(external.len(), 10_000);
        assert!(storage.tombstone("old-1").unwrap().is_none());
    }

    fn remember_sample() -> OperationTombstone {
        let mut live = state::State::new();
        remember_tombstone(&mut live, &wide_publication(1));
        live.operation_tombstones.pop().unwrap()
    }

    fn wide_publication(id: u32) -> PreparedPublication {
        use cgka_traits::{Timestamp, TransportEnvelope, TransportMessage, TransportSource};
        let mut hash = [0u8; 32];
        hash[..4].copy_from_slice(&id.to_le_bytes());
        PreparedPublication {
            alert_id: format!("alert-{id}"),
            recipient_hex: String::new(),
            authorized_recipients: Vec::new(),
            membership_generation: 0,
            device_authorization: Vec::new(),
            operation_kind: "chat".into(),
            payload_sha256: hash,
            group_id: GroupId::new(vec![1, 2, 3, 4]),
            message: TransportMessage {
                id: MessageId::new(id.to_le_bytes().to_vec()),
                payload: id.to_le_bytes().to_vec(),
                timestamp: Timestamp(1),
                causal_deps: Vec::new(),
                source: TransportSource("nostr".into()),
                envelope: TransportEnvelope::GroupMessage {
                    transport_group_id: vec![1],
                },
            },
            confirmed: false,
            message_phase: "relay_accepted".into(),
            pending_ref: None,
            needs_mdk_confirm: false,
            welcomes: Vec::new(),
            push_trigger: None,
            push_published: false,
            push_phase: "not_required".into(),
            push_event_id: None,
            started_at_ms: 1,
            updated_at_ms: 1,
            message_attempts: 1,
            message_publication_attempts: 1,
            message_reconcile_attempts: 1,
            unknown_attempts: 0,
            token_wait_attempts: 0,
            push_publication_attempts: 0,
            unobservable_attempts: 0,
            push_attempts: 0,
            publications: Vec::new(),
        }
    }

    fn sample_publication(id: u8) -> PreparedPublication {
        use cgka_traits::{Timestamp, TransportEnvelope, TransportMessage, TransportSource};
        PreparedPublication {
            alert_id: format!("alert-{id}"),
            recipient_hex: String::new(),
            authorized_recipients: Vec::new(),
            membership_generation: 0,
            device_authorization: Vec::new(),
            operation_kind: "chat".into(),
            payload_sha256: [id; 32],
            group_id: GroupId::new(vec![1, 2, 3, 4]),
            message: TransportMessage {
                id: MessageId::new(vec![id]),
                payload: vec![id],
                timestamp: Timestamp(1),
                causal_deps: Vec::new(),
                source: TransportSource("nostr".into()),
                envelope: TransportEnvelope::GroupMessage {
                    transport_group_id: vec![1],
                },
            },
            confirmed: false,
            message_phase: "relay_accepted".into(),
            pending_ref: None,
            needs_mdk_confirm: false,
            welcomes: Vec::new(),
            push_trigger: None,
            push_published: false,
            push_phase: "not_required".into(),
            push_event_id: None,
            started_at_ms: 1,
            updated_at_ms: 1,
            message_attempts: 1,
            message_publication_attempts: 1,
            message_reconcile_attempts: 1,
            unknown_attempts: 0,
            token_wait_attempts: 0,
            push_publication_attempts: 0,
            unobservable_attempts: 0,
            push_attempts: 0,
            publications: Vec::new(),
        }
    }
}
