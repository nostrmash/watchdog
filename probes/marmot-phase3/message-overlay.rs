//! Owned MDK message state for one revision-fenced operation.
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    future::{poll_fn, Future},
    rc::Rc,
};

use super::MemoryMdkStorage;
use cgka_traits::message::{MessageRecord, MessageState, StoredMessagePayload};
use cgka_traits::storage::{
    MessageStorage, OpenMlsContentFilter, StorageError, StorageProvider, StorageResult,
};
use cgka_traits::{EpochId, GroupId, MessageId};
use openmls::prelude::tls_codec::Deserialize as _;
use openmls::prelude::{ContentType, MlsMessageBodyIn, MlsMessageIn, ProtocolMessage};

pub type OrderedMessage = (u64, MessageRecord);

#[derive(Clone, Debug)]
pub enum MessageRead {
    Point(MessageId),
    Select(MessageQuery),
    Exists {
        query: MessageQuery,
        excluded: BTreeSet<u64>,
    },
}

#[derive(Clone, Debug)]
pub struct MessageQuery {
    pub group: GroupId,
    pub states: Vec<MessageState>,
    pub after_epoch: EpochId,
    pub through_epoch: Option<EpochId>,
    pub content: Option<OpenMlsContentFilter>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub enum MessageContent {
    Unclassified,
    Other,
    Application,
    Proposal,
    Commit,
}

// Match the pinned native parser. Unclassifiable records are always offered
// to the canonical engine rather than inferred from the storage epoch.
pub fn message_content(row: &MessageRecord) -> (MessageContent, u64) {
    use MessageContent::*;
    let Ok(payload) = StoredMessagePayload::decode(&row.payload) else {
        return (Unclassified, 0);
    };
    let Some(wire) = payload.as_openmls_wire() else {
        return (Other, 0);
    };
    let Ok(message) = MlsMessageIn::tls_deserialize_exact(&wire.payload) else {
        return (Unclassified, 0);
    };
    let protocol: ProtocolMessage = match message.extract() {
        MlsMessageBodyIn::PrivateMessage(private) => private.into(),
        MlsMessageBodyIn::PublicMessage(public) => public.into(),
        _ => return (Unclassified, 0),
    };
    let epoch = protocol.epoch().as_u64();
    if i64::try_from(epoch).is_err() {
        return (Unclassified, 0);
    }
    (
        match protocol.content_type() {
            ContentType::Application => Application,
            ContentType::Proposal => Proposal,
            ContentType::Commit => Commit,
        },
        epoch,
    )
}

impl MessageQuery {
    pub fn could_match(
        &self,
        state: MessageState,
        through_record_epoch: u64,
        from_record_epoch: u64,
        content: MessageContent,
        from_wire_epoch: u64,
        through_wire_epoch: u64,
    ) -> bool {
        if through_record_epoch < self.after_epoch.0
            || self
                .through_epoch
                .is_some_and(|epoch| from_record_epoch > epoch.0)
            || (!self.states.is_empty() && !self.states.contains(&state))
        {
            return false;
        }
        use MessageContent::*;
        use OpenMlsContentFilter::*;
        match self.content {
            None => true,
            Some(_) if content == Unclassified => true,
            Some(WithoutProcessedApplications) => {
                content != Other && (content != Application || state != MessageState::Processed)
            }
            Some(WithoutProcessedApplicationsThrough(epoch)) => {
                content != Other
                    && (content != Application
                        || state != MessageState::Processed
                        || through_wire_epoch > epoch.0)
            }
            Some(Commits) => content == Commit,
            Some(ApplicationsAt(epoch)) => {
                content == Application && (from_wire_epoch..=through_wire_epoch).contains(&epoch.0)
            }
            Some(CommitsAndProposalsBetween { from, through }) => {
                matches!(content, Commit | Proposal)
                    && through_wire_epoch >= from.0
                    && from_wire_epoch <= through.0
            }
        }
    }

    pub fn matches(&self, row: &MessageRecord) -> bool {
        let (content, epoch) = message_content(row);
        row.group_id == self.group
            && self.could_match(row.state, row.epoch.0, row.epoch.0, content, epoch, epoch)
    }
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct SupersessionDraft {
    pub welcome: MessageId,
    pub before_epoch: u64,
    pub discard_fork: bool,
}

type ReadMessages =
    dyn Fn(MessageRead, Option<SupersessionDraft>) -> StorageResult<Vec<OrderedMessage>>;

thread_local! {
    static READER: RefCell<Option<(usize, Rc<ReadMessages>)>> = const { RefCell::new(None) };
}

/// Install the host's read callback for a single poll. The callback never
/// enters provider state and is cleared before another request can run.
pub async fn with_message_reader<T>(
    storage: &MemoryMdkStorage,
    reader: impl Fn(MessageRead, Option<SupersessionDraft>) -> StorageResult<Vec<OrderedMessage>>
        + 'static,
    future: impl Future<Output = T>,
) -> StorageResult<T> {
    struct ClearReadScope;
    impl Drop for ClearReadScope {
        fn drop(&mut self) {
            READER.with(|slot| {
                slot.borrow_mut().take();
            });
        }
    }

    let owner = storage.message_read_owner();
    let reader = Rc::new(reader);
    let mut future = std::pin::pin!(future);
    poll_fn(|context| {
        let entered = READER.with(|slot| {
            let Ok(mut slot) = slot.try_borrow_mut() else {
                return false;
            };
            if slot.is_some() {
                return false;
            }
            *slot = Some((owner, reader.clone()));
            true
        });
        if !entered {
            return std::task::Poll::Ready(
                storage.refuse_message_operation("overlapping message read scopes"),
            );
        }
        let _scope = ClearReadScope;
        future.as_mut().poll(context).map(Ok)
    })
    .await
}

#[derive(Clone)]
pub struct MessageMutation {
    pub previous: Option<OrderedMessage>,
    pub current: Option<OrderedMessage>,
}

#[derive(Clone)]
pub(super) struct MessageOverlay {
    group: GroupId,
    pub(super) last: u64,
    points: BTreeMap<Vec<u8>, Option<OrderedMessage>>,
    pub(super) changes: BTreeMap<Vec<u8>, MessageMutation>,
    released: Vec<MessageRecord>,
    has_cutover: bool,
    cutover: Option<SupersessionDraft>,
}

impl MemoryMdkStorage {
    fn message_read_owner(&self) -> usize {
        std::sync::Arc::as_ptr(&self.shared) as usize
    }

    pub fn take_probe_import_messages(&self) -> StorageResult<Vec<MessageRecord>> {
        self.mutate(|state| {
            if state.message_overlay.is_some() {
                return Err(StorageError::Backend(
                    "cannot import from an existing granular ledger".into(),
                ));
            }
            Ok(std::mem::take(&mut state.messages))
        })
    }

    pub fn bind_message_ledger(
        &self,
        group: GroupId,
        last: u64,
        has_cutover: bool,
    ) -> StorageResult<()> {
        self.mutate(|state| {
            if state.message_overlay.is_some() || !state.messages.is_empty() {
                return Err(StorageError::Backend(
                    "message ledger conflicts with live compatibility records".into(),
                ));
            }
            state.message_overlay = Some(MessageOverlay {
                group,
                last,
                points: BTreeMap::new(),
                changes: BTreeMap::new(),
                released: Vec::new(),
                has_cutover,
                cutover: None,
            });
            Ok(())
        })
    }

    pub fn probe_stage_supersession(
        &self,
        group: &GroupId,
        welcome: &MessageId,
        before_epoch: u64,
        discard_fork: bool,
    ) -> StorageResult<bool> {
        let staged = self.mutate(|state| {
            let Some(overlay) = state.message_overlay.as_mut() else {
                return Ok(false);
            };
            if &overlay.group != group
                || overlay.has_cutover
                || overlay.cutover.is_some()
                || !overlay.changes.is_empty()
                || state.probe_read_depth > 0
                || discard_fork != (before_epoch == u64::MAX)
            {
                return Err(StorageError::Backend(
                    "invalid replacement cutover scope or ordering".into(),
                ));
            }
            // Every previously cached point belongs to the old effective view.
            overlay.points.clear();
            overlay.cutover = Some(SupersessionDraft {
                welcome: welcome.clone(),
                before_epoch,
                discard_fork,
            });
            Ok(true)
        });
        if staged.is_err() {
            self.shared.probe_trace.refuse()?;
        }
        staged
    }

    pub fn probe_supersession_draft(&self) -> StorageResult<Option<SupersessionDraft>> {
        Ok(self
            .lock()?
            .state
            .message_overlay
            .as_ref()
            .and_then(|overlay| overlay.cutover.clone()))
    }

    pub fn message_mutations(&self) -> StorageResult<(u64, Vec<MessageMutation>)> {
        self.require_probe_coverage()?;
        let bag = self.lock()?;
        let overlay = bag
            .state
            .message_overlay
            .as_ref()
            .ok_or_else(|| StorageError::Backend("message ledger was not bound".into()))?;
        Ok((overlay.last, overlay.changes.values().cloned().collect()))
    }

    pub fn message_releases(&self) -> StorageResult<Vec<MessageRecord>> {
        self.require_probe_coverage()?;
        let bag = self.lock()?;
        let overlay = bag
            .state
            .message_overlay
            .as_ref()
            .ok_or_else(|| StorageError::Backend("message ledger was not bound".into()))?;
        Ok(overlay
            .released
            .iter()
            .filter(|row| {
                overlay
                    .changes
                    .get(row.id.as_slice())
                    .is_some_and(|change| change.current.is_none())
            })
            .cloned()
            .collect())
    }

    pub(super) fn scoped_message_release(&self, row: &MessageRecord) -> StorageResult<()> {
        if self
            .scoped_message_point(&row.id)?
            .as_ref()
            .is_none_or(|(_, stored)| stored != row)
        {
            return self
                .refuse_message_operation("release does not match the retained message record");
        }
        self.scoped_message_delete(&row.id)?;
        self.mutate(|state| {
            state
                .message_overlay
                .as_mut()
                .expect("active message overlay")
                .released
                .push(row.clone());
            Ok(())
        })
    }

    pub(super) fn scoped_message_delete(&self, id: &MessageId) -> StorageResult<()> {
        self.with_transaction(|store| {
            match store.scoped_message_write(id, None) {
                Ok(()) | Err(StorageError::NotFound) => (),
                Err(error) => return Err(error),
            }
            store.delete_pending_application_events(std::slice::from_ref(id))
        })
    }

    pub fn probe_message_ledger_bound(&self) -> StorageResult<bool> {
        Ok(self.lock()?.state.message_overlay.is_some())
    }

    pub(super) fn refuse_message_operation<T>(&self, reason: &str) -> StorageResult<T> {
        self.shared.probe_trace.refuse()?;
        Err(StorageError::Backend(reason.into()))
    }

    fn read_message_records(&self, query: MessageRead) -> StorageResult<Vec<OrderedMessage>> {
        let reader = READER.with(|slot| {
            slot.borrow()
                .as_ref()
                .filter(|(owner, _)| *owner == self.message_read_owner())
                .map(|(_, reader)| reader.clone())
        });
        let result = match reader {
            Some(reader) => reader(query, self.probe_supersession_draft()?),
            None => {
                return self
                    .refuse_message_operation("authenticated message read scope was not bound");
            }
        };
        if result.is_err() {
            self.shared.probe_trace.refuse()?;
        }
        result
    }

    pub(super) fn scoped_message_point(
        &self,
        id: &MessageId,
    ) -> StorageResult<Option<OrderedMessage>> {
        {
            let bag = self.lock()?;
            let overlay = bag
                .state
                .message_overlay
                .as_ref()
                .expect("active message overlay");
            if let Some(change) = overlay.changes.get(id.as_slice()) {
                return Ok(change.current.clone());
            }
            if let Some(point) = overlay.points.get(id.as_slice()) {
                return Ok(point.clone());
            }
        }
        let mut rows = self.read_message_records(MessageRead::Point(id.clone()))?;
        if rows.len() > 1 || rows.first().is_some_and(|(_, row)| &row.id != id) {
            return self.refuse_message_operation("message proof returned the wrong identity");
        }
        let point = rows.pop();
        self.shared.probe_trace.call(if point.is_some() {
            "authenticated_point_present"
        } else {
            "authenticated_point_absent"
        })?;
        self.mutate(|state| {
            state
                .message_overlay
                .as_mut()
                .expect("active message overlay")
                .points
                .insert(id.as_slice().to_vec(), point.clone());
            Ok(())
        })?;
        Ok(point)
    }

    pub(super) fn scoped_message_write(
        &self,
        id: &MessageId,
        replacement: Option<&MessageRecord>,
    ) -> StorageResult<()> {
        if self.lock()?.state.probe_read_depth > 0 {
            return self.refuse_message_operation("message mutation inside a read-only snapshot");
        }
        let current = self.scoped_message_point(id)?;
        let mut bag = self.lock()?;
        let overlay = bag
            .state
            .message_overlay
            .as_mut()
            .expect("active message overlay");
        if current
            .as_ref()
            .is_some_and(|(_, row)| row.group_id != overlay.group)
            || replacement.is_some_and(|row| row.group_id != overlay.group || &row.id != id)
        {
            return self.refuse_message_operation("message mutation outside the bound group");
        }
        let next = match replacement {
            Some(row) => {
                let position = match current.as_ref() {
                    Some((position, _)) => *position,
                    None => {
                        overlay.last = overlay.last.checked_add(1).ok_or_else(|| {
                            StorageError::Capacity("message order exhausted".into())
                        })?;
                        overlay.last
                    }
                };
                Some((position, row.clone()))
            }
            None if current.is_some() => None,
            None => return Err(StorageError::NotFound),
        };
        let original = overlay
            .changes
            .remove(id.as_slice())
            .map_or(current, |entry| entry.previous);
        if original != next {
            overlay.changes.insert(
                id.as_slice().to_vec(),
                MessageMutation {
                    previous: original,
                    current: next,
                },
            );
        }
        Ok(())
    }

    pub(super) fn scoped_message_select(
        &self,
        query: MessageQuery,
    ) -> StorageResult<Vec<MessageRecord>> {
        if self
            .lock()?
            .state
            .message_overlay
            .as_ref()
            .expect("active message overlay")
            .group
            != query.group
        {
            return self.refuse_message_operation("message selector outside the bound group");
        }
        let selected = self.read_message_records(MessageRead::Select(query.clone()))?;
        let mut rows = BTreeMap::new();
        let mut bag = self.lock()?;
        let overlay = bag
            .state
            .message_overlay
            .as_mut()
            .expect("active message overlay");
        for (position, row) in selected {
            if !query.matches(&row) {
                return self.refuse_message_operation(
                    "message selector proof contains an out-of-scope record",
                );
            }
            overlay
                .points
                .entry(row.id.as_slice().to_vec())
                .or_insert_with(|| Some((position, row.clone())));
            if !overlay.changes.contains_key(row.id.as_slice()) {
                rows.insert(position, row);
            }
        }
        for (position, row) in overlay
            .changes
            .values()
            .filter_map(|change| change.current.as_ref())
        {
            if query.matches(row) {
                rows.insert(*position, row.clone());
            }
        }
        Ok(rows.into_values().collect())
    }

    pub(super) fn scoped_message_exists(&self, query: MessageQuery) -> StorageResult<bool> {
        let excluded = {
            let bag = self.lock()?;
            let overlay = bag
                .state
                .message_overlay
                .as_ref()
                .expect("active message overlay");
            if overlay.group != query.group {
                return self.refuse_message_operation(
                    "message existence selector outside the bound group",
                );
            }
            if overlay
                .changes
                .values()
                .filter_map(|change| change.current.as_ref())
                .any(|(_, row)| query.matches(row))
            {
                return Ok(true);
            }
            overlay
                .changes
                .values()
                .filter_map(|change| change.previous.as_ref())
                .map(|(ordinal, _)| *ordinal)
                .collect::<BTreeSet<_>>()
        };
        let rows = self.read_message_records(MessageRead::Exists {
            query: query.clone(),
            excluded: excluded.clone(),
        })?;
        if rows.len() > 1
            || rows
                .first()
                .is_some_and(|(ordinal, row)| excluded.contains(ordinal) || !query.matches(row))
        {
            return self
                .refuse_message_operation("message existence proof returned an invalid witness");
        }
        Ok(!rows.is_empty())
    }

    pub(super) fn with_probe_read_snapshot<T, E, F>(&self, read: F) -> Result<T, E>
    where
        E: From<StorageError>,
        F: FnOnce(&Self) -> Result<T, E>,
    {
        // Retain the baseline savepoint behavior, but reject message mutations.
        self.with_transaction(|storage| {
            storage
                .mutate(|state| {
                    state.probe_read_depth =
                        state.probe_read_depth.checked_add(1).ok_or_else(|| {
                            StorageError::Backend("read snapshot depth overflow".into())
                        })?;
                    Ok(())
                })
                .map_err(E::from)?;
            let result = read(storage)?;
            storage
                .mutate(|state| {
                    state.probe_read_depth -= 1;
                    Ok(())
                })
                .map_err(E::from)?;
            Ok(result)
        })
    }
}
