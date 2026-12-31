//! Durable, group-local ownership of the pinned MDK buffered replay reducer.
use super::super::live_messages::MessageRoot;
use cgka_traits::message::{MessageRecord, MessageState, StoredMessagePayload};
use cgka_traits::GroupId;
use marmot_worker_runtime::MessageMutation;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Pass {
    pub(super) after: u64,
    pub(super) through: u64,
    pub(super) revision: u64,
    pub(super) parked: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) converge: bool,
    revisit_after: Option<u64>,
}

impl Pass {
    pub(super) fn new(after: u64, through: u64, revision: u64) -> Self {
        Self {
            after,
            through,
            revision,
            parked: false,
            converge: false,
            revisit_after: None,
        }
    }

    pub(super) fn valid(self, last: u64, revision: u64) -> bool {
        self.after <= self.through
            && self.through <= last
            && self.revision <= revision
            && self.revisit_after.is_none_or(|after| after <= self.through)
    }

    pub(super) fn resume_after_convergence(&mut self, last: u64) {
        self.after = self.revisit_after.take().unwrap_or(self.after);
        self.through = self.through.max(last);
        self.parked = self.after == self.through;
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn advance(
        self,
        progress: cgka_traits::storage::BufferedReplayProgress,
        last: u64,
        revision: u64,
    ) -> Option<Self> {
        use cgka_traits::storage::BufferedReplayProgress;
        match progress {
            BufferedReplayProgress::More { after } => Some(Self {
                after,
                revision,
                ..self
            }),
            BufferedReplayProgress::Parked { after, .. } => Some(Self {
                after,
                revision,
                parked: true,
                ..self
            }),
            BufferedReplayProgress::Complete => {
                let after = self.revisit_after.unwrap_or(self.through);
                (after < last).then(|| Self::new(after, last, revision))
            }
        }
    }
}

pub(super) fn raw(row: &MessageRecord) -> bool {
    matches!(
        row.state,
        MessageState::Created | MessageState::Retryable | MessageState::PeelDeferred
    ) && StoredMessagePayload::decode(&row.payload)
        .is_ok_and(|payload| payload.as_raw_transport().is_some())
}

pub(super) fn update(
    passes: &mut BTreeMap<String, Pass>,
    ledger: &MessageRoot,
    revision: u64,
    edits: &[MessageMutation],
    wakes: &[GroupId],
    convergence: &[GroupId],
    removed: &[GroupId],
    settled_convergence: Option<&GroupId>,
) -> bool {
    let mut changed = false;
    for (ordinal, row, prior) in edits.iter().filter_map(|edit| {
        let (ordinal, row) = edit.current.as_ref()?;
        Some((*ordinal, row, edit.previous.as_ref()))
    }) {
        if removed.contains(&row.group_id)
            || !raw(row)
            || prior.is_some_and(|(previous, old)| {
                *previous == ordinal && raw(old) && old.payload == row.payload
            })
        {
            continue;
        }
        let key = hex::encode(row.group_id.as_slice());
        let last = ledger.group_last(&row.group_id);
        let pass = passes.entry(key).or_insert_with(|| {
            changed = true;
            // MDK has not released this backlog for processing yet. The raw
            // wrapper is durable, and fresh ingress can still be buffered.
            Pass { parked: true, ..Pass::new(0, last, revision) }
        });
        if ordinal <= pass.after {
            let revisit = Some(
                pass.revisit_after
                    .map_or(ordinal - 1, |after| after.min(ordinal - 1)),
            );
            if pass.revisit_after != revisit {
                pass.revisit_after = revisit;
                pass.revision = revision;
                changed = true;
            }
        }
        if settled_convergence == Some(&row.group_id) {
            pass.resume_after_convergence(last);
            pass.revision = revision;
            changed = true;
        }
    }
    for group in wakes.iter().filter(|group| !removed.contains(group)) {
        let key = hex::encode(group.as_slice());
        let last = ledger.group_last(group);
        let converge = passes.get(&key).is_some_and(|pass| pass.converge);
        if !ledger.has_buffered_replay(group) && !converge {
            changed |= passes.remove(&key).is_some();
        } else {
            passes.insert(key, Pass { converge, ..Pass::new(0, last, revision) });
            changed = true;
        }
    }
    for group in convergence.iter().filter(|group| !removed.contains(group)) {
        let key = hex::encode(group.as_slice());
        let last = ledger.group_last(group);
        let pass = passes.entry(key).or_insert_with(|| Pass::new(0, last, revision));
        pass.converge = true;
        pass.parked = false;
        changed = true;
    }
    for group in removed {
        changed |= passes.remove(&hex::encode(group.as_slice())).is_some();
    }
    changed
}
