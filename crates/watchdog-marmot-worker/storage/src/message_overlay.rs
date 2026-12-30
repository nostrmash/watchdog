//! Owned MDK message state for one revision-fenced operation.
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    future::{Future, poll_fn},
    rc::Rc,
};

use super::{MemoryMdkStorage, MessageQuery};
use cgka_traits::message::{DeferredMessageMetadata, MessageRecord, MessageState};
use cgka_traits::storage::{StorageError, StorageProvider, StorageResult};
#[cfg(mdk_selected_queries)]
use cgka_traits::storage::{StagedWelcomeTransition, staged_welcome_candidate};
use cgka_traits::{GroupId, MessageId};

#[cfg(mdk_selected_queries)]
use cgka_traits::convergence_pass::ConvergenceSeedInput;

#[cfg(mdk_selected_queries)]
pub type ConvergenceSeedClassifier = fn(&MessageRecord) -> StorageResult<Option<ConvergenceSeedInput>>;

pub type OrderedMessage = (u64, MessageRecord);

#[derive(Clone, Debug)]
pub enum MessageRead {
    Point(MessageId),
    Select { query: MessageQuery, excluded: BTreeSet<u64> },
    #[cfg(mdk_selected_queries)]
    ConvergenceSeed {
        query: MessageQuery,
        excluded: BTreeSet<u64>,
        classify: ConvergenceSeedClassifier,
    },
    Deferred(GroupId),
    #[cfg(mdk_selected_queries)]
    DeferredUsage(GroupId),
    #[cfg(mdk_selected_queries)]
    ValidateWelcome(StagedWelcomeTransition),
    #[cfg(mdk_selected_queries)]
    WithWelcomeProjection(Box<MessageRead>, StagedWelcomeTransition),
    #[cfg(mdk_selected_queries)]
    CanRetireDeferred(GroupId),
    #[cfg(mdk_selected_queries)]
    WithDeferredRetirement(Box<MessageRead>, GroupId),
    #[cfg(mdk_selected_queries)]
    FullImage(GroupId),
    #[cfg(mdk_selected_queries)]
    Replay(GroupId, cgka_traits::storage::BufferedReplayWindow),
    #[cfg(mdk_selected_queries)]
    RefusedRepair(GroupId, cgka_traits::storage::RefusedRepairWindow),
    #[cfg(mdk_selected_queries)]
    RemovedRing { group: GroupId, minimum: usize, excluded: BTreeSet<u64> },
    ProcessedTransport(MessageId),
    Ingress(MessageId),
    Exists {
        query: MessageQuery,
        excluded: BTreeSet<u64>,
    },
}

pub enum MessageReadResult {
    Records(Vec<OrderedMessage>),
    #[cfg(mdk_selected_queries)]
    ConvergenceSeed(Vec<(u64, ConvergenceSeedInput)>),
    #[cfg(mdk_selected_queries)]
    Replay(cgka_traits::storage::BufferedReplayPage),
    #[cfg(mdk_selected_queries)]
    RefusedRepair(cgka_traits::storage::RefusedRepairPage),
    Deferred(Vec<(u64, DeferredMessageMetadata)>),
    #[cfg(mdk_selected_queries)]
    DeferredUsage(usize, usize),
    #[cfg(mdk_selected_queries)]
    ValidatedWelcome(bool),
    #[cfg(mdk_selected_queries)]
    DeferredRetirementAvailable(bool),
    ProcessedTransport(Option<GroupId>),
    Ingress { last: u64, ordinal: Option<u64> },
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct SupersessionDraft {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<GroupId>,
    pub welcome: MessageId,
    pub before_epoch: u64,
    pub discard_fork: bool,
}

type ReadMessages =
    dyn Fn(MessageRead, Option<SupersessionDraft>) -> StorageResult<MessageReadResult>;

thread_local! {
    static READER: RefCell<Option<(usize, Rc<ReadMessages>)>> = const { RefCell::new(None) };
}

/// Install the host's read callback for a single poll. The callback never
/// enters provider state and is cleared before another request can run.
pub async fn with_message_reader<T>(
    storage: &MemoryMdkStorage,
    reader: impl Fn(MessageRead, Option<SupersessionDraft>) -> StorageResult<MessageReadResult>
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
    pub(super) groups: BTreeMap<Vec<u8>, usize>,
    pub(super) last: u64,
    points: BTreeMap<Vec<u8>, Option<OrderedMessage>>,
    pub(super) changes: BTreeMap<Vec<u8>, MessageMutation>,
    #[cfg(mdk_selected_queries)]
    detached: std::collections::HashSet<GroupId>,
    #[cfg(mdk_selected_queries)]
    replay_wakes: BTreeSet<Vec<u8>>,
    #[cfg(mdk_selected_queries)]
    convergence_wakes: BTreeSet<Vec<u8>>,
    #[cfg(mdk_selected_queries)]
    repair: Option<(GroupId, cgka_traits::EpochId)>,
    #[cfg(mdk_selected_queries)]
    live_releases: Vec<OrderedMessage>,
    #[cfg(mdk_selected_queries)]
    owned_ingress: Option<OwnedIngress>,
    #[cfg(archive_ledger)]
    released: Vec<MessageRecord>,
    #[cfg(archive_ledger)]
    has_cutover: bool,
    #[cfg(any(archive_ledger, mdk_selected_queries))]
    cutover: Option<SupersessionDraft>,
    #[cfg(mdk_selected_queries)]
    welcome: Option<StagedWelcomeTransition>,
    #[cfg(mdk_selected_queries)]
    retire_deferred: Option<GroupId>,
}

#[cfg(mdk_selected_queries)]
#[derive(Clone)]
struct OwnedIngress {
    id: MessageId,
    group: GroupId,
    ordinal: Option<u64>,
}

#[cfg(mdk_selected_queries)]
impl MessageOverlay {
    pub(super) fn live_cutover(&self) -> Option<&SupersessionDraft> {
        self.cutover.as_ref()
    }
}

impl MemoryMdkStorage {
    #[cfg(mdk_selected_queries)]
    pub(crate) fn project_partitioned_message_count(&self, group: &GroupId, count: usize) -> StorageResult<()> {
        let mut bag = self.lock()?;
        let overlay = bag.state.message_overlay.as_mut()
            .ok_or_else(|| StorageError::Corruption("partitioned rollback requires a message view".into()))?;
        if !overlay.changes.is_empty() || overlay.detached.contains(group) {
            return Err(StorageError::Corruption("partitioned rollback has pending message changes".into()));
        }
        let current = overlay.groups.get_mut(group.as_slice())
            .ok_or_else(|| StorageError::Corruption("partitioned rollback scope is missing".into()))?;
        *current = count;
        overlay.points.clear();
        Ok(())
    }

    fn message_read_owner(&self) -> usize {
        std::sync::Arc::as_ptr(&self.shared) as usize
    }

    pub fn bind_live_message_ledger(
        &self,
        groups: impl IntoIterator<Item = (GroupId, usize)>,
        last: u64,
    ) -> StorageResult<()> {
        self.mutate(|state| {
            if state.message_overlay.is_some() || !state.messages.is_empty() {
                return Err(StorageError::Backend(
                    "message ledger conflicts with live compatibility records".into(),
                ));
            }
            let groups: BTreeMap<_, _> = groups
                .into_iter()
                .map(|(group, count)| (group.as_slice().to_vec(), count))
                .collect();
            state.message_overlay = Some(MessageOverlay {
                groups,
                last,
                points: BTreeMap::new(),
                changes: BTreeMap::new(),
                #[cfg(mdk_selected_queries)]
                detached: Default::default(),
                #[cfg(mdk_selected_queries)]
                replay_wakes: BTreeSet::new(),
                #[cfg(mdk_selected_queries)]
                convergence_wakes: BTreeSet::new(),
                #[cfg(mdk_selected_queries)]
                repair: None,
                #[cfg(mdk_selected_queries)]
                live_releases: Vec::new(),
                #[cfg(mdk_selected_queries)]
                owned_ingress: None,
                #[cfg(archive_ledger)]
                released: Vec::new(),
                #[cfg(archive_ledger)]
                has_cutover: false,
                #[cfg(any(archive_ledger, mdk_selected_queries))]
                cutover: None,
                #[cfg(mdk_selected_queries)]
                welcome: None,
                #[cfg(mdk_selected_queries)]
                retire_deferred: None,
            });
            Ok(())
        })
    }

    pub fn message_mutations(&self) -> StorageResult<(u64, Vec<MessageMutation>)> {
        if self
            .shared
            .message_read_failed
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            return Err(StorageError::Backend("message ledger scope failed".into()));
        }
        #[cfg(archive_ledger)]
        self.require_probe_coverage()?;
        let bag = self.lock()?;
        let overlay = bag
            .state
            .message_overlay
            .as_ref()
            .ok_or_else(|| StorageError::Backend("message ledger was not bound".into()))?;
        Ok((overlay.last, overlay.changes.values().cloned().collect()))
    }

    #[cfg(mdk_selected_queries)]
    pub fn align_fixture_arrivals(&self, width: u64) -> StorageResult<()> {
        self.mutate(|state| {
            let overlay = state.message_overlay.as_mut()
                .ok_or_else(|| StorageError::Backend("fixture needs a bound ledger".into()))?;
            if !width.is_power_of_two() {
                return Err(StorageError::Backend("invalid fixture selector width".into()));
            }
            let next = overlay.last.checked_add(width)
                .ok_or_else(|| StorageError::Capacity("fixture arrival order exhausted".into()))?;
            overlay.last = (next & !(width - 1)) - 1;
            Ok(())
        })
    }

    #[cfg(mdk_selected_queries)]
    pub(crate) fn stage_live_supersession(
        &self, group: &GroupId, welcome: &MessageId, before_epoch: u64, discard_fork: bool,
    ) -> StorageResult<bool> {
        self.mutate(|state| {
            let Some(overlay) = state.message_overlay.as_mut() else { return Ok(false) };
            if !overlay.groups.contains_key(group.as_slice())
                || overlay.cutover.is_some()
                || !overlay.changes.is_empty()
                || state.message_read_depth > 0
            {
                return Err(StorageError::Backend("replacement requires an unchanged selected message view".into()));
            }
            overlay.points.clear();
            overlay.cutover = Some(SupersessionDraft {
                group: Some(group.clone()), welcome: welcome.clone(), before_epoch, discard_fork,
            });
            Ok(true)
        })
    }

    #[cfg(mdk_selected_queries)]
    pub fn live_supersession(&self) -> StorageResult<Option<SupersessionDraft>> {
        Ok(self.lock()?.state.message_overlay.as_ref().and_then(|overlay| overlay.cutover.clone()))
    }

    #[cfg(mdk_selected_queries)]
    pub fn live_welcome_transition(&self) -> StorageResult<Option<StagedWelcomeTransition>> {
        Ok(self.lock()?.state.message_overlay.as_ref().and_then(|overlay| overlay.welcome.clone()))
    }

    #[cfg(mdk_selected_queries)]
    pub fn live_deferred_retirement(&self) -> StorageResult<Option<GroupId>> {
        Ok(self.lock()?.state.message_overlay.as_ref().and_then(|overlay| overlay.retire_deferred.clone()))
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn stage_live_deferred_retirement(&self, group: &GroupId, retired: &[DeferredMessageMetadata]) -> StorageResult<bool> {
        if retired.len() <= 64 {
            return Ok(false);
        }
        {
            let bag = self.lock()?;
            let Some(overlay) = bag.state.message_overlay.as_ref() else { return Ok(false) };
            if bag.state.message_read_depth > 0 || !overlay.groups.contains_key(group.as_slice())
                || overlay.cutover.is_some() || overlay.welcome.is_some() || overlay.retire_deferred.is_some()
                || overlay.changes.values().any(|change| {
                    change.previous.iter().chain(&change.current).any(|(_, row)| {
                        &row.group_id == group && row.state == MessageState::PeelDeferred
                    })
                })
            {
                return Ok(false);
            }
        }
        let MessageReadResult::DeferredRetirementAvailable(available) =
            self.read_message_scope(MessageRead::CanRetireDeferred(group.clone()))?
        else {
            return self.refuse_message_operation("unexpected terminal deferred retirement result");
        };
        if !available {
            return Ok(false);
        }
        let bytes = retired.iter().try_fold(0usize, |total, row| {
            (&row.group_id == group).then_some(()).and_then(|()| total.checked_add(row.payload_len))
        }).ok_or_else(|| StorageError::Backend("invalid deferred retirement scope".into()))?;
        if self.scoped_deferred_usage(group)? != (retired.len(), bytes) {
            return self.refuse_message_operation("terminal deferred retirement does not match the complete source");
        }
        self.mutate(|state| {
            let overlay = state.message_overlay.as_mut().ok_or(StorageError::NotFound)?;
            overlay.points.clear();
            overlay.retire_deferred = Some(group.clone());
            Ok(())
        })?;
        Ok(true)
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn stage_live_welcome_transition(&self, transition: &StagedWelcomeTransition) -> StorageResult<bool> {
        {
            let bag = self.lock()?;
            let Some(overlay) = bag.state.message_overlay.as_ref() else { return Ok(false) };
            if !overlay.groups.contains_key(transition.group.as_slice()) || overlay.cutover.is_some()
                || overlay.welcome.is_some() || overlay.retire_deferred.is_some() || bag.state.message_read_depth > 0
                || overlay.changes.values().any(|change| {
                    change.previous.iter().chain(&change.current).any(|(_, row)| {
                        row.group_id == transition.group && row.epoch == transition.source_epoch
                            && row.state == MessageState::Sent && staged_welcome_candidate(row)
                    })
                })
            {
                return Err(StorageError::Backend("staged Welcome requires unchanged source candidates".into()));
            }
        }
        let MessageReadResult::ValidatedWelcome(matched) =
            self.read_message_scope(MessageRead::ValidateWelcome(transition.clone()))?
        else {
            return self.refuse_message_operation("unexpected staged Welcome validation result");
        };
        if matched {
            self.mutate(|state| {
                let overlay = state.message_overlay.as_mut().ok_or(StorageError::NotFound)?;
                overlay.points.clear();
                overlay.welcome = Some(transition.clone());
                Ok(())
            })?;
        }
        Ok(true)
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn stage_live_refused_repair(&self, group: &GroupId, floor: cgka_traits::EpochId) -> StorageResult<bool> {
        self.mutate(|state| {
            let Some(overlay) = state.message_overlay.as_mut() else { return Ok(false) };
            if overlay.repair.is_some() || !overlay.groups.contains_key(group.as_slice()) {
                return Err(StorageError::Backend("refused repair wake outside the selected installation".into()));
            }
            overlay.repair = Some((group.clone(), floor));
            Ok(true)
        })
    }

    #[cfg(mdk_selected_queries)]
    pub fn live_refused_repair(&self) -> StorageResult<Option<(GroupId, cgka_traits::EpochId)>> {
        Ok(self.lock()?.state.message_overlay.as_ref().and_then(|overlay| overlay.repair.clone()))
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn live_refused_page(
        &self, group: &GroupId, window: cgka_traits::storage::RefusedRepairWindow,
    ) -> StorageResult<cgka_traits::storage::RefusedRepairPage> {
        let unchanged = self.lock()?.state.message_overlay.as_ref()
            .is_some_and(|overlay| overlay.groups.contains_key(group.as_slice()) && overlay.changes.is_empty());
        if !unchanged {
            return self.refuse_message_operation("refused repair requires the committed message view");
        }
        match self.read_message_scope(MessageRead::RefusedRepair(group.clone(), window))? {
            MessageReadResult::RefusedRepair(page) => Ok(page),
            _ => self.refuse_message_operation("unexpected authenticated refused repair result"),
        }
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn live_removed_ring_eviction(
        &self, group: &GroupId, capacity: usize,
    ) -> StorageResult<Option<MessageRecord>> {
        use cgka_traits::storage::removed_ring_candidate;
        let (excluded, pending, oldest) = {
            let bag = self.lock()?;
            let overlay = bag.state.message_overlay.as_ref().ok_or(StorageError::NotFound)?;
            if !overlay.groups.contains_key(group.as_slice()) || overlay.detached.contains(group) {
                return self.refuse_message_operation("removed-copy ring outside the bound group");
            }
            let belongs = |row: &MessageRecord| &row.group_id == group && removed_ring_candidate(row);
            let excluded = overlay.changes.values().filter_map(|change| change.previous.as_ref())
                .filter(|(_, row)| belongs(row)).map(|(ordinal, _)| *ordinal).collect();
            let eligible = overlay.changes.values().filter_map(|change| change.current.as_ref())
                .filter(|(_, row)| belongs(row));
            (excluded, eligible.clone().count(), eligible.min_by_key(|(ordinal, _)| *ordinal).cloned())
        };
        let minimum = capacity.saturating_sub(pending);
        let records = self.read_message_records(MessageRead::RemovedRing {group: group.clone(), minimum, excluded})?;
        if records.len() > 1 || records.iter().any(|(_, row)| &row.group_id != group || !removed_ring_candidate(row)) {
            return self.refuse_message_operation("invalid removed-copy ring witness");
        }
        if records.is_empty() && minimum != 0 {
            return Ok(None);
        }
        Ok(records.into_iter().chain(oldest).min_by_key(|(ordinal, _)| *ordinal).map(|(_, row)| row))
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn retain_live_release(&self, record: &MessageRecord) -> StorageResult<()> {
        self.with_transaction(|store| {
            let (ordinal, old) = store.scoped_message_point(&record.id)?
                .filter(|(_, row)| row == record)
                .ok_or_else(|| StorageError::Backend("released input disagrees with the canonical preimage".into()))?;
            store.remove_scoped_message(&record.id)?;
            store.mutate(|state| {
                let overlay = state.message_overlay.as_mut().expect("scoped release");
                overlay.live_releases.push((ordinal, old));
                Ok(())
            })
        })
    }

    #[cfg(mdk_selected_queries)]
    pub fn live_message_releases(&self) -> StorageResult<Vec<OrderedMessage>> {
        let bag = self.lock()?;
        let Some(overlay) = bag.state.message_overlay.as_ref() else { return Ok(Vec::new()) };
        Ok(overlay.live_releases.iter().filter(|(_, row)| {
            overlay.changes.get(row.id.as_slice()).is_some_and(|change| change.current.is_none())
        }).cloned().collect())
    }

    #[cfg(mdk_selected_queries)]
    pub fn scope_owned_ingress(&self, id: MessageId, group: GroupId, ordinal: Option<u64>) -> StorageResult<()> {
        self.mutate(|state| {
            let overlay = state.message_overlay.as_mut().ok_or(StorageError::NotFound)?;
            if overlay.owned_ingress.is_some() || !overlay.groups.contains_key(group.as_slice())
                || ordinal.is_some_and(|ordinal| ordinal == 0 || ordinal > overlay.last)
            {
                return Err(StorageError::Backend("invalid owned transport scope".into()));
            }
            overlay.owned_ingress = Some(OwnedIngress {id, group, ordinal});
            Ok(())
        })
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn live_owned_transport_group(&self, id: &MessageId) -> StorageResult<Option<GroupId>> {
        Ok(self.lock()?.state.message_overlay.as_ref().and_then(|view| view.owned_ingress.as_ref())
            .filter(|input| &input.id == id).map(|input| input.group.clone()))
    }

    #[cfg(mdk_selected_queries)]
    pub fn stage_live_convergence(&self, groups: Vec<GroupId>) -> StorageResult<()> {
        self.mutate(|state| {
            if let Some(overlay) = &mut state.message_overlay {
                for group in groups {
                    if overlay.groups.contains_key(group.as_slice()) {
                        overlay.convergence_wakes.insert(group.as_slice().to_vec());
                    }
                }
            }
            Ok(())
        })
    }

    pub fn convergence_wakes(&self) -> StorageResult<Vec<GroupId>> {
        #[cfg(mdk_selected_queries)]
        {
            let bag = self.lock()?;
            return Ok(bag.state.message_overlay.as_ref().map(|overlay| {
                overlay.convergence_wakes.iter().cloned().map(GroupId::new).collect()
            }).unwrap_or_default());
        }
        #[cfg(not(mdk_selected_queries))]
        Ok(Vec::new())
    }

    pub fn buffered_replay_wakes(&self) -> StorageResult<Vec<GroupId>> {
        #[cfg(mdk_selected_queries)]
        {
            let bag = self.lock()?;
            return Ok(bag.state.message_overlay.as_ref().map(|overlay| {
                overlay.replay_wakes.iter().cloned().map(GroupId::new).collect()
            }).unwrap_or_default());
        }
        #[cfg(not(mdk_selected_queries))]
        Ok(Vec::new())
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn stage_live_buffered_replay(&self, group: &GroupId) -> StorageResult<bool> {
        self.mutate(|state| {
            let Some(overlay) = state.message_overlay.as_mut() else { return Ok(false) };
            if !overlay.groups.contains_key(group.as_slice()) {
                return Err(StorageError::Backend("buffered replay wake outside the bound groups".into()));
            }
            overlay.replay_wakes.insert(group.as_slice().to_vec());
            Ok(true)
        })
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn live_buffered_replay_page(&self, group: &GroupId, window: cgka_traits::storage::BufferedReplayWindow)
        -> StorageResult<cgka_traits::storage::BufferedReplayPage>
    {
        let unchanged = self.lock()?.state.message_overlay.as_ref()
            .is_some_and(|overlay| overlay.groups.contains_key(group.as_slice()) && overlay.changes.is_empty());
        if !unchanged {
            return self.refuse_message_operation("buffered replay page requires the committed message view");
        }
        match self.read_message_scope(MessageRead::Replay(group.clone(), window))? {
            MessageReadResult::Replay(page) => Ok(page),
            _ => self.refuse_message_operation("unexpected authenticated replay result"),
        }
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn detach_scoped_messages(&self, group: &GroupId) -> StorageResult<()> {
        if self.startup_group.as_ref().is_some_and(|selected| selected != group) {
            return self.refuse_message_operation("terminal transition outside the active group");
        }
        self.mutate(|state| {
            let overlay = state.message_overlay.as_mut().ok_or(StorageError::NotFound)?;
            if !overlay.groups.contains_key(group.as_slice()) || state.message_read_depth != 0 {
                return Err(StorageError::Backend("terminal transition outside the selected message scope".into()));
            }
            overlay.detached.insert(group.clone());
            overlay.changes.retain(|_, change| {
                change.current.as_ref().or(change.previous.as_ref()).is_none_or(|(_, row)| &row.group_id != group)
            });
            Ok(())
        })
    }

    #[cfg(mdk_selected_queries)]
    pub fn detached_message_groups(&self) -> StorageResult<std::collections::HashSet<GroupId>> {
        Ok(self.lock()?.state.message_overlay.as_ref().map(|view| view.detached.clone()).unwrap_or_default())
    }

    fn scoped_group_detached(&self, _group: &GroupId) -> StorageResult<bool> {
        #[cfg(mdk_selected_queries)]
        {
            return Ok(self.lock()?.state.message_overlay.as_ref().is_some_and(|view| view.detached.contains(_group)));
        }
        #[cfg(not(mdk_selected_queries))]
        Ok(false)
    }

    pub(super) fn remove_scoped_message(&self, id: &MessageId) -> StorageResult<()> {
        self.with_transaction(|store| {
            store.scoped_message_write(id, None)?;
            store.mutate(|state| {
                state
                    .pending_events
                    .retain(|event| !super::event_matches(event, std::slice::from_ref(id)));
                state
                    .authorities
                    .retain(|request| &request.message_id != id);
                Ok(())
            })
        })
    }

    pub fn message_ledger_bound(&self) -> StorageResult<bool> {
        Ok(self.lock()?.state.message_overlay.is_some())
    }

    pub(super) fn refuse_message_operation<T>(&self, reason: &str) -> StorageResult<T> {
        #[cfg(archive_ledger)]
        self.shared.probe_trace.refuse()?;
        self.shared
            .message_read_failed
            .store(true, std::sync::atomic::Ordering::Relaxed);
        Err(StorageError::Backend(reason.into()))
    }

    fn read_message_records(&self, query: MessageRead) -> StorageResult<Vec<OrderedMessage>> {
        match self.read_message_scope(query)? {
            MessageReadResult::Records(records) => Ok(records),
            _ => self.refuse_message_operation("unexpected authenticated message result"),
        }
    }

    fn read_message_scope(&self, query: MessageRead) -> StorageResult<MessageReadResult> {
        #[cfg(mdk_selected_queries)]
        let query = match (self.live_welcome_transition()?, self.live_deferred_retirement()?) {
            (Some(transition), None) => MessageRead::WithWelcomeProjection(Box::new(query), transition),
            (None, Some(group)) => MessageRead::WithDeferredRetirement(Box::new(query), group),
            (None, None) => query,
            (Some(_), Some(_)) => return self.refuse_message_operation("conflicting logical message transitions"),
        };
        let reader = READER.with(|slot| {
            slot.borrow()
                .as_ref()
                .filter(|(owner, _)| *owner == self.message_read_owner())
                .map(|(_, reader)| reader.clone())
        });
        #[cfg(archive_ledger)]
        let draft = self.probe_supersession_draft()?;
        #[cfg(mdk_selected_queries)]
        let draft = self.live_supersession()?;
        #[cfg(not(any(archive_ledger, mdk_selected_queries)))]
        let draft = None;
        let result = match reader {
            Some(reader) => reader(query, draft),
            None => {
                return self
                    .refuse_message_operation("authenticated message read scope was not bound");
            }
        };
        if result.is_err() {
            #[cfg(archive_ledger)]
            self.shared.probe_trace.refuse()?;
            self.shared
                .message_read_failed
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        result
    }

    #[cfg(not(archive_ledger))]
    pub(super) fn has_recorded_ingress(&self, id: &MessageId) -> StorageResult<bool> {
        let pending = {
            let bag = self.lock()?;
            if bag.state.ingress.iter().any(|existing| existing == id) {
                return Ok(true);
            }
            if !bag.state.retained.as_ref().is_some_and(|view| view.has_live_transport()) {
                return Ok(false);
            }
            bag.state.ingress.len() as u64
        };
        let MessageReadResult::Ingress { last, ordinal } = self.read_message_scope(MessageRead::Ingress(id.clone()))?
        else {
            return self.refuse_message_operation("unexpected authenticated ingress result");
        };
        let floor = last.saturating_add(pending).saturating_sub(super::MAX_INGRESS_MARKERS as u64);
        Ok(ordinal.is_some_and(|ordinal| ordinal > floor))
    }

    #[cfg(not(archive_ledger))]
    pub fn processed_transport_owner(&self, id: &MessageId) -> StorageResult<Option<GroupId>> {
        {
            let bag = self.lock()?;
            if let Some(owner) = bag.state.processed.get(id) {
                return Ok(Some(owner.clone()));
            }
            if !bag.state.retained.as_ref().is_some_and(|view| view.has_live_transport()) {
                return Ok(None);
            }
        }
        let MessageReadResult::ProcessedTransport(owner) =
            self.read_message_scope(MessageRead::ProcessedTransport(id.clone()))?
        else {
            return self.refuse_message_operation("unexpected authenticated transport result");
        };
        let bag = self.lock()?;
        let overlay = bag.state.retained.as_ref().ok_or_else(||
            StorageError::Backend("live transport scope disappeared".into()))?;
        Ok(owner.filter(|group| !overlay.processed_wipes.contains(group)))
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn scoped_deferred_usage(&self, group: &GroupId) -> StorageResult<(usize, usize)> {
        if self.scoped_group_detached(group)? {
            return Ok((0, 0));
        }
        let MessageReadResult::DeferredUsage(mut rows, mut bytes) =
            self.read_message_scope(MessageRead::DeferredUsage(group.clone()))?
        else {
            return self.refuse_message_operation("unexpected authenticated deferred usage");
        };
        let bag = self.lock()?;
        let view = bag.state.message_overlay.as_ref().ok_or(StorageError::NotFound)?;
        let deferred = |row: &MessageRecord| &row.group_id == group && row.state == MessageState::PeelDeferred;
        let invalid = || StorageError::Backend("deferred accounting conflicts with its authenticated source".into());
        for change in view.changes.values() {
            if let Some((_, row)) = change.previous.as_ref().filter(|(_, row)| deferred(row)) {
                rows = rows.checked_sub(1).ok_or_else(invalid)?;
                bytes = bytes.checked_sub(row.payload.len()).ok_or_else(invalid)?;
            }
            if let Some((_, row)) = change.current.as_ref().filter(|(_, row)| deferred(row)) {
                rows = rows.checked_add(1).ok_or_else(invalid)?;
                bytes = bytes.checked_add(row.payload.len()).ok_or_else(invalid)?;
            }
        }
        Ok((rows, bytes))
    }

    pub(super) fn scoped_deferred_metadata(
        &self,
        group: &GroupId,
    ) -> StorageResult<Vec<DeferredMessageMetadata>> {
        if self.scoped_group_detached(group)? {
            return Ok(Vec::new());
        }
        let MessageReadResult::Deferred(base) =
            self.read_message_scope(MessageRead::Deferred(group.clone()))?
        else {
            return self.refuse_message_operation("unexpected authenticated deferred result");
        };
        let bag = self.lock()?;
        let overlay = bag
            .state
            .message_overlay
            .as_ref()
            .expect("active message overlay");
        let mut rows = BTreeMap::new();
        for (ordinal, row) in base {
            if &row.group_id != group {
                return self.refuse_message_operation("deferred metadata outside its group");
            }
            if !overlay.changes.contains_key(row.id.as_slice()) {
                rows.insert(ordinal, row);
            }
        }
        for (ordinal, row) in overlay
            .changes
            .values()
            .filter_map(|change| change.current.as_ref())
        {
            if &row.group_id == group && row.state == MessageState::PeelDeferred {
                rows.insert(
                    *ordinal,
                    DeferredMessageMetadata {
                        group_id: group.clone(),
                        id: row.id.clone(),
                        epoch: row.epoch,
                        payload_len: row.payload.len(),
                        deferred_peel: row.deferred_peel.clone(),
                    },
                );
            }
        }
        Ok(rows.into_values().collect())
    }

    #[cfg(mdk_selected_queries)]
    pub fn live_ordered_message(&self, id: &MessageId, group: &GroupId) -> StorageResult<Option<OrderedMessage>> {
        Ok(self.scoped_message_point(id)?.filter(|(_, row)| &row.group_id == group))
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
                #[cfg(mdk_selected_queries)]
                if point.as_ref().is_some_and(|(_, row)| overlay.detached.contains(&row.group_id)) {
                    return Ok(None);
                }
                return Ok(point.clone());
            }
        }
        let mut rows = self.read_message_records(MessageRead::Point(id.clone()))?;
        if rows.len() > 1 || rows.first().is_some_and(|(_, row)| &row.id != id) {
            return self.refuse_message_operation("message proof returned the wrong identity");
        }
        let point = rows.pop();
        if let Some((_, row)) = &point {
            if self.scoped_group_detached(&row.group_id)? {
                return Ok(None);
            }
        }
        #[cfg(archive_ledger)]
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
        self.scoped_message_write_at(id, replacement, None)
    }

    fn scoped_message_write_at(
        &self, id: &MessageId, replacement: Option<&MessageRecord>, snapshot_ordinal: Option<u64>,
    ) -> StorageResult<()> {
        if self.lock()?.state.message_read_depth > 0 {
            return self.refuse_message_operation("message mutation inside a read-only snapshot");
        }
        if let Some(row) = replacement {
            if self.scoped_group_detached(&row.group_id)? {
                return self.refuse_message_operation("terminal group cannot acquire message state");
            }
        }
        let current = self.scoped_message_point(id)?;
        #[cfg(mdk_selected_queries)]
        if let Some(selected) = &self.startup_group {
            if current.as_ref().map(|(_, row)| row).into_iter().chain(replacement)
                .any(|row| row.state == MessageState::PeelDeferred && &row.group_id != selected)
            {
                return self.refuse_message_operation("deferred mutation outside the active group");
            }
        }
        let mut bag = self.lock()?;
        let overlay = bag
            .state
            .message_overlay
            .as_mut()
            .expect("active message overlay");
        if current
            .as_ref()
            .is_some_and(|(_, row)| !overlay.groups.contains_key(row.group_id.as_slice()))
            || replacement.is_some_and(|row| {
                !overlay.groups.contains_key(row.group_id.as_slice())
                    || &row.id != id
                    || overlay
                        .points
                        .get(id.as_slice())
                        .and_then(Option::as_ref)
                        .is_some_and(|(_, before)| before.group_id != row.group_id)
            })
        {
            return self.refuse_message_operation("message mutation outside the bound group");
        }
        let count = match current.as_ref().map(|(_, row)| row).or(replacement) {
            Some(row) => overlay
                .groups
                .get_mut(row.group_id.as_slice())
                .expect("validated group"),
            None => return Err(StorageError::NotFound),
        };
        let next = match replacement {
            Some(row) => {
                let position = match (snapshot_ordinal, current.as_ref()) {
                    (Some(position), _) if position > 0 && position <= overlay.last => position,
                    (Some(_), _) => return self.refuse_message_operation("invalid retained arrival ordinal"),
                    (None, Some((position, _))) => *position,
                    (None, None) => {
                        #[cfg(mdk_selected_queries)]
                        let reserved = overlay.owned_ingress.as_ref()
                            .filter(|input| &input.id == id && input.group == row.group_id)
                            .and_then(|input| input.ordinal);
                        #[cfg(not(mdk_selected_queries))]
                        let reserved = None;
                        if let Some(position) = reserved {
                            position
                        } else {
                            overlay.last = overlay.last.checked_add(1).ok_or_else(|| {
                                StorageError::Capacity("message order exhausted".into())
                            })?;
                            overlay.last
                        }
                    }
                };
                Some((position, row.clone()))
            }
            None if current.is_some() => None,
            None => return Err(StorageError::NotFound),
        };
        match (current.is_some(), next.is_some()) {
            (false, true) => *count += 1,
            (true, false) => {
                *count = count.checked_sub(1).ok_or_else(|| {
                    self.shared
                        .message_read_failed
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                    StorageError::Backend("message ledger count disagrees with proven point".into())
                })?;
            }
            _ => {}
        }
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
        // The native reducer may query again after changing many rows in its
        // current transaction. Their old values must not consume the sealed
        // selector allowance. Merge their effective values from the overlay.
        let excluded = {
            let bag = self.lock()?;
            bag.state.message_overlay.as_ref().expect("active message overlay")
                .changes.values().filter_map(|change| change.previous.as_ref())
                .filter(|(_, row)| query.matches(row))
                .map(|(ordinal, _)| *ordinal).collect()
        };
        let read = MessageRead::Select {query: query.clone(), excluded};
        Ok(self.scoped_ordered_messages(query, read)?.into_iter().map(|(_, row)| row).collect())
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn scoped_convergence_seed(
        &self, query: MessageQuery, classify: ConvergenceSeedClassifier,
    ) -> StorageResult<Vec<ConvergenceSeedInput>> {
        if self.scoped_group_detached(&query.group)? {
            return Ok(Vec::new());
        }
        let (excluded, pending) = {
            let bag = self.lock()?;
            let overlay = bag.state.message_overlay.as_ref().expect("active message overlay");
            if !overlay.groups.contains_key(query.group.as_slice()) {
                return self.refuse_message_operation("convergence seed outside the bound group");
            }
            let excluded = overlay.changes.values()
                .filter_map(|change| change.previous.as_ref())
                .filter(|(_, row)| row.group_id == query.group)
                .map(|(ordinal, _)| *ordinal)
                .collect();
            let mut pending = Vec::new();
            for (ordinal, row) in overlay.changes.values().filter_map(|change| change.current.as_ref()) {
                if query.matches(row) {
                    if let Some(input) = classify(row)? {
                        pending.push((*ordinal, input));
                    }
                }
            }
            (excluded, pending)
        };
        let MessageReadResult::ConvergenceSeed(mut rows) = self.read_message_scope(
            MessageRead::ConvergenceSeed {query, excluded, classify},
        )? else {
            return self.refuse_message_operation("unexpected authenticated convergence seed");
        };
        rows.extend(pending);
        rows.sort_unstable_by_key(|(ordinal, _)| *ordinal);
        Ok(rows.into_iter().map(|(_, input)| input).collect())
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn scoped_image_messages(&self, group: &GroupId) -> StorageResult<Vec<OrderedMessage>> {
        self.scoped_ordered_messages(MessageQuery {
            group: group.clone(), states: Vec::new(), after_epoch: cgka_traits::EpochId(0), through_epoch: None, content: None,
        }, MessageRead::FullImage(group.clone()))
    }

    fn scoped_ordered_messages(&self, query: MessageQuery, read: MessageRead) -> StorageResult<Vec<OrderedMessage>> {
        if self.scoped_group_detached(&query.group)? {
            return Ok(Vec::new());
        }
        if !self
            .lock()?
            .state
            .message_overlay
            .as_ref()
            .expect("active message overlay")
            .groups
            .contains_key(query.group.as_slice())
        {
            return self.refuse_message_operation("message selector outside the bound group");
        }
        let selected = self.read_message_records(read)?;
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
        Ok(rows.into_iter().collect())
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn restore_scoped_message_image(
        &self, group: &GroupId, rows: &[MessageRecord], positions: &[u64],
    ) -> StorageResult<()> {
        if rows.len() != positions.len() || rows.iter().any(|row| &row.group_id != group) {
            return self.refuse_message_operation("retained image has invalid message ownership");
        }
        let current = self.scoped_image_messages(group)?;
        let restored = rows.iter().map(|row| &row.id).collect::<std::collections::HashSet<_>>();
        let current_positions = current.iter().map(|(position, row)| (*position, &row.id)).collect::<BTreeMap<_, _>>();
        for (&position, row) in positions.iter().zip(rows) {
            if current_positions.get(&position).is_some_and(|id| *id != &row.id) {
                return self.refuse_message_operation("retained arrival ordinal has a different live owner");
            }
        }
        for (_, row) in current.iter().filter(|(_, row)| !restored.contains(&row.id)) {
            self.scoped_message_write(&row.id, None)?;
        }
        for (&position, row) in positions.iter().zip(rows) {
            self.scoped_message_write_at(&row.id, Some(row), Some(position))?;
        }
        Ok(())
    }

    pub(super) fn scoped_message_exists(&self, query: MessageQuery) -> StorageResult<bool> {
        if self.scoped_group_detached(&query.group)? {
            return Ok(false);
        }
        let excluded = {
            let bag = self.lock()?;
            let overlay = bag
                .state
                .message_overlay
                .as_ref()
                .expect("active message overlay");
            if !overlay.groups.contains_key(query.group.as_slice()) {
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

    pub(super) fn with_scoped_message_snapshot<T, E, F>(&self, read: F) -> Result<T, E>
    where
        E: From<StorageError>,
        F: FnOnce(&Self) -> Result<T, E>,
    {
        // Retain the baseline savepoint behavior, but reject message mutations.
        self.with_transaction(|storage| {
            storage
                .mutate(|state| {
                    state.message_read_depth =
                        state.message_read_depth.checked_add(1).ok_or_else(|| {
                            StorageError::Backend("read snapshot depth overflow".into())
                        })?;
                    Ok(())
                })
                .map_err(E::from)?;
            let result = read(storage)?;
            storage
                .mutate(|state| {
                    state.message_read_depth -= 1;
                    Ok(())
                })
                .map_err(E::from)?;
            Ok(result)
        })
    }
}
