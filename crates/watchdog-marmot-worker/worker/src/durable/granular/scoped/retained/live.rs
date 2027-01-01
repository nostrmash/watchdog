//! Typed OpenMLS directories under the retained authority's account root.
use super::{super::live_messages, *};
use cgka_traits::{GroupEvent, GroupId, MessageId};
use marmot_worker_runtime::{MAX_INGRESS_MARKERS, LiveOpenMlsRecord, LiveProtocolRecords, MessageMutation};
use std::collections::{BTreeSet, HashSet};

pub(super) const LIVE: &str = "retained_live";
const MLS: &str = "retained_live_openmls";
const MLS_DIRECTORY: &str = "retained_live_openmls_directory";
const MAX_SCOPE_MLS: usize = 512;
const MAX_IMPORT_MESSAGES: usize = 4096;

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Root {
    pub(super) messages: live_messages::MessageRoot,
    openmls_scopes: BTreeMap<String, Pointer>,
    #[cfg(mdk_selected_queries)]
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    compact_typed_openmls: bool,
    outputs: output::Root,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) replay: BTreeMap<String, replay::Pass>,
    #[cfg(mdk_selected_queries)]
    #[serde(default, skip_serializing_if = "custody::Directory::is_empty")]
    pub(super) custody: custody::Directory,
    #[cfg(mdk_selected_queries)]
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) repairs: BTreeMap<String, repair::Pass>,
    #[cfg(mdk_selected_queries)]
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    recovery_proofs: BTreeMap<String, Pointer>,
    #[cfg(mdk_selected_queries)]
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) image_captures: BTreeMap<String, partitioned::Capture>,
    #[cfg(mdk_selected_queries)]
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) image_restores: BTreeMap<String, partitioned::Restore>,
    #[cfg(mdk_selected_queries)]
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) image_garbage: BTreeMap<u64, partitioned::Garbage>,
    #[cfg(mdk_selected_queries)]
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) partitioned_images: bool,
}

type Records = BTreeMap<String, (Pointer, LiveOpenMlsRecord)>;

pub(super) struct View {
    pub(super) root: Root,
    pub(super) reader: live_messages::Reader,
    before: BTreeMap<String, Records>,
    pub(super) outputs: output::View,
    pub(super) replay_dirty: bool,
    pub(super) settled_convergence: Option<GroupId>,
    #[cfg(mdk_selected_queries)]
    pub(super) repair_dirty: bool,
    #[cfg(mdk_selected_queries)]
    pub(super) custody_edit: Option<custody::Queue>,
    #[cfg(mdk_selected_queries)]
    pub(super) restored_image: Option<(GroupId, live_messages::RestoreMessages)>,
    #[cfg(mdk_selected_queries)]
    settled_proof_owner: Option<String>,
}

pub(super) enum Edit {
    Import(LiveProtocolRecords),
    #[cfg(all(mdk_selected_queries, marmot_compatible_reader))]
    PromoteImport(Root, LiveProtocolRecords),
    Update {
        view: View,
        last: u64,
        messages: Vec<MessageMutation>,
        openmls: Vec<LiveOpenMlsRecord>,
        outputs: Vec<GroupEvent>,
        processed: Vec<(MessageId, GroupId)>,
        ingress: Vec<MessageId>,
        processed_wipes: HashSet<GroupId>,
        replay_wakes: Vec<GroupId>,
        convergence_wakes: Vec<GroupId>,
        removed_groups: Vec<GroupId>,
        #[cfg(mdk_selected_queries)]
        cutover: Option<marmot_worker_runtime::SupersessionDraft>,
        #[cfg(mdk_selected_queries)]
        welcome_transition: Option<cgka_traits::storage::StagedWelcomeTransition>,
        #[cfg(mdk_selected_queries)]
        retire_deferred: Option<GroupId>,
        #[cfg(mdk_selected_queries)]
        repair: Option<(GroupId, repair::Pass)>,
        #[cfg(mdk_selected_queries)]
        releases: Vec<marmot_worker_runtime::OrderedMessage>,
    },
}

fn owner(group: Option<&GroupId>) -> String {
    group.map_or_else(|| ACCOUNT.into(), |group| hex::encode(group.as_slice()))
}

fn directory_key(cipher: &RecordCipher, owner: &str) -> Result<String> {
    cipher
        .operation_key(&format!("live-openmls-directory/{owner}"))
        .map_err(|_| corrupt())
}

fn key(cipher: &RecordCipher, row: &LiveOpenMlsRecord) -> Result<(String, String)> {
    let (label, group) = row.classify().map_err(|_| corrupt())?;
    let name = cipher
        .operation_key(&format!("live-openmls/{label}/{}", row.key_hex))
        .map_err(|_| corrupt())?;
    Ok((owner(group.as_ref()), name))
}

pub(super) fn check_import(
    groups: impl Iterator<Item = GroupId>,
    records: &LiveProtocolRecords,
    staged: bool,
) -> Result<()> {
    if !staged && records.messages.len() > MAX_IMPORT_MESSAGES {
        return Err("live import requires bounded staging".into());
    }
    let groups = groups.collect::<HashSet<_>>();
    output::check_import(&groups, &records.outputs)?;
    let mut ids = HashSet::new();
    for row in &records.messages {
        if !groups.contains(&row.group_id) || !ids.insert(&row.id) {
            return Err(corrupt());
        }
    }
    if !staged && (records.processed.len() > MAX_IMPORT_MESSAGES
        || serde_json::to_vec(&records.processed).map_err(|_| corrupt())?.len() > 512 * 1024)
    {
        return Err("processed transport import requires bounded staging".into());
    }
    let mut transport_ids = HashSet::new();
    if records.processed.iter().any(|(id, group)| !groups.contains(group) || !transport_ids.insert(id)) {
        return Err(corrupt());
    }
    if records.ingress.len() > MAX_INGRESS_MARKERS
        || records.ingress.iter().collect::<HashSet<_>>().len() != records.ingress.len()
    {
        return Err(corrupt());
    }
    let mut keys = HashSet::new();
    let mut counts = BTreeMap::new();
    for row in &records.openmls {
        let (_, group) = row.classify().map_err(|_| corrupt())?;
        if group.as_ref().is_some_and(|group| !groups.contains(group)) || !keys.insert(&row.key_hex)
        {
            return Err(corrupt());
        }
        let count = counts.entry(owner(group.as_ref())).or_insert(0);
        *count += 1;
        if *count > MAX_SCOPE_MLS {
            return Err("typed OpenMLS scope exceeds its rehearsal envelope".into());
        }
    }
    Ok(())
}

fn import_replay_groups(records: &LiveProtocolRecords) -> HashSet<GroupId> {
    if cfg!(mdk_selected_queries) {
        records.messages.iter().filter(|row| replay::raw(row)).map(|row| row.group_id.clone()).collect()
    } else {
        HashSet::new()
    }
}

#[cfg(all(mdk_selected_queries, marmot_compatible_reader))]
pub(super) fn import_typed_bytes(cipher: &RecordCipher, revision: u64, records: &LiveProtocolRecords) -> Result<u64> {
    records.openmls.iter().try_fold(0_u64, |total, row| {
        let (_, name) = key(cipher, row)?;
        row.seal_scoped(cipher, Store::scope(MLS, &name, revision), RECORD_LIMIT)
            .map(|(body, _)| total + body.len() as u64).map_err(|error| error.to_string())
    })
}

impl Root {
    fn import_replay(&mut self, revision: u64, groups: HashSet<GroupId>) {
        self.replay.extend(groups.into_iter().map(|group| {
            let through = self.messages.group_last(&group);
            (hex::encode(group.as_slice()), replay::Pass::new(0, through, revision))
        }));
    }

    pub(super) fn has_active_source_retirement_blockers(&self) -> bool {
        if !self.replay.is_empty() || !self.outputs.is_empty() {
            return true;
        }
        #[cfg(mdk_selected_queries)]
        if !self.custody.is_empty() || !self.repairs.is_empty()
            || !self.image_captures.is_empty() || !self.image_restores.is_empty()
            || self.messages.detached_work().next().is_some()
        {
            return true;
        }
        false
    }

    pub(super) fn open(scope: &mut ScopedAccount<'_>) -> Result<Self> {
        let revision = u64::try_from(scope.row.revision).map_err(|_| corrupt())?;
        let pointer = scope.head.live_protocol.as_ref().ok_or_else(corrupt)?;
        if pointer.revision > revision {
            return Err(corrupt());
        }
        let root: Self = scope.store.read(LIVE, ACCOUNT, pointer, RECORD_LIMIT)?;
        #[cfg(mdk_selected_queries)]
        {
            root.custody.validate(revision)?;
            if root.repairs.len() > MAX_GROUPS || root.recovery_proofs.len() > 2 * MAX_GROUPS + 1
                || root.recovery_proofs.iter().any(|(owner, pointer)| {
                    pointer.revision > revision || owner != ACCOUNT
                        && parse_group_hex(owner.strip_prefix(recovery::RECEIPT_PREFIX).unwrap_or(owner)).is_err()
                })
                || root.image_captures.len() > MAX_GROUPS
                || root.image_restores.len() > MAX_GROUPS
                || (!root.partitioned_images && (!root.image_captures.is_empty() || !root.image_restores.is_empty() || !root.image_garbage.is_empty()))
            {
                return Err(corrupt());
            }
            for (tag, capture) in &root.image_captures {
                parse_group_hex(tag)?;
                capture.validate(revision)?;
            }
            for (tag, restore) in &root.image_restores {
                restore.validate(&parse_group_hex(tag)?, revision)?;
            }
            for (namespace, garbage) in &root.image_garbage {
                parse_group_hex(&garbage.group)?;
                if *namespace == 0 || *namespace != garbage.namespace() || *namespace > garbage.revision || garbage.revision > revision {
                    return Err(corrupt());
                }
            }
            for (tag, pass) in &root.repairs {
                let group = parse_group_hex(tag)?;
                if !pass.valid(root.messages.group_last(&group), revision) {
                    return Err(corrupt());
                }
            }
        }
        Ok(root)
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn persist_recovery_proof(&mut self, store: &mut Store<'_>, revision: u64,
        owner: String, checkpoint: recovery::Checkpoint,
    ) -> Result<()> {
        if self.recovery_proofs.len() == 2 * MAX_GROUPS + 1 && !self.recovery_proofs.contains_key(&owner) {
            return Err(corrupt());
        }
        let key = recovery::proof_key(store, &owner)?;
        let limit = checkpoint.record_limit();
        let pointer = store.write(recovery::PROOF, &key, revision, &checkpoint, limit)?;
        self.recovery_proofs.insert(owner, pointer);
        Ok(())
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn remove_recovery_proof(&mut self, store: &Store<'_>, owner: &str) -> Result<bool> {
        if self.recovery_proofs.remove(owner).is_none() {
            return Ok(false);
        }
        remove(store, recovery::PROOF, &recovery::proof_key(store, owner)?)?;
        Ok(true)
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn recovery_proof(&self, store: &mut Store<'_>, owner: &str) -> Result<Option<recovery::Checkpoint>> {
        let Some(pointer) = self.recovery_proofs.get(owner) else { return Ok(None) };
        let key = recovery::proof_key(store, owner)?;
        let limit = if pointer.sealed_bytes > recovery::PROOF_LIMIT + 30 {
            RECORD_LIMIT
        } else {
            recovery::PROOF_LIMIT
        };
        let checkpoint: recovery::Checkpoint = store.read(recovery::PROOF, &key, pointer, limit)?;
        if pointer.sealed_bytes > checkpoint.record_limit() + 30 {
            return Err(corrupt());
        }
        Ok(Some(checkpoint))
    }

    pub(super) fn persist(self, store: &mut Store<'_>, revision: u64) -> Result<Pointer> {
        store.write(LIVE, ACCOUNT, revision, &self, RECORD_LIMIT)
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn recovery_work(&self, excluded: &BTreeSet<String>, removed: &BTreeSet<String>) -> Option<(&str, recovery::Action)> {
        use recovery::Action;
        // The newly installed copy can peel released arrivals before a
        // younger replay advances the receive ratchet beyond their window.
        let earlier_release = |group: &str| !removed.contains(group) && self.custody.has_releases(group);
        let outputs = self.outputs.groups().map(|(group, revision)| (revision, group, Action::Output));
        let replay = self.replay.iter()
            .filter(|(group, pass)| !pass.parked && !self.outputs.groups().any(|(pending, _)| pending == *group))
            .filter(|(group, _)| !earlier_release(group))
            .filter(|(group, _)| self.repairs.get(*group).is_none_or(|pass| !pass.reopening() && self.custody.contains(group)))
            .map(|(group, pass)| (pass.revision, group.as_str(), Action::Replay));
        let custody = self.custody.work().filter(|(_, group)| {
            self.repairs.get(*group).is_none_or(|pass| !pass.reopening())
                && (earlier_release(group) || !self.replay.get(*group).is_some_and(|pass| !pass.parked))
                && !self.outputs.groups().any(|(pending, _)| pending == *group)
                && !(self.custody.released_only(group) && removed.contains(*group))
        }).map(|(revision, group)| (revision, group, Action::Custody));
        let cutovers = self.messages.cutovers()
            .filter(|(_, group)| !self.outputs.groups().any(|(pending, _)| pending == *group))
            .map(|(revision, group)| (revision.saturating_add(1), group, Action::Supersession));
        let repairs = self.repairs.iter()
            .filter(|(group, pass)| pass.reopening() || !self.custody.contains(group))
            .filter(|(group, _)| !self.outputs.groups().any(|(pending, _)| pending == *group))
            .map(|(group, pass)| (pass.revision(), group.as_str(), Action::Repair));
        let drains = self.messages.detached_work()
            .map(|(revision, group)| (revision, group, Action::Drain));
        let images = self.image_captures.iter().map(|(group, work)| (work.revision, group.as_str(), Action::Image));
        let restores = self.image_restores.iter().map(|(group, work)| (work.revision, group.as_str(), Action::RestoreImage));
        let image_garbage = self.image_garbage.values().map(|work| (work.revision, work.group.as_str(), Action::CollectImage));
        let receipts = self.recovery_proofs.iter().filter_map(|(owner, point)| {
            owner.strip_prefix(recovery::RECEIPT_PREFIX).map(|group| (point.revision, group, Action::Receipt))
        });
        outputs.chain(cutovers).chain(repairs).chain(replay).chain(custody).chain(drains).chain(images).chain(restores)
            .chain(image_garbage).chain(receipts)
            .filter(|(_, group, _)| !excluded.contains(*group))
            .min_by_key(|(revision, group, _)| (*revision, *group)).map(|(_, group, action)| (group, action))
    }

    #[cfg(mdk_selected_queries)]
    fn retain_releases(
        &mut self, store: &mut Store<'_>, revision: u64,
        releases: Vec<marmot_worker_runtime::OrderedMessage>, pending: &mut Option<custody::Queue>,
    ) -> Result<bool> {
        use cgka_traits::message::StoredMessagePayload;
        let Some((_, first)) = releases.first() else { return Ok(false) };
        let group = hex::encode(first.group_id.as_slice());
        let mut events = Vec::with_capacity(releases.len());
        for (ordinal, record) in releases {
            if hex::encode(record.group_id.as_slice()) != group {
                return Err(corrupt());
            }
            let payload = StoredMessagePayload::decode(&record.payload).map_err(|_| corrupt())?;
            let transport = payload.as_raw_transport().ok_or_else(corrupt)?;
            if transport.id != record.id || !matches!(transport.envelope, cgka_traits::TransportEnvelope::GroupMessage { .. }) {
                return Err(corrupt());
            }
            let event = Session::transport_json(transport).map_err(|_| corrupt())?;
            let verified = Session::verify_relay_event(event.clone(), &marmot_worker_runtime::RelayFilter::new())
                .ok_or_else(corrupt)?;
            if verified.position.1 != Session::message_id_hex(transport) {
                return Err(corrupt());
            }
            events.push((ordinal, event));
        }
        let mut queue = if pending.as_ref().is_some_and(|queue| queue.owns(&group)) {
            pending.take().expect("selected custody edit")
        } else {
            self.custody.open(store, &group)?
        };
        for (ordinal, event) in events {
            queue.accept_release(ordinal, event)?;
        }
        self.custody.commit(store, revision, queue)?;
        Ok(true)
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn has_pending_output(&self, group: &GroupId, revision: u64) -> Result<bool> {
        self.outputs.contains_group(group, revision)
    }
}

#[cfg(mdk_selected_queries)]
fn processed_proposal_ordinal(change: &marmot_worker_runtime::MessageMutation, group: &GroupId) -> Option<u64> {
    use cgka_traits::message::MessageState;
    use marmot_worker_runtime::{MessageContent, message_content};
    let (ordinal, old) = change.previous.as_ref()?;
    let (current_ordinal, new) = change.current.as_ref()?;
    (ordinal == current_ordinal && &old.group_id == group && new.group_id == old.group_id
        && old.id == new.id && old.epoch == new.epoch && old.payload == new.payload
        && old.deferred_peel.is_none() && new.deferred_peel.is_none()
        && super::super::live_messages::proposal_source_state(old.state)
        && new.state == MessageState::Processed && message_content(old).0 == MessageContent::Proposal)
        .then_some(*ordinal)
}

impl View {
    pub(super) fn open(
        scope: &mut ScopedAccount<'_>,
        root: Root,
        known: &HashSet<GroupId>,
        selected: &GroupId,
        opened: &HashSet<GroupId>,
        allow_new: bool,
    ) -> Result<Self> {
        let revision = u64::try_from(scope.row.revision).map_err(|_| corrupt())?;
        if allow_new && root.messages.is_detached(selected) {
            return Err("group cleanup owns this installation".into());
        }
        let mut allowed: HashSet<_> = known.iter().map(|group| owner(Some(group))).collect();
        allowed.insert(ACCOUNT.into());
        if !root.openmls_scopes.keys().all(|tag| allowed.contains(tag))
            || opened.iter().any(|group| !known.contains(group) && !(allow_new && group == selected))
        {
            return Err(corrupt());
        }
        for (tag, pass) in &root.replay {
            let group = parse_group_hex(tag)?;
            if !known.contains(&group) || !pass.valid(root.messages.group_last(&group), revision) {
                return Err(corrupt());
            }
        }
        let mut before = BTreeMap::new();
        let selected_tag = owner(Some(selected));
        let tags: BTreeSet<_> = opened
            .iter()
            .map(|group| owner(Some(group)))
            .chain(std::iter::once(ACCOUNT.into()))
            .collect();
        for tag in tags {
            let mut rows = BTreeMap::new();
            if let Some(pointer) = root.openmls_scopes.get(&tag) {
                if pointer.revision > revision {
                    return Err(corrupt());
                }
                let directory = directory_key(&scope.store.cipher, &tag)?;
                let pointers: BTreeMap<String, Pointer> =
                    scope
                        .store
                        .read(MLS_DIRECTORY, &directory, pointer, RECORD_LIMIT)?;
                if pointers.len() > MAX_SCOPE_MLS || pointers.is_empty() {
                    return Err(corrupt());
                }
                for (name, pointer) in pointers {
                    if pointer.revision > revision {
                        return Err(corrupt());
                    }
                    #[cfg(mdk_selected_queries)]
                    let row = {
                        let sealed = scope.store.bytes(MLS, &name, &pointer, RECORD_LIMIT + 30)?;
                        LiveOpenMlsRecord::open_scoped(&scope.store.cipher,
                            Store::scope(MLS, &name, pointer.revision), &sealed, RECORD_LIMIT,
                            root.compact_typed_openmls).map_err(|_| corrupt())?
                    };
                    #[cfg(not(mdk_selected_queries))]
                    let row = scope.store.read(MLS, &name, &pointer, RECORD_LIMIT)?;
                    if key(&scope.store.cipher, &row)? != (tag.clone(), name.clone()) {
                        return Err(corrupt());
                    }
                    if tag == selected_tag {
                        scope.store.trace.selected_openmls_reads += 1;
                    } else if tag != ACCOUNT {
                        scope.store.trace.unrelated_openmls_reads += 1;
                    }
                    rows.insert(name, (pointer, row));
                }
            }
            before.insert(tag, rows);
        }
        let outputs = root
            .outputs
            .open(&mut scope.store, revision, selected, known)?;
        let reader = live_messages::Reader::new(scope, root.messages.clone(), selected)?;
        Ok(Self {
            root,
            reader,
            before,
            outputs,
            replay_dirty: false,
            settled_convergence: None,
            #[cfg(mdk_selected_queries)]
            repair_dirty: false,
            #[cfg(mdk_selected_queries)]
            custody_edit: None,
            #[cfg(mdk_selected_queries)]
            restored_image: None,
            #[cfg(mdk_selected_queries)]
            settled_proof_owner: None,
        })
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn resume_recovery_proof(&mut self, store: &mut Store<'_>, owner: &str,
        identity: &recovery::SelectorWork,
    ) -> Result<()> {
        if let Some(checkpoint) = self.root.recovery_proof(store, owner)? {
            if &checkpoint.work == identity {
                self.reader.resume_recovery_selectors(&checkpoint.proof, checkpoint.seed)?;
            }
            self.settled_proof_owner = Some(owner.to_owned());
        }
        Ok(())
    }

    pub(super) fn openmls(&self) -> Vec<LiveOpenMlsRecord> {
        self.before
            .values()
            .flat_map(|rows| rows.values().map(|(_, row)| row.clone()))
            .collect()
    }
}

impl Edit {
    #[cfg(mdk_selected_queries)]
    pub(super) fn retire_image(&mut self, work: partitioned::Garbage) -> Result<()> {
        let Self::Update { view, .. } = self else { return Err(corrupt()) };
        if view.root.image_garbage.insert(work.namespace(), work).is_some() {
            return Err(corrupt());
        }
        view.replay_dirty = true;
        Ok(())
    }

    pub(super) fn persist(
        self,
        store: &mut Store<'_>,
        revision: u64,
        old: Option<Pointer>,
    ) -> Result<Pointer> {
        let (mut root, mut before, openmls, importing, mut changed) = match self {
            Self::Import(records) => {
                let mut root = Root::default();
                let replay_groups = import_replay_groups(&records);
                root.messages.import(store, revision, records.messages)?;
                root.import_replay(revision, replay_groups);
                root.messages.commit_processed(store, revision, &records.processed, &HashSet::new())?;
                root.messages.commit_ingress(store, revision, &records.ingress)?;
                root.outputs.import(store, revision, records.outputs)?;
                (root, BTreeMap::new(), records.openmls, true, true)
            }
            #[cfg(all(mdk_selected_queries, marmot_compatible_reader))]
            Self::PromoteImport(mut root, records) => {
                root.import_replay(revision, import_replay_groups(&records));
                root.messages.commit_ingress(store, revision, &records.ingress)?;
                root.outputs.import(store, revision, records.outputs)?;
                (root, BTreeMap::new(), records.openmls, true, true)
            }
            Self::Update {
                mut view,
                last,
                messages,
                openmls,
                outputs,
                processed,
                ingress,
                processed_wipes,
                replay_wakes,
                convergence_wakes,
                removed_groups,
                #[cfg(mdk_selected_queries)]
                cutover,
                #[cfg(mdk_selected_queries)]
                welcome_transition,
                #[cfg(mdk_selected_queries)]
                retire_deferred,
                #[cfg(mdk_selected_queries)]
                repair,
                #[cfg(mdk_selected_queries)]
                releases,
            } => {
                view.reader.collect(&mut store.trace);
                // The native reducer already authenticated and selected the
                // exact proposal dispositions. If they exceed the physical
                // transaction budget, persist just their committed ordinals
                // under the existing logical cutover and materialize later.
                #[cfg(mdk_selected_queries)]
                let (messages, proposal_cutover) = if messages.len() > 128 {
                    let group = view.reader.group_id();
                    let mut ordinals = BTreeSet::new();
                    let ordinary = messages.into_iter().filter(|change| {
                        if let Some(ordinal) = processed_proposal_ordinal(change, &group) {
                            ordinals.insert(ordinal);
                            false
                        } else {
                            true
                        }
                    }).collect::<Vec<_>>();
                    (ordinary, (!ordinals.is_empty()).then_some((group, ordinals)))
                } else {
                    (messages, None)
                };
                if messages.len() > 128 {
                    return Err("granular message delta exceeds its transaction envelope".into());
                }
                #[cfg(mdk_selected_queries)]
                let restored = if let Some((group, prepared)) = view.restored_image.take() {
                    view.root.messages.install_image(store, revision, &group, prepared)?;
                    view.root.remove_recovery_proof(store, &owner(Some(&group)))?;
                    true
                } else { false };
                #[cfg(not(mdk_selected_queries))]
                let restored = false;
                #[cfg(mdk_selected_queries)]
                for row in messages.iter().filter(|change| change.previous.is_none()).filter_map(|change| change.current.as_ref().map(|(_, row)| row)) {
                    for (tag, work) in &view.root.image_restores {
                        if tag != &owner(Some(&row.group_id)) && !work.discarding && work.messages.owns(store, revision, &row.id)? {
                            return Err("message identity is reserved by a prepared restore".into());
                        }
                    }
                }
                let changed = !messages.is_empty() || view.root.messages.last() != last;
                #[cfg(mdk_selected_queries)]
                let changed = if let Some(cutover) = cutover {
                    view.root.messages.begin_cutover(view.reader.revision(), cutover)?;
                    true
                } else {
                    changed
                };
                #[cfg(mdk_selected_queries)]
                let changed = if let Some(transition) = welcome_transition {
                    view.root.messages.begin_welcome_transition(view.reader.revision(), transition)?;
                    true
                } else {
                    changed
                };
                #[cfg(mdk_selected_queries)]
                let compound_retirement = proposal_cutover.as_ref().is_some_and(|(group, _)| retire_deferred.as_ref() == Some(group));
                #[cfg(mdk_selected_queries)]
                let changed = if let Some((group, ordinals)) = proposal_cutover {
                    view.root.messages.begin_processed_proposals(view.reader.revision(), group, ordinals, compound_retirement)?;
                    true
                } else {
                    changed
                };
                if changed {
                    view.root.messages.commit(
                        store,
                        revision,
                        last,
                        &messages,
                        Some(&view.reader.selected_group()),
                    )?;
                }
                #[cfg(mdk_selected_queries)]
                let changed = if let Some(group) = retire_deferred {
                    if messages.iter().any(|change| change.current.as_ref().is_some_and(|(_, row)| {
                        row.group_id == group && row.state == cgka_traits::message::MessageState::PeelDeferred
                    })) {
                        return Err("terminal group acquired new deferred ownership".into());
                    }
                    view.root.messages.commit_deferred_retirement(store, view.reader.revision(), &group, compound_retirement)?;
                    true
                } else {
                    changed
                };
                if processed.len() > 128 || ingress.len() > 128 {
                    return Err("transport evidence delta exceeds its transaction envelope".into());
                }
                #[cfg(mdk_selected_queries)]
                for group in &removed_groups {
                    let tag = owner(Some(group));
                    if view.root.repairs.contains_key(&tag) || view.root.custody.contains(&tag)
                        || view.root.replay.get(&tag).is_some_and(|pass| !pass.parked)
                        || view.root.has_pending_output(group, u64::try_from(view.reader.revision()).map_err(|_| corrupt())?)?
                    {
                        return Err("terminal transition has unresolved recovery ownership".into());
                    }
                    view.root.messages.detach_group(store, revision, group)?;
                    view.root.remove_recovery_proof(store, &tag)?;
                }
                let processed_changed = view.root.messages.commit_processed(
                    store, revision, &processed, &processed_wipes,
                )?;
                let ingress_changed = view.root.messages.commit_ingress(store, revision, &ingress)?;
                let replay_changed = (cfg!(mdk_selected_queries) && replay::update(
                    &mut view.root.replay, &view.root.messages, revision, &messages,
                    &replay_wakes, &convergence_wakes, &removed_groups, view.settled_convergence.as_ref(),
                )) || view.replay_dirty;
                #[cfg(mdk_selected_queries)]
                let replay_changed = {
                    let mut changed = replay_changed || view.repair_dirty;
                    if let Some((group, repair)) = repair {
                        let group = hex::encode(group.as_slice());
                        if view.root.repairs.insert(group, repair).is_some() {
                            return Err("prior refused repair still owns this installation".into());
                        }
                        changed = true;
                    }
                    view.root.retain_releases(store, revision, releases, &mut view.custody_edit)? || changed
                };
                let output_changed =
                    view.root
                        .outputs
                        .commit(store, revision, view.outputs, outputs)?;
                #[cfg(mdk_selected_queries)]
                let output_changed = if let Some(queue) = view.custody_edit {
                    view.root.custody.commit(store, revision, queue)?;
                    true
                } else {
                    output_changed
                };
                #[cfg(mdk_selected_queries)]
                let replay_changed = if let Some(owner) = view.settled_proof_owner {
                    view.root.remove_recovery_proof(store, &owner)? || replay_changed
                } else {
                    replay_changed
                };
                (
                    view.root,
                    view.before,
                    openmls,
                    false,
                    restored || changed || output_changed || processed_changed || ingress_changed || replay_changed || !removed_groups.is_empty(),
                )
            }
        };
        let mut current: BTreeMap<String, BTreeMap<String, Pointer>> = BTreeMap::new();
        let mut edited = BTreeSet::new();
        for row in openmls {
            let (tag, name) = key(&store.cipher, &row)?;
            if !importing && !before.contains_key(&tag) {
                return Err("OpenMLS mutation outside the bound scope".into());
            }
            let previous = before.get_mut(&tag).and_then(|rows| rows.remove(&name));
            let pointer = match previous {
                Some((pointer, old)) if old == row => pointer,
                _ => {
                    edited.insert(tag.clone());
                    #[cfg(mdk_selected_queries)]
                    {
                        let (sealed, compact) = row.seal_scoped(&store.cipher, Store::scope(MLS, &name, revision), RECORD_LIMIT)
                            .map_err(|error| error.to_string())?;
                        // Older selected readers reject the unknown field upon opening the live root.
                        root.compact_typed_openmls |= compact;
                        store.write_raw(MLS, &name, revision, sealed)?
                    }
                    #[cfg(not(mdk_selected_queries))]
                    store.write(MLS, &name, revision, &row, RECORD_LIMIT)?
                }
            };
            let scoped = current.entry(tag).or_default();
            if scoped.insert(name, pointer).is_some() {
                return Err(corrupt());
            }
            if scoped.len() > MAX_SCOPE_MLS {
                return Err("typed OpenMLS scope exceeds its rehearsal envelope".into());
            }
        }
        for (tag, rows) in before {
            if !rows.is_empty() {
                edited.insert(tag);
                for name in rows.keys() {
                    remove(store, MLS, name)?;
                }
            }
        }
        for tag in edited {
            let directory = directory_key(&store.cipher, &tag)?;
            if let Some(entries) = current.remove(&tag) {
                let pointer =
                    store.write(MLS_DIRECTORY, &directory, revision, &entries, RECORD_LIMIT)?;
                root.openmls_scopes.insert(tag, pointer);
            } else {
                root.openmls_scopes.remove(&tag);
                remove(store, MLS_DIRECTORY, &directory)?;
            }
            changed = true;
        }
        if !changed {
            return old.ok_or_else(corrupt);
        }
        root.persist(store, revision)
    }
}

pub(super) fn remove(store: &Store<'_>, family: &str, name: &str) -> Result<()> {
    store
        .sql
        .exec(
            "DELETE FROM marmot_granular WHERE generation = ? AND family = ? AND name = ?",
            vec![(GENERATION as i64).into(), family.into(), name.into()],
        )
        .map_err(|error| error.to_string())?;
    Ok(())
}
