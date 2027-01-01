//! One Marmot account-device backed by [`mdk_do_storage::MemoryMdkStorage`].
//!
//! Each call builds an official [`cgka_engine::Engine`], hydrates stored groups,
//! and drops the engine before the caller seals the snapshot. The engine is
//! the only MLS implementation. This crate does not publish to relays.

pub mod clock;
mod roster;
use roster::Admission;
pub use roster::{test_id as roster_test_id, welcome_id as roster_welcome_id};
pub use mdk_do_storage::{
    LiveOpenMlsRecord, LiveProtocolRecords, LiveProtocolView, MessageContent, MessageMutation,
    MessageQuery, MessageRead, MessageReadResult, MessageSelection, OrderedMessage, SupersessionDraft, message_content, pending_output_identity, with_message_reader,
    RetainedImageAuthority, RetainedImageBase, RetainedImageCommit, RetainedImageDirectory, RetainedImageEdit,
    RetainedImageEntry, RetainedImageId, RetainedImageKind, RetainedImageMember, RetainedImageRecord,
    VerifiedRetainedImageBase, VerifiedRetainedImageDirectory, VerifiedRetainedImageRecord,
};
pub use mdk_do_storage::{AccountBinding, SyncCursor};
#[cfg(mdk_selected_queries)]
pub use cgka_engine::openmls_projection::{ReplayContinuation, refused_repair_allowance, retained_anchor_epoch_from_snapshot_name, replacement_superseded_source_epoch};
#[cfg(mdk_selected_queries)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ConvergenceStep {
    Settled,
    Continue,
    Yielded,
    WaitingForInput,
}

pub use watchdog_core::marmot_failure;
pub mod inbox;
pub mod publication;
pub mod push;

pub use mdk_do_storage::{
    CapacityReading, HistoryManifest, MAX_DOCUMENT_BYTES, MAX_INGRESS_MARKERS, PreparedPublication, RecordCipher, RecordCommitment, RecordScope, SealBinding, split_sealed, verify_split_protocol,
    verify_tombstone, stamp_tombstone, publication_tombstone, is_terminal_push_target, ConversationMigration, OperationTombstone, PublicationChanges, PublicationRecord, ServerRelays, StoredWake,
    KEY_PACKAGE_OPERATION, KEY_PACKAGE_RECOVERY,
};
pub use watchdog_core::marmot_conversation::{ConversationConfig, MarmotConversationMode};

use std::collections::BTreeSet;
use std::sync::Arc;

use cgka_engine::account_identity_proof::{
    AccountIdentityProofRequest, AccountIdentityProofSigner,
};
use cgka_engine::{Engine, EngineBuilder, FeatureRegistry};
use cgka_traits::app_event::{MARMOT_APP_EVENT_KIND_CHAT, MarmotAppEvent};
use cgka_traits::app_components::{
    AppComponentData, DEVICE_ROSTER_COMPONENT_ID, NOSTR_ROUTING_COMPONENT_ID, NostrRoutingV1,
    decode_nostr_routing_v1, default_group_components, encode_nostr_routing_v1,
};
use cgka_traits::group::ProtocolProfile;
use cgka_traits::ingest::IngestOutcome;
use cgka_traits::maintenance::PeriodicMaintenancePolicy;
use cgka_traits::storage::{CommittedRosterStorage, GroupStorage, MaintenanceStorage};
use cgka_traits::{
    CgkaEngine, CreateGroupRequest, EpochId, GroupEvent, GroupId, KeyPackage, MemberId,
    PendingStateRef, SendIntent, SendResult, TransportMessage,
};
use k256::schnorr::SigningKey;
use k256::schnorr::signature::hazmat::PrehashSigner;
use mdk_do_storage::{
    MemoryMdkStorage, PersistError,
};
use nostr::key::{Keys, SecretKey};
use sha2::{Digest, Sha256};
use transport_nostr_peeler::NostrMlsPeeler;

pub use nostr::filter::Filter as RelayFilter;

#[cfg(mdk_selected_queries)]
use cgka_traits::storage::MessageStorage;

/// A relay page may advance only when MDK owns every recoverable input.
#[derive(Debug)]
pub struct RelayIngress {
    /// Only a verified relay event can contribute a cursor position.
    pub position: Option<(u64, String)>,
    /// A deterministic transport-envelope rejection never reaches MDK.
    pub outcome: Option<IngestOutcome>,
    pub chats: Vec<String>,
    pub needs_relay_retry: bool,
}

#[derive(Clone, Copy)]
enum IngressProjection {
    Immediate,
    Deferred,
    #[cfg(mdk_selected_queries)]
    Custody,
}

pub struct PreparedChat {
    pub message: TransportMessage,
    pub skipped_notification_outputs: usize,
}

#[derive(Default)]
struct GroupProjection {
    chats: Vec<String>,
    skipped_notification_outputs: usize,
}

/// A query result may narrow the old range, prove completion, or hold it.
pub enum SyncPage<'a> {
    Backfill { until: u64, newest: u64, boundary_ids: &'a [String] },
    Complete { newest: Option<u64> },
    Hold,
}

/// A signed event verified against the exact relay subscription.
pub struct VerifiedRelayEvent {
    pub position: (u64, String),
    message: Option<TransportMessage>,
}

impl VerifiedRelayEvent {
    pub fn is_group_transport_for(&self, route: &[u8]) -> bool {
        self.message.as_ref().is_some_and(|message| matches!(
            &message.envelope,
            cgka_traits::TransportEnvelope::GroupMessage { transport_group_id }
                if transport_group_id == route
        ))
    }

    pub fn is_account_transport_for(&self, account: &[u8]) -> bool {
        self.message.as_ref().is_some_and(|message| matches!(
            &message.envelope,
            cgka_traits::TransportEnvelope::Welcome { recipient } if recipient.as_slice() == account
        ))
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("storage: {0}")]
    Storage(String),
    #[error("storage: {0}")]
    Provider(cgka_traits::StorageError),
    #[error("engine: {0}")]
    Engine(String),
    #[error("engine: {error}")]
    Protocol {
        step: &'static str,
        error: Box<cgka_traits::EngineError>,
    },
    #[error("alert {alert_id} is already bound to a different payload")]
    AlertConflict { alert_id: String },
    #[error("publication {0} is missing")]
    MissingPublication(String),
    #[error("randomness failed")]
    Random,
    #[error("account secret does not match the Nostr identity")]
    IdentityMismatch,
    #[error("operation {operation_id} is already bound to a different group or kind")]
    OperationConflict { operation_id: String },
    #[error("operation {0} is retired and cannot be encrypted again")]
    Retired(String),
    #[error("push requires an accepted application message")]
    PushBeforeAcceptance,
    #[error("recipient is not a current group member")]
    RecipientAbsent,
    #[error("group contains a member outside the authorized set")]
    UnauthorizedMember,
    #[error("group epoch is unsettled")]
    EpochUnsettled { native_reason: Option<&'static str>, mwg5_progress: bool },
    #[error("group epoch changed before encryption")]
    EpochChanged,
    #[error("group epoch requires repair")]
    EpochRepairRequired,
    #[error("membership transition withheld this operation")]
    MembershipHeld,
    #[error("a roster transition is pending for this conversation")]
    TransitionPending,
    #[error("new alert is not published to a removed account")]
    RemovedAccount,
    #[error("{0}")]
    Roster(&'static str),
}

impl SessionError {
    pub fn native_refusal_reason(&self) -> Option<&'static str> {
        match self {
            Self::EpochUnsettled { native_reason, .. } => *native_reason,
            _ => None,
        }
    }

    pub fn mwg5_refusal_progress(&self) -> bool {
        matches!(self, Self::EpochUnsettled { mwg5_progress: true, .. })
    }

    fn protocol(step: &'static str, error: cgka_traits::EngineError) -> Self {
        Self::Protocol { step, error: Box::new(error) }
    }

    /// Stable observations for the authenticated admission boundary. Display
    /// text belongs to the local error and may contain protocol data.
    pub fn admission_observation(&self) -> (&'static str, &'static str) {
        use cgka_traits::EngineError;
        match self {
            Self::Protocol { step, error } => (*step, match error.as_ref() {
                EngineError::Storage(error) => storage_error_kind(error),
                other => other.privacy_safe_kind(),
            }),
            Self::Provider(error) => ("chat_storage", storage_error_kind(error)),
            Self::Storage(_) => ("chat_storage", "storage"),
            Self::Engine(_) => ("prepare_chat", "engine"),
            Self::AlertConflict { .. } | Self::OperationConflict { .. } => ("operation_binding", "operation_conflict"),
            Self::MissingPublication(_) => ("operation_binding", "publication_missing"),
            Self::Retired(_) => ("operation_binding", "operation_retired"),
            Self::Random => ("prepare_chat", "randomness"),
            Self::IdentityMismatch => ("conversation", "identity_mismatch"),
            Self::PushBeforeAcceptance => ("prepare_chat", "push_before_acceptance"),
            Self::RecipientAbsent => ("conversation", "recipient_absent"),
            Self::UnauthorizedMember => ("conversation", "unauthorized_member"),
            Self::EpochUnsettled { .. } => ("send_application", "app_message_epoch_unsettled"),
            Self::EpochChanged => ("send_application", "app_message_epoch_mismatch"),
            Self::EpochRepairRequired => ("send_application", "epoch_repair_required"),
            Self::MembershipHeld => ("roster_admission", "membership_held"),
            Self::TransitionPending => ("roster_admission", "transition_pending"),
            Self::RemovedAccount => ("roster_admission", "removed_account"),
            Self::Roster(_) => ("roster_admission", "roster_refused"),
        }
    }
}

pub struct Session {
    storage: MemoryMdkStorage,
    keys: Keys,
    proof: Arc<ProofSigner>,
    committed_plain_bytes: Option<usize>,
    #[cfg(mdk_selected_queries)]
    mwg5: bool,
}

impl Session {
    pub fn generate() -> Result<Self, SessionError> {
        let mut secret = [0u8; 32];
        for _ in 0..8 {
            getrandom::getrandom(&mut secret).map_err(|_| SessionError::Random)?;
            if let Ok(session) = Self::bind(MemoryMdkStorage::empty(), secret) {
                return Ok(session);
            }
        }
        Err(SessionError::IdentityMismatch)
    }

    /// Import an existing project sender secret. The public key must match the
    /// Nostr identity derived from those 32 bytes.
    pub fn import(secret: [u8; 32]) -> Result<Self, SessionError> {
        Self::bind(MemoryMdkStorage::empty(), secret)
    }

    pub fn open(
        storage_key: &[u8; 32],
        project_id: &str,
        account_hex: &str,
        sealed: &[u8],
    ) -> Result<Self, SessionError> {
        let (document, plain_bytes) = mdk_do_storage::open_sealed_with_size(
            storage_key,
            SealBinding {
                project_id,
                account_hex,
            },
            sealed,
        )
        .map_err(persist)?;
        Self::open_document(document, plain_bytes, account_hex)
    }

    pub fn open_publications(
        storage_key: &[u8; 32], project_id: &str, account_hex: &str, sealed: &[u8],
        journal: Vec<PreparedPublication>,
    ) -> Result<Self, SessionError> {
        let (mut document, plain_bytes) = mdk_do_storage::open_sealed_with_size(
            storage_key, SealBinding { project_id, account_hex }, sealed,
        ).map_err(persist)?;
        if !document.take_publications().is_empty() {
            return Err(SessionError::Storage("granular protocol snapshot contains publications".into()));
        }
        document.set_publications(journal);
        Self::open_document(document, plain_bytes, account_hex)
    }

    fn open_document(document: mdk_do_storage::Document, plain_bytes: usize, account_hex: &str) -> Result<Self, SessionError> {
        let storage = MemoryMdkStorage::from_document(document).map_err(persist)?;
        Self::bind_committed_storage(storage, Some(plain_bytes), account_hex)
    }

    pub fn split_retained_image_source(
        storage_key: &[u8; 32],
        binding: SealBinding<'_>,
        sealed: &[u8],
    ) -> Result<(RetainedImageBase, Vec<RetainedImageRecord>), SessionError> {
        mdk_do_storage::open_sealed(storage_key, binding, sealed)
            .and_then(|document| document.split_retained_images(binding))
            .map_err(persist)
    }

    /// Capture the already verified live state for the inactive image importer.
    /// The caller commits the original sealed source separately from this view.
    pub fn retained_image_import(
        &self,
        binding: SealBinding<'_>,
    ) -> Result<(RetainedImageBase, Vec<RetainedImageRecord>), SessionError> {
        let mut document = self.storage.to_document().map_err(persist)?;
        drop(document.take_publications());
        document.split_retained_images(binding).map_err(persist)
    }

    /// Open an inactive granular retained-image view with the real MDK engine.
    /// The caller authenticates its directories against the current authority.
    pub fn open_retained_image_view(
        account_hex: &str,
        authority: RetainedImageAuthority<'_>,
        base: VerifiedRetainedImageBase<'_>,
        directories: Vec<VerifiedRetainedImageDirectory<'_>>,
        records: Vec<VerifiedRetainedImageRecord<'_>>,
        journal: Vec<PreparedPublication>,
    ) -> Result<Self, SessionError> {
        let storage = MemoryMdkStorage::from_retained_image_base(authority, base, directories, records, journal)
            .map_err(persist)?;
        Self::bind_committed_storage(storage, None, account_hex)
    }

    /// Open the inactive granular authority before starting a canonical engine.
    pub fn open_live_retained_view(
        account_hex: &str,
        authority: RetainedImageAuthority<'_>,
        base: VerifiedRetainedImageBase<'_>,
        directories: Vec<VerifiedRetainedImageDirectory<'_>>,
        records: Vec<VerifiedRetainedImageRecord<'_>>,
        journal: Vec<PreparedPublication>,
        live: LiveProtocolView,
    ) -> Result<Self, SessionError> {
        let storage = MemoryMdkStorage::open_retained_scope(
            authority, base, directories, records, journal, Some(live),
        ).map_err(persist)?;
        Self::bind_committed_storage(storage, None, account_hex)
    }

    fn bind_committed_storage(
        storage: MemoryMdkStorage,
        plain_bytes: Option<usize>,
        account_hex: &str,
    ) -> Result<Self, SessionError> {
        let secret = storage
            .account_secret()
            .ok_or_else(|| SessionError::Storage("account secret is missing".into()))?;
        let mut session = Self::bind(storage, secret)?;
        session.committed_plain_bytes = plain_bytes;
        if session.public_key_hex() != account_hex.to_ascii_lowercase() {
            return Err(SessionError::IdentityMismatch);
        }
        Ok(session)
    }

    pub fn committed_plain_bytes(&self) -> Option<usize> {
        self.committed_plain_bytes
    }

    pub fn seal(&self, storage_key: &[u8; 32], project_id: &str) -> Result<Vec<u8>, SessionError> {
        let document = self.storage.to_document().map_err(persist)?;
        mdk_do_storage::seal(
            storage_key,
            SealBinding {
                project_id,
                account_hex: &self.public_key_hex(),
            },
            &document,
        )
        .map_err(persist)
    }

    pub fn seal_protocol(&self, storage_key: &[u8; 32], project_id: &str) -> Result<(Vec<u8>, Vec<PreparedPublication>), SessionError> {
        let mut document = self.storage.to_document().map_err(persist)?;
        let journal = document.take_publications();
        let sealed = mdk_do_storage::seal(
            storage_key, SealBinding { project_id, account_hex: &self.public_key_hex() }, &document,
        ).map_err(persist)?;
        Ok((sealed, journal))
    }

    pub fn seal_protocol_state(&self, storage_key: &[u8; 32], project_id: &str) -> Result<Vec<u8>, SessionError> {
        let document = self.storage.to_protocol_document().map_err(persist)?;
        mdk_do_storage::seal(
            storage_key, SealBinding { project_id, account_hex: &self.public_key_hex() }, &document,
        ).map_err(persist)
    }

    /// Observers queued by MDK. Run them only after the Durable Object
    /// compare-and-swap commits. A losing writer drops them unrun.
    pub fn take_commit_hooks(&self) -> Vec<Box<dyn FnOnce() + Send + 'static>> {
        self.storage.drain_commit_hooks()
    }

    pub fn public_key_hex(&self) -> String {
        hex::encode(self.keys.public_key().to_bytes())
    }

    pub fn storage(&self) -> &MemoryMdkStorage {
        &self.storage
    }

    pub fn revision(&self) -> Result<u64, SessionError> {
        self.storage.revision().map_err(map_storage)
    }

    pub fn binding(&self) -> Result<AccountBinding, SessionError> {
        let mut binding = self.storage.binding().map_err(map_storage)?;
        binding.reconcile_roster_routes();
        Ok(binding)
    }

    /// Bind this Durable Object to one project, recipient, and relay set.
    /// A different recipient is refused once a group exists.
    pub fn configure(
        &self,
        project_id: &str,
        recipient_hex: &str,
        relays: &[String],
        replace: bool,
    ) -> Result<bool, SessionError> {
        let existing = self.binding()?;
        let reused = !existing.project_id.is_empty();
        self.storage
            .set_binding(
                AccountBinding {
                    project_id: project_id.to_owned(),
                    recipient_hex: recipient_hex.to_ascii_lowercase(),
                    extra_recipients: existing.extra_recipients,
                    relays: if relays.is_empty() {
                        existing.relays
                    } else {
                        relays.to_vec()
                    },
                    welcome_relays: existing.welcome_relays,
                    nostr_group_hex: existing.nostr_group_hex,
                    group_id_hex: existing.group_id_hex,
                    migrations: existing.migrations,
                    membership_generation: existing.membership_generation,
                    roster_transitions: existing.roster_transitions,
                    membership_intents: existing.membership_intents,
                },
                replace,
            )
            .map_err(map_storage)?;
        Ok(reused)
    }

    /// Records the other accounts of an explicit group.
    ///
    /// The primary recipient stays the original operation binding. A different
    /// list is refused once a group exists, so a later catalog edit cannot
    /// rewrite that group.
    pub fn note_explicit_members(&self, extras: &[String]) -> Result<(), SessionError> {
        let sender = self.public_key_hex();
        let binding = self.binding()?;
        let mut normalized = Vec::new();
        for extra in extras {
            let extra = extra.trim().to_ascii_lowercase();
            if extra.len() != 64 || !extra.chars().all(|ch| ch.is_ascii_hexdigit()) {
                return Err(SessionError::Engine("explicit group member is invalid".into()));
            }
            if extra == sender || extra == binding.recipient_hex || normalized.iter().any(|item| item == &extra) {
                return Err(SessionError::Engine("explicit group member is not distinct".into()));
            }
            normalized.push(extra);
        }
        if normalized.len() > 7 {
            return Err(SessionError::Engine("explicit group is too large".into()));
        }
        if normalized == binding.extra_recipients {
            return Ok(());
        }
        if binding.group_id_hex.is_some() {
            return Err(SessionError::Engine("explicit group membership does not match the stored operation".into()));
        }
        let mut next = binding;
        next.extra_recipients = normalized;
        self.storage.set_binding(next, false).map_err(map_storage)?;
        Ok(())
    }

    pub async fn fresh_key_package(&self) -> Result<KeyPackage, SessionError> {
        let mut engine = if self.storage.message_ledger_bound().map_err(map_storage)? {
            self.build_engine(self.storage.scoped_startup(None))?
        } else {
            self.engine()?
        };
        let package = engine.fresh_key_package().await.map_err(map_engine)?;
        self.note_epochs()?;
        Ok(package)
    }

    pub async fn create_group(
        &self,
        operation_id: &str,
        name: &str,
        members: Vec<KeyPackage>,
        relays: Vec<String>,
    ) -> Result<(GroupId, Vec<TransportMessage>), SessionError> {
        self.create_conversation(operation_id, name, members, relays, None).await
    }

    pub async fn create_conversation(
        &self,
        operation_id: &str,
        name: &str,
        members: Vec<KeyPackage>,
        relays: Vec<String>,
        migration: Option<(&str, &str)>,
    ) -> Result<(GroupId, Vec<TransportMessage>), SessionError> {
        self.create_conversation_in_scope(operation_id, name, members, relays, migration, None).await
    }

    #[cfg(mdk_selected_queries)]
    pub async fn create_scoped_conversation(
        &self, group: &GroupId, operation_id: &str, name: &str, members: Vec<KeyPackage>, relays: Vec<String>,
        migration: Option<(&str, &str)>,
    ) -> Result<(GroupId, Vec<TransportMessage>), SessionError> {
        self.storage.require_provisional_live_group(group).map_err(map_storage)?;
        self.create_conversation_in_scope(operation_id, name, members, relays, migration, Some(group)).await
    }

    async fn create_conversation_in_scope(
        &self,
        operation_id: &str,
        name: &str,
        members: Vec<KeyPackage>,
        relays: Vec<String>,
        migration: Option<(&str, &str)>,
        _scoped: Option<&GroupId>,
    ) -> Result<(GroupId, Vec<TransportMessage>), SessionError> {
        if let Some(existing) = self.storage.publication(operation_id).map_err(map_storage)? {
            if existing.operation_kind != "welcome" {
                return Err(SessionError::OperationConflict {
                    operation_id: operation_id.to_owned(),
                });
            }
            let welcomes = if existing.welcomes.is_empty() {
                vec![existing.message.clone()]
            } else {
                existing.welcomes.clone()
            };
            return Ok((existing.group_id, welcomes));
        }
        let mut binding = self.binding()?;
        if binding.group_id_hex.is_some() && migration.is_none() {
            return Err(SessionError::Engine(
                "conversation already exists".into(),
            ));
        }
        let mut nostr_group_id = [0u8; 32];
        getrandom::getrandom(&mut nostr_group_id).map_err(|_| SessionError::Random)?;
        let routing = NostrRoutingV1::new(nostr_group_id, relays.clone())
            .map_err(|error| SessionError::Engine(error))?;
        let routing_bytes = encode_nostr_routing_v1(&routing)
            .map_err(|error| SessionError::Engine(error))?;
        let request = CreateGroupRequest {
            name: name.to_owned(),
            description: String::new(),
            members,
            required_features: Vec::new(),
            app_components: vec![AppComponentData {
                component_id: NOSTR_ROUTING_COMPONENT_ID,
                data: routing_bytes,
            }],
            initial_admins: Vec::new(),
        };
        #[cfg(mdk_selected_queries)]
        let (group_id, result) = if let Some(group) = _scoped {
            self.build_engine(self.storage.scoped_startup(None))?
                .create_conversation_with_id(request, group.clone()).await.map_err(map_engine)?
        } else {
            self.engine()?.create_group(request).await.map_err(map_engine)?
        };
        #[cfg(not(mdk_selected_queries))]
        let (group_id, result) = self.engine()?.create_group(request).await.map_err(map_engine)?;
        let (welcomes, pending, needs_confirm) = match result {
            SendResult::FoundingGroupCreated { welcomes } => (welcomes, None, false),
            SendResult::GroupCreated { welcomes, pending } => {
                (welcomes, Some(pending.as_u64()), true)
            }
            other => {
                return Err(SessionError::Engine(format!(
                    "group creation returned {other:?}"
                )));
            }
        };
        let welcome = welcomes
            .first()
            .cloned()
            .ok_or_else(|| SessionError::Engine("group creation produced no welcome".into()))?;
        let group_hex = hex::encode(group_id.as_slice());
        let route = hex::encode(nostr_group_id);
        if let Some((migration_id, source)) = migration {
            binding.migrations.insert(migration_id.to_owned(), ConversationMigration {
                source_group: source.to_owned(), target_group: group_hex, target_route: route,
                welcome_relays: relays, prepared_at_ms: clock::unix_ms(), committed: false, cancelled: false,
            });
        } else {
            binding.group_id_hex = Some(group_hex);
            binding.nostr_group_hex = Some(route);
            binding.welcome_relays = relays;
            if binding.membership_generation == 0 {
                binding.membership_generation = 1;
            }
        }
        self.storage.set_binding(binding, false).map_err(map_storage)?;
        self.storage
            .put_publication(blank_publication(
                operation_id,
                "welcome",
                hash_text(operation_id),
                group_id.clone(),
                welcome,
                pending,
                needs_confirm,
                welcomes.clone(),
                "not_required",
            ))
            .map_err(map_storage)?;
        self.note_epochs()?;
        let _ = self.storage.bump_revision().map_err(map_storage)?;
        Ok((group_id, welcomes))
    }

    pub fn conversation_profile(&self, group_id: &GroupId) -> Result<Option<ConversationConfig>, SessionError> {
        let group = self.storage.get_group(group_id).map_err(map_storage)?;
        if group.removed || group.disbanded.is_some() {
            return Ok(None);
        }
        if group.required_capabilities.app_components.contains(DEVICE_ROSTER_COMPONENT_ID) {
            return Ok(None);
        }
        // Hydration gates access to committed state after a partial restore.
        self.engine_for(group_id)?.epoch(group_id).map_err(map_engine)?;
        let name = group.name.trim().to_owned();
        let roster = self.storage.committed_roster(group_id).map_err(map_storage)?
            .ok_or_else(|| SessionError::Engine("committed conversation roster is unavailable".into()))?;
        let mode = if name.is_empty() && roster.members.ids().len() == 2 {
            MarmotConversationMode::Direct
        } else {
            MarmotConversationMode::Group
        };
        Ok(Some(ConversationConfig { mode, name }))
    }

    pub fn conversation_membership(&self, group_id: &GroupId) -> Result<Option<usize>, SessionError> {
        let binding = self.binding()?;
        let members = self.member_ids(group_id)?;
        let roster = self.storage.committed_roster(group_id).map_err(map_storage)?
            .ok_or_else(|| SessionError::Engine("committed conversation roster is unavailable".into()))?;
        let accounts = roster.members.ids().iter().map(|member| hex::encode(member.as_slice())).collect::<Vec<_>>();
        let sender = self.public_key_hex();
        let recipients = authorized_recipient_hexes(&binding);
        let refs = recipients.iter().map(String::as_str).collect::<Vec<_>>();
        if watchdog_core::group_auth::authorize_explicit_roster(&accounts, &sender, &refs).is_err()
            || watchdog_core::group_auth::authorize_explicit_roster(&members, &sender, &refs).is_err() {
            return Ok(None);
        }
        Ok(Some(members.iter().filter(|member| recipients.iter().any(|id| id == *member)).count()))
    }

    pub fn reusable_conversation(&self, config: &ConversationConfig, excluding: Option<&str>) -> Result<Option<GroupId>, SessionError> {
        self.reusable_conversation_with_welcome(config, excluding, |group| {
            Ok(self.storage.welcome_publication_for_group(group).map_err(map_storage)?
                .map(|welcome| welcome.started_at_ms))
        })
    }

    /// The caller supplies the preparation time of the first retained Welcome
    /// for each candidate group, or authenticated absence of local admission.
    pub fn reusable_conversation_with_welcome(
        &self,
        config: &ConversationConfig,
        excluding: Option<&str>,
        mut welcome_started_at: impl FnMut(&str) -> Result<Option<u64>, SessionError>,
    ) -> Result<Option<GroupId>, SessionError> {
        let mut candidates = Vec::new();
        for id in self.storage.list_groups().map_err(map_storage)? {
            let group = hex::encode(id.as_slice());
            if excluding == Some(group.as_str()) || self.conversation_profile(&id)?.as_ref() != Some(config) || self.conversation_membership(&id)?.is_none() {
                continue;
            }
            // A locally created conversation must retain its exact Welcome. A
            // separately joined group needs independent admission evidence.
            let Some(started_at) = welcome_started_at(&group)? else {
                return Err(SessionError::Engine("existing conversation admission is unknown".into()));
            };
            candidates.push((started_at, group, id));
        }
        // Prefer the most recently created matching local conversation.
        candidates.sort_unstable_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
        Ok(candidates.pop().map(|(_, _, id)| id))
    }

    pub fn conversation_route(&self, id: &GroupId) -> Result<(String, Vec<String>), SessionError> {
        let engine = self.engine_for(id)?;
        let bytes = engine.app_component(id, NOSTR_ROUTING_COMPONENT_ID).map_err(map_engine)?
            .ok_or_else(|| SessionError::Engine("conversation routing is unavailable".into()))?;
        let routing = decode_nostr_routing_v1(&bytes).map_err(SessionError::Engine)?;
        Ok((hex::encode(routing.nostr_group_id), routing.relays))
    }

    /// Apply MDK's local-forget transition in an isolated retained rehearsal.
    pub fn forget_retained_rehearsal_group(&self, group: &GroupId) -> Result<bool, SessionError> {
        self.engine_for(group)?.forget_group_local(group).map_err(map_engine)
    }

    pub async fn join_welcome(&self, welcome: TransportMessage) -> Result<(), SessionError> {
        let mut engine = self.engine()?;
        let _joined = engine.join_welcome(welcome).await.map_err(map_engine)?;
        self.note_epochs()?;
        let _ = self.storage.bump_revision().map_err(map_storage)?;
        Ok(())
    }

    pub async fn ingest_event(&self, event: serde_json::Value) -> Result<Vec<String>, SessionError> {
        self.ingest(Self::decode_transport_event(event)?).await
    }

    fn decode_transport_event(event: serde_json::Value) -> Result<TransportMessage, SessionError> {
        let parsed: transport_nostr_peeler::NostrTransportEvent = serde_json::from_value(event)
            .map_err(|error| SessionError::Engine(error.to_string()))?;
        parsed.to_transport_message().map_err(|error| SessionError::Engine(error.to_string()))
    }

    /// Only deterministic envelope rejection is terminal here. An error after
    /// entering MDK leaves the caller's staging session unusable for commit.
    pub async fn ingest_relay_event(
        &self, event: serde_json::Value, filter: &RelayFilter,
    ) -> Result<RelayIngress, SessionError> {
        let Some(event) = Self::verify_relay_event(event, filter) else {
            return Ok(RelayIngress { position: None, outcome: None, chats: Vec::new(), needs_relay_retry: false });
        };
        self.ingest_verified_relay_event(event).await
    }

    pub fn verify_relay_event(event: serde_json::Value, filter: &RelayFilter) -> Option<VerifiedRelayEvent> {
        let signed: nostr::event::Event = serde_json::from_value(event.clone()).ok()?;
        if !filter.match_event(&signed, nostr::filter::MatchEventOptions::new()) || signed.verify().is_err() {
            return None;
        }
        let position = (signed.created_at.as_secs(), signed.id.to_hex());
        let message = Self::decode_transport_event(event).ok();
        Some(VerifiedRelayEvent { position, message })
    }

    pub async fn ingest_verified_relay_event(&self, event: VerifiedRelayEvent) -> Result<RelayIngress, SessionError> {
        let VerifiedRelayEvent { position, message } = event;
        let mut ingress = if let Some(message) = message {
            self.ingest_observed(message).await?
        } else {
            RelayIngress { position: None, outcome: None, chats: Vec::new(), needs_relay_retry: false }
        };
        ingress.position = Some(position);
        Ok(ingress)
    }

    pub async fn ingest_verified_relay_event_in_group(
        &self, group: &GroupId, event: VerifiedRelayEvent, _convergence_parked: bool,
    ) -> Result<RelayIngress, SessionError> {
        let VerifiedRelayEvent { position, message } = event;
        let mut ingress = match message {
            Some(message) if matches!(message.envelope, cgka_traits::TransportEnvelope::GroupMessage { .. }) => {
                #[cfg(mdk_selected_queries)]
                if _convergence_parked && self.storage.message_ledger_bound().map_err(map_storage)? {
                    if let Some(owner) = self.storage.processed_transport_owner(&message.id).map_err(map_storage)? {
                        if &owner != group {
                            return Err(SessionError::Storage("processed transport belongs to another group".into()));
                        }
                        // The transport can be owned before its MLS work is
                        // settled. Avoid repeating a wake only where the
                        // authoritative pass has already parked.
                        return Ok(RelayIngress {
                            position: Some(position),
                            outcome: Some(IngestOutcome::Ignored {
                                category: cgka_traits::ingest::InputRejectionCategory::Duplicate,
                            }),
                            chats: Vec::new(),
                            needs_relay_retry: false,
                        });
                    }
                }
                self.ingest_in_group(group, message, false).await?
            }
            // The selected scope cannot own a Welcome or another account
            // envelope. Keep the relay window until that path can own it.
            Some(_) => RelayIngress { position: None, outcome: None, chats: Vec::new(), needs_relay_retry: true },
            None => RelayIngress { position: None, outcome: None, chats: Vec::new(), needs_relay_retry: false },
        };
        ingress.position = Some(position);
        Ok(ingress)
    }

    #[cfg(mdk_selected_queries)]
    pub async fn ingest_owned_relay_event(
        &self, group: &GroupId, event: VerifiedRelayEvent, ordinal: Option<u64>,
    ) -> Result<RelayIngress, SessionError> {
        let VerifiedRelayEvent { position, message } = event;
        let message = message.ok_or_else(|| SessionError::Engine("owned transport envelope is missing".into()))?;
        if !matches!(&message.envelope, cgka_traits::TransportEnvelope::GroupMessage { .. }) {
            return Err(SessionError::Engine("owned transport is outside the group scope".into()));
        }
        self.storage.scope_owned_ingress(message.id.clone(), group.clone(), ordinal).map_err(map_storage)?;
        let mut ingress = self.ingest_group_with_projection(group, message, IngressProjection::Custody).await?;
        ingress.position = Some(position);
        Ok(ingress)
    }

    #[cfg(mdk_selected_queries)]
    pub async fn ingest_scoped_account_event(&self, event: VerifiedRelayEvent) -> Result<RelayIngress, SessionError> {
        let VerifiedRelayEvent { position, message } = event;
        let message = message.ok_or_else(|| SessionError::Engine("account envelope is missing".into()))?;
        if !matches!(&message.envelope, cgka_traits::TransportEnvelope::Welcome { recipient }
            if recipient.as_slice() == self.keys.public_key().to_bytes())
        {
            return Err(SessionError::Engine("account envelope has another recipient".into()));
        }
        let mut engine = self.build_engine(self.storage.scoped_startup(None))?;
        engine.hydrate_stable_groups_from_storage().map_err(|error| SessionError::protocol("seed_groups", error))?;
        let mut outcome = self.ingest_with_engine(engine, message, IngressProjection::Deferred).await?;
        outcome.position = Some(position);
        Ok(outcome)
    }

    #[cfg(mdk_selected_queries)]
    pub fn pending_rejoins(&self, group: &GroupId) -> Result<Vec<serde_json::Value>, SessionError> {
        self.engine_for(group)?.pending_group_rejoins_for(Some(group)).map_err(map_engine)
            .map(|offers| offers.into_iter().filter_map(|offer| {
                let rejoin = offer.rejoin?;
                Some(serde_json::json!({
                    "welcomeId":hex::encode(offer.message_id.as_slice()),
                    "groupIdHex":hex::encode(offer.group_id.as_slice()),
                    "offeredEpoch":rejoin.epoch.0,
                    "localStateToken":hex::encode(rejoin.local_state_token),
                }))
            }).collect())
    }

    #[cfg(mdk_selected_queries)]
    pub async fn confirm_rejoin(
        &self, group: &GroupId, welcome: &cgka_traits::MessageId, token: &[u8],
    ) -> Result<(), SessionError> {
        let mut engine = self.engine_for(group)?;
        let prior = engine.drain_events();
        let confirmed = engine.confirm_group_rejoin(welcome, token).await.map_err(map_engine)?;
        if &confirmed != group {
            return Err(SessionError::Engine("consent installed another group".into()));
        }
        let events = engine.drain_events();
        drop(engine);
        self.storage.note_welcome_replacement(group, welcome, true).map_err(map_storage)?;
        self.record_unqueued_group_events(prior.into_iter().chain(events))?;
        self.note_epochs()?;
        Ok(())
    }

    pub async fn ingest(&self, message: TransportMessage) -> Result<Vec<String>, SessionError> {
        Ok(self.ingest_observed(message).await?.chats)
    }

    /// The caller has already checked the authenticated transport route for this group.
    pub async fn ingest_in_group(
        &self, group: &GroupId, message: TransportMessage, defer_projection: bool,
    ) -> Result<RelayIngress, SessionError> {
        let projection = if defer_projection { IngressProjection::Deferred } else { IngressProjection::Immediate };
        self.ingest_group_with_projection(group, message, projection).await
    }

    async fn ingest_group_with_projection(
        &self, group: &GroupId, message: TransportMessage, projection: IngressProjection,
    ) -> Result<RelayIngress, SessionError> {
        #[cfg(mdk_selected_queries)]
        let prior_epoch = self.epoch(group)?;
        let engine = self.engine_for(group)?;
        let ingested = self.ingest_with_engine(engine, message, projection).await?;
        #[cfg(mdk_selected_queries)]
        if self.epoch(group)? != prior_epoch {
            self.storage.stage_buffered_replay_wake(group).map_err(map_storage)?;
        }
        Ok(ingested)
    }

    async fn ingest_observed(&self, message: TransportMessage) -> Result<RelayIngress, SessionError> {
        self.ingest_with_engine(self.engine()?, message, IngressProjection::Immediate).await
    }

    async fn ingest_with_engine(
        &self, mut engine: Engine<MemoryMdkStorage>, message: TransportMessage, projection: IngressProjection,
    ) -> Result<RelayIngress, SessionError> {
        let prior = engine.drain_events();
        #[cfg(mdk_selected_queries)]
        let welcome = matches!(&message.envelope, cgka_traits::TransportEnvelope::Welcome{..}).then(|| message.id.clone());
        let outcome = engine.ingest(message).await.map_err(map_engine)?;
        #[cfg(mdk_selected_queries)]
        if let Some(welcome) = welcome {
            if let Some(draft) = self.storage.live_supersession().map_err(map_storage)? {
                let group = draft.group.as_ref().ok_or_else(|| SessionError::Engine("replacement group missing".into()))?;
                self.storage.note_welcome_replacement(group, &welcome, false).map_err(map_storage)?;
            }
        }
        #[cfg(mdk_selected_queries)]
        if !matches!(projection, IngressProjection::Deferred) {
            // Native hosts schedule buffered outcomes alongside the engine's
            // supplemental pending-group signals.
            let mut pending = engine.drain_pending_convergence_groups();
            if let IngestOutcome::Buffered { group_id, .. } = &outcome {
                pending.push(group_id.clone());
            }
            self.storage.stage_live_convergence(pending).map_err(map_storage)?;
        }
        let needs_relay_retry = engine.last_ingest_left_object_unpersisted();
        let events = engine.drain_events();
        drop(engine);
        let chats = if !matches!(projection, IngressProjection::Immediate) {
            self.record_unqueued_group_events(prior.into_iter().chain(events))?.chats
        } else {
            self.record_group_events(prior)?;
            self.record_group_events(events)?.chats
        };
        self.note_epochs()?;
        let _ = self.storage.bump_revision().map_err(map_storage)?;
        Ok(RelayIngress { position: None, outcome: Some(outcome), chats, needs_relay_retry })
    }

    #[cfg(mdk_selected_queries)]
    pub fn advance_refused_repair(&self, group: &GroupId, window: cgka_traits::storage::RefusedRepairWindow)
        -> Result<cgka_traits::storage::RefusedRepairProgress, SessionError>
    {
        self.engine_for(group)?.advance_refused_repair_page(group, window).map_err(map_engine)
    }

    #[cfg(mdk_selected_queries)]
    pub async fn advance_scoped_convergence(&self, group: &GroupId) -> Result<ConvergenceStep, SessionError> {
        self.advance_scoped_convergence_inner(group, None, None).await
    }

    #[cfg(mdk_selected_queries)]
    pub async fn advance_scoped_replay(
        &self, group: &GroupId, replay: &mut Option<ReplayContinuation>, probe_limit: Option<usize>,
    ) -> Result<ConvergenceStep, SessionError> {
        self.advance_scoped_convergence_inner(group, Some(replay), probe_limit).await
    }

    #[cfg(mdk_selected_queries)]
    async fn advance_scoped_convergence_inner(
        &self, group: &GroupId, replay: Option<&mut Option<ReplayContinuation>>, probe_limit: Option<usize>,
    ) -> Result<ConvergenceStep, SessionError> {
        let prior_epoch = self.epoch(group)?;
        let storage = replay.as_ref().map(|_| self.storage.scoped_group_startup(group).scoped_replay_slices());
        let mut engine = self.engine_for_with(group, storage)?;
        if let Some(probes) = probe_limit {
            engine.limit_background_replay_probes(probes);
        }
        match engine.prepare_convergence_cutoff_delay_ms(group).map_err(map_engine)? {
            Some(0) => {},
            Some(_) => return Ok(ConvergenceStep::Continue),
            None if engine.convergence_pass_parked(group).map_err(map_storage)? => {
                return Ok(ConvergenceStep::WaitingForInput);
            },
            None => return Ok(ConvergenceStep::Settled),
        }
        let mut replay = replay;
        if let Some(continuation) = replay.as_deref_mut().and_then(Option::take) {
            engine.resume_background_replay(group, continuation);
        }
        let prior = engine.drain_events();
        let settled = engine.advance_convergence_inputs_with_row_budget(group, 8).await.map_err(map_engine)?;
        let yielded = if let Some(slot) = replay {
            *slot = engine.take_background_replay(group);
            slot.is_some() && !settled
        } else {
            false
        };
        self.record_unqueued_group_events(prior.into_iter().chain(engine.drain_events()))?;
        self.note_epochs()?;
        if self.epoch(group)? != prior_epoch {
            self.storage.stage_buffered_replay_wake(group).map_err(map_storage)?;
        }
        if settled {
            // A settled native pass can leave later inputs outside its frozen
            // membership. Give native scheduling a fresh scoped transaction
            // to check for another pass. The early idle/parked return above
            // does not stage another wake.
            self.storage.stage_live_convergence(vec![group.clone()]).map_err(map_storage)?;
            Ok(ConvergenceStep::Settled)
        } else if yielded {
            Ok(ConvergenceStep::Yielded)
        } else if engine.convergence_pass_parked(group).map_err(map_storage)? {
            Ok(ConvergenceStep::WaitingForInput)
        } else {
            Ok(ConvergenceStep::Continue)
        }
    }

    /// Advance the pinned MDK reducer and leave app output in durable order.
    #[cfg(mdk_selected_queries)]
    pub async fn advance_buffered_replay(&self, group: &GroupId, window: cgka_traits::storage::BufferedReplayWindow)
        -> Result<cgka_traits::storage::BufferedReplayProgress, SessionError>
    {
        let prior_epoch = self.epoch(group)?;
        let mut engine = self.engine_for(group)?;
        let prior = engine.drain_events();
        let progress = engine.advance_buffered_replay_page(group, window).await.map_err(map_engine)?;
        self.storage.stage_live_convergence(engine.drain_pending_convergence_groups()).map_err(map_storage)?;
        self.record_unqueued_group_events(prior.into_iter().chain(engine.drain_events()))?;
        self.note_epochs()?;
        if self.epoch(group)? != prior_epoch {
            self.storage.stage_buffered_replay_wake(group).map_err(map_storage)?;
        }
        Ok(progress)
    }

    /// Discover a group-local page without applying or acknowledging it.
    pub fn pending_output_page(&self, group: &GroupId) -> Result<(Vec<GroupEvent>, bool), SessionError> {
        self.storage.require_live_output_group(group).map_err(map_storage)?;
        self.storage.scoped_output_page(group).map_err(map_storage)
    }

    /// Settle only the exact page already delivered to the consumer.
    pub fn acknowledge_output_page(&self, group: &GroupId, projected: Vec<GroupEvent>) -> Result<bool, SessionError> {
        let (current, _) = self.pending_output_page(group)?;
        if projected.is_empty() || !current.starts_with(&projected) {
            return Err(SessionError::Storage("pending output page changed".into()));
        }
        self.refresh_pending_output(group, projected.len())?;
        if !self.pending_output_page(group)?.0.starts_with(&projected) {
            // The upgraded value remains pending. In particular, do not
            // apply side effects from the earlier projection.
            return Ok(false);
        }
        self.project_pending_output(group, projected)?;
        Ok(true)
    }

    /// The scheduled consumer applies the authoritative value and removes it
    /// in the same account transaction. The caller commits both effects.
    #[cfg(mdk_selected_queries)]
    pub fn settle_pending_output(&self, group: &GroupId, observe: impl FnOnce(&[GroupEvent])) -> Result<(usize, usize), SessionError> {
        let (page, _) = self.pending_output_page(group)?;
        if page.is_empty() {
            return Ok((0, 0));
        }
        self.refresh_pending_output(group, page.len())?;
        let (page, _) = self.pending_output_page(group)?;
        observe(&page);
        let count = page.len();
        let projected = self.project_pending_output(group, page)?;
        Ok((count, projected.chats.len()))
    }

    fn refresh_pending_output(&self, group: &GroupId, count: usize) -> Result<(), SessionError> {
        // The builder can upgrade an older same-ID output in this view.
        drop(self.build_engine(self.storage.scoped_startup(Some((group, count))))?);
        Ok(())
    }

    fn project_pending_output(&self, group: &GroupId, events: Vec<GroupEvent>) -> Result<GroupProjection, SessionError> {
        // Old output still belongs to the consumer, but it no longer proves
        // that its sender's leaf participates in the current group copy.
        let active = match self.storage.get_group(group) {
            Ok(record) if !record.removed && record.disbanded.is_none() && !record.unrecoverable => self.active_leaves(group)?,
            Ok(_) | Err(cgka_traits::StorageError::NotFound) => Vec::new(),
            Err(error) => return Err(map_storage(error)),
        };
        self.project_group_events(events, Some((group, &active)))
    }

    fn record_unqueued_group_events(
        &self, events: impl IntoIterator<Item = GroupEvent>,
    ) -> Result<GroupProjection, SessionError> {
        // Only events already owned by MDK's durable output queue can wait
        // for acknowledgement. Apply immediate host effects before commit.
        let mut immediate = Vec::new();
        for event in events {
            if !self.storage.owns_pending_output(&event).map_err(map_storage)? {
                immediate.push(event);
            }
        }
        self.record_group_events(immediate)
    }

    fn record_group_events(&self, events: Vec<GroupEvent>) -> Result<GroupProjection, SessionError> {
        self.project_group_events(events, None)
    }

    fn project_group_events(
        &self, events: Vec<GroupEvent>, active: Option<(&GroupId, &[(String, u32)])>,
    ) -> Result<GroupProjection, SessionError> {
        let mut projection = GroupProjection::default();
        for event in &events {
            match event {
                GroupEvent::GroupMemberLeavesRemoved {
                    group_id, leaves, ..
                } => {
                    let group_hex = hex::encode(group_id.as_slice());
                    for leaf in leaves {
                        self.storage
                            .retire_leaf(
                                &group_hex,
                                &hex::encode(leaf.member.as_slice()),
                                leaf.leaf_index,
                            )
                            .map_err(map_storage)?;
                    }
                }
                GroupEvent::MessageReceived {
                    payload,
                    group_id,
                    sender_leaf_index,
                    sender,
                    epoch,
                    ..
                } => {
                    let sender_hex = hex::encode(sender.as_slice());
                    if let Some(leaf) = sender_leaf_index.as_ref().filter(|leaf| {
                        active.is_none_or(|(group, leaves)| group == group_id
                            && leaves.iter().any(|(member, index)| member == &sender_hex && index == *leaf))
                    }) {
                        self.storage
                            .observe_leaf(
                                &hex::encode(group_id.as_slice()),
                                &sender_hex,
                                *leaf,
                                epoch.0,
                            )
                            .map_err(map_storage)?;
                    }
                    if let Ok(app) = MarmotAppEvent::decode(payload) {
                        if app.kind == MARMOT_APP_EVENT_KIND_CHAT {
                            projection.chats.push(app.content.clone());
                        }
                        if matches!(app.kind, 447 | 448 | 449) {
                            let group_hex = hex::encode(group_id.as_slice());
                            let Ok(records) = push::records_from_gossip(app.kind, &group_hex, &app.content) else {
                                // MDK has already authenticated and retained the input. An
                                // unsupported notification payload cannot update the token directory.
                                projection.skipped_notification_outputs += 1;
                                continue;
                            };
                            self.observe_gossip(
                                group_id,
                                records,
                                *sender_leaf_index,
                                &sender_hex,
                                *epoch,
                            )?;
                        }
                    }
                }
                _ => {}
            }
        }
        self.storage
            .acknowledge_projected_application_events(&events)
            .map_err(map_storage)?;
        Ok(projection)
    }

    /// Encrypt one chat alert. The same alert id and text returns the original
    /// ciphertext. A different text for that id fails closed.
    pub async fn send_chat(
        &self,
        alert_id: &str,
        group_id: &GroupId,
        text: &str,
    ) -> Result<TransportMessage, SessionError> {
        Ok(self.prepare_chat(alert_id, group_id, text).await?.message)
    }

    /// Prepare a signed chat together with the observations made while
    /// projecting pending output. The host reports these after commit.
    pub async fn prepare_chat(
        &self,
        alert_id: &str,
        group_id: &GroupId,
        text: &str,
    ) -> Result<PreparedChat, SessionError> {
        let payload_sha256 = hash_text(text);
        if let Some(retired) = self.storage.tombstone(alert_id).map_err(map_storage)? {
            if retired.payload_sha256 != payload_sha256
                || retired.group_id != *group_id
                || retired.operation_kind != "chat"
            {
                return Err(SessionError::OperationConflict {
                    operation_id: alert_id.to_owned(),
                });
            }
            return Err(SessionError::Retired(alert_id.to_owned()));
        }
        if let Some(existing) = self.storage.publication(alert_id).map_err(map_storage)? {
            if existing.payload_sha256 != payload_sha256 {
                return Err(SessionError::AlertConflict {
                    alert_id: alert_id.to_owned(),
                });
            }
            if existing.group_id != *group_id || existing.operation_kind != "chat" {
                return Err(SessionError::OperationConflict {
                    operation_id: alert_id.to_owned(),
                });
            }
            return Ok(PreparedChat { message: existing.message, skipped_notification_outputs: 0 });
        }
        let admission = self.prepare_admission(alert_id, group_id, text)?;
        self.encrypt_chat(alert_id, group_id, text, payload_sha256, admission)
            .await
    }

    async fn encrypt_chat(
        &self,
        alert_id: &str,
        group_id: &GroupId,
        text: &str,
        payload_sha256: [u8; 32],
        admission: Admission,
    ) -> Result<PreparedChat, SessionError> {
        let binding = self.binding()?;
        if binding.recipient_hex.len() != 64 {
            return Err(SessionError::RecipientAbsent);
        }
        if self.storage.message_ledger_bound().map_err(map_storage)?
            && self.storage.has_pending_group_output(group_id).map_err(map_storage)?
        {
            return Err(SessionError::Storage("selected group has pending application output".into()));
        }
        let mut engine = self.engine_for(group_id)?;
        let allowed = member_ids_for(&self.public_key_hex(), &admission.roster);
        let app = MarmotAppEvent::new(
            self.public_key_hex(),
            unix_now(),
            MARMOT_APP_EVENT_KIND_CHAT,
            Vec::new(),
            text,
        );
        let payload = app.encode().map_err(|error| SessionError::Engine(error.to_string()))?;
        let recipients = admission.roster.clone();
        let intent = |engine: &Engine<MemoryMdkStorage>| {
            let members = engine.members(group_id)
                .map_err(|error| SessionError::protocol("group_members", error))?;
            if recipients.iter().any(|id| !members.iter().any(|member| member_hex(member) == *id)) {
                return Err(SessionError::RecipientAbsent);
            }
            if members.iter().any(|member| !allowed.iter().any(|id| id == &member.id)) {
                return Err(SessionError::UnauthorizedMember);
            }
            let pin = engine.epoch_pin(group_id)
                .map_err(|error| SessionError::protocol("epoch_pin", error))?;
            Ok(SendIntent::AppMessage {
                group_id: group_id.clone(),
                payload: payload.clone(),
                expected_epoch: Some(pin),
                only_to_members: Some(allowed.clone()),
            })
        };
        #[cfg(mdk_selected_queries)]
        if self.mwg5 {
            // These are notifications of durable work restored at hydration.
            // Reconciliation can reopen the exact publication independently.
            // Anything generated after this point needs an owner before a
            // protocol-only refusal transaction can be committed.
            let _ = engine.drain_auto_publish();
            let _ = engine.drain_auto_proposals();
        }
        let result = engine.send(intent(&engine)?).await;
        // MDK may fold a retained commit or select a different branch in send's
        // preflight. This specific refusal guarantees that encryption never
        // started. Reauthorize and pin the new branch in the same engine once,
        // while it still holds the convergence progress.
        let result = match result {
            Err(cgka_traits::EngineError::AppMessageEpochMismatch { .. }) => {
                engine.send(intent(&engine)?).await
            }
            result => result,
        };
        if matches!(result, Err(cgka_traits::EngineError::AppMessageEpochUnsettled { .. })) {
            #[cfg(mdk_selected_queries)]
            let native_reason = engine.last_pinned_send_refusal();
            #[cfg(not(mdk_selected_queries))]
            let native_reason = None;
            let mwg5_progress = false;
            #[cfg(mdk_selected_queries)]
            let mwg5_progress = if self.mwg5 && native_reason == Some("foreground_budget_exhausted") {
                // Run one native background input slice, without draining or
                // staging outbound intents. Leave the guarded chat refused.
                engine.advance_convergence_inputs(group_id).await
                    .map_err(|error| SessionError::protocol("mwg5_deferred_recovery", error))?;
                if engine.drain_auto_publish().is_empty() && engine.drain_auto_proposals().is_empty() {
                    self.record_unqueued_group_events(engine.drain_events())?;
                    self.note_epochs()?;
                    true
                } else {
                    // This protocol-only transaction cannot own publications.
                    false
                }
            } else {
                mwg5_progress
            };
            return Err(SessionError::EpochUnsettled { native_reason, mwg5_progress });
        }
        let result = result.map_err(|error| {
            use cgka_traits::EngineError;
            match error {
                EngineError::AppMessageEpochMismatch { .. } => SessionError::EpochChanged,
                EngineError::AppMessageNewMembers => SessionError::UnauthorizedMember,
                EngineError::GroupUnrecoverableRepairRequired { .. } => SessionError::EpochRepairRequired,
                EngineError::InvalidTransition(ref transition) if transition.from == "RestoredEpoch" => {
                    SessionError::EpochRepairRequired
                }
                other => SessionError::protocol("send_application", other),
            }
        })?;
        let SendResult::ApplicationMessage { msg, .. } = result else {
            return Err(SessionError::Engine(format!(
                "chat send returned {result:?}"
            )));
        };
        let events = engine.drain_events();
        drop(engine);
        // A send's convergence pass can deliver previously retained token
        // updates and member removals. Apply them before preparing a trigger.
        let projection = self.record_group_events(events)?;
        let mut publication = blank_publication(
            alert_id,
            "chat",
            payload_sha256,
            group_id.clone(),
            msg.clone(),
            None,
            false,
            Vec::new(),
            "not_attempted",
        );
        publication.authorized_recipients.clone_from(&admission.roster);
        publication.membership_generation = admission.generation;
        publication.device_authorization.clone_from(&admission.devices);
        if publication.recipient_hex.is_empty() {
            publication.recipient_hex.clone_from(&binding.recipient_hex);
        }
        self.storage
            .put_publication(publication)
            .map_err(map_storage)?;
        self.note_epochs()?;
        let _ = self.storage.bump_revision().map_err(map_storage)?;
        Ok(PreparedChat { message: msg, skipped_notification_outputs: projection.skipped_notification_outputs })
    }

    #[cfg(all(mdk_selected_queries, not(target_arch = "wasm32")))]
    pub async fn qualification_evolve_membership(
        &self, intent: SendIntent,
    ) -> Result<(TransportMessage, Vec<TransportMessage>), SessionError> {
        let mut engine = self.engine()?;
        let SendResult::GroupEvolution { msg, welcomes, pending, .. } = engine.send(intent).await.map_err(map_engine)? else {
            return Err(SessionError::Engine("qualification expected a prepared evolution".into()));
        };
        engine.confirm_published(pending).await.map_err(map_engine)?;
        Ok((msg, welcomes))
    }

    #[cfg(all(mdk_selected_queries, not(target_arch = "wasm32")))]
    pub async fn qualification_cancelled_invite(
        &self, group_id: &GroupId, packages: Vec<KeyPackage>,
    ) -> Result<Vec<cgka_traits::message::MessageRecord>, SessionError> {
        let mut engine = self.engine()?;
        let SendResult::GroupEvolution { welcomes, pending, .. } = engine.send(SendIntent::Invite {
            group_id: group_id.clone(), key_packages: packages, initial_admins: Vec::new(),
        }).await.map_err(map_engine)? else {
            return Err(SessionError::Engine("qualification expected a staged invitation".into()));
        };
        let before = welcomes.iter().map(|message| self.storage.get_message(&message.id))
            .collect::<Result<Vec<_>, _>>().map_err(map_storage)?;
        engine.publish_failed(pending).await.map_err(map_engine)?;
        Ok(before)
    }

    /// Stage a native invite for the inactive Worker qualification route.
    /// The fixture journals the commit and reads Welcome delivery artifacts
    /// from MDK after settlement.
    #[cfg(mdk_selected_queries)]
    pub async fn qualification_stage_invite(
        &self, operation: &str, group: &GroupId, packages: Vec<KeyPackage>,
    ) -> Result<(TransportMessage, Vec<cgka_traits::MessageId>), SessionError> {
        if self.storage.publication(operation).map_err(map_storage)?.is_some() {
            return Err(SessionError::OperationConflict { operation_id: operation.to_owned() });
        }
        let mut engine = self.engine_for(group)?;
        let SendResult::GroupEvolution { msg, welcomes, pending } = engine.send(SendIntent::Invite {
            group_id: group.clone(), key_packages: packages, initial_admins: Vec::new(),
        }).await.map_err(map_engine)? else {
            return Err(SessionError::Engine("qualification expected a staged invitation".into()));
        };
        engine.retain_journaled_invite(pending, &msg).map_err(map_engine)?;
        let ids = welcomes.into_iter().map(|message| message.id).collect();
        self.storage.put_publication(blank_publication(
            operation, "self_update", hash_text(operation), group.clone(), msg.clone(),
            Some(pending.as_u64()), true, Vec::new(), "not_required",
        )).map_err(map_storage)?;
        Ok((msg, ids))
    }

    pub async fn self_update(
        &self,
        operation_id: &str,
        group_id: &GroupId,
    ) -> Result<(TransportMessage, u64), SessionError> {
        let payload_sha256 = hash_text(operation_id);
        if let Some(existing) = self.storage.publication(operation_id).map_err(map_storage)? {
            if existing.group_id != *group_id || existing.operation_kind != "self_update" {
                return Err(SessionError::OperationConflict {
                    operation_id: operation_id.to_owned(),
                });
            }
            let pending = existing.pending_ref.ok_or_else(|| {
                SessionError::Engine("stored update has no pending reference".into())
            })?;
            return Ok((existing.message, pending));
        }
        let mut engine = self.engine_for(group_id)?;
        let result = engine
            .send(SendIntent::SelfUpdate {
                group_id: group_id.clone(),
            })
            .await
            .map_err(map_engine)?;
        let SendResult::GroupEvolution {
            msg,
            pending,
            welcomes,
        } = result
        else {
            return Err(SessionError::Engine(format!(
                "self-update returned {result:?}"
            )));
        };
        if !welcomes.is_empty() {
            return Err(SessionError::Engine(
                "self-update produced unexpected welcomes".into(),
            ));
        }
        self.storage
            .put_publication(blank_publication(
                operation_id,
                "self_update",
                payload_sha256,
                group_id.clone(),
                msg.clone(),
                Some(pending.as_u64()),
                true,
                Vec::new(),
                "not_required",
            ))
            .map_err(map_storage)?;
        self.note_epochs()?;
        let _ = self.storage.bump_revision().map_err(map_storage)?;
        Ok((msg, pending.as_u64()))
    }

    pub async fn confirm(&self, operation_id: &str) -> Result<(), SessionError> {
        let Some(mut existing) = self.storage.publication(operation_id).map_err(map_storage)? else {
            return Err(SessionError::MissingPublication(operation_id.to_owned()));
        };
        if self.confirm_prepared(&mut existing).await? {
            self.storage.put_publication(existing).map_err(map_storage)?;
        }
        Ok(())
    }

    /// Confirm only the MDK operation. The caller owns the publication receipt
    /// and must commit it together with this session's protocol changes.
    /// This transition uses the prepared message and pending reference only.
    pub async fn confirm_prepared(&self, existing: &mut PreparedPublication) -> Result<bool, SessionError> {
        if existing.confirmed {
            return Ok(false);
        }
        let stored_pending = existing.pending_ref.ok_or_else(|| {
            SessionError::Engine("publication has no pending reference".into())
        })?;
        let mut engine = self.engine_for(&existing.group_id)?;
        // A restarted engine restores a staged evolution under a new pending
        // reference and queues the original ciphertext on the auto-publish
        // buffer. Confirm that reference. The ciphertext does not change.
        let pending = engine
            .drain_auto_publish()
            .into_iter()
            .find(|item| item.msg == existing.message)
            .map(|item| item.pending.as_u64())
            .unwrap_or(stored_pending);
        engine
            .confirm_published(PendingStateRef::new(pending))
            .await
            .map_err(map_engine)?;
        existing.pending_ref = Some(pending);
        existing.confirmed = true;
        if existing.message_phase != "relay_accepted" {
            existing.message_reconcile_attempts = existing.message_reconcile_attempts.saturating_add(1);
        }
        existing.message_phase = "relay_accepted".into();
        existing.updated_at_ms = clock::unix_ms();
        self.note_epochs()?;
        let _ = self.storage.bump_revision().map_err(map_storage)?;
        Ok(true)
    }

    pub fn signed_key_package_event(
        &self,
        package: &KeyPackage,
    ) -> Result<serde_json::Value, SessionError> {
        use base64::Engine as _;
        use base64::engine::general_purpose::STANDARD;
        use nostr::event::FinalizeEvent;
        use nostr::prelude::{EventBuilder, Kind, Tag, Timestamp};
        let digest = hex::encode(sha2::Sha256::digest(&package.bytes));
        let event = EventBuilder::new(Kind::Custom(30443), STANDARD.encode(&package.bytes))
            .tags([
                Tag::custom("d", ["watchdog".to_owned()]),
                Tag::custom("client", ["nostr-watchdog".to_owned()]),
                Tag::custom("mls_protocol_version", ["1.0".to_owned()]),
                Tag::custom("i", [digest]),
            ])
            .custom_created_at(Timestamp::from_secs(unix_now()))
            .finalize(&self.keys)
            .map_err(|error| SessionError::Engine(error.to_string()))?;
        serde_json::to_value(&event).map_err(|error| SessionError::Engine(error.to_string()))
    }

    pub fn encoded_package_hex(event: &serde_json::Value) -> Result<String, SessionError> {
        use base64::Engine as _;
        let content = event.get("content").and_then(|value| value.as_str()).unwrap_or("");
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(content)
            .map_err(|error| SessionError::Engine(error.to_string()))?;
        Ok(hex::encode(bytes))
    }

    /// Accept a relay key-package event only when it is signed by the configured recipient.
    pub fn key_package_from_relay_event(
        value: &serde_json::Value,
        recipient_hex: &str,
    ) -> Result<KeyPackage, SessionError> {
        use base64::Engine as _;
        use base64::engine::general_purpose::STANDARD;
        let event: nostr::event::Event = serde_json::from_value(value.clone())
            .map_err(|error| SessionError::Engine(error.to_string()))?;
        if event.kind != nostr::event::Kind::Custom(30443) {
            return Err(SessionError::Engine(
                "key package kind is not 30443".into(),
            ));
        }
        if hex::encode(event.pubkey.to_bytes()) != recipient_hex.to_ascii_lowercase() {
            return Err(SessionError::Engine(
                "key package belongs to a different account".into(),
            ));
        }
        event
            .verify()
            .map_err(|error| SessionError::Engine(error.to_string()))?;
        let bytes = STANDARD
            .decode(event.content.as_str())
            .map_err(|error| SessionError::Engine(error.to_string()))?;
        let mut package = KeyPackage::new(bytes).with_protocol_profile(ProtocolProfile::Current);
        package.source = Some(cgka_traits::KeyPackageSource {
            event_id: cgka_traits::MessageId::new(event.id.to_bytes().to_vec()),
        });
        Ok(package)
    }

    /// Select current device slots belonging to a single authorized account.
    /// The relay envelope and the embedded MDK credential must agree.
    pub fn recipient_key_packages(events: &[serde_json::Value], recipient: &str) -> Vec<KeyPackage> {
        use cgka_engine::key_package::key_package_metadata;
        use std::collections::BTreeSet;

        let mut events = events.iter().filter_map(|value| {
            let event: nostr::event::Event = serde_json::from_value(value.clone()).ok()?;
            (event.pubkey.to_hex() == recipient && event.verify().is_ok()).then_some((event, value))
        }).collect::<Vec<_>>();
        let now = unix_now();
        events.retain(|(event, _)| event.created_at.as_secs() <= now.saturating_add(60));
        events.sort_by(|(a, _), (b, _)| b.created_at.cmp(&a.created_at).then_with(|| a.id.cmp(&b.id)));

        let mut slots = BTreeSet::new();
        let mut candidates = Vec::new();
        for (event, value) in &events {
            if event.kind != nostr::event::Kind::Custom(30443) {
                continue;
            }
            let slot = value["tags"].as_array().and_then(|tags| tags.iter()
                .find(|tag| tag[0] == "d")).and_then(|tag| tag[1].as_str()).unwrap_or_default();
            if !slots.insert(slot) {
                continue;
            }
            let address = format!("30443:{recipient}:{slot}");
            let id = event.id.to_hex();
            let deleted = events.iter().any(|(deletion, value)| {
                deletion.kind == nostr::event::Kind::EventDeletion
                    && deletion.created_at >= event.created_at
                    && value["tags"].as_array().is_some_and(|tags| tags.iter()
                        .any(|tag| (tag[0] == "a" && tag[1] == address) || (tag[0] == "e" && tag[1] == id)))
            });
            if deleted {
                continue;
            }
            let Ok(package) = Self::key_package_from_relay_event(value, recipient) else { continue; };
            let Ok(metadata) = key_package_metadata(&package) else { continue; };
            if metadata.credential_identity_hex != recipient || metadata.not_before > now || now >= metadata.not_after {
                continue;
            }
            candidates.push((package, metadata, event.created_at.as_secs()));
        }
        candidates.sort_by(|(_, a, a_time), (_, b, b_time)| a.last_resort.cmp(&b.last_resort)
            .then_with(|| b_time.cmp(a_time)).then_with(|| a.key_package_ref_hex.cmp(&b.key_package_ref_hex)));
        const FRESHNESS_SECONDS: u64 = 30 * 24 * 60 * 60;
        let fresh = |stamp: u64| stamp.saturating_add(FRESHNESS_SECONDS) >= now;
        let has_fresh = candidates.iter().any(|(_, _, stamp)| fresh(*stamp));
        let mut signature_keys = BTreeSet::new();
        candidates.into_iter()
            .filter(|(_, meta, stamp)| (!has_fresh || fresh(*stamp)) && signature_keys.insert(meta.leaf_signature_key.clone()))
            .take(if has_fresh { 5 } else { 1 })
            .map(|(package, _, _)| package)
            .collect()
    }

    pub fn transport_json(message: &TransportMessage) -> Result<serde_json::Value, SessionError> {
        serde_json::from_slice(&message.payload).map_err(|error| SessionError::Engine(error.to_string()))
    }

    pub fn message_id_hex(message: &TransportMessage) -> String {
        hex::encode(message.id.as_slice())
    }

    pub fn member_ids(&self, group_id: &GroupId) -> Result<Vec<String>, SessionError> {
        let engine = self.engine_for(group_id)?;
        Ok(engine
            .members(group_id)
            .map_err(map_engine)?
            .iter()
            .map(member_hex)
            .collect())
    }

    pub fn epoch(&self, group_id: &GroupId) -> Result<u64, SessionError> {
        Ok(self.storage.get_group(group_id).map_err(map_storage)?.epoch.0)
    }

    /// Record relay acceptance without encrypting again.
    ///
    /// Official MDK confirmation runs only after `accepted` and only when the
    /// stored operation still needs it. An ambiguous or failed publication
    /// keeps the original ciphertext.
    pub async fn note_publication(&self, operation_id: &str, accepted: bool) -> Result<(), SessionError> {
        let Some(existing) = self.storage.publication(operation_id).map_err(map_storage)? else {
            return Err(SessionError::MissingPublication(operation_id.to_owned()));
        };
        if existing.message_phase == "relay_accepted" {
            return Ok(());
        }
        if existing.needs_mdk_confirm {
            if !accepted {
                let mut held = existing;
                held.message_phase = "completion_unknown".into();
                held.unknown_attempts = held.unknown_attempts.saturating_add(1);
                held.updated_at_ms = clock::unix_ms();
                self.storage.put_publication(held).map_err(map_storage)?;
                let _ = self.storage.bump_revision().map_err(map_storage)?;
                return Ok(());
            }
            return self.confirm(operation_id).await;
        }
        let mut held = existing;
        if accepted {
            held.message_phase = "relay_accepted".into();
            held.message_reconcile_attempts = held.message_reconcile_attempts.saturating_add(1);
        } else {
            held.message_phase = "completion_unknown".into();
            held.unknown_attempts = held.unknown_attempts.saturating_add(1);
        }
        held.updated_at_ms = clock::unix_ms();
        self.storage.put_publication(held).map_err(map_storage)?;
        let _ = self.storage.bump_revision().map_err(map_storage)?;
        Ok(())
    }

    /// Attach a push trigger to an already prepared application message.
    /// A second call returns the original trigger bytes.
    pub fn stage_push(&self, alert_id: &str, trigger: &[u8]) -> Result<Vec<u8>, SessionError> {
        let Some(mut existing) = self.storage.publication(alert_id).map_err(map_storage)? else {
            return Err(SessionError::MissingPublication(alert_id.to_owned()));
        };
        if existing.message_phase != "relay_accepted" {
            return Err(SessionError::PushBeforeAcceptance);
        }
        if let Some(stored) = existing.push_trigger.clone() {
            return Ok(stored);
        }
        let message = existing.message.clone();
        existing.push_trigger = Some(trigger.to_vec());
        existing.push_phase = "prepared".into();
        existing.push_published = false;
        existing.updated_at_ms = clock::unix_ms();
        self.storage.put_publication(existing).map_err(map_storage)?;
        let stored = self.storage.publication(alert_id).map_err(map_storage)?;
        if stored.as_ref().and_then(|row| row.push_trigger.clone()).as_deref() != Some(trigger) {
            return Err(SessionError::Engine("push trigger was not stored".into()));
        }
        if stored.unwrap().message != message {
            return Err(SessionError::Engine(
                "push staging changed the application message".into(),
            ));
        }
        Ok(trigger.to_vec())
    }

    /// Replace the stored trigger envelope without counting a publication attempt.
    /// Signed event bytes inside an accepted item are left to the caller.
    pub fn replace_push_envelope(&self, alert_id: &str, trigger: &[u8]) -> Result<(), SessionError> {
        let Some(mut existing) = self.storage.publication(alert_id).map_err(map_storage)? else {
            return Err(SessionError::MissingPublication(alert_id.to_owned()));
        };
        if existing.message_phase != "relay_accepted" {
            return Err(SessionError::PushBeforeAcceptance);
        }
        let message = existing.message.clone();
        existing.push_trigger = Some(trigger.to_vec());
        existing.updated_at_ms = clock::unix_ms();
        self.storage.put_publication(existing).map_err(map_storage)?;
        let stored = self.storage.publication(alert_id).map_err(map_storage)?.unwrap();
        if stored.message != message {
            return Err(SessionError::Engine(
                "push staging changed the application message".into(),
            ));
        }
        Ok(())
    }

    pub fn note_push(
        &self,
        alert_id: &str,
        phase: &str,
        event_id: Option<String>,
    ) -> Result<(), SessionError> {
        let Some(mut existing) = self.storage.publication(alert_id).map_err(map_storage)? else {
            return Err(SessionError::MissingPublication(alert_id.to_owned()));
        };
        if existing.push_phase == "relay_accepted" {
            return Ok(());
        }
        let message = existing.message.clone();
        let message_phase = existing.message_phase.clone();
        if existing.push_phase != phase {
            if phase == "publication_attempted" {
                existing.push_publication_attempts = existing.push_publication_attempts.saturating_add(1);
            }
            if phase == "unobservable" {
                existing.unobservable_attempts = existing.unobservable_attempts.saturating_add(1);
            }
            if phase == "token_unavailable" {
                existing.token_wait_attempts = existing.token_wait_attempts.saturating_add(1);
            }
            if matches!(phase, "relay_accepted" | "rejected" | "unobservable") {
                existing.push_attempts = existing.push_attempts.saturating_add(1);
            }
        }
        existing.push_phase = phase.to_owned();
        existing.push_published = phase == "relay_accepted";
        if event_id.is_some() {
            existing.push_event_id = event_id;
        }
        existing.updated_at_ms = clock::unix_ms();
        self.storage.put_publication(existing).map_err(map_storage)?;
        let stored = self.storage.publication(alert_id).map_err(map_storage)?.unwrap();
        if stored.message != message || stored.message_phase != message_phase {
            return Err(SessionError::Engine(
                "push result changed the application message".into(),
            ));
        }
        Ok(())
    }

    pub fn mark_message_publication(&self, operation_id: &str) -> Result<(), SessionError> {
        let Some(mut existing) = self.storage.publication(operation_id).map_err(map_storage)? else {
            return Err(SessionError::MissingPublication(operation_id.to_owned()));
        };
        existing.message_publication_attempts = existing.message_publication_attempts.saturating_add(1);
        existing.updated_at_ms = clock::unix_ms();
        self.storage.put_publication(existing).map_err(map_storage)?;
        Ok(())
    }

    /// Record a relay result for the exact prepared event. A later failure cannot
    /// downgrade an acceptance, and an unrelated event id is refused.
    pub async fn note_message_outcome(
        &self,
        operation_id: &str,
        outcome: &str,
        event_id: &str,
        destination: &str,
        attempt_id: &str,
        reason: &str,
    ) -> Result<(), SessionError> {
        let Some(mut existing) = self.storage.publication(operation_id).map_err(map_storage)? else {
            return Err(SessionError::MissingPublication(operation_id.to_owned()));
        };
        let Some(confirm) = apply_message_receipt(&mut existing, outcome, event_id, destination, attempt_id, reason)? else {
            return Ok(());
        };
        self.storage.put_publication(existing).map_err(map_storage)?;
        if confirm {
            self.confirm(operation_id).await?;
        }
        Ok(())
    }

    /// Persist one network attempt before any socket is opened.
    /// Returns false when that event already has a verified acceptance.
    pub fn begin_network_attempt(
        &self,
        operation_id: &str,
        role: &str,
        attempt_id: &str,
        event_id: &str,
        destination: &str,
    ) -> Result<bool, SessionError> {
        let Some(mut existing) = self.storage.publication(operation_id).map_err(map_storage)? else {
            return Err(SessionError::MissingPublication(operation_id.to_owned()));
        };
        let result = apply_network_attempt(&mut existing, role, attempt_id, event_id, destination);
        if result == AttemptStart::Recorded {
            self.storage.put_publication(existing).map_err(map_storage)?;
        }
        if result == AttemptStart::Conflict {
            return Err(SessionError::Engine("attempt identity conflicts with the prepared event".into()));
        }
        Ok(result != AttemptStart::Accepted)
    }

    pub fn record_trigger_target(
        &self,
        operation_id: &str,
        event_id: &str,
        server: &str,
        phase: &str,
    ) -> Result<(), SessionError> {
        let row = self.storage.publication(operation_id).map_err(map_storage)?
            .ok_or_else(|| SessionError::MissingPublication(operation_id.to_owned()))?;
        if row.publications.iter().any(|record| record.role == "push" && record.event_id == event_id &&
            (phase == "prepared" || record.phase == phase || record.phase == "relay_accepted")) {
            return Ok(());
        }
        let id = push_target_attempt_id(event_id, phase);
        self.note_trigger(operation_id, phase, event_id, "", &id, push_target_reason(phase), server)?;
        Ok(())
    }

    /// Record one trigger without hiding another trigger's result.
    pub fn note_trigger(
        &self,
        operation_id: &str,
        outcome: &str,
        event_id: &str,
        destination: &str,
        attempt_id: &str,
        reason: &str,
        server: &str,
    ) -> Result<String, SessionError> {
        let Some(mut existing) = self.storage.publication(operation_id).map_err(map_storage)? else {
            return Err(SessionError::MissingPublication(operation_id.to_owned()));
        };
        let message = existing.message.clone();
        let message_phase = existing.message_phase.clone();
        let (phase, changed) = apply_trigger_receipt(&mut existing, outcome, event_id, destination, attempt_id, reason, server);
        if !changed { return Ok(phase); }
        self.storage.put_publication(existing).map_err(map_storage)?;
        let stored = self.storage.publication(operation_id).map_err(map_storage)?.unwrap();
        if stored.message != message || stored.message_phase != message_phase {
            return Err(SessionError::Engine("push result changed the application message".into()));
        }
        Ok(phase)
    }

    pub fn select_push_tokens(&self, group_id: &GroupId) -> Result<Vec<StoredWake>, SessionError> {
        let binding = self.binding()?;
        let leaves = self.active_leaves(group_id)?;
        let sender = self.public_key_hex();

        let group_hex = hex::encode(group_id.as_slice());
        let observed = self.storage.observed_leaves().map_err(map_storage)?;
        let mut selected = Vec::new();
        for wake in self.storage.wakes().map_err(map_storage)? {
            if wake.removed
                || wake.leaf_retired
                || wake.group_id_hex != group_hex
                || wake.member_id_hex == sender
            {
                continue;
            }
            let recipients = authorized_recipient_hexes(&binding);
            if !recipients.iter().any(|id| id == &wake.member_id_hex) {
                continue;
            }
            if !leaves
                .iter()
                .any(|(member, leaf)| member == &wake.member_id_hex && *leaf == wake.leaf_index)
            {
                continue;
            }
            if observed.iter().any(|leaf| {
                leaf.removed
                    && leaf.group_id_hex == group_hex
                    && leaf.member_id_hex == wake.member_id_hex
                    && leaf.leaf_index == wake.leaf_index
            }) {
                continue;
            }
            selected.push(wake);
        }
        Ok(selected)
    }

    /// Devices and notification tokens for each account this group names.
    pub fn recipient_notification_evidence(&self, group_id: &GroupId) -> Result<Vec<serde_json::Value>, SessionError> {
        let recipients = authorized_recipient_hexes(&self.binding()?);
        let members = self.member_ids(group_id)?;
        let tokens = self.select_push_tokens(group_id)?;
        Ok(recipients.into_iter().map(|account| serde_json::json!({
            "account": account,
            "devices": members.iter().filter(|member| *member == &account).count(),
            "tokens": tokens.iter().filter(|wake| wake.member_id_hex == account).count(),
        })).collect())
    }

    pub fn note_token_wait(&self, alert_id: &str) -> Result<(), SessionError> {
        let Some(mut existing) = self.storage.publication(alert_id).map_err(map_storage)? else {
            return Err(SessionError::MissingPublication(alert_id.to_owned()));
        };
        if existing.push_phase == "relay_accepted" {
            return Ok(());
        }
        existing.token_wait_attempts = existing.token_wait_attempts.saturating_add(1);
        if !existing
            .publications
            .iter()
            .any(|record| record.role == "push" && record.phase == "relay_accepted")
        {
            existing.push_phase = "token_unavailable".into();
        }
        existing.updated_at_ms = clock::unix_ms();
        self.storage.put_publication(existing).map_err(map_storage)?;
        Ok(())
    }

    fn observe_gossip(
        &self,
        group_id: &GroupId,
        records: Vec<push::TokenRecord>,
        sender_leaf: Option<u32>,
        sender_hex: &str,
        epoch: EpochId,
    ) -> Result<(), SessionError> {
        let leaves = self.active_leaves(group_id)?;
        let newest_epoch = self.storage.get_group(group_id).map_err(map_storage)?.epoch;
        let previous = self.storage.wakes().map_err(map_storage)?;
        let mut directory = directory_from_wakes(&previous);
        for record in records {
            if record.member_id_hex == self.public_key_hex() {
                continue;
            }
            let retired_version = previous
                .iter()
                .find(|wake| wake.leaf_retired && same_wake_slot(wake, &record));
            if let Some(retired) = retired_version {
                // Only a newer proof announced directly by the owner from this
                // canonical leaf can authorize a replacement after retirement.
                if !record.removed
                    && (record.owner_ts <= retired.owner_ts
                        || epoch != newest_epoch
                        || record.member_id_hex != sender_hex
                        || Some(record.leaf_index) != sender_leaf)
                {
                    continue;
                }
            }
            let _ = directory.admit(record, &leaves);
        }
        self.storage
            .put_wakes(wakes_from_directory(&directory, &previous))
            .map_err(map_storage)?;
        Ok(())
    }

    fn active_leaves(&self, group_id: &GroupId) -> Result<Vec<(String, u32)>, SessionError> {
        let engine = self.engine_for(group_id)?;
        let membership = engine.canonical_group_membership(group_id).map_err(map_engine)?;
        if !membership.local_leaf_active {
            return Ok(Vec::new());
        }
        Ok(membership.member_leaves.into_iter()
            .map(|leaf| (hex::encode(leaf.member.as_slice()), leaf.leaf_index))
            .collect())
    }

    pub fn onboarding_view(&self) -> Result<serde_json::Value, SessionError> {
        let binding = self.binding()?;
        self.conversation_onboarding_view(binding.group_id_hex.as_deref().unwrap_or_default())
    }

    pub fn conversation_onboarding_view(&self, group_hex: &str) -> Result<serde_json::Value, SessionError> {
        let welcome = self.storage.welcome_publication_for_group(group_hex).map_err(map_storage)?;
        self.onboarding_with_welcome(group_hex, welcome.as_ref().map(|row| {
            (row.alert_id.as_str(), row.message_phase == "relay_accepted")
        }))
    }

    /// The caller can supply the exact Welcome status from authenticated
    /// publication metadata without loading any attempt history.
    pub fn onboarding_with_welcome(&self, group_hex: &str, welcome: Option<(&str, bool)>) -> Result<serde_json::Value, SessionError> {
        let binding = self.binding()?;
        let recipients = authorized_recipient_hexes(&binding);
        let observed = self.storage.observed_leaves().map_err(map_storage)?;
        let recipient_seen = !recipients.is_empty() && recipients.iter().all(|id| {
            observed.iter().any(|leaf| !leaf.removed && leaf.member_id_hex == *id && leaf.group_id_hex == group_hex)
        });
        let welcome_accepted = welcome.is_some_and(|(_, accepted)| accepted);
        let welcome_prepared = welcome.is_some();
        let group_persisted = !group_hex.is_empty();
        let ready = welcome_accepted && recipient_seen;
        let completion = if ready {
            "ready"
        } else if welcome_prepared && !welcome_accepted {
            "pending"
        } else if group_persisted {
            "unknown"
        } else {
            "not_started"
        };
        Ok(serde_json::json!({
            "accountInitialized": !binding.project_id.is_empty(),
            "recipientDiscovered": binding.recipient_hex.len() == 64,
            "groupAdmitted": welcome_prepared,
            "groupPersisted": group_persisted,
            "welcomePrepared": welcome_prepared,
            "welcomePublicationPending": welcome_prepared && !welcome_accepted,
            "welcomeAccepted": welcome_accepted,
            "recipientParticipationObserved": recipient_seen,
            "conversationReady": ready,
            "completion": completion,
            "welcomeOperationId": welcome.map(|(operation, _)| operation),
        }))
    }

    pub fn project_operation(&self, operation_id: &str) -> Result<serde_json::Value, SessionError> {
        let Some(row) = self.storage.publication(operation_id).map_err(map_storage)? else {
            let Some(stone) = self.storage.tombstone(operation_id).map_err(map_storage)? else {
                return Err(SessionError::MissingPublication(operation_id.to_owned()));
            };
            let project_id = self.binding().map(|binding| binding.project_id).unwrap_or_default();
            return Ok(project_retired_publication(&stone, &project_id, operation_id));
        };
        let project_id = self.binding().map(|binding| binding.project_id).unwrap_or_default();
        Ok(project_live_publication(&row, &project_id, operation_id))
    }

    pub fn active_key_package(&self) -> Result<Option<PreparedPublication>, SessionError> {
        let canonical = self.storage.publication(KEY_PACKAGE_OPERATION).map_err(map_storage)?;
        let recovery = self.storage.publication(KEY_PACKAGE_RECOVERY).map_err(map_storage)?;
        if canonical.is_some() && recovery.is_some() {
            return Err(SessionError::Engine("multiple active KeyPackage publications".into()));
        }
        let active = canonical.or(recovery);
        if active.as_ref().is_some_and(|row| row.operation_kind != "key_package") {
            return Err(SessionError::Engine("invalid active KeyPackage publication".into()));
        }
        Ok(active)
    }

    pub fn key_package_ready(&self) -> Result<bool, SessionError> {
        self.key_package_readiness().map(|(ready, _)| ready)
    }

    pub fn key_package_readiness(&self) -> Result<(bool, Option<u64>), SessionError> {
        let Some(row) = self.active_key_package()? else {
            return Ok((false, None));
        };
        self.key_package_evidence_readiness(&row.alert_id, &row.message_phase, &row.message.payload)
    }

    /// Check readiness from the selected authenticated preparation and receipt.
    /// A recovery also returns the verified expiry for cached projections.
    pub fn key_package_evidence_readiness(
        &self, identity: &str, phase: &str, payload: &[u8],
    ) -> Result<(bool, Option<u64>), SessionError> {
        if phase != "relay_accepted" {
            return Ok((false, None));
        }
        if identity == KEY_PACKAGE_OPERATION {
            return Ok((true, None));
        }
        if identity != KEY_PACKAGE_RECOVERY {
            return Err(SessionError::Engine("invalid active KeyPackage publication".into()));
        }
        let Ok(event) = serde_json::from_slice(payload) else {
            return Ok((false, None));
        };
        let expiry = self.recovery_package_expiry(&event)?;
        Ok((expiry.is_some(), expiry))
    }

    fn recovery_package_expiry(&self, event: &serde_json::Value) -> Result<Option<u64>, SessionError> {
        use cgka_engine::key_package::{durably_owned_key_packages, key_package_metadata};

        let account = self.public_key_hex();
        let Ok(package) = Self::key_package_from_relay_event(event, &account) else {
            return Ok(None);
        };
        let now = unix_now();
        let Ok(metadata) = key_package_metadata(&package) else {
            return Ok(None);
        };
        if metadata.credential_identity_hex != account || metadata.not_before > now || now >= metadata.not_after {
            return Ok(None);
        }
        let owned = durably_owned_key_packages(&self.storage, ProtocolProfile::Current).map_err(map_engine)?;
        Ok(owned.iter().any(|candidate| candidate.bytes == package.bytes).then_some(metadata.not_after))
    }

    pub async fn ensure_key_package_event(&self) -> Result<serde_json::Value, SessionError> {
        let (_, event) = self.ensure_key_package_publication().await?;
        Ok(event)
    }

    pub async fn ensure_key_package_publication(&self) -> Result<(String, serde_json::Value), SessionError> {
        let retired = self.storage.tombstone(KEY_PACKAGE_OPERATION).map_err(map_storage)?;
        if retired.as_ref().is_some_and(|fact| fact.operation_kind != "key_package") {
            return Err(SessionError::Engine("invalid canonical KeyPackage history".into()));
        }
        if let Some(active) = self.active_key_package()? {
            if retired.is_some() != (active.alert_id == KEY_PACKAGE_RECOVERY) {
                return Err(SessionError::Engine("KeyPackage publication conflicts with history".into()));
            }
            let event = serde_json::from_slice(&active.message.payload)
                .map_err(|error| SessionError::Engine(error.to_string()))?;
            if active.alert_id == KEY_PACKAGE_RECOVERY {
                if self.storage.tombstone(KEY_PACKAGE_RECOVERY).map_err(map_storage)?.is_some() {
                    return Err(SessionError::Engine("KeyPackage publication conflicts with history".into()));
                }
                if self.recovery_package_expiry(&event)?.is_none() {
                    return Err(SessionError::Engine("recovered KeyPackage is no longer usable".into()));
                }
            }
            return Ok((active.alert_id, event));
        }
        let operation = if retired.is_some() { KEY_PACKAGE_RECOVERY } else { KEY_PACKAGE_OPERATION };
        self.storage.require_history_consulted(operation).map_err(map_storage)?;
        if self.storage.tombstone(operation).map_err(map_storage)?.is_some() {
            return Err(SessionError::Retired(operation.to_owned()));
        }
        let package = self.fresh_key_package().await?;
        let event = self.signed_key_package_event(&package)?;
        let event_id = event["id"].as_str().ok_or_else(|| SessionError::Engine("signed KeyPackage is missing its event id".into()))?;
        let event_id = hex::decode(event_id).map_err(|error| SessionError::Engine(error.to_string()))?;
        let payload = serde_json::to_vec(&event).map_err(|error| SessionError::Engine(error.to_string()))?;
        let message = cgka_traits::TransportMessage {
            id: cgka_traits::MessageId::new(event_id),
            payload,
            timestamp: cgka_traits::Timestamp(unix_now()),
            causal_deps: Vec::new(),
            source: cgka_traits::TransportSource("nostr".into()),
            envelope: cgka_traits::TransportEnvelope::GroupMessage {
                transport_group_id: vec![0],
            },
        };
        self.storage
            .put_publication(blank_publication(
                operation,
                "key_package",
                hash_text(operation),
                GroupId::new(vec![0; 16]),
                message,
                None,
                false,
                Vec::new(),
                "not_required",
            ))
            .map_err(map_storage)?;
        Ok((operation.to_owned(), event))
    }

    pub fn note_sync_page(
        &self,
        stream: &str,
        events: &[(u64, String)],
        page_limit: usize,
        complete: bool,
    ) -> Result<(), SessionError> {
        let newest = events.iter().map(|(created, _)| *created).max();
        if !complete {
            return self.note_sync_result(stream, SyncPage::Hold);
        }
        if events.len() >= page_limit {
            if let (Some(until), Some(newest)) = (events.iter().map(|(created, _)| *created).min(), newest) {
                let boundary_ids = events.iter()
                    .filter(|(created, _)| *created == until)
                    .map(|(_, id)| id.clone())
                    .collect::<Vec<_>>();
                return self.note_sync_result(stream, SyncPage::Backfill { until, newest, boundary_ids: &boundary_ids });
            }
        }
        self.note_sync_result(stream, SyncPage::Complete { newest })
    }

    pub fn note_sync_result(&self, stream: &str, page: SyncPage<'_>) -> Result<(), SessionError> {
        let mut cursor = self.storage.sync_cursors().map_err(map_storage)?.into_iter()
            .find(|cursor| cursor.stream == stream)
            .unwrap_or_else(|| mdk_do_storage::SyncCursor {
                stream: stream.to_owned(),
                since: 0,
                until: None,
                caught_up: false,
                updated_at_ms: 0,
                boundary_ids: Vec::new(),
                pending_newest: None,
            });
        match page {
            // Holds retain both bounds and the previously verified high-water mark.
            SyncPage::Hold => cursor.caught_up = false,
            SyncPage::Backfill { until, newest, boundary_ids } => {
                cursor.until = Some(until);
                cursor.boundary_ids = boundary_ids.to_vec();
                cursor.pending_newest = cursor.pending_newest.max(Some(newest));
                cursor.caught_up = false;
            }
            SyncPage::Complete { newest } => {
                cursor.since = cursor.since.max(newest.max(cursor.pending_newest).unwrap_or_default());
                cursor.until = None;
                cursor.boundary_ids.clear();
                cursor.pending_newest = None;
                cursor.caught_up = true;
            }
        }
        cursor.updated_at_ms = clock::unix_ms();
        self.storage.put_sync_cursor(cursor).map_err(map_storage)
    }

    /// Record a notification server that has authorized devices and no usable inbox.
    /// This is not a publication attempt.
    pub fn note_destination_gap(&self, operation_id: &str, server: &str) -> Result<(), SessionError> {
        self.write_gap(operation_id, server, false)
    }

    /// Drop a destination gap once a real trigger exists for that server.
    pub fn retire_destination_gap(&self, operation_id: &str, server: &str) -> Result<(), SessionError> {
        self.write_gap(operation_id, server, true)
    }

    fn write_gap(&self, operation_id: &str, server: &str, resolved: bool) -> Result<(), SessionError> {
        let Some(mut existing) = self.storage.publication(operation_id).map_err(map_storage)? else {
            return Err(SessionError::MissingPublication(operation_id.to_owned()));
        };
        let event_id = destination_gap_id(server);
        let position = existing.publications.iter().position(|record| record.role == "push" && record.event_id == event_id);
        let prior = position.map(|pos| &existing.publications[pos]);
        if prior.is_some_and(|record| record.phase == "relay_accepted") {
            return Ok(());
        }
        let now = clock::unix_ms();
        if let Some(record) = stage_destination_gap(server, resolved, prior, now) {
            if let Some(position) = position {
                existing.publications[position] = record;
            } else {
                existing.publications.push(record);
            }
        }
        let aggregate = aggregate_push(&existing.publications);
        set_destination_gap_outcome(&mut existing, &aggregate, now);
        self.storage.put_publication(existing).map_err(map_storage)?;
        Ok(())
    }

    fn bind(storage: MemoryMdkStorage, secret: [u8; 32]) -> Result<Self, SessionError> {
        let keys = Keys::new(
            SecretKey::from_slice(&secret).map_err(|error| SessionError::Engine(error.to_string()))?,
        );
        let proof = ProofSigner::new(&secret)?;
        if proof.public_bytes() != keys.public_key().to_bytes() {
            return Err(SessionError::IdentityMismatch);
        }
        storage.set_account_secret(&secret).map_err(map_storage)?;
        storage
            .put_periodic_maintenance_policy(PeriodicMaintenancePolicy::Disabled)
            .map_err(map_storage)?;
        Ok(Self {
            storage,
            keys,
            proof: Arc::new(proof),
            committed_plain_bytes: None,
            #[cfg(mdk_selected_queries)]
            mwg5: false,
        })
    }

    #[cfg(mdk_selected_queries)]
    pub fn use_mwg5_convergence(mut self) -> Self {
        self.mwg5 = true;
        self
    }

    fn engine(&self) -> Result<Engine<MemoryMdkStorage>, SessionError> {
        let mut engine = self.build_engine(self.storage.clone())?;
        engine.hydrate_all_stored_groups()
            .map_err(|error| SessionError::protocol("hydrate_groups", error))?;
        Ok(engine)
    }

    fn engine_for(&self, group: &GroupId) -> Result<Engine<MemoryMdkStorage>, SessionError> {
        self.engine_for_with(group, None)
    }

    fn engine_for_with(&self, group: &GroupId, storage: Option<MemoryMdkStorage>)
        -> Result<Engine<MemoryMdkStorage>, SessionError>
    {
        if !self.storage.message_ledger_bound().map_err(map_storage)? {
            return self.engine();
        }
        self.storage.require_live_group(group).map_err(map_storage)?;
        #[cfg(mdk_selected_queries)]
        let storage = storage.unwrap_or_else(|| self.storage.scoped_group_startup(group));
        #[cfg(not(mdk_selected_queries))]
        let storage = storage.unwrap_or_else(|| self.storage.scoped_startup(None));
        let mut engine = self.build_engine(storage)?;
        engine.hydrate_stable_groups_from_storage()
            .map_err(|error| SessionError::protocol("seed_groups", error))?;
        // Forget can address a stored group whose native state was already
        // quarantined. Preserve the eager opener's handling of that result.
        #[cfg(mdk_selected_queries)]
        let _ = engine.ensure_hydrated_for_inputs(group);
        #[cfg(not(mdk_selected_queries))]
        let _ = engine.ensure_hydrated(group);
        Ok(engine)
    }

    fn build_engine(&self, storage: MemoryMdkStorage) -> Result<Engine<MemoryMdkStorage>, SessionError> {
        let builder = EngineBuilder::new(storage)
            .identity(self.keys.public_key().to_bytes().to_vec())
            .account_identity_proof_signer(self.proof.clone())
            .feature_registry(FeatureRegistry::new())
            .supported_app_components(supported_components())
            .protocol_profile(ProtocolProfile::Current)
            .peeler(Box::new(
                NostrMlsPeeler::new().with_welcome_signer(self.keys.clone()),
            ))
            .maintenance_sources(Arc::new(clock::PortableWallClock), Arc::new(clock::PortableRandom))
            .monotonic_clock(Arc::new(clock::PortableMonotonic::new()))
            .convergence_clock(Arc::new(clock::PortableConvergence::new()));
        #[cfg(mdk_selected_queries)]
        let builder = if self.mwg5 {
            let (clock, instance) = clock::mwg5_convergence_clock().ok_or(SessionError::Random)?;
            builder.shared_convergence_clock(clock, instance)
        } else {
            builder
        };
        builder.build()
            .map_err(|error| SessionError::protocol("open_engine", error))
    }

    fn note_epochs(&self) -> Result<(), SessionError> {
        for group_id in self.storage.list_groups().map_err(map_storage)? {
            let epoch = self.storage.get_group(&group_id).map_err(map_storage)?.epoch.0;
            self.storage.note_epoch(&group_id, epoch).map_err(map_storage)?;
        }
        Ok(())
    }
}

struct ProofSigner {
    key: SigningKey,
}

impl ProofSigner {
    fn new(secret: &[u8; 32]) -> Result<Self, SessionError> {
        let key = SigningKey::from_slice(secret)
            .map_err(|error| SessionError::Engine(error.to_string()))?;
        Ok(Self { key })
    }

    fn public_bytes(&self) -> [u8; 32] {
        self.key.verifying_key().to_bytes().into()
    }
}

impl AccountIdentityProofSigner for ProofSigner {
    fn sign_account_identity_proof(
        &self,
        request: &AccountIdentityProofRequest,
    ) -> Result<[u8; 64], String> {
        if self.key.verifying_key().to_bytes().as_slice() != request.account_identity.as_slice() {
            return Err("account identity does not match the Nostr key".into());
        }
        let signature = self
            .key
            .sign_prehash(&request.proof_event_id()?)
            .map_err(|error| error.to_string())?;
        Ok(signature.to_bytes())
    }
}

fn supported_components() -> Vec<cgka_traits::app_components::AppComponentId> {
    let mut components = default_group_components();
    components.insert(NOSTR_ROUTING_COMPONENT_ID);
    components.into_iter().collect()
}

fn hash_text(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

fn unix_now() -> u64 {
    clock::unix_secs()
}

pub fn project_retired_publication(stone: &OperationTombstone, project_id: &str, operation_id: &str) -> serde_json::Value {
    serde_json::json!({
        "projectId": project_id,
        "operationId": operation_id,
        "messagePhase": stone.message_phase,
        "messageState": stone.message_phase,
        "messageEventId": stone.message_event_id,
        "pushPhase": stone.push_phase,
        "pushState": stone.push_phase,
        "pushEventId": stone.push_event_id,
        "evidence": "retired",
        "error": null,
        "settled": true,
        "disposition": "settled",
        "retryAfterMs": 0,
        "retryAtMs": 0,
        "reconcileAfterMs": 0,
        "phoneDelivery": false,
        "resubmittable": false,
        "pushRetryable": false,
        "startedAtMs": stone.started_at_ms,
        "updatedAtMs": stone.updated_at_ms,
    })
}

/// Order-sensitive evidence used by the live delivery response. Merging
/// adjacent groups of attempts preserves the rightmost matching failure and
/// the presence of older transport errors.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AttemptProjection {
    #[serde(rename = "m")]
    last_unknown: [Option<bool>; 4],
    #[serde(rename = "t")]
    push_timeout: bool,
    #[serde(rename = "u")]
    push_unobservable: bool,
    #[serde(rename = "d")]
    discovery_failed: bool,
    #[serde(rename = "tt")]
    terminal_timeout: bool,
    #[serde(rename = "tu")]
    terminal_unobservable: bool,
}

impl AttemptProjection {
    fn message_kind(role: &str) -> Option<usize> {
        ["chat", "welcome", "self_update", "key_package"].iter().position(|kind| *kind == role)
    }

    pub fn record(&mut self, record: &PublicationRecord) {
        if record.phase == "completion_unknown" {
            if let Some(kind) = Self::message_kind(&record.role) {
                self.last_unknown[kind] = Some(record.reason == "publication_timeout");
            }
        }
        if record.role == "push" && record.phase != "relay_accepted" {
            self.push_timeout |= record.reason == "publication_timeout";
            self.push_unobservable |= record.reason == "push_unobservable";
            if matches!(record.phase.as_str(), "rejected" | "retired") {
                self.terminal_timeout |= record.reason == "publication_timeout";
                self.terminal_unobservable |= record.reason == "push_unobservable";
            }
            self.discovery_failed |= record.event_id.starts_with("gap:")
                && record.phase == "unobservable" && record.reason == "push_unobservable";
        }
    }

    pub fn append(&mut self, later: &Self) {
        for (current, next) in self.last_unknown.iter_mut().zip(later.last_unknown) {
            if next.is_some() {
                *current = next;
            }
        }
        self.push_timeout |= later.push_timeout;
        self.push_unobservable |= later.push_unobservable;
        self.discovery_failed |= later.discovery_failed;
        self.terminal_timeout |= later.terminal_timeout;
        self.terminal_unobservable |= later.terminal_unobservable;
    }

    pub fn expire_push(&mut self) {
        self.push_timeout = self.terminal_timeout;
        self.push_unobservable = self.terminal_unobservable;
        self.discovery_failed = false;
    }

    fn push_error(&self) -> Option<&'static str> {
        if self.push_timeout {
            Some("publication_timeout")
        } else if self.push_unobservable {
            Some("push_unobservable")
        } else {
            None
        }
    }

    fn message_timed_out(&self, role: &str) -> bool {
        Self::message_kind(role).is_some_and(|kind| self.last_unknown[kind] == Some(true))
    }
}

pub struct LivePublicationEvidence<'a> {
    pub attempts: &'a AttemptProjection,
    pub targets: Option<&'a [PublicationRecord]>,
    pub has_accepted_push: bool,
    pub push_terminal: bool,
}

pub fn project_live_publication(row: &PreparedPublication, project_id: &str, operation_id: &str) -> serde_json::Value {
    let mut attempts = AttemptProjection::default();
    for record in &row.publications {
        attempts.record(record);
    }
    project_publication_evidence(row, project_id, operation_id, LivePublicationEvidence {
        attempts: &attempts,
        targets: Some(&row.publications),
        has_accepted_push: row.publications.iter().any(|record| record.role == "push" && record.phase == "relay_accepted"),
        push_terminal: row.terminal_push_records().is_some(),
    })
}

pub fn project_publication_evidence(
    row: &PreparedPublication, project_id: &str, operation_id: &str, evidence: LivePublicationEvidence<'_>,
) -> serde_json::Value {
    let settled = evidence.push_terminal && matches!(row.message_phase.as_str(), "relay_accepted" | "rejected");
    let retry_after = if settled { 0 } else { 15_000 };
    let mut body = publication_counters(row);
    let map = body.as_object_mut().expect("counters");
    map.insert("projectId".into(), serde_json::json!(project_id));
    map.insert("operationId".into(), serde_json::json!(operation_id));
    map.insert("messagePhase".into(), serde_json::json!(row.message_phase));
    map.insert("messageState".into(), serde_json::json!(row.message_phase));
    map.insert(
        "messageEventId".into(),
        serde_json::json!(Session::message_id_hex(&row.message)),
    );
    map.insert("pushPhase".into(), serde_json::json!(row.push_phase));
    map.insert("pushState".into(), serde_json::json!(row.push_phase));
    map.insert("pushEventId".into(), serde_json::json!(row.push_event_id));
    if let Some(targets) = evidence.targets {
        map.insert("triggers".into(), trigger_evidence(targets));
        map.insert("targets".into(), target_evidence(targets));
    } else {
        map.insert("targetEvidenceOmitted".into(), serde_json::json!(true));
    }
    let observation = if evidence.has_accepted_push && row.push_phase != "relay_accepted" {
        "partial_push"
    } else if row.message_phase == "relay_accepted" {
        "relay_acknowledgement"
    } else {
        "not_observed"
    };
    map.insert("evidence".into(), serde_json::json!(observation));
    map.insert("error".into(), serde_json::json!(evidence.attempts.push_error()));
    if let Some(failure) = publication_failure(row, evidence.attempts, settled) {
        map.insert("failure".into(), serde_json::json!(failure));
    }
    map.insert("settled".into(), serde_json::json!(settled));
    map.insert(
        "disposition".into(),
        serde_json::json!(if settled { "settled" } else { "reconcile" }),
    );
    map.insert("retryAfterMs".into(), serde_json::json!(retry_after));
    map.insert("retryAtMs".into(), serde_json::json!(retry_after));
    map.insert("reconcileAfterMs".into(), serde_json::json!(retry_after));
    map.insert("phoneDelivery".into(), serde_json::json!(false));
    map.insert("pushRetryable".into(), serde_json::json!(!evidence.push_terminal));
    map.insert("ok".into(), serde_json::json!(true));
    body
 }

pub fn push_target_attempt_id(event: &str, phase: &str) -> String {
    format!("target:{phase}:{event}")
}

pub fn push_target_reason(phase: &str) -> &'static str {
    match phase {
        "expired" => "trigger_attempts_exhausted",
        "retired" => "capability_changed",
        _ => "",
    }
}

pub fn destination_gap_id(server: &str) -> String {
    format!("gap:{server}")
}

/// Construct a gap edit after the caller has checked its authenticated prior
/// record for sticky acceptance.
pub fn stage_destination_gap(
    server: &str, resolved: bool, prior: Option<&PublicationRecord>, now: u64,
) -> Option<PublicationRecord> {
    let (phase, reason) = if resolved {
        ("retired", "destination_resolved")
    } else {
        ("unobservable", "push_unobservable")
    };
    match prior {
        Some(record) => Some(PublicationRecord {
            phase: phase.into(), reason: reason.into(), server: server.into(), finished_at_ms: now,
            ..record.clone()
        }),
        None if resolved => None,
        None => {
            let event_id = destination_gap_id(server);
            Some(PublicationRecord {
                attempt_id: event_id.clone(), event_id, role: "push".into(),
                destination: String::new(), phase: phase.into(), server: server.into(),
                reason: reason.into(), started_at_ms: now, finished_at_ms: now,
            })
        }
    }
}

pub fn set_destination_gap_outcome(row: &mut PreparedPublication, aggregate: &str, now: u64) {
    if aggregate != "not_attempted" {
        row.push_phase = aggregate.into();
        row.push_published = aggregate == "relay_accepted";
    }
    row.updated_at_ms = now;
}

pub fn apply_trigger_receipt(
    existing: &mut PreparedPublication,
    outcome: &str,
    event_id: &str,
    destination: &str,
    attempt_id: &str,
    reason: &str,
    server: &str,
) -> (String, bool) {
    if existing.publications.iter().any(|record| {
        record.role == "push" && record.event_id == event_id && record.phase == "relay_accepted"
    }) {
        return (aggregate_push(&existing.publications), false);
    }
    let position = existing.publications.iter().position(|record| record.attempt_id == attempt_id);
    let prior = position.map(|pos| existing.publications[pos].clone());
    if ignore_expired_push_receipt(existing, outcome, prior.as_ref()) {
        return (existing.push_phase.clone(), false);
    }
    let target = AttemptIdentity { id: attempt_id, event: event_id, destination };
    if let Some(record) = stage_trigger_receipt(existing, target, outcome, reason, server, prior.as_ref()) {
        if let Some(position) = position {
            existing.publications[position] = record;
        } else {
            existing.publications.push(record);
        }
    }
    let phase = aggregate_push(&existing.publications);
    let first = existing.publications.iter().find(|record|
        record.role == "push" && record.phase == "relay_accepted"
    ).map(|record| record.event_id.clone());
    set_push_outcome(existing, &phase, first);
    (phase, true)
}

/// An expired trigger cannot become retryable again from an old failure.
/// A late acceptance still requires the original durable attempt.
pub fn ignore_expired_push_receipt(
    publication: &PreparedPublication, outcome: &str, previous: Option<&PublicationRecord>,
) -> bool {
    if outcome == "relay_accepted" {
        publication.push_phase == "expired" && previous.is_none()
    } else {
        publication.push_phase == "expired" || previous.is_some_and(|record| record.phase == "expired")
    }
}

/// The caller checks sticky event acceptance and the identity of the selected
/// attempt. This transition changes only its outcome and receipt metadata.
pub fn stage_trigger_receipt(
    existing: &mut PreparedPublication,
    target: AttemptIdentity<'_>,
    outcome: &str,
    reason: &str,
    server: &str,
    previous: Option<&PublicationRecord>,
) -> Option<PublicationRecord> {
    let now = clock::unix_ms();
    let change = match previous.cloned() {
        Some(record) if record.phase == outcome => None,
        Some(mut record) => {
            record.phase = outcome.to_owned();
            record.destination = target.destination.to_owned();
            record.reason = reason.to_owned();
            record.server = server.to_owned();
            record.finished_at_ms = now;
            Some(record)
        }
        None => Some(PublicationRecord {
            attempt_id: target.id.to_owned(),
            event_id: target.event.to_owned(),
            role: "push".into(),
            destination: target.destination.to_owned(),
            phase: outcome.to_owned(),
            server: server.to_owned(),
            reason: reason.to_owned(),
            started_at_ms: now,
            finished_at_ms: now,
        }),
    };
    if change.is_some() && outcome == "unobservable" {
        existing.unobservable_attempts = existing.unobservable_attempts.saturating_add(1);
    }
    if change.is_some() && matches!(outcome, "relay_accepted" | "rejected" | "unobservable") {
        existing.push_attempts = existing.push_attempts.saturating_add(1);
    }
    if let Some(bytes) = existing.push_trigger.as_deref() {
        if let Ok(serde_json::Value::Array(mut items)) = serde_json::from_slice(bytes) {
            let phase = serde_json::Value::String(outcome.to_owned());
            let mut changed = false;
            for item in &mut items {
                if item.pointer("/event/id").and_then(serde_json::Value::as_str) == Some(target.event) {
                    if let Some(map) = item.as_object_mut() {
                        if map.get("phase") != Some(&phase) {
                            map.insert("phase".into(), phase.clone());
                            changed = true;
                        }
                    }
                }
            }
            if changed {
                if let Ok(encoded) = serde_json::to_vec(&items) {
                    existing.push_trigger = Some(encoded);
                }
            }
        }
    }
    existing.updated_at_ms = now;
    change
}

pub fn set_push_outcome(existing: &mut PreparedPublication, phase: &str, first: Option<String>) {
    existing.push_phase = phase.into();
    existing.push_published = phase == "relay_accepted";
    existing.push_event_id = first;
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AttemptStart {
    Accepted,
    AlreadyRecorded,
    Recorded,
    Conflict,
}

fn reannounces_key_package(publication: &PreparedPublication) -> bool {
    publication.alert_id == KEY_PACKAGE_RECOVERY && publication.operation_kind == "key_package"
}

#[derive(Clone, Copy)]
pub struct AttemptIdentity<'a> {
    pub id: &'a str,
    pub event: &'a str,
    pub destination: &'a str,
}

pub fn apply_network_attempt(
    existing: &mut PreparedPublication,
    role: &str,
    attempt_id: &str,
    event_id: &str,
    destination: &str,
) -> AttemptStart {
    let accepted = existing.publications.iter().any(|record| {
        record.event_id == event_id && record.phase == "relay_accepted"
    });
    let prior = existing.publications.iter().find(|record| record.attempt_id == attempt_id).cloned();
    let id = AttemptIdentity { id: attempt_id, event: event_id, destination };
    let (result, change) = stage_network_attempt(existing, role, id, prior.as_ref(), accepted);
    if let Some(record) = change {
        existing.publications.push(record);
    }
    result
}

/// Attempt history is an explicit input. `previous` must be the verified
/// attempt for this ID or verified absence. The caller persists the returned
/// record together with the updated publication metadata.
pub fn stage_network_attempt(
    existing: &mut PreparedPublication,
    role: &str,
    identity: AttemptIdentity<'_>,
    previous: Option<&PublicationRecord>,
    accepted: bool,
) -> (AttemptStart, Option<PublicationRecord>) {
    // Recovery maintenance may reannounce the exact signed recovery event.
    if accepted && !reannounces_key_package(existing) {
        return (AttemptStart::Accepted, None);
    }
    if let Some(previous) = previous {
        let result = if previous.attempt_id == identity.id && previous.event_id == identity.event && previous.role == role {
            AttemptStart::AlreadyRecorded
        } else {
            AttemptStart::Conflict
        };
        return (result, None);
    }
    let now = clock::unix_ms();
    if role == "push" {
        existing.push_publication_attempts =
            existing.push_publication_attempts.saturating_add(1);
    } else {
        existing.message_publication_attempts =
            existing.message_publication_attempts.saturating_add(1);
    }
    existing.updated_at_ms = now;
    (AttemptStart::Recorded, Some(PublicationRecord {
        attempt_id: identity.id.to_owned(),
        event_id: identity.event.to_owned(),
        role: role.to_owned(),
        destination: identity.destination.to_owned(),
        phase: "publication_attempted".into(),
        server: String::new(),
        reason: String::new(),
        started_at_ms: now,
        finished_at_ms: 0,
    }))
}

/// `None` represents an idempotent result. `Some(true)` requires the MDK
/// confirmation to commit in the same unit as the updated receipt.
pub fn apply_message_receipt(
    existing: &mut PreparedPublication,
    outcome: &str,
    event_id: &str,
    destination: &str,
    attempt_id: &str,
    reason: &str,
) -> Result<Option<bool>, SessionError> {
    let accepted = existing.publications.iter().filter(|record| record.phase == "relay_accepted")
        .map(|record| record.event_id.clone()).collect::<BTreeSet<_>>();
    let position = existing.publications.iter().position(|record| record.attempt_id == attempt_id);
    let prior = position.map(|pos| existing.publications[pos].clone());
    let id = AttemptIdentity { id: attempt_id, event: event_id, destination };
    let Some(change) = stage_message_receipt(existing, outcome, id, reason, prior.as_ref(), &accepted)? else {
        return Ok(None);
    };
    if let Some(position) = position {
        existing.publications[position] = change.record;
    } else {
        existing.publications.push(change.record);
    }
    Ok(Some(change.confirm))
}

pub struct MessageReceiptChange {
    pub record: PublicationRecord,
    pub confirm: bool,
}

/// Canonical metadata transition with explicit attempt evidence. The accepted
/// set contains all accepted prepared message or Welcome events, and the
/// previous record is the exact authenticated attempt, if present.
pub fn stage_message_receipt(
    existing: &mut PreparedPublication,
    outcome: &str,
    identity: AttemptIdentity<'_>,
    reason: &str,
    previous: Option<&PublicationRecord>,
    accepted: &BTreeSet<String>,
) -> Result<Option<MessageReceiptChange>, SessionError> {
    if !event_matches_publication(existing, identity.event) {
        return Err(SessionError::Engine(
            "acknowledgement does not match the prepared event".into(),
        ));
    }
    if previous.is_some_and(|record| record.attempt_id != identity.id || record.event_id != identity.event || record.role == "push") {
        return Err(SessionError::Engine("acknowledgement conflicts with the stored attempt".into()));
    }
    // A republish can settle its own recorded attempt while preserving the
    // earlier acceptance and refusing an unrecorded attempt.
    if accepted.contains(identity.event)
        && (!reannounces_key_package(existing)
            || previous.is_none_or(|record| record.phase == "relay_accepted"))
    {
        return Ok(None);
    }
    let now = clock::unix_ms();
    let reason = match reason {
        "publication_timeout" => "publication_timeout",
        "relay_disconnected" => "relay_disconnected",
        "relay_rejected" => "relay_rejected",
        _ => "",
    };
    let record = if let Some(mut record) = previous.cloned() {
        if record.phase == outcome {
            return Ok(None);
        }
        record.phase = outcome.to_owned();
        record.destination = identity.destination.to_owned();
        record.reason = reason.to_owned();
        record.finished_at_ms = now;
        record
    } else {
        PublicationRecord {
            attempt_id: identity.id.to_owned(),
            event_id: identity.event.to_owned(),
            role: existing.operation_kind.clone(),
            destination: identity.destination.to_owned(),
            phase: outcome.to_owned(),
            server: String::new(),
            reason: reason.to_owned(),
            started_at_ms: now,
            finished_at_ms: now,
        }
    };
    let welcome_ids = welcome_event_ids(existing);
    if existing.operation_kind == "welcome" && !welcome_ids.is_empty() {
        let all_accepted = welcome_ids.iter().all(|id| {
            accepted.contains(id) || (*id == identity.event && outcome == "relay_accepted")
        });
        if all_accepted && existing.message_phase != "relay_accepted" {
            existing.message_phase = "relay_accepted".into();
            existing.message_reconcile_attempts =
                existing.message_reconcile_attempts.saturating_add(1);
        } else if outcome == "completion_unknown" && existing.message_phase != "relay_accepted" {
            existing.message_phase = "completion_unknown".into();
            existing.unknown_attempts = existing.unknown_attempts.saturating_add(1);
        } else if outcome == "rejected" && existing.message_phase != "relay_accepted" {
            existing.message_phase = "rejected".into();
        }
    } else if existing.message_phase != "relay_accepted" {
        match outcome {
            "relay_accepted" => {
                existing.message_phase = "relay_accepted".into();
                existing.message_reconcile_attempts =
                    existing.message_reconcile_attempts.saturating_add(1);
            }
            "rejected" => existing.message_phase = "rejected".into(),
            "completion_unknown" => {
                existing.message_phase = "completion_unknown".into();
                existing.unknown_attempts = existing.unknown_attempts.saturating_add(1);
            }
            _ => {
                return Err(SessionError::Engine(
                    "publication outcome is not recognized".into(),
                ))
            }
        }
    }
    existing.updated_at_ms = now;
    Ok(Some(MessageReceiptChange {
        record,
        confirm: existing.needs_mdk_confirm && existing.message_phase == "relay_accepted",
    }))
}

pub fn event_matches_publication(row: &PreparedPublication, event_id: &str) -> bool {
    transport_event_id(&row.message).as_deref() == Some(event_id)
        || row
            .welcomes
            .iter()
            .any(|welcome| transport_event_id(welcome).as_deref() == Some(event_id))
}

pub fn welcome_event_ids(row: &PreparedPublication) -> Vec<String> {
    row.welcomes.iter().filter_map(transport_event_id).collect()
}

fn transport_event_id(message: &TransportMessage) -> Option<String> {
    let value: serde_json::Value = serde_json::from_slice(&message.payload).ok()?;
    value
        .get("id")
        .and_then(|item| item.as_str())
        .map(str::to_owned)
}

fn directory_from_wakes(wakes: &[StoredWake]) -> push::PushDirectory {
    let mut directory = push::PushDirectory::default();
    for wake in wakes {
        let Ok(platform) = push::Platform::from_name(&wake.platform) else {
            continue;
        };
        let record = push::TokenRecord {
            group_id_hex: wake.group_id_hex.clone(),
            member_id_hex: wake.member_id_hex.clone(),
            leaf_index: wake.leaf_index,
            platform,
            token_fingerprint: wake.token_fingerprint.clone(),
            server_pubkey_hex: wake.server_pubkey_hex.clone(),
            relay_hint: wake.relay_hint.clone(),
            owner_ts: wake.owner_ts,
            encrypted_token: wake.encrypted_token.clone(),
            owner_sig: wake.owner_sig.clone(),
            removed: wake.removed,
        };
        let leaves = [(record.member_id_hex.clone(), record.leaf_index)];
        let _ = directory.admit(record, &leaves);
    }
    directory
}

fn same_wake_slot(wake: &StoredWake, record: &push::TokenRecord) -> bool {
    wake.group_id_hex == record.group_id_hex
        && wake.member_id_hex == record.member_id_hex
        && wake.leaf_index == record.leaf_index
        && wake.platform == record.platform.name()
        && wake.server_pubkey_hex == record.server_pubkey_hex
}

fn wakes_from_directory(directory: &push::PushDirectory, previous: &[StoredWake]) -> Vec<StoredWake> {
    directory
        .records()
        .iter()
        .map(|record| StoredWake {
            group_id_hex: record.group_id_hex.clone(),
            member_id_hex: record.member_id_hex.clone(),
            leaf_index: record.leaf_index,
            platform: record.platform.name().to_owned(),
            token_fingerprint: record.token_fingerprint.clone(),
            server_pubkey_hex: record.server_pubkey_hex.clone(),
            relay_hint: record.relay_hint.clone(),
            owner_ts: record.owner_ts,
            encrypted_token: record.encrypted_token.clone(),
            owner_sig: record.owner_sig.clone(),
            removed: record.removed,
            leaf_retired: previous.iter().any(|wake| {
                wake.leaf_retired && wake.owner_ts >= record.owner_ts && same_wake_slot(wake, record)
            }),
        })
        .collect()
}

fn target_evidence(records: &[PublicationRecord]) -> serde_json::Value {
    let mut by_event = std::collections::BTreeMap::<&str, &PublicationRecord>::new();
    for record in records.iter().filter(|record| record.role == "push") {
        let effective = by_event.entry(&record.event_id).or_insert(record);
        if effective.phase != "relay_accepted" {
            *effective = record;
        }
    }
    serde_json::Value::Array(by_event.into_values().map(|record| {
        let retryable = !matches!(record.phase.as_str(), "relay_accepted" | "rejected" | "retired" | "expired")
            && record.reason != "push_unobservable";
        serde_json::json!({
            "eventId": record.event_id,
            "server": record.server,
            "phase": record.phase,
            "reason": record.reason,
            "retryable": retryable,
        })
    }).collect())
}

fn aggregate_push(records: &[PublicationRecord]) -> String {
    let mut by_event = std::collections::BTreeMap::new();
    for (position, record) in records.iter().enumerate().filter(|(_, row)| row.role == "push") {
        let point = by_event.entry(record.event_id.as_str()).or_insert_with(|| (position, record));
        if push_outcome_precedes(point.0 as u64, &point.1.phase, position as u64, &record.phase) {
            *point = (position, record);
        }
    }
    let mut tally = PushOutcomeTally::default();
    for (_, record) in by_event.into_values() {
        tally.add(&record.phase, &record.reason);
    }
    tally.phase().into()
}

/// The first accepted attempt wins, otherwise the last inserted attempt wins.
/// Updating an attempt in place does not move it to the end of the sequence.
pub fn push_outcome_precedes(current: u64, phase: &str, candidate: u64, next: &str) -> bool {
    match (phase == "relay_accepted", next == "relay_accepted") {
        (true, true) => candidate <= current,
        (true, false) => false,
        (false, true) => true,
        (false, false) => candidate >= current,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PushOutcomeTally {
    pub targets: usize,
    accepted: usize,
    rejected: usize,
    unobservable: usize,
    aggregate_terminal: usize,
    terminal: usize,
}

impl PushOutcomeTally {
    fn matching(phase: &str, reason: &str) -> [bool; 5] {
        [phase == "relay_accepted", phase == "rejected", phase == "unobservable",
         matches!(phase, "relay_accepted" | "rejected" | "expired" | "retired"),
         mdk_do_storage::is_terminal_push_target(phase, reason)]
    }

    pub fn add(&mut self, phase: &str, reason: &str) {
        self.targets += 1;
        for (total, applies) in [&mut self.accepted, &mut self.rejected, &mut self.unobservable,
            &mut self.aggregate_terminal, &mut self.terminal].into_iter().zip(Self::matching(phase, reason)) {
            *total += usize::from(applies);
        }
    }

    pub fn remove(&mut self, phase: &str, reason: &str) -> Option<()> {
        self.targets = self.targets.checked_sub(1)?;
        for (total, applies) in [&mut self.accepted, &mut self.rejected, &mut self.unobservable,
            &mut self.aggregate_terminal, &mut self.terminal].into_iter().zip(Self::matching(phase, reason)) {
            *total = total.checked_sub(usize::from(applies))?;
        }
        Some(())
    }

    pub fn phase(&self) -> &'static str {
        match self.targets {
            0 => "not_attempted",
            n if self.accepted == n => "relay_accepted",
            _ if self.unobservable > 0 => "unobservable",
            n if self.rejected == n => "rejected",
            n if self.aggregate_terminal == n => "terminal_failure",
            _ => "publication_attempted",
        }
    }

    pub fn expire(&mut self) {
        self.unobservable = 0;
        self.aggregate_terminal = self.targets;
        self.terminal = self.targets;
    }

    pub fn all_terminal(&self) -> bool {
        self.terminal == self.targets
    }

    pub fn settled(&self, publication: &PreparedPublication) -> bool {
        publication.settled_with_push_targets(self.targets, self.all_terminal())
    }

    pub fn valid(&self, first_accepted: bool) -> bool {
        (self.accepted != 0) == first_accepted && self.accepted <= self.aggregate_terminal
            && self.rejected <= self.aggregate_terminal - self.accepted
            && self.unobservable <= self.targets.saturating_sub(self.aggregate_terminal)
            && self.aggregate_terminal <= self.terminal && self.terminal <= self.targets
    }
}

fn trigger_evidence(records: &[PublicationRecord]) -> serde_json::Value {
    let mut items: Vec<serde_json::Value> = Vec::new();
    let mut seen = Vec::new();
    for record in records.iter().filter(|record| record.role == "push") {
        if seen.iter().any(|id| id == &record.event_id) {
            if let Some(item) = items.iter_mut().find(|item| {
                item.get("eventId").and_then(|value| value.as_str()) == Some(record.event_id.as_str())
            }) {
                if item.get("phase").and_then(|value| value.as_str()) != Some("relay_accepted") {
                    *item = trigger_item(record);
                }
            }
            continue;
        }
        seen.push(record.event_id.clone());
        items.push(trigger_item(record));
    }
    serde_json::Value::Array(items)
}

fn trigger_item(record: &PublicationRecord) -> serde_json::Value {
    serde_json::json!({
        "eventId": record.event_id,
        "phase": record.phase,
        "relay": record.destination,
        "server": record.server,
        "attemptId": record.attempt_id,
        "retryable": !matches!(record.phase.as_str(), "relay_accepted" | "rejected" | "retired" | "expired") && record.reason != "push_unobservable",
    })
}

fn publication_failure(
    row: &PreparedPublication, attempts: &AttemptProjection, settled: bool,
) -> Option<marmot_failure::Failure> {
    use marmot_failure::{Admission, Code, Failure, Stage};
    let (code, stage) = match row.message_phase.as_str() {
        "rejected" => (Code::RelayPublicationRejected, Stage::PublishMessage),
        "completion_unknown" if attempts.message_timed_out(&row.operation_kind) =>
            (Code::RelayPublicationTimedOut, Stage::PublishMessage),
        "completion_unknown" => (Code::RelayPublicationUncertain, Stage::PublishMessage),
        "relay_accepted" => match row.push_phase.as_str() {
            "token_unavailable" => (Code::RecipientTokenUnavailable, Stage::PreparePush),
            "unobservable" if attempts.discovery_failed => (Code::NotificationServerDiscoveryFailed, Stage::DiscoverNotificationServer),
            "rejected" | "unobservable" | "terminal_failure" =>
                (Code::NotificationTriggerPublicationFailed, Stage::PublishPush),
            _ => return None,
        },
        _ => return None,
    };
    Some(Failure::new(code, stage, !settled, Admission::Admitted))
}

pub fn publication_counters(row: &PreparedPublication) -> serde_json::Value {
    serde_json::json!({
        "messageAttempts": row.message_attempts,
        "messagePublicationAttempts": row.message_publication_attempts,
        "messageReconcileAttempts": row.message_reconcile_attempts,
        "unknownAttempts": row.unknown_attempts,
        "tokenWaitAttempts": row.token_wait_attempts,
        "pushPublicationAttempts": row.push_publication_attempts,
        "unobservableAttempts": row.unobservable_attempts,
        "pushAttempts": row.push_attempts,
        "operationAgeMs": clock::unix_ms().saturating_sub(row.started_at_ms),
        "startedAtMs": row.started_at_ms,
        "updatedAtMs": row.updated_at_ms,
    })
}

fn member_hex(member: &cgka_traits::group::Member) -> String {
    hex::encode(member.id.as_slice())
}

fn authorized_recipient_hexes(binding: &AccountBinding) -> Vec<String> {
    let mut ids = Vec::new();
    if binding.recipient_hex.len() == 64 {
        ids.push(binding.recipient_hex.to_ascii_lowercase());
    }
    for extra in &binding.extra_recipients {
        let extra = extra.to_ascii_lowercase();
        if extra.len() == 64 && !ids.iter().any(|id| id == &extra) {
            ids.push(extra);
        }
    }
    ids
}

fn member_ids_for(sender_hex: &str, roster: &[String]) -> Vec<MemberId> {
    let mut ids = Vec::new();
    for hex_id in std::iter::once(sender_hex.to_owned()).chain(roster.iter().cloned()) {
        if let Ok(bytes) = hex::decode(&hex_id) {
            if bytes.len() == 32 {
                ids.push(MemberId::new(bytes));
            }
        }
    }
    ids
}

#[cfg(test)]
fn authorized_members(sender_hex: &str, binding: &AccountBinding) -> Vec<MemberId> {
    let mut ids = Vec::new();
    for hex_id in std::iter::once(sender_hex.to_owned()).chain(authorized_recipient_hexes(binding))
    {
        if let Ok(bytes) = hex::decode(hex_id) {
            if bytes.len() == 32 {
                ids.push(MemberId::new(bytes));
            }
        }
    }
    ids
}

#[allow(clippy::too_many_arguments)]
fn blank_publication(
    alert_id: &str,
    kind: &str,
    payload_sha256: [u8; 32],
    group_id: GroupId,
    message: TransportMessage,
    pending_ref: Option<u64>,
    needs_mdk_confirm: bool,
    welcomes: Vec<TransportMessage>,
    push_phase: &str,
) -> PreparedPublication {
    PreparedPublication {
        alert_id: alert_id.to_owned(),
        recipient_hex: String::new(),
        authorized_recipients: Vec::new(),
        membership_generation: 0,
        device_authorization: Vec::new(),
        operation_kind: kind.to_owned(),
        payload_sha256,
        group_id,
        message,
        confirmed: false,
        message_phase: "accepted_pending".into(),
        pending_ref,
        needs_mdk_confirm,
        welcomes,
        push_trigger: None,
        push_published: false,
        push_phase: push_phase.to_owned(),
        push_event_id: None,
        started_at_ms: clock::unix_ms(),
        updated_at_ms: clock::unix_ms(),
        message_attempts: 1,
        message_publication_attempts: 0,
        message_reconcile_attempts: 0,
        unknown_attempts: 0,
        token_wait_attempts: 0,
        push_publication_attempts: 0,
        unobservable_attempts: 0,
        push_attempts: 0,
        publications: Vec::new(),
    }
}

fn map_storage(error: cgka_traits::StorageError) -> SessionError {
    SessionError::Provider(error)
}

fn storage_error_kind(error: &cgka_traits::StorageError) -> &'static str {
    use cgka_traits::StorageError;
    match error {
        StorageError::NotFound | StorageError::SnapshotMissing(_) => "storage_not_found",
        StorageError::AlreadyExists => "storage_already_exists",
        StorageError::TimelineCursorExpired => "storage_cursor_expired",
        StorageError::InvalidAttachmentBody(_) => "storage_invalid_attachment",
        StorageError::Busy(_) => "storage_busy",
        StorageError::Corruption(_) => "storage_corruption",
        StorageError::Capacity(_) => "storage_capacity",
        StorageError::Closed(_) => "storage_closed",
        StorageError::UnsupportedSchemaVersion { .. } => "storage_unsupported_schema",
        StorageError::Backend(_) => "storage_backend",
        StorageError::Serialization(_) => "storage_serialization",
    }
}

fn map_engine(error: impl ToString) -> SessionError {
    SessionError::Engine(error.to_string())
}

fn persist(error: PersistError) -> SessionError {
    SessionError::Storage(error.to_string())
}

#[allow(dead_code)]
fn _epoch(epoch: EpochId) -> u64 {
    epoch.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use cgka_traits::storage::MessageStorage;

    #[cfg(mdk_selected_queries)]
    #[tokio::test]
    async fn mwg5_refused_chat_commits_bounded_native_deferred_progress() {
        let sender = Session::generate().unwrap();
        let peer = Session::generate().unwrap();
        let relays = vec!["wss://relay.example".to_owned()];
        sender.configure("admission-fixture", &peer.public_key_hex(), &relays, false).unwrap();
        let mut package = peer.fresh_key_package().await.unwrap();
        package.source = Some(cgka_traits::KeyPackageSource {
            event_id: cgka_traits::MessageId::new(vec![39; 32]),
        });
        let (group, mut welcomes) = sender.create_group("welcome", "admission fixture", vec![package], relays).await.unwrap();
        peer.join_welcome(welcomes.pop().unwrap()).await.unwrap();
        sender.note_publication("welcome", true).await.unwrap();
        for _ in 0..2 {
            peer.qualification_evolve_membership(SendIntent::SelfUpdate { group_id: group.clone() }).await.unwrap();
        }

        // Authentic traffic from the peer's later epoch remains opaque until
        // the missing commits arrive. Its identity must survive the sweep.
        let mut messages = Vec::new();
        let mut engine = peer.engine().unwrap();
        for index in 0..9 {
            let payload = MarmotAppEvent::new(peer.public_key_hex(), unix_now(), MARMOT_APP_EVENT_KIND_CHAT,
                vec![], &format!("later epoch {index}")).encode().unwrap();
            let SendResult::ApplicationMessage { msg, .. } = engine.send(SendIntent::AppMessage {
                group_id: group.clone(), payload, expected_epoch: None, only_to_members: None,
            }).await.unwrap() else { panic!("native peer must send") };
            let ingress = sender.ingest_observed(msg.clone()).await.unwrap();
            assert!(matches!(ingress.outcome, Some(IngestOutcome::TransportDeferred { .. })));
            messages.push(msg.id);
        }
        let original = messages.iter().map(|id| sender.storage().get_message(id).unwrap()).collect::<Vec<_>>();
        let mut package = peer.fresh_key_package().await.unwrap();
        package.source = Some(cgka_traits::KeyPackageSource {
            event_id: cgka_traits::MessageId::new(vec![40; 32]),
        });
        let (unrelated, _) = sender.create_conversation(
            "unrelated-welcome", "unrelated fixture group", vec![package], vec!["wss://relay.example".to_owned()],
            Some(("unrelated-migration", &hex::encode(group.as_slice()))),
        ).await.unwrap();
        sender.note_publication("unrelated-welcome", true).await.unwrap();
        let other_update = sender.self_update("unrelated-update", &unrelated).await.unwrap().0;
        let key = [13; 32];
        let committed = sender.seal(&key, "admission-fixture").unwrap();
        let account = sender.public_key_hex();
        let reopen = |snapshot| Session::open(&key, "admission-fixture", &account, snapshot).unwrap();

        // Without persisting native progress, a cold reopen hits the same guard.
        for _ in 0..2 {
            let refused = reopen(&committed).prepare_chat("alert", &group, "test alert").await.err().unwrap();
            assert_eq!(refused.native_refusal_reason(), Some("foreground_budget_exhausted"));
            assert!(!refused.mwg5_refusal_progress());
        }

        let candidate = reopen(&committed).use_mwg5_convergence();
        let refusal = candidate.prepare_chat("alert", &group, "test alert").await.err().unwrap();
        assert_eq!(refusal.native_refusal_reason(), Some("foreground_budget_exhausted"));
        assert!(refusal.mwg5_refusal_progress());
        assert!(candidate.storage().publication("alert").unwrap().is_none());
        let next = candidate.seal(&key, "admission-fixture").unwrap();
        let reopened = reopen(&next).use_mwg5_convergence();
        let retained = reopened.storage().list_messages(&group, cgka_traits::EpochId(0)).unwrap()
            .into_iter().filter(|row| messages.contains(&row.id)).collect::<Vec<_>>();
        assert_eq!(retained.len(), original.len());
        for (actual, expected) in retained.iter().zip(original.iter()) {
            assert_eq!(actual.id, expected.id);
            assert_eq!(actual.payload, expected.payload);
            assert_eq!(actual.state, expected.state);
        }
        let prepared = reopened.prepare_chat("alert", &group, "test alert").await.unwrap();
        let retry = reopened.prepare_chat("alert", &group, "test alert").await.unwrap();
        assert_eq!(prepared.message, retry.message);
        let saved = reopened.storage().publication("unrelated-update").unwrap().unwrap();
        assert_eq!(saved.message, other_update);
        assert!(!saved.confirmed);
        assert_eq!(reopened.self_update("unrelated-update", &unrelated).await.unwrap().0, other_update);
    }

    #[cfg(mdk_selected_queries)]
    #[tokio::test]
    async fn native_epoch_refusal_observes_staged_publication_without_admitting_chat() {
        let sender = Session::generate().unwrap();
        let peer = Session::generate().unwrap();
        let relays = vec!["wss://relay.example".to_owned()];
        sender.configure("admission-fixture", &peer.public_key_hex(), &relays, false).unwrap();
        let mut package = peer.fresh_key_package().await.unwrap();
        package.source = Some(cgka_traits::KeyPackageSource {
            event_id: cgka_traits::MessageId::new(vec![39; 32]),
        });
        let (group, _) = sender.create_group("welcome", "admission fixture", vec![package], relays).await.unwrap();
        sender.note_publication("welcome", true).await.unwrap();
        sender.self_update("update", &group).await.unwrap();
        let key = [13; 32];
        let committed = sender.seal(&key, "admission-fixture").unwrap();
        let reopened = Session::open(&key, "admission-fixture", &sender.public_key_hex(), &committed).unwrap();

        let Err(refusal) = reopened.prepare_chat("alert", &group, "test alert").await else {
            panic!("chat should wait for the pending epoch publication");
        };
        assert_eq!(refusal.admission_observation(), ("send_application", "app_message_epoch_unsettled"));
        assert_eq!(refusal.native_refusal_reason(), Some("resolving_local_publish"));
        assert!(reopened.storage().publication("alert").unwrap().is_none());

        reopened.note_publication("update", true).await.unwrap();
        assert!(reopened.prepare_chat("alert", &group, "test alert").await.is_ok());
    }

    #[tokio::test]
    async fn malformed_optional_notification_output_does_not_block_chat_after_reopen() {
        let sender = Session::generate().unwrap();
        let peer = Session::generate().unwrap();
        let relays = vec!["wss://relay.example".to_owned()];
        sender.configure("admission-fixture", &peer.public_key_hex(), &relays, false).unwrap();
        let mut package = peer.fresh_key_package().await.unwrap();
        package.source = Some(cgka_traits::KeyPackageSource {
            event_id: cgka_traits::MessageId::new(vec![39; 32]),
        });
        let (group, mut welcomes) = sender.create_group("welcome", "admission fixture", vec![package], relays).await.unwrap();
        peer.join_welcome(welcomes.pop().unwrap()).await.unwrap();
        sender.note_publication("welcome", true).await.unwrap();
        let (update, _) = sender.self_update("update", &group).await.unwrap();
        let payload = MarmotAppEvent::new(peer.public_key_hex(), unix_now(), 447, vec![], "invalid optional content")
            .encode().unwrap();
        let mut engine = peer.engine().unwrap();
        let SendResult::ApplicationMessage { msg, .. } = engine.send(SendIntent::AppMessage {
            group_id: group.clone(), payload, expected_epoch: None, only_to_members: None,
        }).await.unwrap() else { panic!("expected a peer application message") };
        let id = msg.id.clone();
        let buffered = sender.ingest_observed(msg.clone()).await.unwrap();
        assert!(matches!(buffered.outcome, Some(IngestOutcome::Buffered { .. })));
        sender.note_publication("update", true).await.unwrap();
        let committed_input = sender.storage().get_message(&id).unwrap();
        let wakes = sender.storage().wakes().unwrap();
        let output_id = sender.storage().list_pending_application_events().unwrap().into_iter()
            .find_map(|event| match event {
                GroupEvent::MessageReceived { message_id, payload, .. }
                    if MarmotAppEvent::decode(&payload).is_ok_and(|app| app.kind == 447) => Some(message_id),
                _ => None,
            }).expect("the canonical replay leaves the notification output pending");

        let key = [13; 32];
        let committed = sender.seal(&key, "admission-fixture").unwrap();
        let reopen = |snapshot| Session::open(&key, "admission-fixture", &sender.public_key_hex(), snapshot).unwrap();
        let sender = reopen(&committed);
        assert_eq!(sender.conversation_membership(&group).unwrap(), Some(1));
        let prepared = sender.prepare_chat("first-chat", &group, "normal alert").await.unwrap();
        assert_eq!(prepared.skipped_notification_outputs, 1);
        assert_eq!(sender.storage().get_message(&id).unwrap(), committed_input);
        assert_eq!(sender.storage().wakes().unwrap(), wakes);
        assert!(!sender.storage().list_pending_application_events().unwrap().iter().any(|event| matches!(
            event, GroupEvent::MessageReceived { message_id, .. } if message_id == &output_id
        )));

        let settled = sender.seal(&key, "admission-fixture").unwrap();
        let sender = reopen(&settled);
        let retry = sender.prepare_chat("first-chat", &group, "normal alert").await.unwrap();
        assert_eq!(retry.message, prepared.message);
        assert_eq!(retry.skipped_notification_outputs, 0);
        let _ = sender.ingest_observed(msg).await.unwrap();
        assert_eq!(sender.storage().get_message(&id).unwrap(), committed_input);
        peer.ingest(update).await.unwrap();
        let mut engine = peer.engine().unwrap();
        if let Some(delay) = engine.prepare_convergence_cutoff_delay_ms(&group).unwrap() {
            tokio::time::sleep(std::time::Duration::from_millis(delay + 50)).await;
        }
        engine.advance_convergence(&group).await.unwrap();
        drop(engine);
        assert_eq!(peer.ingest(retry.message).await.unwrap(), ["normal alert"]);
    }

    #[tokio::test]
    async fn staged_ingress_retires_removed_leaves_before_output_acknowledgement() {
        verify_staged_removal(true).await;
        verify_staged_removal(false).await;
    }

    async fn verify_staged_removal(preobserved: bool) {
        let owner = Session::generate().unwrap();
        let observer = Session::generate().unwrap();
        let removed = Session::generate().unwrap();
        let relays = vec!["wss://relay.example".to_owned()];
        owner.configure("staged-removal", &observer.public_key_hex(), &relays, false).unwrap();
        owner.note_explicit_members(&[removed.public_key_hex()]).unwrap();
        let mut packages = Vec::new();
        for (index, peer) in [&observer, &removed].into_iter().enumerate() {
            let mut package = peer.fresh_key_package().await.unwrap();
            package.source = Some(cgka_traits::KeyPackageSource {
                event_id: cgka_traits::MessageId::new(vec![10 + index as u8; 32]),
            });
            packages.push(package);
        }
        let (group, welcomes) = owner.create_group("welcome", "staged removal", packages, relays).await.unwrap();
        observer.join_welcome(welcomes[0].clone()).await.unwrap();
        removed.join_welcome(welcomes[1].clone()).await.unwrap();
        owner.note_publication("welcome", true).await.unwrap();
        let group_hex = hex::encode(group.as_slice());
        let member = MemberId::new(hex::decode(removed.public_key_hex()).unwrap());
        let leaf = observer.engine().unwrap().canonical_group_membership(&group).unwrap()
            .member_leaves.into_iter().find(|leaf| leaf.member == member).unwrap().leaf_index;
        if preobserved {
        observer.storage().observe_leaf(&group_hex, &removed.public_key_hex(), leaf, observer.epoch(&group).unwrap()).unwrap();
        }
        observer.storage().put_wakes(vec![StoredWake {
            group_id_hex: group_hex.clone(), member_id_hex: removed.public_key_hex(), leaf_index: leaf,
            platform: "ios".into(), token_fingerprint: "synthetic-token".into(), server_pubkey_hex: owner.public_key_hex(),
            relay_hint: None, owner_ts: 1, encrypted_token: vec![1], owner_sig: String::new(), removed: false, leaf_retired: false,
        }]).unwrap();
        let old_chat = MarmotAppEvent::new(removed.public_key_hex(), unix_now(), MARMOT_APP_EVENT_KIND_CHAT, vec![], "message before removal");
        let SendResult::ApplicationMessage { msg: old_chat, .. } = removed.engine().unwrap().send(SendIntent::AppMessage {
            group_id: group.clone(), payload: old_chat.encode().unwrap(), expected_epoch: None, only_to_members: None,
        }).await.unwrap() else { panic!("expected a canonical application message") };
        let staged = observer.ingest_with_engine(
            observer.engine().unwrap(), old_chat, IngressProjection::Deferred,
        ).await.unwrap();
        assert_eq!(staged.outcome, Some(IngestOutcome::Processed));
        assert!(staged.chats.is_empty());
        let (old_page, more) = observer.pending_output_page(&group).unwrap();
        assert!(!more);
        assert!(old_page.iter().any(|event| matches!(event, GroupEvent::MessageReceived { .. })));
        assert_eq!(observer.storage().observed_leaves().unwrap().iter()
            .any(|row| row.member_id_hex == removed.public_key_hex()), preobserved);
        let mut engine = owner.engine().unwrap();
        let SendResult::GroupEvolution { msg, pending, .. } = engine.send(SendIntent::RemoveMembers {
            group_id: group.clone(), members: vec![member],
        }).await.unwrap() else { panic!("expected a canonical removal commit") };
        engine.confirm_published(pending).await.unwrap();

        let prior_epoch = observer.epoch(&group).unwrap();
        let mut engine = observer.engine().unwrap();
        engine.ingest(msg).await.unwrap();
        if let Some(wait) = engine.prepare_convergence_cutoff_delay_ms(&group).unwrap() {
            tokio::time::sleep(std::time::Duration::from_millis(wait + 50)).await;
        }
        engine.advance_convergence(&group).await.unwrap();
        let events = engine.drain_events();
        assert!(events.iter().any(|event| matches!(event,
            GroupEvent::GroupMemberLeavesRemoved { leaves, .. } if leaves.iter().any(|item| item.leaf_index == leaf)
        )));
        assert_eq!(observer.epoch(&group).unwrap(), prior_epoch + 1);
        observer.record_unqueued_group_events(events).unwrap();
        observer.note_epochs().unwrap();
        let key = [29; 32];
        let sealed = observer.seal(&key, "staged-removal").unwrap();
        let reopened = Session::open(&key, "staged-removal", &observer.public_key_hex(), &sealed).unwrap();
        reopened.acknowledge_output_page(&group, old_page).unwrap();
        assert!(reopened.pending_output_page(&group).unwrap().0.is_empty());
        let observed = reopened.storage().observed_leaves().unwrap();
        let retired = observed.iter().find(|row| row.member_id_hex == removed.public_key_hex());
        assert_eq!(retired.map(|row| row.removed), preobserved.then_some(true));
        assert!(reopened.storage().wakes().unwrap()[0].leaf_retired);
    }

    #[test]
    fn admission_observation_names_typed_errors_without_their_details() {
        let error = SessionError::protocol("send_application", cgka_traits::EngineError::Storage(
            cgka_traits::StorageError::Capacity("fixture storage detail".into()),
        ));
        assert_eq!(error.admission_observation(), ("send_application", "storage_capacity"));
        assert_eq!(SessionError::TransitionPending.admission_observation(), ("roster_admission", "transition_pending"));
        assert_eq!(SessionError::Provider(cgka_traits::StorageError::Busy("fixture database detail".into()))
            .admission_observation(), ("chat_storage", "storage_busy"));
    }

    #[tokio::test]
    async fn scoped_deferred_metadata_preserves_lengths_and_overlay_rollback() {
        use cgka_traits::message::{MessageRecord, MessageState};
        use cgka_traits::storage::{MessageStorage, StorageError, StorageProvider};
        use cgka_traits::MessageId;

        let store = MemoryMdkStorage::empty();
        let group = GroupId::new(vec![77]);
        let initial = MessageRecord {
            id: MessageId::new(vec![1]), group_id: group.clone(), epoch: EpochId(3),
            state: MessageState::PeelDeferred, payload: vec![8; 1025], deferred_peel: None,
        };
        store.bind_live_message_ledger([(group.clone(), 1)], 1).unwrap();
        let committed = initial.clone();
        mdk_do_storage::with_message_reader(&store, move |query, _| {
            match query {
                MessageRead::Deferred(group) if group == committed.group_id => {
                    Ok(MessageReadResult::Deferred(vec![(1, committed.clone().into())]))
                }
                MessageRead::Point(id) if id == committed.id => Ok(MessageReadResult::Records(vec![(1, committed.clone())])),
                MessageRead::Point(_) => Ok(MessageReadResult::Records(Vec::new())),
                _ => Err(StorageError::Backend("unexpected payload query".into())),
            }
        }, async {
            let lengths = || store.list_deferred_message_metadata(&group).unwrap().into_iter()
                .map(|row| row.payload_len).collect::<Vec<_>>();
            assert_eq!(lengths(), [1025]);
            let failed: Result<(), StorageError> = store.with_transaction(|tx| {
                let mut next = initial.clone();
                next.id = MessageId::new(vec![2]);
                next.payload.truncate(27);
                tx.put_message(&next)?;
                assert_eq!(lengths(), [1025, 27]);
                tx.update_message_state(&initial.id, MessageState::Processed)?;
                assert_eq!(lengths(), [27]);
                Err(StorageError::Backend("injected rollback".into()))
            });
            assert!(failed.is_err());
            assert_eq!(lengths(), [1025]);
        }).await.unwrap();
    }

    #[test]
    fn a_stale_host_projection_does_not_acknowledge_a_newer_same_id_output() {
        use cgka_traits::app_event::{AppMessageAuthority, MARMOT_APP_EVENT_KIND_REVIEW};
        use cgka_traits::message::{MessageRecord, MessageState};
        use cgka_traits::storage::MessageStorage;

        let session = Session::import([8; 32]).unwrap();
        let group = GroupId::new(vec![2; 32]);
        let id = cgka_traits::MessageId::new(vec![3; 32]);
        let epoch = EpochId(1);
        session.storage().put_message(&MessageRecord {
            id: id.clone(),
            group_id: group.clone(),
            epoch,
            state: MessageState::Processed,
            payload: vec![4],
            deferred_peel: None,
        }).unwrap();
        let actor = vec![5; 32];
        let payload = MarmotAppEvent::new(hex::encode(&actor), 1, MARMOT_APP_EVENT_KIND_REVIEW, vec![], "review")
            .encode().unwrap();
        let output = |authority| GroupEvent::MessageReceived {
            group_id: group.clone(),
            message_id: id.clone(),
            sender: cgka_traits::MemberId::new(actor.clone()),
            sender_leaf_index: None,
            epoch,
            payload: payload.clone(),
            retention: None,
            authority,
            encrypted_media_secret: None,
        };
        session.storage().put_pending_application_event(&output(None)).unwrap();
        let prior = session.storage().list_pending_application_events().unwrap();
        let resolved = output(Some(AppMessageAuthority { source_context: [6; 32], moderation_grant: true }));
        session.storage().put_pending_application_event(&resolved).unwrap();
        assert!(session.record_group_events(prior).unwrap().chats.is_empty());

        let key = [7; 32];
        let bytes = session.seal(&key, "output-reopen").unwrap();
        let reopened = Session::open(&key, "output-reopen", &session.public_key_hex(), &bytes).unwrap();
        let pending = reopened.storage().list_pending_application_events().unwrap();
        assert_eq!(pending, [resolved]);
        assert!(reopened.record_group_events(pending).unwrap().chats.is_empty());
        assert!(reopened.storage().list_pending_application_events().unwrap().is_empty());
    }

    #[tokio::test]
    async fn an_empty_account_generates_a_key_package_and_restores() {
        let session = Session::generate().unwrap();
        let package = session.fresh_key_package().await.unwrap();
        assert!(!package.bytes.is_empty());
        assert_eq!(package.protocol_profile, ProtocolProfile::Current);
        let key = [4u8; 32];
        let sealed = session.seal(&key, "watchdog").unwrap();
        let restored = Session::open(&key, "watchdog", &session.public_key_hex(), &sealed).unwrap();
        assert_eq!(restored.public_key_hex(), session.public_key_hex());
        let again = restored.fresh_key_package().await.unwrap();
        assert!(!again.bytes.is_empty());
    }

    #[tokio::test]
    async fn alert_admission_repins_after_folding_a_retained_peer_commit() {
        let sender = Session::generate().unwrap();
        let recipient = Session::generate().unwrap();
        let relay = "wss://relay.example".to_owned();
        sender.configure("watchdog", &recipient.public_key_hex(), std::slice::from_ref(&relay), false).unwrap();
        let mut package = recipient.fresh_key_package().await.unwrap();
        package.source = Some(cgka_traits::KeyPackageSource {
            event_id: cgka_traits::MessageId::new(vec![0x70; 32]),
        });
        let (group, mut welcomes) = sender.create_group("create-1", "watchdog", vec![package], vec![relay]).await.unwrap();
        recipient.join_welcome(welcomes.pop().unwrap()).await.unwrap();
        let before = sender.epoch(&group).unwrap();
        let (commit, _) = recipient.self_update("recipient-update", &group).await.unwrap();
        recipient.confirm("recipient-update").await.unwrap();
        sender.ingest(commit).await.unwrap();
        assert_eq!(sender.epoch(&group).unwrap(), before);

        let key = [5u8; 32];
        let identity = sender.public_key_hex();
        let sealed = sender.seal(&key, "watchdog").unwrap();
        let stale_copy = Session::open(&key, "watchdog", &identity, &sealed).unwrap();
        let sender = Session::open(&key, "watchdog", &identity, &sealed).unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(1_100)).await;

        // Reproduce the old single admission attempt against the same snapshot.
        let mut engine = stale_copy.engine().unwrap();
        let old_pin = engine.epoch_pin(&group).unwrap();
        let allowed = authorized_members(&identity, &stale_copy.binding().unwrap());
        let payload = MarmotAppEvent::new(
            identity, unix_now(), MARMOT_APP_EVENT_KIND_CHAT, Vec::new(), "watchdog alert",
        ).encode().unwrap();
        assert!(matches!(
            engine.send(SendIntent::AppMessage {
                group_id: group.clone(), payload, expected_epoch: Some(old_pin),
                only_to_members: Some(allowed),
            }).await,
            Err(cgka_traits::EngineError::AppMessageEpochMismatch { .. })
        ));

        let first = sender.send_chat("alert-1", &group, "watchdog alert").await.unwrap();
        assert_eq!(sender.epoch(&group).unwrap(), before + 1);
        assert_eq!(recipient.ingest(first.clone()).await.unwrap(), vec!["watchdog alert"]);
        let sealed = sender.seal(&key, "watchdog").unwrap();
        let reopened = Session::open(&key, "watchdog", &sender.public_key_hex(), &sealed).unwrap();
        assert_eq!(reopened.send_chat("alert-1", &group, "watchdog alert").await.unwrap(), first);
    }

    #[tokio::test]
    async fn a_pending_conversation_migration_admits_its_target_and_the_active_group() {
        let sender = Session::generate().unwrap();
        let recipient = Session::generate().unwrap();
        let relay = "wss://relay.example".to_owned();
        sender.configure("watchdog", &recipient.public_key_hex(), std::slice::from_ref(&relay), false).unwrap();
        let mut package = recipient.fresh_key_package().await.unwrap();
        package.source = Some(cgka_traits::KeyPackageSource {
            event_id: cgka_traits::MessageId::new(vec![0x71; 32]),
        });
        let (group, _) = sender.create_group("create-migration", "watchdog", vec![package], vec![relay.clone()]).await.unwrap();
        let target = cgka_traits::GroupId::new(vec![9u8; 32]);
        let mut binding = sender.binding().unwrap();
        binding.migrations.insert("nm-named-v1".into(), mdk_do_storage::ConversationMigration {
            source_group: hex::encode(group.as_slice()),
            target_group: hex::encode(target.as_slice()),
            target_route: "route".into(),
            welcome_relays: vec![relay],
            prepared_at_ms: 1,
            committed: false,
            cancelled: false,
        });
        sender.storage.set_binding(binding, false).unwrap();

        let admitted = sender.prepare_admission("migration-test:nm-named-v1", &target, "migration qualification").unwrap();
        assert_eq!(admitted.roster, vec![recipient.public_key_hex()]);
        assert!(admitted.generation >= 1);
        let again = sender.prepare_admission("migration-test:nm-named-v1", &target, "migration qualification").unwrap();
        assert_eq!(again.roster, admitted.roster);
        assert_eq!(again.generation, admitted.generation);
        sender.prepare_admission("alert-active", &group, "previous conversation").unwrap();
        let unrelated = cgka_traits::GroupId::new(vec![8u8; 32]);
        assert!(matches!(
            sender.prepare_admission("alert-other", &unrelated, "not authorized"),
            Err(SessionError::TransitionPending)
        ));
    }

    fn stored_chat(id: &str, event_id: &str) -> mdk_do_storage::PreparedPublication {
        use cgka_traits::{Timestamp, TransportEnvelope, TransportMessage, TransportSource};
        mdk_do_storage::PreparedPublication {
            alert_id: id.to_owned(),
            recipient_hex: String::new(),
            authorized_recipients: Vec::new(),
            membership_generation: 0,
            device_authorization: Vec::new(),
            operation_kind: "chat".into(),
            payload_sha256: [7u8; 32],
            group_id: cgka_traits::GroupId::new(vec![1, 2, 3, 4]),
            message: TransportMessage {
                id: cgka_traits::MessageId::new(b"message-id".to_vec()),
                payload: format!(r#"{{"id":"{event_id}"}}"#).into_bytes(),
                timestamp: Timestamp(1),
                causal_deps: Vec::new(),
                source: TransportSource("nostr".into()),
                envelope: TransportEnvelope::GroupMessage {
                    transport_group_id: vec![1],
                },
            },
            confirmed: true,
            message_phase: "relay_accepted".into(),
            pending_ref: None,
            needs_mdk_confirm: false,
            welcomes: Vec::new(),
            push_trigger: None,
            push_published: false,
            push_phase: "not_attempted".into(),
            push_event_id: None,
            started_at_ms: 10,
            updated_at_ms: 10,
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

    #[test]
    fn indexed_chat_evidence_matches_full_outcomes_in_both_arrival_orders() {
        const EVENT: &str = "prepared-event";
        const DESTINATION: &str = "wss://fixture.invalid";
        for order in [["earlier", "later"], ["later", "earlier"]] {
            let mut original = stored_chat("indexed-chat", EVENT);
            original.message_phase = "accepted_pending".into();
            for attempt in order {
                assert!(apply_network_attempt(&mut original, "message", attempt, EVENT, DESTINATION) == AttemptStart::Recorded);
            }
            for (id, outcome) in [("later", "rejected"), ("earlier", "completion_unknown"),
                                  ("earlier", "relay_accepted"), ("later", "rejected"),
                                  ("missing", "completion_unknown")] {
                let mut selected = original.clone();
                let acceptance = original.publications.iter().filter(|record| record.phase == "relay_accepted").map(|record| record.event_id.clone()).collect();
                let previous = original.publications.iter().find(|record| record.attempt_id == id).cloned();
                selected.publications.clear();
                let canonical = apply_message_receipt(&mut original, outcome, EVENT, DESTINATION, id, "relay_disconnected").unwrap();
                let point = stage_message_receipt(&mut selected, outcome, AttemptIdentity { id, event: EVENT, destination: DESTINATION },
                    "relay_disconnected", previous.as_ref(), &acceptance).unwrap();
                assert_eq!(point.as_ref().map(|change| change.confirm), canonical);
                assert_eq!(selected.message_phase, original.message_phase);
                assert_eq!(selected.unknown_attempts, original.unknown_attempts);
                assert_eq!(selected.message_reconcile_attempts, original.message_reconcile_attempts);
                let expected = original.publications.iter().find(|record| record.attempt_id == id);
                match (point.as_ref().map(|change| &change.record).or(previous.as_ref()), expected) {
                    (Some(actual), Some(expected)) => {
                        assert_eq!(actual.attempt_id, expected.attempt_id);
                        assert_eq!(actual.phase, expected.phase);
                        assert_eq!(actual.reason, expected.reason);
                        assert_eq!(actual.destination, expected.destination);
                    }
                    (None, None) => {}
                    _ => panic!("the point transition changed attempt membership"),
                }
            }
        }
    }

    #[tokio::test]
    async fn historical_key_package_tombstone_uses_a_protected_recovery_identity() {
        let original = Session::generate().unwrap();
        let event = original.ensure_key_package_event().await.unwrap();
        let old = original.active_key_package().unwrap().unwrap();
        // Keep the original private bundle when reproducing a historical
        // retirement with a sealed protocol image and no live publication.
        let seal = original.seal_protocol_state(&[28; 32], "historical").unwrap();
        let restored = Session::open_publications(&[28; 32], "historical", &original.public_key_hex(), &seal, Vec::new()).unwrap();
        restored.storage.enable_incremental_history().unwrap();
        let fact = publication_tombstone(&old, "historical");
        restored.storage.consult_history(KEY_PACKAGE_OPERATION, Some(fact.clone())).unwrap();
        assert!(restored.ensure_key_package_event().await.is_err(), "recovery identity needs authenticated absence");
        restored.storage.consult_history(KEY_PACKAGE_RECOVERY, None).unwrap();
        let collision = restored.storage.put_publication(stored_chat(KEY_PACKAGE_RECOVERY, "fixture"));
        assert!(collision.unwrap_err().to_string().contains("reserved for KeyPackage"));
        let (identity, recovered) = restored.ensure_key_package_publication().await.unwrap();
        assert_eq!(identity, KEY_PACKAGE_RECOVERY);
        assert_ne!(recovered["id"], event["id"]);
        assert_eq!(restored.storage.tombstone(KEY_PACKAGE_OPERATION).unwrap(), Some(fact));
        assert_eq!(restored.ensure_key_package_event().await.unwrap(), recovered);
        let id = recovered["id"].as_str().unwrap();
        restored.note_message_outcome(identity.as_str(), "relay_accepted", id, "first", "initial", "").await.unwrap();
        assert!(restored.key_package_ready().unwrap());
        assert!(restored.begin_network_attempt(&identity, "message", "maintenance", id, "second").unwrap());
        restored.note_message_outcome(&identity, "rejected", id, "second", "maintenance", "relay_rejected").await.unwrap();
        let publication = restored.active_key_package().unwrap().unwrap();
        assert_eq!(publication.message_phase, "relay_accepted");
        assert_eq!(publication.publications.len(), 2);
        assert_eq!(publication.publications[0].phase, "relay_accepted");
        assert_eq!(publication.publications[1].phase, "rejected");
        assert_eq!(restored.ensure_key_package_event().await.unwrap(), recovered);
    }

    #[test]
    fn push_acceptance_is_sticky_and_order_is_original_attempt_order() {
        let mut row = stored_chat("audit-push", "message");
        for (attempt, event) in [("a1", "a"), ("a2", "a"), ("b1", "b")] {
            assert!(apply_network_attempt(&mut row, "push", attempt, event, "first-route") == AttemptStart::Recorded);
        }
        let cases = [
            ("a2", "a", "rejected", "publication_attempted"),
            ("a1", "a", "unobservable", "publication_attempted"),
            ("b1", "b", "relay_accepted", "terminal_failure"),
            ("a1", "a", "relay_accepted", "relay_accepted"),
        ];
        for (attempt, event, outcome, expected) in cases {
            assert_eq!(apply_trigger_receipt(&mut row, outcome, event, "answering-route",
                attempt, "publication_timeout", "server").0, expected);
        }
        assert_eq!(row.push_event_id.as_deref(), Some("a"));
        assert_eq!(row.push_attempts, 4);
        assert_eq!(apply_trigger_receipt(&mut row, "rejected", "a", "different-route", "a2", "", "server"),
            ("relay_accepted".into(), false));
        assert_eq!(row.push_attempts, 4);
    }

    #[test]
    fn composed_attempt_projection_matches_legacy_failure_and_push_evidence() {
        let mut row = stored_chat("projection", "original-chat");
        row.message_phase = "completion_unknown".into();
        row.push_phase = "unobservable".into();
        let data = [
            ("chat", "original-chat", "completion_unknown", "publication_timeout"),
            ("push", "trigger-a", "unobservable", "publication_timeout"),
            ("chat", "original-chat", "completion_unknown", "relay_disconnected"),
            ("push", "gap:server-b", "unobservable", "push_unobservable"),
            ("message", "original-chat", "completion_unknown", "publication_timeout"),
            ("push", "trigger-a", "relay_accepted", ""),
        ];
        for (index, (role, event, phase, reason)) in data.into_iter().enumerate() {
            row.publications.push(PublicationRecord {
                attempt_id: index.to_string(), event_id: event.into(), role: role.into(),
                destination: "relay".into(), server: "server".into(), phase: phase.into(),
                reason: reason.into(), started_at_ms: 10, finished_at_ms: 11,
            });
        }
        let mut summary = AttemptProjection::default();
        for records in row.publications.chunks(2) {
            let mut chunk = AttemptProjection::default();
            for record in records { chunk.record(record); }
            summary.append(&chunk);
        }
        let effective = &row.publications[3..];
        let reference = project_live_publication(&row, "project", "projection");
        let projected = project_publication_evidence(&row, "project", "projection", LivePublicationEvidence {
            attempts: &summary, targets: Some(effective), has_accepted_push: true, push_terminal: true,
        });
        // The chunk-composed evidence retains the old timeout from a superseded
        // push and ignores the more recent completion from an unrelated role.
        for field in ["error", "failure", "settled", "evidence", "pushRetryable", "targets"] {
            assert_eq!(projected[field], reference[field], "{field}");
        }
        assert_eq!(projected["error"], "publication_timeout");
        assert!(!summary.message_timed_out("chat"));
        assert!(summary.discovery_failed);

        row.publications.remove(2);
        let mut summary = AttemptProjection::default();
        for record in &row.publications { summary.record(record); }
        assert!(summary.message_timed_out("chat"), "an older matching unknown must be exposed");
    }

    #[test]
    fn push_outcome_evidence_matches_ordered_history() {
        use std::collections::BTreeMap;

        let sequences = [
            [("a0", "a", "rejected"), ("a1", "a", "unobservable"), ("b0", "b", "expired"),
             ("a0", "a", "rejected"), ("a0", "a", "relay_accepted"), ("a1", "a", "rejected"),
             ("b0", "b", "relay_accepted"), ("b0", "b", "relay_accepted")],
            [("a1", "a", "unobservable"), ("a0", "a", "rejected"), ("b0", "b", "rejected"),
             ("a1", "a", "unobservable"), ("b0", "b", "relay_accepted"), ("a1", "a", "relay_accepted"),
             ("a0", "a", "rejected"), ("a1", "a", "relay_accepted")],
        ];
        for sequence in sequences {
            let mut reference = stored_chat("vector", "chat");
            let mut point = reference.clone();
            let mut ordered = Vec::<PublicationRecord>::new();
            let mut outcomes = BTreeMap::<String, (usize, PublicationRecord)>::new();
            let mut tally = PushOutcomeTally::default();
            let mut first_accepted = None;
            let mut count = 0;
            let mut unknown = 0;
            fn stable_fields(row: &PublicationRecord) -> (&str, &str, &str, &str, &str, &str) {
                (&row.attempt_id, &row.event_id, &row.phase, &row.reason, &row.destination, &row.server)
            }

            for (id, event, phase) in sequence {
                let position = ordered.iter().position(|row| row.attempt_id == id).unwrap_or(ordered.len());
                let prior = ordered.get(position).cloned();
                let reason = if phase == "unobservable" { "publication_timeout" } else { "" };
                let (reference_phase, changed) = apply_trigger_receipt(
                    &mut reference, phase, event, "relay", id, reason, "fixture-server",
                );
                let previous = outcomes.get(event).cloned();
                let already_accepted = previous.as_ref().is_some_and(|(_, row)| row.phase == "relay_accepted");
                assert_eq!(changed, !already_accepted);
                if !already_accepted {
                    let identity = AttemptIdentity { id, event, destination: "relay" };
                    if let Some(record) = stage_trigger_receipt(&mut point, identity, phase, reason, "fixture-server", prior.as_ref()) {
                        count += usize::from(matches!(phase, "relay_accepted" | "rejected" | "unobservable"));
                        unknown += usize::from(phase == "unobservable");
                        if position == ordered.len() {
                            ordered.push(record.clone());
                        } else {
                            ordered[position] = record.clone();
                        }
                        if previous.as_ref().is_none_or(|(index, old)|
                            push_outcome_precedes(*index as u64, &old.phase, position as u64, &record.phase))
                        {
                            if let Some((_, old)) = previous {
                                assert!(tally.remove(&old.phase, &old.reason).is_some());
                            }
                            tally.add(&record.phase, &record.reason);
                            outcomes.insert(event.into(), (position, record));
                        }
                        if phase == "relay_accepted" && first_accepted.as_ref().is_none_or(|(index, _)| position < *index) {
                            first_accepted = Some((position, event.to_owned()));
                        }
                    }
                    set_push_outcome(&mut point, tally.phase(), first_accepted.as_ref().map(|(_, id)| id.clone()));
                }
                let mut effective = BTreeMap::<&str, &PublicationRecord>::new();
                for record in &reference.publications {
                    let prior = effective.entry(&record.event_id).or_insert(record);
                    if prior.phase != "relay_accepted" {
                        *prior = record;
                    }
                }
                assert_eq!(outcomes.len(), effective.len());
                for (event, (_, value)) in &outcomes {
                    assert_eq!(stable_fields(value), stable_fields(effective[event.as_str()]));
                }
                assert!(tally.valid(first_accepted.is_some()));
                assert_eq!(reference_phase, tally.phase());
                assert_eq!(reference.settled(), tally.settled(&point));
                assert_eq!(reference.push_event_id, point.push_event_id);
                assert_eq!(reference.push_published, point.push_published);
                assert_eq!(reference.push_attempts, count as u64);
                assert_eq!(reference.push_attempts, point.push_attempts);
                assert_eq!(reference.unobservable_attempts, unknown as u64);
                assert_eq!(reference.unobservable_attempts, point.unobservable_attempts);
                assert_eq!(reference.publications.iter().map(stable_fields).collect::<Vec<_>>(),
                           ordered.iter().map(stable_fields).collect::<Vec<_>>());
            }
        }
    }

    #[tokio::test]
    async fn a_later_success_is_not_erased_by_a_stale_acknowledgement() {
        let session = Session::generate().unwrap();
        session
            .storage()
            .put_publication(stored_chat("alert-1", "event-1"))
            .unwrap();
        session
            .note_message_outcome("alert-1", "relay_accepted", "event-1", "wss://later.example", "attempt-2", "")
            .await
            .unwrap();
        session
            .note_message_outcome(
                "alert-1",
                "completion_unknown",
                "event-1",
                "wss://earlier.example",
                "attempt-1",
                "publication_timeout",
            )
            .await
            .unwrap();
        let row = session.storage().publication("alert-1").unwrap().unwrap();
        assert_eq!(row.message_phase, "relay_accepted");
        assert!(session
            .note_message_outcome("alert-1", "relay_accepted", "other-event", "wss://x.example", "attempt-3", "")
            .await
            .is_err());
    }

    #[tokio::test]
    async fn one_accepted_trigger_does_not_hide_an_unresolved_trigger() {
        let session = Session::generate().unwrap();
        let mut row = stored_chat("alert-1", "event-1");
        row.push_trigger = Some(
            serde_json::to_vec(&serde_json::json!([
                {"event": {"id": "trigger-a"}, "relays": ["wss://a.example"], "server": "s1", "fingerprints": ["sha256:aaa"], "phase": "prepared"},
                {"event": {"id": "trigger-b"}, "relays": ["wss://b.example"], "server": "s2", "fingerprints": ["sha256:bbb"], "phase": "prepared"}
            ]))
            .unwrap(),
        );
        session.storage().put_publication(row).unwrap();
        let before = session.storage().publication("alert-1").unwrap().unwrap().push_publication_attempts;
        session
            .stage_push("alert-1", br#"{"id":"ignored"}"#)
            .unwrap();
        let staged = session.storage().publication("alert-1").unwrap().unwrap();
        assert_eq!(staged.push_publication_attempts, before);
        session
            .note_trigger("alert-1", "relay_accepted", "trigger-a", "wss://a.example", "a1", "", "s1")
            .unwrap();
        let phase = session
            .note_trigger(
                "alert-1",
                "unobservable",
                "trigger-b",
                "wss://b.example",
                "b1",
                "publication_timeout",
                "s2",
            )
            .unwrap();
        assert_eq!(phase, "unobservable");
        let view = session.project_operation("alert-1").unwrap();
        assert_eq!(view["disposition"], "reconcile");
        assert_eq!(view["pushRetryable"], true);
        assert_eq!(view["error"], "publication_timeout");
        assert_eq!(view["messageAttempts"], 1);
        let triggers = view["triggers"].as_array().unwrap();
        assert_eq!(triggers.len(), 2);
        assert!(triggers.iter().any(|item| item["phase"] == "relay_accepted"));
        assert!(triggers.iter().any(|item| item["phase"] == "unobservable"));
        session
            .note_token_wait("alert-1")
            .unwrap();
        session
            .note_token_wait("alert-1")
            .unwrap();
        let waits = session.storage().publication("alert-1").unwrap().unwrap().token_wait_attempts;
        assert_eq!(waits, 2);
        let attempts = session
            .storage()
            .publication("alert-1")
            .unwrap()
            .unwrap()
            .push_publication_attempts;
        session.note_destination_gap("alert-1", "server-c").unwrap();
        let after_gap = session.storage().publication("alert-1").unwrap().unwrap();
        assert_eq!(after_gap.push_publication_attempts, attempts);
        let gap = session.project_operation("alert-1").unwrap();
        assert_eq!(gap["disposition"], "reconcile");
        assert!(gap["targets"].as_array().unwrap().iter().any(|item| item["eventId"] == "gap:server-c"));
    }

    #[tokio::test]
    async fn a_terminal_gap_is_visible_and_a_full_same_timestamp_page_is_not_skipped() {
        let session = Session::generate().unwrap();
        session.storage().put_publication(stored_chat("alert-1", "event-1")).unwrap();
        session
            .note_trigger("alert-1", "relay_accepted", "trigger-a", "wss://a.example", "a1", "", "s1")
            .unwrap();
        session.note_destination_gap("alert-1", "server-b").unwrap();
        let view = session.project_operation("alert-1").unwrap();
        assert_eq!(view["disposition"], "settled");
        assert_eq!(view["pushRetryable"], false);
        assert_eq!(view["error"], "push_unobservable");
        assert_eq!(view["evidence"], "partial_push");
        assert!(view["targets"].as_array().unwrap().iter().any(|item| {
            item["server"] == "server-b" && item["retryable"] == false
        }));
        session
            .note_trigger("alert-1", "unobservable", "trigger-a", "wss://a.example", "a2", "publication_timeout", "s1")
            .unwrap();
        let kept = session.project_operation("alert-1").unwrap();
        assert_eq!(kept["triggers"][0]["phase"], "relay_accepted");

        let page = vec![(20u64, "e1".into()), (20, "e2".into())];
        session.note_sync_page("group-445", &page, 2, true).unwrap();
        let cursor = session.storage().sync_cursors().unwrap();
        assert_eq!(cursor[0].until, Some(20));
        assert!(!cursor[0].caught_up);
        session.note_sync_page("group-445", &page, 2, true).unwrap();
        let again = session.storage().sync_cursors().unwrap();
        assert_eq!(again[0].until, Some(20));
        session
            .note_sync_page("group-445", &[(20, "e1".into()), (21, "e3".into())], 2, false)
            .unwrap();
        let failed = session.storage().sync_cursors().unwrap();
        assert!(!failed[0].caught_up);
        assert_eq!(failed[0].until, Some(20));
        session
            .note_sync_page("group-445", &[(30, "e4".into())], 2, true)
            .unwrap();
        let done = session.storage().sync_cursors().unwrap();
        assert!(done[0].caught_up);
        assert_eq!(done[0].since, 30);
        assert!(done[0].until.is_none());
    }

    #[test]
    fn incomplete_relay_page_preserves_the_full_query_window_across_restart() {
        let key = [47; 32];
        let session = Session::generate().unwrap();
        let account = session.public_key_hex();
        for stream in ["live", "history", "equal-second"] {
            session.note_sync_page(stream, &[(70, "seen".into())], 20, true).unwrap();
        }
        session.note_sync_page("history", &[(110, "latest".into()), (101, "edge".into())], 2, true).unwrap();
        session.note_sync_page("equal-second", &[(100, "same-a".into()), (100, "same-b".into())], 2, true).unwrap();
        let history = session.storage().sync_cursors().unwrap().into_iter()
            .find(|cursor| cursor.stream == "history").unwrap();
        assert_eq!(history.until, Some(101));
        assert_eq!(history.boundary_ids, ["edge"]);
        let prior = session.storage().sync_cursors().unwrap();
        // Newest, middle, and oldest can each lack ownership. Retain the same
        // request either way, including when inputs share the boundary second.
        for (stream, stamps) in [("live", [100, 92, 80]), ("history", [100, 90, 80]), ("equal-second", [100, 100, 80])] {
            for failed in 0..stamps.len() {
                let page = stamps.into_iter().enumerate().map(|(index, stamp)| {
                    (stamp, format!("{}-{index}", if index == failed { "retry" } else { "settled" }))
                }).collect::<Vec<_>>();
                session.note_sync_page(stream, &page, 20, false).unwrap();
            }
        }
        let sealed = session.seal(&key, "cursor-restart").unwrap();
        let reopened = Session::open(&key, "cursor-restart", &account, &sealed).unwrap();
        for cursor in reopened.storage().sync_cursors().unwrap() {
            let before = prior.iter().find(|saved| saved.stream == cursor.stream).unwrap();
            assert_eq!(cursor.since, before.since, "{}", cursor.stream);
            assert_eq!(cursor.until, before.until, "{}", cursor.stream);
            assert_eq!(cursor.boundary_ids, before.boundary_ids, "{}", cursor.stream);
            assert!(!cursor.caught_up);
        }
        reopened.note_sync_page("history", &[(100, "retried".into()), (80, "older".into())], 20, true).unwrap();
        let recovered = reopened.storage().sync_cursors().unwrap().into_iter().find(|cursor| cursor.stream == "history").unwrap();
        assert_eq!((recovered.since, recovered.until, recovered.caught_up), (110, None, true));
    }

    #[tokio::test]
    async fn relay_ingress_reports_native_unowned_signed_input_and_accepts_it_after_join() {
        let group_filter: RelayFilter = serde_json::from_value(serde_json::json!({"kinds":[445]})).unwrap();
        let gossip_filter: RelayFilter = serde_json::from_value(serde_json::json!({"kinds":[447]})).unwrap();
        let recipient = Session::generate().unwrap();
        let sender = Session::generate().unwrap();
        let known_sender = Session::generate().unwrap();
        let relays = vec!["wss://relay.example".to_owned()];
        let recipient_id = recipient.public_key_hex();
        let mut welcomes = Vec::new();
        let mut groups = Vec::new();
        for (index, peer) in [&sender, &known_sender].into_iter().enumerate() {
            peer.configure("cursor-native", &recipient_id, &relays, false).unwrap();
            let mut package = recipient.fresh_key_package().await.unwrap();
            package.source = Some(cgka_traits::KeyPackageSource {
                event_id: cgka_traits::MessageId::new(vec![10 + index as u8; 32]),
            });
            let (group, mut offer) = peer.create_group("first-welcome", "fixture", vec![package], relays.clone()).await.unwrap();
            welcomes.push(offer.pop().unwrap());
            groups.push(group);
        }
        recipient.join_welcome(welcomes.pop().unwrap()).await.unwrap();
        let old = sender.send_chat("older", &groups[0], "delayed until Welcome").await.unwrap();
        let fresh = known_sender.send_chat("newer", &groups[1], "already joined").await.unwrap();
        let old = serde_json::from_slice::<serde_json::Value>(&old.payload).unwrap();
        let fresh = serde_json::from_slice::<serde_json::Value>(&fresh.payload).unwrap();
        let unowned = recipient.ingest_relay_event(old.clone(), &group_filter).await.unwrap();
        let owned = recipient.ingest_relay_event(fresh.clone(), &group_filter).await.unwrap();
        assert!(unowned.needs_relay_retry);
        assert_eq!(owned.outcome, Some(IngestOutcome::Processed));
        assert_eq!(owned.chats, ["already joined"]);
        assert!(!owned.needs_relay_retry);
        // Use the signed event positions to verify the retained window. An
        // unsupported outer gossip envelope is a deterministic rejection.
        let positions = [&old, &fresh].into_iter().map(|event| (
            event["created_at"].as_u64().unwrap(), event["id"].as_str().unwrap().to_owned(),
        )).collect::<Vec<_>>();
        use nostr::event::FinalizeEvent;
        use nostr::prelude::{EventBuilder, Kind, Timestamp};
        let rejected_event = EventBuilder::new(Kind::Custom(447), "")
            .custom_created_at(Timestamp::from_secs(77))
            .finalize(&Keys::generate()).unwrap();
        let rejection = recipient.ingest_relay_event(serde_json::to_value(&rejected_event).unwrap(), &gossip_filter).await.unwrap();
        assert_eq!(rejection.position, Some((77, rejected_event.id.to_hex())));
        assert_eq!(rejection.outcome, None);
        assert!(!rejection.needs_relay_retry);
        let other_stream = recipient.ingest_relay_event(serde_json::to_value(&rejected_event).unwrap(), &group_filter).await.unwrap();
        assert_eq!(other_stream.position, None);
        let mut invalid_event = fresh.clone();
        invalid_event["created_at"] = serde_json::json!(u64::MAX);
        let invalid = recipient.ingest_relay_event(invalid_event, &group_filter).await.unwrap();
        assert_eq!(invalid.position, None);
        assert_eq!(invalid.outcome, None);
        recipient.note_sync_page("group-445", &positions, 20, false).unwrap();
        let key = [48; 32];
        let frozen = recipient.seal_protocol_state(&key, "cursor-native").unwrap();
        let reopened = Session::open_publications(&key, "cursor-native", &recipient_id, &frozen, Vec::new()).unwrap();
        let cursor = reopened.storage().sync_cursors().unwrap();
        assert_eq!((cursor[0].since, cursor[0].until), (0, None));
        assert!(!cursor[0].caught_up);
        reopened.join_welcome(welcomes.pop().unwrap()).await.unwrap();
        let retry = reopened.ingest_relay_event(old, &group_filter).await.unwrap();
        assert_eq!(retry.outcome, Some(IngestOutcome::Processed));
        assert_eq!(retry.chats, ["delayed until Welcome"]);
        assert!(!retry.needs_relay_retry);
        reopened.note_sync_page("group-445", &positions, 20, true).unwrap();
        assert!(reopened.storage().sync_cursors().unwrap()[0].caught_up);
    }

    #[tokio::test]
    async fn canonical_key_package_survives_pressure_and_reuses_the_signed_event() {
        let session = Session::generate().unwrap();
        for identity in [KEY_PACKAGE_OPERATION, KEY_PACKAGE_RECOVERY] {
            let error = session.storage.put_publication(stored_chat(identity, "fixture")).unwrap_err();
            assert!(error.to_string().contains("reserved for KeyPackage"));
            assert!(session.storage.publication(identity).unwrap().is_none());
        }
        let event = session.ensure_key_package_event().await.unwrap();
        let id = event["id"].as_str().unwrap();
        session.note_message_outcome(KEY_PACKAGE_OPERATION, "relay_accepted", id, "first", "initial", "").await.unwrap();
        for index in 0..65 {
            let mut row = stored_chat(&format!("pressure-{index}"), "fixture");
            row.push_phase = "not_required".into();
            session.storage.put_publication(row).unwrap();
        }
        let restored = Session::open(&[27; 32], "pressure", &session.public_key_hex(),
            &session.seal(&[27; 32], "pressure").unwrap()).unwrap();
        assert!(restored.storage.tombstone(KEY_PACKAGE_OPERATION).unwrap().is_none());
        assert_eq!(restored.ensure_key_package_event().await.unwrap(), event);
        assert!(!restored.begin_network_attempt(KEY_PACKAGE_OPERATION, "message", "maintenance", id, "second").unwrap());
        let publication = restored.active_key_package().unwrap().unwrap();
        assert_eq!(publication.message_phase, "relay_accepted");
        assert_eq!(publication.publications.len(), 1);
    }

    #[tokio::test]
    async fn usable_recovery_evidence_requires_the_owned_private_bundle() {
        let secret = [27; 32];
        let session = Session::import(secret).unwrap();
        let event = session.ensure_key_package_event().await.unwrap();
        let expiry = session.recovery_package_expiry(&event).unwrap().unwrap();
        assert!(expiry > unix_now());

        let missing_bundle = Session::import(secret).unwrap();
        assert_eq!(session.public_key_hex(), missing_bundle.public_key_hex());
        assert_eq!(missing_bundle.recovery_package_expiry(&event).unwrap(), None);
    }

    #[tokio::test]
    async fn a_failed_key_package_publication_is_reused() {
        let session = Session::generate().unwrap();
        let first = session.ensure_key_package_event().await.unwrap();
        session
            .note_message_outcome(
                "key-package",
                "rejected",
                first["id"].as_str().unwrap(),
                "wss://relay.example",
                "attempt-1",
                "relay_rejected",
            )
            .await
            .unwrap();
        let second = session.ensure_key_package_event().await.unwrap();
        assert_eq!(first["id"], second["id"]);
    }
}
