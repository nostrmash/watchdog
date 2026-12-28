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
    outputs: output::Root,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) replay: BTreeMap<String, replay::Pass>,
    #[cfg(mdk_selected_queries)]
    #[serde(default, skip_serializing_if = "custody::Directory::is_empty")]
    pub(super) custody: custody::Directory,
}

type Records = BTreeMap<String, (Pointer, LiveOpenMlsRecord)>;

pub(super) struct View {
    pub(super) root: Root,
    pub(super) reader: live_messages::Reader,
    before: BTreeMap<String, Records>,
    pub(super) outputs: output::View,
    pub(super) replay_dirty: bool,
    #[cfg(mdk_selected_queries)]
    pub(super) custody_edit: Option<custody::Queue>,
}

pub(super) enum Edit {
    Import(LiveProtocolRecords),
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
        removed_groups: Vec<GroupId>,
        #[cfg(mdk_selected_queries)]
        cutover: Option<marmot_worker_runtime::SupersessionDraft>,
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
) -> Result<()> {
    if records.messages.len() > MAX_IMPORT_MESSAGES {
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
    if records.processed.len() > MAX_IMPORT_MESSAGES
        || serde_json::to_vec(&records.processed).map_err(|_| corrupt())?.len() > 512 * 1024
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

impl Root {
    pub(super) fn open(scope: &mut ScopedAccount<'_>) -> Result<Self> {
        let revision = u64::try_from(scope.row.revision).map_err(|_| corrupt())?;
        let pointer = scope.head.live_protocol.as_ref().ok_or_else(corrupt)?;
        if pointer.revision > revision {
            return Err(corrupt());
        }
        let root: Self = scope.store.read(LIVE, ACCOUNT, pointer, RECORD_LIMIT)?;
        #[cfg(mdk_selected_queries)]
        root.custody.validate(revision)?;
        Ok(root)
    }

    pub(super) fn persist(self, store: &mut Store<'_>, revision: u64) -> Result<Pointer> {
        store.write(LIVE, ACCOUNT, revision, &self, RECORD_LIMIT)
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn recovery_work(&self, excluded: &BTreeSet<String>) -> Option<(&str, recovery::Action)> {
        use recovery::Action;
        let outputs = self.outputs.groups().map(|(group, revision)| (revision, group, Action::Output));
        let replay = self.replay.iter()
            .filter(|(group, pass)| !pass.parked && !self.outputs.groups().any(|(pending, _)| pending == *group))
            .map(|(group, pass)| (pass.revision, group.as_str(), Action::Replay));
        let custody = self.custody.work().filter(|(_, group)| {
            !self.replay.get(*group).is_some_and(|pass| !pass.parked)
                && !self.outputs.groups().any(|(pending, _)| pending == *group)
        }).map(|(revision, group)| (revision, group, Action::Custody));
        let cutovers = self.messages.cutovers()
            .filter(|(_, group)| !self.outputs.groups().any(|(pending, _)| pending == *group))
            .map(|(revision, group)| (revision.saturating_add(1), group, Action::Supersession));
        outputs.chain(cutovers).chain(replay).chain(custody).filter(|(_, group, _)| !excluded.contains(*group))
            .min_by_key(|(revision, group, _)| (*revision, *group)).map(|(_, group, action)| (group, action))
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn has_pending_output(&self, group: &GroupId, revision: u64) -> Result<bool> {
        self.outputs.contains_group(group, revision)
    }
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
            #[cfg(mdk_selected_queries)]
            custody_edit: None,
        })
    }

    pub(super) fn openmls(&self) -> Vec<LiveOpenMlsRecord> {
        self.before
            .values()
            .flat_map(|rows| rows.values().map(|(_, row)| row.clone()))
            .collect()
    }
}

impl Edit {
    pub(super) fn persist(
        self,
        store: &mut Store<'_>,
        revision: u64,
        old: Option<Pointer>,
    ) -> Result<Pointer> {
        let (mut root, mut before, openmls, importing, mut changed) = match self {
            Self::Import(records) => {
                let mut root = Root::default();
                let replay_groups = if cfg!(mdk_selected_queries) {
                    records.messages.iter().filter(|row| replay::raw(row))
                        .map(|row| row.group_id.clone()).collect::<HashSet<_>>()
                } else {
                    HashSet::new()
                };
                root.messages.import(store, revision, records.messages)?;
                root.replay.extend(replay_groups.into_iter().map(|group| {
                    let through = root.messages.group_last(&group);
                    (hex::encode(group.as_slice()), replay::Pass::new(0, through, revision))
                }));
                root.messages.commit_processed(store, revision, &records.processed, &HashSet::new())?;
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
                removed_groups,
                #[cfg(mdk_selected_queries)]
                cutover,
            } => {
                view.reader.collect(&mut store.trace);
                if messages.len() > 128 {
                    return Err("granular message delta exceeds its transaction envelope".into());
                }
                let changed = !messages.is_empty() || view.root.messages.last() != last;
                #[cfg(mdk_selected_queries)]
                let changed = if let Some(cutover) = cutover {
                    view.root.messages.begin_cutover(view.reader.revision(), cutover)?;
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
                if processed.len() > 128 || ingress.len() > 128 {
                    return Err("transport evidence delta exceeds its transaction envelope".into());
                }
                let processed_changed = view.root.messages.commit_processed(
                    store, revision, &processed, &processed_wipes,
                )?;
                let ingress_changed = view.root.messages.commit_ingress(store, revision, &ingress)?;
                let replay_changed = (cfg!(mdk_selected_queries) && replay::update(
                    &mut view.root.replay, &view.root.messages, revision, &messages,
                    &replay_wakes, &removed_groups,
                )) || view.replay_dirty;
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
                (
                    view.root,
                    view.before,
                    openmls,
                    false,
                    changed || output_changed || processed_changed || ingress_changed || replay_changed,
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
