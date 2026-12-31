//! Scratch-installed owned provider binding for an authenticated replay page.
use super::{MemoryMdkStorage, StorageError, StorageResult};
use cgka_traits::storage::{BufferedReplayPage, BufferedReplayWindow, RefusedRepairWindow};
use cgka_traits::{EpochId, GroupId};

pub(super) struct BoundPage {
    group: GroupId,
    window: BoundedSelector,
    page: BufferedReplayPage,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum BoundedSelector {
    Replay(BufferedReplayWindow),
    Refused(RefusedRepairWindow),
}

impl MemoryMdkStorage {
    pub fn bind_probe_replay_page(
        &self,
        group: GroupId,
        window: BufferedReplayWindow,
        page: BufferedReplayPage,
    ) -> StorageResult<()> {
        self.bind_probe_page(group, BoundedSelector::Replay(window), page)
    }

    pub fn bind_probe_refused_page(
        &self,
        group: GroupId,
        window: RefusedRepairWindow,
        page: BufferedReplayPage,
    ) -> StorageResult<()> {
        self.bind_probe_page(group, BoundedSelector::Refused(window), page)
    }

    fn bind_probe_page(
        &self,
        group: GroupId,
        window: BoundedSelector,
        page: BufferedReplayPage,
    ) -> StorageResult<()> {
        let mut slot = self
            .shared
            .probe_buffered_page
            .lock()
            .map_err(|_| StorageError::Backend("buffered page lock poisoned".into()))?;
        if slot.is_some() {
            return Err(StorageError::Backend(
                "buffered replay page already bound".into(),
            ));
        }
        *slot = Some(BoundPage {
            group,
            window,
            page,
        });
        Ok(())
    }

    pub(super) fn take_probe_replay_page(
        &self,
        group: &GroupId,
        window: BoundedSelector,
    ) -> StorageResult<BufferedReplayPage> {
        self.shared.probe_trace.call(match window {
            BoundedSelector::Replay(_) => "buffered_replay_page",
            BoundedSelector::Refused(_) => "refused_raw_repair_page",
        })?;
        let mut slot = self
            .shared
            .probe_buffered_page
            .lock()
            .map_err(|_| StorageError::Backend("buffered page lock poisoned".into()))?;
        if !slot
            .as_ref()
            .is_some_and(|bound| &bound.group == group && bound.window == window)
        {
            self.shared.probe_trace.refuse()?;
            return Err(StorageError::Backend(
                "buffered replay dependency was not loaded".into(),
            ));
        }
        Ok(slot.take().expect("verified binding").page)
    }

    pub fn enable_probe_replay_wakes(&self) -> StorageResult<()> {
        self.mutate(|state| {
            state.probe_replay_enabled = true;
            Ok(())
        })
    }

    pub fn probe_replay_wake(&self) -> StorageResult<Option<GroupId>> {
        Ok(self.lock()?.state.probe_replay_wake.clone())
    }

    pub fn probe_refused_repair(&self) -> StorageResult<Option<(GroupId, EpochId)>> {
        Ok(self.lock()?.state.probe_refused_repair.clone())
    }

    pub(super) fn queue_probe_refused_repair(
        &self,
        group: &GroupId,
        floor: EpochId,
    ) -> StorageResult<bool> {
        self.mutate(|state| {
            if !state.probe_replay_enabled {
                return Ok(false);
            }
            if state
                .probe_refused_repair
                .as_ref()
                .is_some_and(|prior| prior != &(group.clone(), floor))
            {
                return Err(StorageError::Backend(
                    "multiple refused repair generations in probe".into(),
                ));
            }
            state.probe_refused_repair = Some((group.clone(), floor));
            Ok(true)
        })
    }

    pub(super) fn queue_probe_replay_wake(&self, group: &GroupId) -> StorageResult<bool> {
        self.mutate(|state| {
            if !state.probe_replay_enabled {
                return Ok(false);
            }
            if state
                .probe_replay_wake
                .as_ref()
                .is_some_and(|prior| prior != group)
            {
                return Err(StorageError::Backend(
                    "multiple replay groups in probe mutation".into(),
                ));
            }
            state.probe_replay_wake = Some(group.clone());
            Ok(true)
        })
    }
}
