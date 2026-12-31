//! SQLite adapter for the revision-fenced canonical message ledger.

mod identities;
#[cfg(mdk_selected_queries)]
mod image;
mod ledger;
mod selector_progress;

use super::*;
use cgka_traits::message::{
    DeferredMessageMetadata, DeferredPeelLifecycle, MessageRecord, MessageState,
};
use cgka_traits::{EpochId, GroupId, MessageId, storage::StorageError};
use identities::{IdIndex, IndexKind, Location};
#[cfg(mdk_selected_queries)]
pub(super) use image::{ImageMessages, ImagePage, RESTORE_CONFLICT, RestoreMessages};
use ledger::Ledger;
#[cfg(mdk_selected_queries)]
pub(super) use ledger::proposal_source_state;
use selector_progress::SelectorProgress;
#[cfg(mdk_selected_queries)]
pub(super) use selector_progress::ConvergenceSeed;
use marmot_worker_runtime::{MAX_INGRESS_MARKERS, MessageMutation, MessageRead, MessageReadResult};
use std::cell::RefCell;
use std::collections::{BTreeSet, VecDeque};
use std::future::Future;
use std::rc::Rc;

type Fallible<T> = Result<T>;
const LIMIT: usize = 512 * 1024;
const READ_BYTES: usize = 8 * 1024 * 1024;
const CACHE_BYTES: usize = 512 * 1024;
const CACHE_ROWS: usize = 256;

#[derive(Default)]
struct ReadCache {
    records: BTreeMap<String, (i64, Vec<u8>)>,
    bytes: usize,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pointer {
    revision: i64,
    digest: [u8; 32],
}

fn display(value: impl std::fmt::Display) -> String {
    value.to_string()
}

/// Translate the qualified tree's row operations to the existing granular
/// store. The authority transaction is owned by ScopedAccount.
struct Store<'a> {
    inner: super::super::Store<'a>,
    revision: u64,
    remaining: Option<usize>,
    cache: Option<&'a mut ReadCache>,
    selected_group: Option<&'a str>,
}

impl Store<'_> {
    fn cipher(&self) -> Result<&RecordCipher> {
        Ok(&self.inner.cipher)
    }

    fn compact(name: &str) -> bool {
        cfg!(mdk_selected_queries) && name.split_once('/').is_some_and(|(family, _)| {
            matches!(family, "mdk-message" | "mdk-selector" | "mdk-message-id"
                | "retained_live_processed_transport" | "retained_live_ingress_ids")
        })
    }

    fn raw(&mut self, name: &str) -> Result<Option<(i64, Vec<u8>)>> {
        self.raw_bounded(name, LIMIT + 30 + usize::from(Self::compact(name)))
    }

    fn raw_bounded(&mut self, name: &str, limit: usize) -> Result<Option<(i64, Vec<u8>)>> {
        if let Some(record) = self
            .cache
            .as_ref()
            .and_then(|cache| cache.records.get(name))
        {
            if record.1.len() > limit {
                return Err(corrupt());
            }
            return Ok(Some(record.clone()));
        }
        let (family, key) = name.split_once('/').ok_or_else(corrupt)?;
        let limit = self
            .remaining
            .map_or(limit, |remaining| limit.min(remaining));
        let Some((revision, bytes)) = self.inner.raw(family, key, limit)? else {
            return Ok(None);
        };
        if revision > self.revision {
            return Err(corrupt());
        }
        if let Some(selected) = self.selected_group.filter(|_| family == "mdk-message") {
            if key.split_once('/').map(|(owner, _)| owner) == Some(selected) {
                self.inner.trace.selected_message_reads += 1;
            } else {
                self.inner.trace.unrelated_message_reads += 1;
            }
        }
        if let Some(remaining) = &mut self.remaining {
            *remaining -= bytes.len();
        }
        let record = (i64::try_from(revision).map_err(|_| corrupt())?, bytes);
        if let Some(cache) = &mut self.cache {
            let size = name.len() + record.1.len();
            if cache.records.len() < CACHE_ROWS && size <= CACHE_BYTES - cache.bytes {
                cache.bytes += size;
                cache.records.insert(name.to_owned(), record.clone());
            }
        }
        Ok(Some(record))
    }

    fn decode_bounded<T: DeserializeOwned>(
        &self, name: &str, revision: i64, bytes: &[u8], limit: usize, expected_len: Option<usize>,
    ) -> Result<T> {
        let (family, key) = name.split_once('/').ok_or_else(corrupt)?;
        let revision = u64::try_from(revision).map_err(|_| corrupt())?;
        let scope = super::super::Store::scope(family, key, revision);
        let value = if Self::compact(name) {
            self.inner.cipher.open_compact(scope, bytes, limit, expected_len)
        } else {
            self.inner.cipher.open(scope, bytes, limit)
        };
        value.map_err(|_| corrupt())
    }

    fn write<T: Serialize>(&mut self, name: &str, revision: i64, value: &T) -> Result<Pointer> {
        let (family, key) = name.split_once('/').ok_or_else(corrupt)?;
        let next = u64::try_from(revision).map_err(|_| corrupt())?;
        let point = if Self::compact(name) {
            let bytes = self.inner.cipher.seal_compact(
                super::super::Store::scope(family, key, next), value, LIMIT,
            ).map_err(display)?;
            self.inner.write_raw(family, key, next, bytes)?
        } else {
            self.inner.write(family, key, next, value, LIMIT)?
        };
        let digest = hex::decode(point.digest)
            .map_err(|_| corrupt())?
            .try_into()
            .map_err(|_| corrupt())?;
        Ok(Pointer { revision, digest })
    }

    fn remove_ledger_row(&mut self, name: &str) -> Result<()> {
        let (family, key) = name.split_once('/').ok_or_else(corrupt)?;
        self.inner
            .sql
            .exec(
                "DELETE FROM marmot_granular WHERE generation = ? AND family = ? AND name = ?",
                vec![(GENERATION as i64).into(), family.into(), key.into()],
            )
            .map_err(display)?;
        Ok(())
    }
}

const DEFERRED: &str = "retained_live_deferred";

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct DeferredRow {
    id: MessageId,
    epoch: EpochId,
    payload_len: usize,
    lifecycle: Option<DeferredPeelLifecycle>,
}

impl From<&MessageRecord> for DeferredRow {
    fn from(row: &MessageRecord) -> Self {
        Self {
            id: row.id.clone(),
            epoch: row.epoch,
            payload_len: row.payload.len(),
            lifecycle: row.deferred_peel.clone(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum DeferredPointer {
    Counted { body: super::super::Pointer, rows: usize, payload_bytes: usize },
    Previous(super::super::Pointer),
}

impl DeferredPointer {
    fn body(&self) -> &super::super::Pointer {
        match self {
            Self::Counted {body, ..} | Self::Previous(body) => body,
        }
    }

    fn verify(&self, rows: &BTreeMap<u64, DeferredRow>) -> Result<()> {
        if let Self::Counted {rows: count, payload_bytes, ..} = self {
            if rows.len() != *count || deferred_payload_bytes(rows)? != *payload_bytes {
                return Err(corrupt());
            }
        }
        Ok(())
    }
}

fn deferred_payload_bytes(rows: &BTreeMap<u64, DeferredRow>) -> Result<usize> {
    rows.values().try_fold(0usize, |total, row| total.checked_add(row.payload_len).ok_or_else(corrupt))
}

#[cfg(mdk_selected_queries)]
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DetachedGroup {
    revision: u64,
    ledger: Ledger,
    transport_after: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    identities: Option<IdIndex>,
}

#[cfg(mdk_selected_queries)]
impl DetachedGroup {
    fn valid_identity_scope(&self) -> bool {
        // A drained index has a transparent null root after cold reopen.
        // The ledger namespace still distinguishes it from the legacy index.
        if self.ledger.namespace() == 0 {
            self.identities.is_none()
        } else {
            self.ledger.len() == 0 || self.identities.is_some()
        }
    }
}


#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MessageRoot {
    last: u64,
    identities: IdIndex,
    groups: BTreeMap<String, Ledger>,
    #[cfg(mdk_selected_queries)]
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    detached: BTreeMap<String, DetachedGroup>,
    #[cfg(mdk_selected_queries)]
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    retired: BTreeMap<String, DetachedGroup>,
    #[cfg(mdk_selected_queries)]
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    restored_ids: BTreeMap<String, IdIndex>,
    deferred: BTreeMap<String, DeferredPointer>,
    processed: ProcessedTransport,
    ingress: IngressMarkers,
}

impl MessageRoot {
    #[cfg(mdk_selected_queries)]
    pub(super) fn owns_inbox_transport(&self, store: &mut super::super::Store<'_>, revision: u64, id: &MessageId) -> Result<bool> {
        let mut adapter = Store {inner:store.scoped_records(), revision, remaining:None, cache:None, selected_group:None};
        let known = self.identity(&mut adapter, id)?.is_some() || self.ingress.find(&mut adapter, id)?.is_some();
        store.trace.merge_records(adapter.inner.trace);
        Ok(known)
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn processed_transport_owner(&self, store: &mut super::super::Store<'_>, revision: u64, id: &MessageId) -> Result<Option<GroupId>> {
        let mut adapter = Store {inner:store.scoped_records(), revision, remaining:None, cache:None, selected_group:None};
        let owner = self.processed.find(&mut adapter, id)?;
        store.trace.merge_records(adapter.inner.trace);
        Ok(owner)
    }

    pub(super) fn has_buffered_replay(&self, group: &GroupId) -> bool {
        self.groups.get(&hex::encode(group.as_slice())).is_some_and(Ledger::has_buffered_replay)
    }

    pub(super) fn group_last(&self, group: &GroupId) -> u64 {
        self.groups.get(&hex::encode(group.as_slice())).map_or(0, Ledger::last)
    }

    pub(super) fn last(&self) -> u64 {
        self.last
    }

    pub(super) fn validate(&self, groups: impl Iterator<Item = GroupId>, revision: u64) -> Result<()> {
        let tags = groups
            .map(|group| hex::encode(group.as_slice()))
            .collect::<BTreeSet<_>>();
        if !self.groups.keys().all(|tag| tags.contains(tag))
            || !self
                .deferred
                .keys()
                .all(|tag| self.groups.contains_key(tag))
            || !self.processed.owners.keys().all(|tag| tags.contains(tag))
        {
            return Err(corrupt());
        }
        for (group, ledger) in &self.groups {
            ledger.validate_live(self.last, revision, group)?;
        }
        #[cfg(mdk_selected_queries)]
        {
            if self.detached.len() > 8 || self.retired.len() > 8
                || !self.restored_ids.keys().all(|tag| self.groups.contains_key(tag))
                || self.groups.iter().any(|(tag, ledger)| (ledger.namespace() != 0) != self.restored_ids.contains_key(tag))
            {
                return Err(corrupt());
            }
            for (group, detached) in &self.detached {
                if tags.contains(group) || detached.revision == 0 || detached.revision > revision
                    || !detached.valid_identity_scope()
                {
                    return Err(corrupt());
                }
                detached.ledger.validate_live(self.last, revision, group)?;
            }
            for (group, retired) in &self.retired {
                if retired.revision == 0 || retired.revision > revision
                    || retired.transport_after.is_some()
                    || !retired.valid_identity_scope()
                    || self.groups.get(group).is_some_and(|active| active.namespace() == retired.ledger.namespace())
                {
                    return Err(corrupt());
                }
                retired.ledger.validate_live(self.last, revision, group)?;
            }
        }
        Ok(())
    }

    pub(super) fn is_detached(&self, _group: &GroupId) -> bool {
        #[cfg(mdk_selected_queries)]
        return self.detached.contains_key(&hex::encode(_group.as_slice()));
        #[cfg(not(mdk_selected_queries))]
        false
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn detached_work(&self) -> impl Iterator<Item = (u64, &str)> {
        self.detached.iter().chain(&self.retired).map(|(group, work)| (work.revision, group.as_str()))
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn detach_group(&mut self, store: &mut super::super::Store<'_>, revision: u64, group: &GroupId) -> Result<()> {
        let tag = hex::encode(group.as_slice());
        let mut ledger = self.groups.remove(&tag).unwrap_or_default();
        ledger.detach();
        let identities = self.restored_ids.remove(&tag);
        let key = Self::deferred_key(&store.cipher, &tag, ledger.namespace())?;
        let transport_after = self.processed.owners.contains_key(&tag).then(String::new);
        if self.detached.len() >= 8 || self.detached.insert(tag.clone(), DetachedGroup {
            revision, ledger, transport_after, identities,
        }).is_some() {
            return Err("terminal cleanup exceeds its envelope".into());
        }
        if self.deferred.remove(&tag).is_some() {
            store.sql.exec(
                "DELETE FROM marmot_granular WHERE generation = ? AND family = ? AND name = ?",
                vec![(GENERATION as i64).into(), DEFERRED.into(), key.into()],
            ).map_err(display)?;
        }
        Ok(())
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn drain_group(&mut self, store: &mut super::super::Store<'_>, revision: u64, group: &GroupId) -> Result<()> {
        let tag = hex::encode(group.as_slice());
        let worklist = if self.retired.contains_key(&tag) { &mut self.retired } else { &mut self.detached };
        let work = worklist.get_mut(&tag).ok_or_else(corrupt)?;
        let owner = work.ledger.owner(&store.cipher, group)?;
        let mut adapter = Store {inner:store.scoped_records(), revision, remaining:Some(READ_BYTES), cache:None,
            selected_group:Some(&owner)};
        let next = i64::try_from(revision).map_err(|_| corrupt())?;
        let complete = if work.ledger.len() != 0 {
            for (ordinal, row) in work.ledger.terminal_page(&mut adapter, group)? {
                let expected = location(ordinal, &row);
                if let Some(identities) = work.identities.as_mut() {
                    identities.edit_in(&mut adapter, IndexKind::Restored(work.ledger.namespace()),
                        next, &row.id, Some(&expected), None)?;
                } else if self.identities.find(&mut adapter, &row.id)?.as_ref() == Some(&expected) {
                    self.identities.edit(&mut adapter, next, &row.id, Some(&expected), None)?;
                }
                work.ledger.edit(&mut adapter, next, group, ordinal, Some(&row.id), None)?;
            }
            false
        } else if let Some(after) = work.transport_after.take() {
            work.transport_after = self.processed.index.drain_transport_owner(&mut adapter, next, group, after)?;
            false
        } else {
            work.ledger.drain_terminal_audit(&mut adapter, group)?
        };
        work.revision = revision;
        if complete {
            worklist.remove(&tag);
        }
        store.trace.merge_records(adapter.inner.trace);
        Ok(())
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn cutovers(&self) -> impl Iterator<Item = (u64, &str)> {
        self.groups.iter().filter_map(|(group, ledger)| Some((ledger.cutover_revision()?, group.as_str())))
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn begin_cutover(&mut self, revision: i64, draft: marmot_worker_runtime::SupersessionDraft) -> Result<()> {
        let group = draft.group.as_ref().ok_or_else(corrupt)?;
        if let Some(ledger) = self.groups.get_mut(&hex::encode(group.as_slice())) {
            ledger.begin_cutover(revision, draft)?;
        }
        Ok(())
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn begin_welcome_transition(&mut self, revision: i64, draft: cgka_traits::storage::StagedWelcomeTransition) -> Result<()> {
        let ledger = self.groups.get_mut(&hex::encode(draft.group.as_slice())).ok_or_else(corrupt)?;
        ledger.begin_welcome_transition(revision, draft)
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn begin_processed_proposals(
        &mut self, revision: i64, group: GroupId, ordinals: BTreeSet<u64>, terminal_deferred: bool,
    ) -> Result<()> {
        let ledger = self.groups.get_mut(&hex::encode(group.as_slice())).ok_or_else(corrupt)?;
        ledger.begin_processed_proposals(revision, group, ordinals, terminal_deferred)
    }

    #[cfg(mdk_selected_queries)]
    fn begin_deferred_retirement(&mut self, revision: i64, group: &GroupId) -> Result<u64> {
        let tag = hex::encode(group.as_slice());
        self.groups.get_mut(&tag).ok_or_else(corrupt)?.begin_deferred_retirement(revision, group.clone())?;
        self.remove_deferred_directory(&tag)
    }

    #[cfg(mdk_selected_queries)]
    fn remove_deferred_directory(&mut self, tag: &str) -> Result<u64> {
        let namespace = self.groups.get(tag).ok_or_else(corrupt)?.namespace();
        self.deferred.remove(tag).ok_or_else(corrupt)?;
        Ok(namespace)
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn commit_deferred_retirement(&mut self, store: &mut super::super::Store<'_>, source_revision: i64,
        group: &GroupId, already_projected: bool,
    ) -> Result<()> {
        let tag = hex::encode(group.as_slice());
        let namespace = if already_projected { self.remove_deferred_directory(&tag)? }
            else { self.begin_deferred_retirement(source_revision, group)? };
        let key = Self::deferred_key(&store.cipher, &tag, namespace)?;
        let revision = u64::try_from(source_revision).map_err(|_| corrupt())?;
        Store { inner: store.scoped_records(), revision, remaining: None, cache: None, selected_group: None }
            .remove_ledger_row(&format!("{DEFERRED}/{key}"))
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn materialize_cutover(
        &mut self, store: &mut super::super::Store<'_>, revision: u64, group: &GroupId,
    ) -> Result<()> {
        let ledger = self.groups.get_mut(&hex::encode(group.as_slice())).ok_or_else(corrupt)?;
        let mut adapter = Store {
            inner: store.scoped_records(), revision, remaining: Some(READ_BYTES), cache: None,
            selected_group: None,
        };
        ledger.materialize_cutover(&mut adapter, group, i64::try_from(revision).map_err(|_| corrupt())?)?;
        store.trace.merge_records(adapter.inner.trace);
        Ok(())
    }

    pub(super) fn group_counts(&self) -> BTreeMap<String, usize> {
        self.groups
            .iter()
            .map(|(key, ledger)| (key.clone(), ledger.len()))
            .collect()
    }

    fn read(&self, db: &mut Store<'_>, progress: &mut SelectorProgress, query: MessageRead) -> Result<MessageReadResult> {
        match query {
            #[cfg(mdk_selected_queries)]
            MessageRead::ValidateWelcome(draft) => {
                let Some(ledger) = self.groups.get(&hex::encode(draft.group.as_slice())) else {
                    return Ok(MessageReadResult::ValidatedWelcome(false));
                };
                progress.validate_welcome(db, ledger, &draft, |db, rows| self.verify(db, rows))
                    .map(MessageReadResult::ValidatedWelcome)
            }
            #[cfg(mdk_selected_queries)]
            MessageRead::WithWelcomeProjection(_, _) => Err(corrupt()),
            #[cfg(mdk_selected_queries)]
            MessageRead::CanRetireDeferred(group) => {
                let available = self.groups.get(&hex::encode(group.as_slice()))
                    .is_some_and(|ledger| !ledger.projection_pending());
                Ok(MessageReadResult::DeferredRetirementAvailable(available))
            }
            #[cfg(mdk_selected_queries)]
            MessageRead::WithDeferredRetirement(_, _) => Err(corrupt()),
            #[cfg(mdk_selected_queries)]
            MessageRead::RemovedRing {group, minimum, excluded} => {
                let Some(ledger) = self.groups.get(&hex::encode(group.as_slice())) else {
                    return Ok(MessageReadResult::Records(Vec::new()));
                };
                let rows = progress.removed_ring_eviction(db, ledger, &group, minimum, &excluded)?
                    .into_iter().collect::<Vec<_>>();
                self.verify(db, &rows)?;
                Ok(MessageReadResult::Records(rows))
            }
            #[cfg(mdk_selected_queries)]
            MessageRead::RefusedRepair(group, window) => {
                let ledger = self.groups.get(&hex::encode(group.as_slice())).ok_or_else(corrupt)?;
                let page = ledger.repair_page(db, &group, window)?;
                self.verify(db, &page.records)?;
                Ok(MessageReadResult::RefusedRepair(page))
            }
            #[cfg(mdk_selected_queries)]
            MessageRead::Replay(group, window) => {
                let page = match self.groups.get(&hex::encode(group.as_slice())) {
                    Some(ledger) => ledger.buffered_page(db, &group, window)?,
                    None => cgka_traits::storage::BufferedReplayPage {
                        records: Vec::new(), more: false, examined_through: window.through,
                    },
                };
                self.verify(db, &page.records)?;
                Ok(MessageReadResult::Replay(page))
            }
            MessageRead::ProcessedTransport(id) => self.processed.find(db, &id)
                .map(MessageReadResult::ProcessedTransport),
            MessageRead::Ingress(id) => self.ingress.find(db, &id).map(|ordinal| {
                MessageReadResult::Ingress { last: self.ingress.last, ordinal }
            }),
            #[cfg(mdk_selected_queries)]
            MessageRead::DeferredUsage(group) => {
                let tag = hex::encode(group.as_slice());
                match self.deferred.get(&tag) {
                    None => Ok(MessageReadResult::DeferredUsage(0, 0)),
                    Some(DeferredPointer::Counted {rows, payload_bytes, ..}) =>
                        Ok(MessageReadResult::DeferredUsage(*rows, *payload_bytes)),
                    Some(DeferredPointer::Previous(_)) => {
                        let rows = self.read_deferred(db, &tag)?;
                        Ok(MessageReadResult::DeferredUsage(rows.len(), deferred_payload_bytes(&rows)?))
                    }
                }
            }
            MessageRead::Deferred(group) => {
                let rows = self.read_deferred(db, &hex::encode(group.as_slice()))?;
                Ok(MessageReadResult::Deferred(
                    rows.into_iter()
                        .map(|(ordinal, row)| {
                            (
                                ordinal,
                                DeferredMessageMetadata {
                                    group_id: group.clone(),
                                    id: row.id,
                                    epoch: row.epoch,
                                    payload_len: row.payload_len,
                                    deferred_peel: row.lifecycle,
                                },
                            )
                        })
                        .collect(),
                ))
            }
            #[cfg(mdk_selected_queries)]
            MessageRead::FullImage(group) => {
                let Some(ledger) = self.groups.get(&hex::encode(group.as_slice())) else {
                    return Ok(MessageReadResult::Records(Vec::new()));
                };
                let rows = ledger.image_messages(db, &group)?;
                self.verify(db, &rows)?;
                Ok(MessageReadResult::Records(rows))
            }
            MessageRead::Point(id) => Ok(MessageReadResult::Records(self.point(db, &id)?.into_iter().collect())),
            #[cfg(mdk_selected_queries)]
            MessageRead::ConvergenceSeed {query, excluded, classify} => {
                let Some(ledger) = self.groups.get(&hex::encode(query.group.as_slice())) else {
                    return Ok(MessageReadResult::ConvergenceSeed(Vec::new()));
                };
                progress.convergence_seed(db, ledger, &query, &excluded, classify,
                    |db, rows| self.verify(db, rows)).map(MessageReadResult::ConvergenceSeed)
            }
            MessageRead::Select {query, excluded} => {
                let Some(ledger) = self.groups.get(&hex::encode(query.group.as_slice())) else {
                    return Ok(MessageReadResult::Records(Vec::new()));
                };
                let records = progress.select(db, ledger, &query, &excluded, false)?;
                self.verify(db, &records)?;
                Ok(MessageReadResult::Records(records))
            }
            MessageRead::Exists { query, excluded } => {
                let Some(ledger) = self.groups.get(&hex::encode(query.group.as_slice())) else {
                    return Ok(MessageReadResult::Records(Vec::new()));
                };
                let records = progress.select(db, ledger, &query, &excluded, true)?;
                self.verify(db, &records)?;
                Ok(MessageReadResult::Records(records))
            }
        }
    }

    fn identity(&self, db: &mut Store<'_>, id: &MessageId) -> Result<Option<Location>> {
        let legacy = self.identities.find(db, id)?.filter(|at| !self.is_detached(&at.group));
        #[cfg(mdk_selected_queries)]
        {
            let mut found = legacy.filter(|at| !self.restored_ids.contains_key(&hex::encode(at.group.as_slice())));
            for (tag, index) in &self.restored_ids {
                let namespace = self.groups.get(tag).ok_or_else(corrupt)?.namespace();
                if let Some(at) = index.find_in(db, IndexKind::Restored(namespace), id)? {
                    if hex::encode(at.group.as_slice()) != *tag || found.replace(at).is_some() {
                        return Err(corrupt());
                    }
                }
            }
            Ok(found)
        }
        #[cfg(not(mdk_selected_queries))]
        Ok(legacy)
    }

    fn point(&self, db: &mut Store<'_>, id: &MessageId) -> Result<Option<marmot_worker_runtime::OrderedMessage>> {
        let Some(at) = self.identity(db, id)? else { return Ok(None) };
        let ledger = self.groups.get(&hex::encode(at.group.as_slice())).ok_or_else(corrupt)?;
        let row = ledger.point(db, &at.group, at.ordinal)?.ok_or_else(corrupt)?;
        if &row.id != id {
            return Err(corrupt());
        }
        Ok(Some((at.ordinal, row)))
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn raw_transport_owner(&self, store: &mut super::super::Store<'_>, revision: u64,
        message: &cgka_traits::TransportMessage,
    ) -> Result<Option<GroupId>> {
        use cgka_traits::message::StoredMessagePayload;
        let mut adapter = Store {inner:store.scoped_records(), revision, remaining:Some(READ_BYTES), cache:None, selected_group:None};
        let owned = self.point(&mut adapter, &message.id)?.and_then(|(_, row)| {
            StoredMessagePayload::decode(&row.payload).ok()
                .is_some_and(|payload| payload.as_raw_transport() == Some(message))
                .then_some(row.group_id)
        });
        store.trace.merge_records(adapter.inner.trace);
        Ok(owned)
    }

    fn verify(
        &self,
        db: &mut Store<'_>,
        records: &[marmot_worker_runtime::OrderedMessage],
    ) -> Result<()> {
        for (ordinal, row) in records {
            #[cfg(mdk_selected_queries)]
            let known = {
                let tag = hex::encode(row.group_id.as_slice());
                if let Some(index) = self.restored_ids.get(&tag) {
                    let namespace = self.groups.get(&tag).ok_or_else(corrupt)?.namespace();
                    index.find_in(db, IndexKind::Restored(namespace), &row.id)?
                } else {
                    self.identities.find(db, &row.id)?
                }
            };
            #[cfg(not(mdk_selected_queries))]
            let known = self.identities.find(db, &row.id)?;
            if known != Some(location(*ordinal, row)) {
                return Err(corrupt());
            }
        }
        Ok(())
    }

    fn read_deferred(&self, db: &mut Store<'_>, tag: &str) -> Result<BTreeMap<u64, DeferredRow>> {
        let Some(pointer) = self.deferred.get(tag) else { return Ok(BTreeMap::new()) };
        let namespace = self.groups.get(tag).map_or(0, Ledger::namespace);
        Self::deferred_rows(db, tag, namespace, pointer)
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn has_deferred(&self, tag: &str) -> bool {
        // Both pointer formats remove the authenticated entry when its last
        // deferred row leaves the ledger.
        self.deferred.contains_key(tag)
    }

    fn deferred_key(cipher: &RecordCipher, tag: &str, namespace: u64) -> Result<String> {
        let label = if namespace == 0 { format!("live-deferred/{tag}") }
            else { format!("live-deferred/{tag}/{namespace}") };
        cipher.operation_key(&label).map_err(|_| corrupt())
    }

    fn deferred_rows(db: &mut Store<'_>, tag: &str, namespace: u64, pointer: &DeferredPointer) -> Result<BTreeMap<u64, DeferredRow>> {
        let name = format!("{DEFERRED}/{}", Self::deferred_key(&db.inner.cipher, tag, namespace)?);
        let (revision, bytes) = db.raw(&name)?.ok_or_else(corrupt)?;
        if !pointer.body().matches(u64::try_from(revision).map_err(|_| corrupt())?, &bytes) {
            return Err(corrupt());
        }
        let rows = db.decode_bounded(&name, revision, &bytes, LIMIT, None)?;
        pointer.verify(&rows)?;
        Ok(rows)
    }

    pub(super) fn commit(
        &mut self,
        store: &mut super::super::Store<'_>,
        revision: u64,
        last: u64,
        changes: &[MessageMutation],
        selected_group: Option<&str>,
    ) -> Result<()> {
        if last < self.last {
            return Err(corrupt());
        }
        let mut adapter = Store {
            inner: store.scoped_records(),
            revision,
            remaining: None,
            cache: None,
            selected_group,
        };
        let next = i64::try_from(revision).map_err(|_| corrupt())?;
        let mut deferred = BTreeMap::new();
        for change in changes {
            let from = change.previous.as_ref();
            let to = change.current.as_ref();
            let Some((_, row)) = from.or(to) else {
                continue;
            };
            if to.is_some_and(|(_, replacement)| {
                replacement.id != row.id || replacement.group_id != row.group_id
            }) {
                return Err(corrupt());
            }
            let tag = hex::encode(row.group_id.as_slice());
            #[cfg(mdk_selected_queries)]
            if from.is_none() && !self.restored_ids.is_empty() && self.identity(&mut adapter, &row.id)?.is_some() {
                return Err("message identity already belongs to an active group".into());
            }
            let old_deferred = from.filter(|(_, row)| row.state == MessageState::PeelDeferred);
            let new_deferred = to.filter(|(_, row)| row.state == MessageState::PeelDeferred);
            if old_deferred.is_some() || new_deferred.is_some() {
                let rows = match deferred.entry(tag.clone()) {
                    std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        entry.insert(self.read_deferred(&mut adapter, &tag)?)
                    }
                };
                if let Some((ordinal, old)) = old_deferred {
                    if rows.remove(ordinal).as_ref() != Some(&DeferredRow::from(old)) {
                        return Err(corrupt());
                    }
                }
                if let Some((ordinal, new)) = new_deferred {
                    if rows.insert(*ordinal, DeferredRow::from(new)).is_some() {
                        return Err(corrupt());
                    }
                }
            }
            let ledger = self.groups.entry(tag.clone()).or_default();
            if let Some((ordinal, old)) = from {
                if to.is_none_or(|(new_ordinal, _)| new_ordinal != ordinal) {
                    ledger.edit(
                        &mut adapter,
                        next,
                        &row.group_id,
                        *ordinal,
                        Some(&old.id),
                        None,
                    )?;
                }
            }
            if let Some((ordinal, replacement)) = to {
                let prior = from
                    .filter(|(before, _)| before == ordinal)
                    .map(|(_, row)| &row.id);
                ledger.edit(
                    &mut adapter,
                    next,
                    &row.group_id,
                    *ordinal,
                    prior,
                    Some(replacement),
                )?;
                if *ordinal > ledger.last() {
                    ledger.advance_to(*ordinal)?;
                }
            }
            let old = from.map(|(ordinal, row)| location(*ordinal, row));
            let new = to.map(|(ordinal, row)| location(*ordinal, row));
            #[cfg(mdk_selected_queries)]
            if let Some(index) = self.restored_ids.get_mut(&tag) {
                if old != new {
                    index.edit_in(&mut adapter, IndexKind::Restored(ledger.namespace()), next,
                        &row.id, old.as_ref(), new)?;
                }
                continue;
            }
            #[cfg(mdk_selected_queries)]
            let old = if old.is_none() && (!self.detached.is_empty() || !self.restored_ids.is_empty()) {
                self.identities.find(&mut adapter, &row.id)?.filter(|at| {
                    self.is_detached(&at.group) || self.restored_ids.contains_key(&hex::encode(at.group.as_slice()))
                })
            } else {
                old
            };
            if old != new {
                self.identities
                    .edit(&mut adapter, next, &row.id, old.as_ref(), new)?;
            }
        }
        for (tag, rows) in deferred {
            let namespace = self.groups.get(&tag).map_or(0, Ledger::namespace);
            let key = Self::deferred_key(&adapter.inner.cipher, &tag, namespace)?;
            if rows.is_empty() {
                self.deferred.remove(&tag);
                adapter.remove_ledger_row(&format!("{DEFERRED}/{key}"))?;
            } else {
                let pointer = adapter
                    .inner
                    .write(DEFERRED, &key, revision, &rows, LIMIT)?;
                let projection = if cfg!(mdk_selected_queries) {
                    DeferredPointer::Counted {body: pointer, rows: rows.len(), payload_bytes: deferred_payload_bytes(&rows)?}
                } else {
                    DeferredPointer::Previous(pointer)
                };
                self.deferred.insert(tag, projection);
            }
        }
        #[cfg(mdk_selected_queries)]
        self.groups.retain(|tag, ledger| ledger.len() != 0 || self.restored_ids.contains_key(tag));
        #[cfg(not(mdk_selected_queries))]
        self.groups.retain(|_, ledger| ledger.len() != 0);
        self.last = last;
        store.trace.merge_records(adapter.inner.trace);
        Ok(())
    }

    pub(super) fn commit_ingress(
        &mut self,
        store: &mut super::super::Store<'_>,
        revision: u64,
        ids: &[MessageId],
    ) -> Result<bool> {
        if ids.is_empty() {
            return Ok(false);
        }
        let mut adapter = Store {
            inner: store.scoped_records(), revision, remaining: None,
            cache: None, selected_group: None,
        };
        let changed = self.ingress.append(&mut adapter, revision, ids)?;
        store.trace.merge_records(adapter.inner.trace);
        Ok(changed)
    }

    pub(super) fn commit_processed(
        &mut self,
        store: &mut super::super::Store<'_>,
        revision: u64,
        writes: &[(MessageId, GroupId)],
        wiped: &std::collections::HashSet<GroupId>,
    ) -> Result<bool> {
        let mut changed = false;
        for group in wiped {
            changed |= self.processed.owners.remove(&hex::encode(group.as_slice())).is_some();
        }
        if writes.is_empty() {
            return Ok(changed);
        }
        let next = i64::try_from(revision).map_err(|_| corrupt())?;
        let mut adapter = Store {
            inner: store.scoped_records(), revision, remaining: None,
            cache: None, selected_group: None,
        };
        for (id, group) in writes {
            self.processed.insert(&mut adapter, next, id, group)?;
        }
        store.trace.merge_records(adapter.inner.trace);
        Ok(true)
    }

    pub(super) fn import(
        &mut self,
        store: &mut super::super::Store<'_>,
        revision: u64,
        rows: Vec<MessageRecord>,
    ) -> Result<()> {
        let last = self.last.checked_add(rows.len() as u64).ok_or_else(corrupt)?;
        let changes = rows
            .into_iter()
            .zip(self.last.checked_add(1).ok_or_else(corrupt)?..)
            .map(|(row, ordinal)| MessageMutation {
                previous: None,
                current: Some((ordinal, row)),
            })
            .collect::<Vec<_>>();
        self.commit(store, revision, last, &changes, None)
    }

    #[cfg(all(mdk_selected_queries, marmot_compatible_reader))]
    pub(super) fn import_body_bytes(cipher: &RecordCipher, revision: u64, messages: &[MessageRecord]) -> Result<u64> {
        // Use the live encoding for the preflight without writing a body.
        messages.iter().try_fold(0_u64, |total, message| {
            let scope = super::super::Store::scope("mdk-message", "storage-import-preflight", revision);
            cipher.seal_compact(scope, message, LIMIT)
                .map(|body| total + body.len() as u64)
                .map_err(|error| error.to_string())
        })
    }

    #[cfg(all(mdk_selected_queries, marmot_compatible_reader))]
    pub(super) fn verify_import_page(
        &self, store: &mut super::super::Store<'_>, revision: u64, offset: usize, messages: &[MessageRecord],
        processed: &[(MessageId, GroupId)],
    ) -> Result<()> {
        let mut adapter = Store { inner: store.scoped_records(), revision, remaining: Some(READ_BYTES), cache: None, selected_group: None };
        let mut deferred = BTreeMap::new();
        for (index, expected) in messages.iter().enumerate() {
            let (ordinal, row) = self.point(&mut adapter, &expected.id)?.ok_or_else(corrupt)?;
            if ordinal != (offset + index + 1) as u64 || &row != expected { return Err(corrupt()); }
            if row.state == MessageState::PeelDeferred {
                let tag = hex::encode(row.group_id.as_slice());
                let rows = match deferred.entry(tag.clone()) {
                    std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::btree_map::Entry::Vacant(entry) => entry.insert(self.read_deferred(&mut adapter, &tag)?),
                };
                if rows.get(&ordinal) != Some(&DeferredRow::from(&row)) { return Err(corrupt()); }
            }
        }
        for (id, group) in processed {
            if self.processed.find(&mut adapter, id)?.as_ref() != Some(group) { return Err(corrupt()); }
        }
        store.trace.merge_records(adapter.inner.trace);
        Ok(())
    }
}

/// Point evidence for an outer transport id is independent of the canonical
/// MLS message id. The location carries the owner's live incarnation, using
/// the first authority revision for that incarnation instead of an ordinal.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProcessedTransport {
    index: IdIndex,
    owners: BTreeMap<String, u64>,
}

impl ProcessedTransport {
    fn current(&self, location: &Location) -> bool {
        self.owners.get(&hex::encode(location.group.as_slice())) == Some(&location.ordinal)
    }

    fn find(&self, db: &mut Store<'_>, id: &MessageId) -> Result<Option<GroupId>> {
        Ok(self.index.find_in(db, IndexKind::ProcessedTransport, id)?
            .filter(|location| self.current(location))
            .map(|location| location.group))
    }

    fn insert(&mut self, db: &mut Store<'_>, revision: i64, id: &MessageId, group: &GroupId) -> Result<()> {
        let previous = self.index.find_in(db, IndexKind::ProcessedTransport, id)?;
        if let Some(prior) = previous.as_ref().filter(|location| self.current(location)) {
            return if prior.group == *group { Ok(()) } else { Err(corrupt()) };
        }
        let incarnation = u64::try_from(revision).map_err(|_| corrupt())?;
        let ordinal = *self.owners.entry(hex::encode(group.as_slice())).or_insert(incarnation);
        self.index.edit_in(
            db, IndexKind::ProcessedTransport, revision, id, previous.as_ref(),
            Some(Location { group: group.clone(), ordinal }),
        )
    }
}

const INGRESS_QUEUE: &str = "retained_live_ingress_queue";

/// The exact lookup does not open the legacy bounded FIFO. The queue is
/// needed only when recording a new marker and retains the pinned eviction
/// order. The empty group identifies an account-level marker.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct IngressMarkers {
    index: IdIndex,
    last: u64,
    queue: Option<super::super::Pointer>,
}

impl IngressMarkers {
    fn find(&self, db: &mut Store<'_>, id: &MessageId) -> Result<Option<u64>> {
        let Some(at) = self.index.find_in(db, IndexKind::Ingress, id)? else { return Ok(None) };
        let floor = self.last.saturating_sub(MAX_INGRESS_MARKERS as u64);
        if at.ordinal <= floor || at.ordinal > self.last || !at.group.as_slice().is_empty() {
            return Err(corrupt());
        }
        Ok(Some(at.ordinal))
    }

    fn append(&mut self, db: &mut Store<'_>, revision: u64, ids: &[MessageId]) -> Result<bool> {
        let mut queue: VecDeque<String> = match &self.queue {
            Some(pointer) if pointer.revision <= revision => db.inner.read(INGRESS_QUEUE, ACCOUNT, pointer, LIMIT)?,
            None if self.last == 0 => VecDeque::new(),
            _ => return Err(corrupt()),
        };
        if queue.len() as u64 != self.last.min(MAX_INGRESS_MARKERS as u64) {
            return Err(corrupt());
        }
        let original = self.last;
        let next = i64::try_from(revision).map_err(|_| corrupt())?;
        let location = |ordinal| Location { group: GroupId::new(Vec::new()), ordinal };
        for id in ids {
            if self.find(db, id)?.is_some() {
                continue;
            }
            self.last = self.last.checked_add(1).ok_or_else(corrupt)?;
            if queue.len() == MAX_INGRESS_MARKERS {
                let evicted = queue.pop_front().ok_or_else(corrupt)?;
                let evicted = MessageId::new(hex::decode(evicted).map_err(|_| corrupt())?);
                let expected = location(self.last - MAX_INGRESS_MARKERS as u64);
                self.index.edit_in(db, IndexKind::Ingress, next, &evicted, Some(&expected), None)?;
            }
            self.index.edit_in(db, IndexKind::Ingress, next, id, None, Some(location(self.last)))?;
            queue.push_back(hex::encode(id.as_slice()));
        }
        if self.last != original {
            self.queue = Some(db.inner.write(INGRESS_QUEUE, ACCOUNT, revision, &queue, LIMIT)?);
        }
        Ok(self.last != original)
    }
}

fn location(ordinal: u64, row: &MessageRecord) -> Location {
    Location {
        group: row.group_id.clone(),
        ordinal,
    }
}

#[derive(Clone)]
pub(super) struct Reader(Rc<RefCell<ReadScope>>);

struct ReadScope {
    sql: AccountSql,
    cipher: RecordCipher,
    writer: String,
    revision: i64,
    account: String,
    root: MessageRoot,
    trace: Trace,
    remaining: usize,
    cache: ReadCache,
    selected_group: String,
    #[cfg(mdk_selected_queries)]
    group: GroupId,
    progress: SelectorProgress,
}

impl Reader {
    pub(super) fn new(
        scope: &ScopedAccount<'_>,
        root: MessageRoot,
        group: &GroupId,
    ) -> Result<Self> {
        let selected_group = root.groups.get(&hex::encode(group.as_slice())).map_or_else(
            || ledger::group_owner(&scope.store.cipher, group),
            |ledger| ledger.owner(&scope.store.cipher, group),
        )?;
        Ok(Self(Rc::new(RefCell::new(ReadScope {
            sql: scope.store.sql.clone(),
            cipher: scope.store.cipher.clone(),
            writer: scope.row.writer.clone(),
            revision: scope.row.revision,
            account: scope.row.account_hex.clone(),
            root,
            trace: Trace::default(),
            remaining: READ_BYTES,
            cache: ReadCache::default(),
            selected_group,
            #[cfg(mdk_selected_queries)]
            group: group.clone(),
            progress: SelectorProgress::default(),
        }))))
    }

    pub(super) async fn run<T>(
        &self,
        session: &Session,
        operation: impl Future<Output = Result<T>>,
    ) -> Result<T> {
        self.enter(session, operation).await?
    }

    pub(super) async fn enter<T>(&self, session: &Session, operation: impl Future<Output = T>) -> Result<T> {
        let reader = self.0.clone();
        marmot_worker_runtime::with_message_reader(
            session.storage(),
            move |query, draft| {
                reader
                    .try_borrow_mut()
                    .map_err(|_| StorageError::Backend("recursive live message read".into()))?
                    .read(query, draft)
                    .map_err(StorageError::Backend)
            },
            operation,
        )
        .await
        .map_err(display)
    }

    pub(super) fn resume_selectors(&self, token: Option<&str>) -> Result<()> {
        if let Some(token) = token {
            let mut reader = self.0.borrow_mut();
            reader.progress = SelectorProgress::open(&reader.cipher, GENERATION, token)?;
        }
        Ok(())
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn resume_recovery_selectors(&self, token: &str, seed: Option<ConvergenceSeed>) -> Result<()> {
        self.resume_selectors(Some(token))?;
        let mut reader = self.0.borrow_mut();
        reader.progress.convergence_seed = seed;
        reader.progress.recheck_changed_source();
        Ok(())
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn take_convergence_seed(&self) -> Option<ConvergenceSeed> {
        self.0.borrow_mut().progress.convergence_seed.take()
    }

    pub(super) fn pending_selectors(&self) -> Result<Option<Value>> {
        let reader = self.0.borrow();
        let mut pending = reader.progress.pending(&reader.cipher, GENERATION)?;
        if let Some(progress) = &mut pending {
            progress["selectorTrace"] = serde_json::to_value(&reader.trace).map_err(display)?;
        }
        Ok(pending)
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn revision(&self) -> i64 {
        self.0.borrow().revision
    }

    pub(super) fn selected_group(&self) -> String {
        self.0.borrow().selected_group.clone()
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn group_id(&self) -> GroupId {
        self.0.borrow().group.clone()
    }

    pub(super) fn collect(&self, trace: &mut Trace) {
        trace.merge_records(std::mem::take(&mut self.0.borrow_mut().trace));
    }
}

impl ReadScope {
    fn read(&mut self, query: MessageRead, draft: Option<marmot_worker_runtime::SupersessionDraft>) -> Result<MessageReadResult> {
        #[cfg(mdk_selected_queries)]
        let (query, welcome, retirement) = match query {
            MessageRead::WithWelcomeProjection(query, welcome) => (*query, Some(welcome), None),
            MessageRead::WithDeferredRetirement(query, group) => (*query, None, Some(group)),
            query => (query, None, None),
        };
        #[cfg(mdk_selected_queries)]
        let view = if let Some(draft) = draft {
            if draft.group.as_ref() != Some(&self.group) {
                return Err("replacement draft outside the selected message scope".into());
            }
            let mut view = self.root.clone();
            view.begin_cutover(self.revision, draft)?;
            Some(view)
        } else if let Some(welcome) = welcome {
            if welcome.group != self.group {
                return Err("staged Welcome outside the selected message scope".into());
            }
            let mut view = self.root.clone();
            view.begin_welcome_transition(self.revision, welcome)?;
            Some(view)
        } else if let Some(group) = retirement {
            if group != self.group {
                return Err("terminal retirement outside the selected message scope".into());
            }
            let mut view = self.root.clone();
            view.begin_deferred_retirement(self.revision, &group)?;
            Some(view)
        } else {
            None
        };
        #[cfg(mdk_selected_queries)]
        if matches!(&query, MessageRead::ValidateWelcome(transition) if transition.group != self.group)
            || matches!(&query, MessageRead::CanRetireDeferred(group) if group != &self.group)
        {
            return Err("message transition outside the selected message scope".into());
        }
        #[cfg(not(mdk_selected_queries))]
        let view: Option<MessageRoot> = if draft.is_some() {
            return Err("live replacement cutover is not enabled".into());
        } else {
            None
        };
        if self.sql.exec("SELECT 1 FROM marmot_account WHERE id=? AND revision=? AND writer=? AND account_hex=?",
            vec![ACCOUNT.into(), self.revision.into(), self.writer.as_str().into(), self.account.as_str().into()],
        ).map_err(display)?.raw().next().transpose().map_err(display)?.is_none() {
            return Err("message authority changed during execution".into());
        }
        let mut adapter = Store {
            inner: super::super::Store {
                sql: &self.sql,
                cipher: self.cipher.clone(),
                trace: Trace::default(),
                attempt_owner: None,
                indexed_outcomes: true,
                segmented_welcomes: false,
            },
            revision: self.revision.try_into().map_err(|_| corrupt())?,
            remaining: Some(self.remaining),
            cache: Some(&mut self.cache),
            selected_group: Some(&self.selected_group),
        };
        let rows = view.as_ref().unwrap_or(&self.root).read(&mut adapter, &mut self.progress, query);
        self.remaining = adapter.remaining.expect("bound message read allowance");
        self.trace.merge_records(adapter.inner.trace);
        rows
    }
}
