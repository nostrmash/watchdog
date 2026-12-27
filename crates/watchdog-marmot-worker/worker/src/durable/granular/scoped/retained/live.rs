//! Typed live rows under the retained authority's account root.
use super::{super::live_messages, *};
use marmot_worker_runtime::{LiveOpenMlsRecord, LiveProtocolRecords, MessageMutation};
use std::collections::HashSet;

pub(super) const LIVE: &str = "retained_live";
const MLS: &str = "retained_live_openmls";
const MAX_MLS: usize = 512;
const MAX_IMPORT_MESSAGES: usize = 4096;

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Root {
    pub(super) messages: live_messages::MessageRoot,
    openmls: BTreeMap<String, Pointer>,
}

pub(super) struct View {
    pub(super) root: Root,
    pub(super) reader: live_messages::Reader,
    before: BTreeMap<String, LiveOpenMlsRecord>,
}

pub(super) enum Edit {
    Import(LiveProtocolRecords),
    Update {
        view: View,
        last: u64,
        messages: Vec<MessageMutation>,
        openmls: Vec<LiveOpenMlsRecord>,
    },
}

fn key(cipher: &RecordCipher, row: &LiveOpenMlsRecord) -> Result<String> {
    let (label, _) = row.classify().map_err(|_| corrupt())?;
    cipher
        .operation_key(&format!("live-openmls/{label}/{}", row.key_hex))
        .map_err(|_| corrupt())
}

pub(super) fn check_import(
    groups: impl Iterator<Item = cgka_traits::GroupId>,
    records: &LiveProtocolRecords,
) -> Result<()> {
    if records.messages.len() > MAX_IMPORT_MESSAGES || records.openmls.len() > MAX_MLS {
        return Err("live import requires bounded staging".into());
    }
    let groups = groups.collect::<HashSet<_>>();
    let mut ids = HashSet::new();
    for row in &records.messages {
        if !groups.contains(&row.group_id) || !ids.insert(&row.id) {
            return Err(corrupt());
        }
    }
    let mut keys = HashSet::new();
    for row in &records.openmls {
        let (_, owner) = row.classify().map_err(|_| corrupt())?;
        if owner.is_some_and(|group| !groups.contains(&group)) || !keys.insert(&row.key_hex) {
            return Err(corrupt());
        }
    }
    Ok(())
}

impl View {
    pub(super) fn open(scope: &mut ScopedAccount<'_>) -> Result<Self> {
        let revision = u64::try_from(scope.row.revision).map_err(|_| corrupt())?;
        let pointer = scope.head.live_protocol.as_ref().ok_or_else(corrupt)?;
        if pointer.revision > revision {
            return Err(corrupt());
        }
        let root: Root = scope.store.read(LIVE, ACCOUNT, pointer, RECORD_LIMIT)?;
        if root.openmls.len() > MAX_MLS {
            return Err(corrupt());
        }
        let mut before = BTreeMap::new();
        for (name, pointer) in &root.openmls {
            if pointer.revision > revision {
                return Err(corrupt());
            }
            let row = scope.store.read(MLS, name, pointer, RECORD_LIMIT)?;
            if key(&scope.store.cipher, &row)? != *name {
                return Err(corrupt());
            }
            before.insert(name.clone(), row);
        }
        let reader = live_messages::Reader::new(scope, root.messages.clone());
        Ok(Self {
            root,
            reader,
            before,
        })
    }

    pub(super) fn openmls(&self) -> Vec<LiveOpenMlsRecord> {
        self.before.values().cloned().collect()
    }
}

impl Edit {
    pub(super) fn persist(
        self,
        store: &mut Store<'_>,
        revision: u64,
        old: Option<Pointer>,
    ) -> Result<Pointer> {
        let (mut root, before, openmls, mut changed) = match self {
            Self::Import(records) => {
                let mut root = Root::default();
                root.messages.import(store, revision, records.messages)?;
                (root, BTreeMap::new(), records.openmls, true)
            }
            Self::Update {
                mut view,
                last,
                messages,
                openmls,
            } => {
                view.reader.collect(&mut store.trace);
                if messages.len() > 128 {
                    return Err("granular message delta exceeds its transaction envelope".into());
                }
                let changed = !messages.is_empty() || view.root.messages.last() != last;
                if changed {
                    view.root
                        .messages
                        .commit(store, revision, last, &messages)?;
                }
                (view.root, view.before, openmls, changed)
            }
        };
        if openmls.len() > MAX_MLS {
            return Err("typed OpenMLS scope exceeds its rehearsal envelope".into());
        }
        let mut remaining = std::mem::take(&mut root.openmls);
        for row in openmls {
            let name = key(&store.cipher, &row)?;
            let previous = remaining.remove(&name);
            let pointer = match previous {
                Some(pointer) if before.get(&name) == Some(&row) => pointer,
                _ => {
                    changed = true;
                    store.write(MLS, &name, revision, &row, RECORD_LIMIT)?
                }
            };
            if root.openmls.insert(name, pointer).is_some() {
                return Err(corrupt());
            }
        }
        for name in remaining.keys() {
            store
                .sql
                .exec(
                    "DELETE FROM marmot_granular WHERE generation = ? AND family = ? AND name = ?",
                    vec![(GENERATION as i64).into(), MLS.into(), name.as_str().into()],
                )
                .map_err(|error| error.to_string())?;
            changed = true;
        }
        if !changed {
            return old.ok_or_else(corrupt);
        }
        store.write(LIVE, ACCOUNT, revision, &root, RECORD_LIMIT)
    }
}
