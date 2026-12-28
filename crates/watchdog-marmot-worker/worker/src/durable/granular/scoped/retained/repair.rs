//! Durable scope for the pinned newest-first replacement repair reducer.
use super::*;
use cgka_traits::{EpochId, GroupId, MessageId, storage::GroupStorage};

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Pass {
    welcome: MessageId,
    install_epoch: EpochId,
    floor: EpochId,
    before: u64,
    through: u64,
    source_revision: u64,
    remaining: usize,
}

impl Pass {
    pub(super) fn start(session: &Session, group: &GroupId, floor: EpochId, through: u64, source_revision: u64) -> Result<Self> {
        let (welcome, install_epoch) = Self::installation(session, group)?;
        Ok(Self {
            welcome, install_epoch, floor, before: through + 1, through, source_revision,
            remaining: marmot_worker_runtime::refused_repair_allowance(),
        })
    }

    fn installation(session: &Session, group: &GroupId) -> Result<(MessageId, EpochId)> {
        let storage = session.storage();
        let state = storage.get_group(group).map_err(|error| error.to_string())?;
        let welcome = storage.invitation_admission(group).map_err(|error| error.to_string())?
            .and_then(|admission| admission.via_welcome).ok_or_else(corrupt)?;
        Ok((welcome, state.local_copy_install_epoch))
    }

    pub(super) fn reopening(&self) -> bool {
        self.remaining != 0
    }

    pub(super) fn revision(&self) -> u64 {
        self.source_revision + 1
    }

    pub(super) fn valid(&self, last: u64, revision: u64) -> bool {
        self.source_revision < revision && self.through <= last
            && self.before > 0 && self.before <= self.through + 1
            && self.remaining <= marmot_worker_runtime::refused_repair_allowance()
    }

    pub(super) fn advance(mut self, session: &Session, group: &GroupId) -> Result<Option<Self>> {
        if Self::installation(session, group)? != (self.welcome.clone(), self.install_epoch) {
            return Err("refused repair belongs to a different Welcome installation".into());
        }
        let progress = session.advance_refused_repair(group, cgka_traits::storage::RefusedRepairWindow {
            floor: self.floor, before: self.before, through: self.through,
            source_revision: self.source_revision,
            rows: if self.reopening() { self.remaining.min(4) } else { 1 },
            bytes: RECORD_LIMIT, reopen_remaining: self.remaining,
        }).map_err(|error| error.to_string())?;
        if progress.reopen_remaining < self.remaining {
            // A re-opened row is runnable because the new installation has
            // already committed. Ordinary raw ingestion defaults to parked.
            session.storage().stage_buffered_replay_wake(group).map_err(|error| error.to_string())?;
        }
        let Some(before) = progress.before else { return Ok(None) };
        self.before = before;
        self.remaining = progress.reopen_remaining;
        Ok(Some(self))
    }
}
