//! Authenticated arrival index for persisted MDK message rows.
use super::{Fallible, LIMIT, Pointer, Store, display};
use marmot_worker_runtime::RecordCipher;
use cgka_traits::message::{MessageRecord, MessageState, StoredMessagePayload};
#[cfg(archive_ledger)]
use cgka_traits::storage::{BufferedReplayWindow, RefusedRepairWindow};
use cgka_traits::{GroupId, MessageId};
#[cfg(mdk_selected_queries)]
use cgka_traits::storage::StagedWelcomeTransition;
use marmot_worker_runtime::{MessageContent, MessageQuery, message_content};
#[cfg(any(archive_ledger, mdk_selected_queries))]
use marmot_worker_runtime::replacement_superseded_source_epoch;
use marmot_worker_runtime::SupersessionDraft;

const BUFFERED_REPLAY_STATES: [MessageState; 3] = [
    MessageState::Created, MessageState::Retryable, MessageState::PeelDeferred,
];

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::borrow::Borrow;
use std::collections::{BTreeMap, BTreeSet};

#[cfg(archive_ledger)]
pub(super) type Selection = cgka_traits::storage::BufferedReplayPage;

#[cfg(not(archive_ledger))]
pub(super) struct Selection {
    pub(super) records: Vec<(u64, MessageRecord)>,
    pub(super) more: bool,
}

pub(super) struct SelectorPage {
    pub(super) through: u64,
    pub(super) selection: Selection,
    pub(super) nodes: usize,
    pub(super) matched_bytes: usize,
}

const WIDTH: u8 = 16;
const DEPTH: u8 = 16;
const SEAL_OVERHEAD: usize = 30;
const NODE_BYTES: usize = 16 * 1024;
const MAX_LINK_JSON_BYTES: usize = 1016;
// Radix digits use at most two decimal characters, two quotes, a colon
// and a separator. The enclosing JSON object adds two braces.
const _: () = assert!(16 * (MAX_LINK_JSON_BYTES + 6) + 2 < NODE_BYTES);

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Link {
    point: Pointer,
    bytes: usize,
    replay: bool,
    refused_epoch: Option<u64>,
    summary: Summary,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Ledger {
    head: Option<Link>,
    last: u64,
    root_depth: u8,
    #[serde(default, skip_serializing_if = "is_zero")]
    namespace: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cutover: Option<Cutover>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    audit: Option<AuditLink>,
}

impl Default for Ledger {
    fn default() -> Self {
        Self {
            head: None,
            last: 0,
            root_depth: DEPTH - 1,
            namespace: 0,
            cutover: None,
            audit: None,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cutover {
    intent: CutoverIntent,
    source_revision: i64,
    through: u64,
    examined: u64,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(untagged)]
enum CutoverIntent {
    Replacement(SupersessionDraft),
    #[cfg(mdk_selected_queries)]
    Welcome(StagedWelcomeTransition),
    #[cfg(mdk_selected_queries)]
    TerminalDeferred { terminal_group: GroupId },
    #[cfg(mdk_selected_queries)]
    ProcessedProposals {
        proposal_group: GroupId,
        ordinals: BTreeSet<u64>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        terminal_deferred: bool,
    },
}

impl CutoverIntent {
    fn replacement(&self) -> Option<&SupersessionDraft> {
        match self {
            Self::Replacement(draft) => Some(draft),
            #[cfg(mdk_selected_queries)]
            Self::Welcome(_) | Self::TerminalDeferred { .. } | Self::ProcessedProposals { .. } => None,
        }
    }

    #[cfg(not(archive_ledger))]
    fn valid(&self, group: &str, _through: u64) -> bool {
        match self {
            Self::Replacement(draft) => draft.group.as_ref().is_some_and(|id| hex::encode(id.as_slice()) == group)
                && draft.welcome.as_slice().len() == 32
                && draft.discard_fork == (draft.before_epoch == u64::MAX),
            #[cfg(mdk_selected_queries)]
            Self::Welcome(draft) => hex::encode(draft.group.as_slice()) == group
                && matches!(draft.state, MessageState::Sent | MessageState::Failed)
                && draft.origin_commit_id.as_ref().is_none_or(|id| id.as_slice().len() == 32),
            #[cfg(mdk_selected_queries)]
            Self::TerminalDeferred { terminal_group } => hex::encode(terminal_group.as_slice()) == group,
            #[cfg(mdk_selected_queries)]
            Self::ProcessedProposals { proposal_group, ordinals, .. } => hex::encode(proposal_group.as_slice()) == group
                && ordinals.first().is_some_and(|ordinal| *ordinal != 0)
                && ordinals.last().is_some_and(|ordinal| *ordinal <= _through),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AuditLink {
    sequence: u64,
    point: Pointer,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AuditEntry {
    ordinal: u64,
    id: MessageId,
    source_epoch: u64,
    intent: SupersessionDraft,
    previous: Option<AuditLink>,
}

impl Cutover {
    fn includes(&self, ordinal: u64, revision: i64) -> bool {
        ordinal > self.examined && ordinal <= self.through && revision <= self.source_revision
    }

    fn intersects(&self, from: u64, through: u64) -> bool {
        #[cfg(mdk_selected_queries)]
        if let CutoverIntent::ProcessedProposals { ordinals, terminal_deferred: false, .. } = &self.intent {
            return ordinals.range(from..=through).next().is_some();
        }
        let _ = (from, through);
        true
    }

    fn source_epoch(&self, ordinal: u64, revision: i64, row: &MessageRecord) -> Option<u64> {
        if !self.includes(ordinal, revision) {
            return None;
        }
        #[cfg(any(archive_ledger, mdk_selected_queries))]
        { replacement_superseded_source_epoch(row, self.intent.replacement()?.before_epoch) }
        #[cfg(not(any(archive_ledger, mdk_selected_queries)))]
        { let _ = row; None }
    }

    fn project(&self, ordinal: u64, revision: i64, row: &mut MessageRecord) -> Fallible<bool> {
        #[cfg(mdk_selected_queries)]
        match &self.intent {
            CutoverIntent::Welcome(draft) => {
                return if self.includes(ordinal, revision) { draft.apply(row).map_err(display) } else { Ok(false) };
            }
            CutoverIntent::TerminalDeferred { terminal_group } => {
                if self.includes(ordinal, revision) && &row.group_id == terminal_group && row.state == MessageState::PeelDeferred {
                    row.state = MessageState::Failed;
                    row.deferred_peel = None;
                    return Ok(true);
                }
                return Ok(false);
            }
            CutoverIntent::ProcessedProposals { proposal_group, ordinals, terminal_deferred } => {
                if !self.includes(ordinal, revision) {
                    return Ok(false);
                }
                if *terminal_deferred && &row.group_id == proposal_group && row.state == MessageState::PeelDeferred {
                    row.state = MessageState::Failed;
                    row.deferred_peel = None;
                    return Ok(true);
                }
                if !ordinals.contains(&ordinal) {
                    return Ok(false);
                }
                if &row.group_id != proposal_group || !proposal_source_state(row.state)
                    || row.deferred_peel.is_some() || message_content(row).0 != MessageContent::Proposal
                {
                    return Err("processed proposal cutover does not match the live record".into());
                }
                row.state = MessageState::Processed;
                return Ok(true);
            }
            CutoverIntent::Replacement(_) => {}
        }
        if self.source_epoch(ordinal, revision, row).is_some() {
            row.state = MessageState::EpochInvalidated;
            row.deferred_peel = None;
            return Ok(true);
        }
        Ok(false)
    }

    fn might_change(&self, summary: &Summary) -> bool {
        match &self.intent {
            CutoverIntent::Replacement(draft) => summary.may_be_superseded(draft.before_epoch),
            #[cfg(mdk_selected_queries)]
            CutoverIntent::Welcome(draft) => summary.could_match(&welcome_query(draft), None, false),
            #[cfg(mdk_selected_queries)]
            CutoverIntent::TerminalDeferred { .. } => summary.state_epochs[MessageState::PeelDeferred as usize].is_some(),
            #[cfg(mdk_selected_queries)]
            CutoverIntent::ProcessedProposals { terminal_deferred, .. } =>
                (*terminal_deferred && summary.state_epochs[MessageState::PeelDeferred as usize].is_some())
                || PROPOSAL_SOURCE_STATES.iter().any(|state| {
                    summary.state_content[*state as usize] & (1 << MessageContent::Proposal as u8) != 0
                }),
        }
    }

    #[cfg(mdk_selected_queries)]
    fn might_project(&self, summary: &Summary, query: &MessageQuery) -> bool {
        match &self.intent {
            CutoverIntent::Welcome(draft) => {
                let epoch = draft.source_epoch.0;
                [MessageState::Failed, draft.state].into_iter().any(|state| {
                    query.could_match(state, epoch, epoch, MessageContent::Other, 0, 0)
                })
            }
            CutoverIntent::TerminalDeferred { .. } => terminal_deferred_might_project(summary, query),
            CutoverIntent::ProcessedProposals { terminal_deferred, .. } =>
                (*terminal_deferred && terminal_deferred_might_project(summary, query))
                || PROPOSAL_SOURCE_STATES.iter().any(|state| {
                    summary.state_epochs[*state as usize].is_some_and(|(from, through)| {
                        query.could_match(MessageState::Processed, through, from, MessageContent::Proposal, 0, u64::MAX)
                    })
                }),
            CutoverIntent::Replacement(_) => false,
        }
    }
}

#[cfg(mdk_selected_queries)]
fn terminal_deferred_might_project(summary: &Summary, query: &MessageQuery) -> bool {
    let index = MessageState::PeelDeferred as usize;
    summary.state_epochs[index].is_some_and(|(from, through)| {
        CONTENTS.into_iter().any(|content| {
            summary.state_content[index] & (1 << (content as u8)) != 0
                && query.could_match(MessageState::Failed, through, from, content, 0, u64::MAX)
        })
    })
}

#[cfg(mdk_selected_queries)]
const PROPOSAL_SOURCE_STATES: [MessageState; 3] = [
    MessageState::Created, MessageState::Retryable, MessageState::ConvergenceDeferred,
];

#[cfg(mdk_selected_queries)]
pub(in super::super) fn proposal_source_state(state: MessageState) -> bool {
    PROPOSAL_SOURCE_STATES.contains(&state)
}

#[cfg(mdk_selected_queries)]
pub(super) fn welcome_query(draft: &StagedWelcomeTransition) -> MessageQuery {
    MessageQuery {
        group: draft.group.clone(), states: vec![MessageState::Sent], after_epoch: draft.source_epoch,
        through_epoch: Some(draft.source_epoch), content: Some(marmot_worker_runtime::MessageSelection::StagedWelcome),
    }
}

const SUPERSEDED_STATES: [MessageState; 4] = [
    MessageState::Sent,
    MessageState::Created,
    MessageState::Retryable,
    MessageState::ConvergenceDeferred,
];

fn audit_path(owner: &str, position: u64) -> String {
    format!("mdk-supersession/{owner}/{position:016x}")
}

fn depth_for(ordinal: u64) -> u8 {
    u8::try_from(ordinal.leading_zeros() / 4)
        .unwrap_or(DEPTH)
        .min(DEPTH - 1)
}

type Children = BTreeMap<u8, Link>;

// Keep branch encoding bounded independently of mixed state/content history.
// The per-state record interval and per-class wire interval are conservative
// when combined. A false positive opens another authenticated branch, never
// omits a matching leaf.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Summary {
    records: usize,
    state_epochs: [Option<(u64, u64)>; 8],
    #[serde(with = "epoch_residue_codec")]
    epoch_residues: [u64; 8],
    state_content: [u8; 8],
    application_epochs: Option<(u64, u64)>,
    convergence_epochs: Option<(u64, u64)>,
    #[serde(default, rename = "rr", skip_serializing_if = "Option::is_none")]
    removed_ring_rows: Option<usize>,
    #[serde(default, rename = "nw", skip_serializing_if = "std::ops::Not::not")]
    no_staged_welcomes: bool,
}

// Fixed-width representation keeps a fully populated branch inside its
// existing physical row envelope, regardless of the residue values.
mod epoch_residue_codec {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub(super) fn serialize<S: Serializer>(bits: &[u64; 8], serializer: S) -> Result<S::Ok, S::Error> {
        let mut bytes = [0; 64];
        for (chunk, mask) in bytes.chunks_exact_mut(8).zip(bits) {
            chunk.copy_from_slice(&mask.to_le_bytes());
        }
        serializer.serialize_str(&hex::encode(bytes))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<[u64; 8], D::Error> {
        let encoded = String::deserialize(deserializer)?;
        let mut bytes = [0; 64];
        hex::decode_to_slice(encoded, &mut bytes).map_err(D::Error::custom)?;
        let mut bits = [0; 8];
        for (mask, chunk) in bits.iter_mut().zip(bytes.chunks_exact(8)) {
            *mask = u64::from_le_bytes(chunk.try_into().expect("eight-byte chunk"));
        }
        Ok(bits)
    }
}

const STATES: [MessageState; 8] = [
    MessageState::Sent,
    MessageState::Created,
    MessageState::Processed,
    MessageState::Failed,
    MessageState::Retryable,
    MessageState::ConvergenceDeferred,
    MessageState::PeelDeferred,
    MessageState::EpochInvalidated,
];
const CONTENTS: [MessageContent; 5] = [
    MessageContent::Unclassified,
    MessageContent::Other,
    MessageContent::Application,
    MessageContent::Proposal,
    MessageContent::Commit,
];

fn union(target: &mut Option<(u64, u64)>, source: Option<(u64, u64)>) {
    if let Some((from, through)) = source {
        *target = Some(target.map_or((from, through), |(low, high)| {
            (from.min(low), through.max(high))
        }));
    }
}

impl Summary {
    fn row(row: &MessageRecord) -> Self {
        let (content, epoch) = message_content(row);
        let mut summary = Self { records: 1, ..Self::default() };
        summary.state_epochs[row.state as usize] = Some((row.epoch.0, row.epoch.0));
        summary.epoch_residues[row.state as usize] = 1 << (row.epoch.0 % 64);
        summary.state_content[row.state as usize] = 1 << (content as u8);
        #[cfg(mdk_selected_queries)]
        if summary.may_hold_removed_ring_rows() {
            summary.removed_ring_rows = Some(usize::from(cgka_traits::storage::removed_ring_candidate(row)));
        }
        #[cfg(mdk_selected_queries)]
        if summary.staged_welcome_candidates() {
            summary.no_staged_welcomes = !cgka_traits::storage::staged_welcome_candidate(row);
        }
        match content {
            MessageContent::Application => summary.application_epochs = Some((epoch, epoch)),
            MessageContent::Commit | MessageContent::Proposal => {
                summary.convergence_epochs = Some((epoch, epoch))
            }
            _ => (),
        }
        summary
    }

    fn could_match(
        &self,
        query: &MessageQuery,
        cutover_epoch: Option<u64>,
        fully_covered: bool,
    ) -> bool {
        #[cfg(mdk_selected_queries)]
        if query.selects_staged_welcomes() && self.no_staged_welcomes {
            return false;
        }
        STATES.into_iter().any(|state| {
            let Some((from, through)) = self.state_epochs[state as usize] else {
                return false;
            };
            let lo = from.max(query.after_epoch.0);
            let hi = query.through_epoch.map_or(through, |epoch| through.min(epoch.0));
            // A residue may collide with a later epoch, but a missing bit is
            // a proof that this state has no row at that epoch. Use the same
            // original stored epochs for both sides of a logical cutover.
            if lo > hi || (hi - lo < 63 &&
                self.epoch_residues[state as usize] &
                   ((1_u64 << (hi - lo + 1)) - 1).rotate_left((lo % 64) as u32) == 0)
            {
                return false;
            }
            CONTENTS.into_iter().any(|content| {
                if self.state_content[state as usize] & (1 << (content as u8)) == 0 {
                    return false;
                }
                let (low, high) = match content {
                    MessageContent::Application => self.application_epochs,
                    MessageContent::Commit | MessageContent::Proposal => self.convergence_epochs,
                    _ => None,
                }
                .unwrap_or((0, u64::MAX));
                let possible = cutover_epoch.is_some_and(|epoch| {
                    SUPERSEDED_STATES.contains(&state)
                        && (content == MessageContent::Unclassified
                            || (content == MessageContent::Commit && low < epoch))
                });
                let invalidated = possible
                    && fully_covered
                    && content == MessageContent::Commit
                    && cutover_epoch.is_some_and(|epoch| high < epoch);
                // Keep each source state's epoch interval separate. Merging
                // projected states can fill a hole in the exact epoch range.
                (!invalidated && query.could_match(state, through, from, content, low, high))
                    || (possible
                        && query.could_match(
                            MessageState::EpochInvalidated,
                            through,
                            from,
                            content,
                            low,
                            high,
                        ))
            })
        })
    }

    fn may_be_superseded(&self, before_epoch: u64) -> bool {
        let plausible_commit = self
            .convergence_epochs
            .is_some_and(|(lo, _)| lo < before_epoch);
        SUPERSEDED_STATES.into_iter().any(|state| {
            let bits = self.state_content[state as usize];
            (bits & (1 << MessageContent::Unclassified as u8)) != 0
                || (plausible_commit && (bits & (1 << MessageContent::Commit as u8)) != 0)
        })
    }

    fn all_replay_rows_are_old_commits(&self, before_epoch: u64) -> bool {
        self.convergence_epochs
            .is_some_and(|(_, high)| high < before_epoch)
            && BUFFERED_REPLAY_STATES.into_iter().all(|state| {
                let content = self.state_content[state as usize];
                content == 0
                    || (SUPERSEDED_STATES.contains(&state)
                        && content == 1 << (MessageContent::Commit as u8))
            })
    }

    fn may_hold_removed_ring_rows(&self) -> bool {
        self.state_content[MessageState::Retryable as usize] & (1 << MessageContent::Other as u8) != 0
    }

    fn removed_ring_count(&self) -> Option<usize> {
        if self.may_hold_removed_ring_rows() { self.removed_ring_rows } else { Some(0) }
    }

    fn staged_welcome_candidates(&self) -> bool {
        let bits = self.state_content[MessageState::Sent as usize];
        bits & ((1 << MessageContent::Other as u8) | (1 << MessageContent::Unclassified as u8)) != 0
    }

    fn merge(&mut self, other: &Self) {
        if self.may_hold_removed_ring_rows() || other.may_hold_removed_ring_rows() {
            self.removed_ring_rows = self.removed_ring_count().zip(other.removed_ring_count())
                .and_then(|(left, right)| left.checked_add(right));
        }
        let left = self.staged_welcome_candidates();
        let right = other.staged_welcome_candidates();
        self.no_staged_welcomes = (left || right)
            && (!left || self.no_staged_welcomes)
            && (!right || other.no_staged_welcomes);
        self.records = self.records.saturating_add(other.records);
        for state in 0..STATES.len() {
            union(&mut self.state_epochs[state], other.state_epochs[state]);
            self.epoch_residues[state] |= other.epoch_residues[state];
            self.state_content[state] |= other.state_content[state];
        }
        union(&mut self.application_epochs, other.application_epochs);
        union(&mut self.convergence_epochs, other.convergence_epochs);
    }
}

fn summarize(children: &Children) -> Summary {
    let mut result = Summary::default();
    for child in children.values() {
        result.merge(&child.summary);
    }
    result
}

#[cfg(archive_ledger)]
pub(super) fn maximum_node_encoding() -> Fallible<usize> {
    let epochs = Some((u64::MAX, u64::MAX));
    let largest = Link {
        point: Pointer {
            revision: i64::MAX,
            digest: [u8::MAX; 32],
        },
        bytes: LIMIT + SEAL_OVERHEAD,
        replay: false,
        refused_epoch: Some(u64::MAX),
        summary: Summary {
            records: usize::MAX,
            state_epochs: [epochs; 8],
            epoch_residues: [u64::MAX; 8],
            state_content: [31; 8],
            application_epochs: epochs,
            convergence_epochs: epochs,
            removed_ring_rows: Some(usize::MAX),
            no_staged_welcomes: true,
        },
    };
    let children: Children = (0..WIDTH).map(|digit| (digit, largest.clone())).collect();
    if serde_json::to_vec(&largest).map_err(display)?.len() > MAX_LINK_JSON_BYTES {
        return Err("largest selector child exceeds its encoded bound".into());
    }
    let bytes = serde_json::to_vec(&children).map_err(display)?.len();
    if bytes > NODE_BYTES {
        return Err("largest mixed message selector node exceeds its envelope".into());
    }
    Ok(bytes)
}

fn eligible(record: &MessageRecord) -> bool {
    BUFFERED_REPLAY_STATES.contains(&record.state)
}

fn refused_raw_epoch(record: &MessageRecord) -> Option<u64> {
    (record.state == MessageState::Failed
        && StoredMessagePayload::decode(&record.payload)
            .is_ok_and(|payload| payload.as_raw_transport().is_some()))
    .then_some(record.epoch.0)
}

fn check_leaf(row: &MessageRecord, link: &Link, group: &GroupId) -> Fallible<()> {
    let mut expected = Summary::row(row);
    if link.summary.removed_ring_rows.is_none() {
        // Existing MWIL nodes omit this classification. They cannot certify
        // a raw count, even when their other summary fields still match.
        expected.removed_ring_rows = None;
    }
    if !link.summary.no_staged_welcomes {
        // A legacy node without this exclusion remains a valid conservative witness.
        expected.no_staged_welcomes = false;
    }
    if &row.group_id != group
        || eligible(row) != link.replay
        || refused_raw_epoch(row) != link.refused_epoch
        || link.summary != expected
    {
        return Err("message differs from the selector commitment".into());
    }
    Ok(())
}

fn is_zero(number: &u64) -> bool {
    *number == 0
}

pub(super) fn group_owner(cipher: impl Borrow<RecordCipher>, group: &GroupId) -> Fallible<String> {
    cipher.borrow().operation_key(&format!("mdk-messages\0{}", hex::encode(group.as_slice())))
        .map_err(display)
}

fn path(owner: &str, position: u64, depth: u8) -> String {
    if depth == DEPTH {
        return format!("mdk-message/{owner}/{position:016x}");
    }
    let prefix = format!("{position:016x}");
    format!("mdk-selector/{owner}/{}", &prefix[..usize::from(depth)])
}

fn read<T: serde::de::DeserializeOwned>(
    db: &mut Store<'_>,
    name: &str,
    link: &Link,
    limit: usize,
) -> Fallible<T> {
    if link.bytes < SEAL_OVERHEAD || link.bytes > limit + SEAL_OVERHEAD {
        return Err("message ledger byte commitment exceeds its envelope".into());
    }
    let compact = Store::compact(name);
    let (revision, sealed) = db
        .raw_bounded(name, link.bytes + usize::from(compact))?
        .ok_or("message ledger link is missing")?;
    if (!compact && sealed.len() != link.bytes)
        || revision != link.point.revision
        || Sha256::digest(&sealed)[..] != link.point.digest
    {
        return Err("message ledger link conflicts with authority".into());
    }
    let logical_len = link.bytes - SEAL_OVERHEAD;
    db.decode_bounded(name, revision, &sealed, logical_len, Some(logical_len))
}

fn write<T: Serialize>(
    db: &mut Store<'_>,
    name: &str,
    revision: i64,
    value: &T,
    replay: bool,
    refused_epoch: Option<u64>,
    limit: usize,
    summary: Summary,
) -> Fallible<Link> {
    let size = serde_json::to_vec(value).map_err(display)?.len();
    if size > limit {
        return Err("message ledger record exceeds its envelope".into());
    }
    Ok(Link {
        point: db.write(name, revision, value)?,
        bytes: size + SEAL_OVERHEAD,
        replay,
        refused_epoch,
        summary,
    })
}

fn branch(db: &mut Store<'_>, name: &str, link: &Link) -> Fallible<Children> {
    let children: Children = read(db, name, link, NODE_BYTES)?;
    if children.is_empty()
        || children.keys().any(|&digit| digit >= WIDTH)
        || children
            .values()
            .any(|child| child.point.revision > link.point.revision)
        || children.values().any(|child| child.replay) != link.replay
        || children
            .values()
            .filter_map(|child| child.refused_epoch)
            .max()
            != link.refused_epoch
        || summarize(&children) != link.summary
    {
        return Err("invalid message selector branch".into());
    }
    Ok(children)
}

impl Ledger {
    pub(super) fn owner(&self, cipher: impl Borrow<RecordCipher>, group: &GroupId) -> Fallible<String> {
        if self.namespace == 0 {
            return group_owner(cipher, group);
        }
        cipher.borrow().operation_key(&format!("mdk-image-messages\0{}\0{}", self.namespace, hex::encode(group.as_slice())))
            .map_err(display)
    }

    pub(super) fn namespaced(namespace: u64) -> Self {
        Self { namespace, ..Self::default() }
    }

    pub(super) fn namespace(&self) -> u64 {
        self.namespace
    }

    pub(super) fn len(&self) -> usize {
        self.head.as_ref().map_or(0, |head| head.summary.records)
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn removed_ring_eviction(
        &self, db: &mut Store<'_>, group: &GroupId, minimum: usize, excluded: &BTreeSet<u64>,
    ) -> Fallible<Option<Option<(u64, MessageRecord)>>> {
        let Some(head) = &self.head else { return Ok(Some(None)) };
        let Some(count) = head.summary.removed_ring_count() else { return Ok(None) };
        let count = count.checked_sub(excluded.len()).ok_or("invalid removed-copy ring overlay")?;
        if count == 0 || count < minimum {
            return Ok(Some(None));
        }
        // More exclusions could require many distinct paths. Let the usual
        // bounded continuation carry that work instead.
        if excluded.len() > 8 {
            return Ok(None);
        }
        if self.root_depth >= DEPTH {
            return Err("invalid removed-copy ring authority depth".into());
        }
        let mut walk = RingOldest {owner: self.owner(db.cipher()?, group)?, excluded, remaining: 256};
        let Some(ordinal) = walk.seek(db, head, 0, self.root_depth)? else {
            return Err("removed-copy ring count has no matching row".into());
        };
        let row = self.point(db, group, ordinal)?
            .filter(cgka_traits::storage::removed_ring_candidate).ok_or("invalid removed-copy ring witness")?;
        Ok(Some(Some((ordinal, row))))
    }

    #[cfg(not(archive_ledger))]
    pub(super) fn validate_live(&self, last: u64, revision: u64, group: &str) -> Fallible<()> {
        if (!cfg!(mdk_selected_queries) && (self.cutover.is_some() || self.audit.is_some()))
            || self.namespace > revision || self.last > last || self.root_depth >= DEPTH
            || self.cutover.as_ref().is_some_and(|cutover| {
                u64::try_from(cutover.source_revision).map_or(true, |source| source >= revision)
                    || cutover.examined > cutover.through || cutover.through > self.last
                    || !cutover.intent.valid(group, cutover.through)
            })
        {
            return Err("unsupported live message ledger state".into());
        }
        Ok(())
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn inherit_audit(&mut self, source: &mut Ledger) {
        self.audit = source.audit.take();
    }

    pub(super) fn has_buffered_replay(&self) -> bool {
        self.head.as_ref().is_some_and(|head| head.replay)
    }

    pub(super) fn last(&self) -> u64 {
        self.last
    }

    pub(super) fn advance_to(&mut self, ordinal: u64) -> Fallible<()> {
        if ordinal < self.last || ordinal > i64::MAX as u64 {
            return Err("invalid message insertion high-water mark".into());
        }
        self.last = ordinal;
        Ok(())
    }

#[cfg(archive_ledger)]
    pub(super) fn cutover_pending(&self) -> bool {
        self.cutover.is_some()
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn cutover_revision(&self) -> Option<u64> {
        self.cutover.as_ref().and_then(|cutover| u64::try_from(cutover.source_revision).ok())
    }

    #[cfg(any(archive_ledger, mdk_selected_queries))]
    pub(super) fn begin_cutover(
        &mut self,
        source_revision: i64,
        intent: SupersessionDraft,
    ) -> Fallible<()> {
        if self.cutover.is_some()
            || intent.discard_fork != (intent.before_epoch == u64::MAX)
            || intent.welcome.as_slice().is_empty()
        {
            return Err("invalid or already pending replacement cutover".into());
        }
        self.begin_projection(source_revision, CutoverIntent::Replacement(intent))?;
        Ok(())
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn begin_welcome_transition(&mut self, source_revision: i64, draft: StagedWelcomeTransition) -> Fallible<()> {
        self.begin_projection(source_revision, CutoverIntent::Welcome(draft))
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn begin_deferred_retirement(&mut self, source_revision: i64, terminal_group: GroupId) -> Fallible<()> {
        self.begin_projection(source_revision, CutoverIntent::TerminalDeferred { terminal_group })
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn begin_processed_proposals(
        &mut self, source_revision: i64, group: GroupId, ordinals: BTreeSet<u64>, terminal_deferred: bool,
    ) -> Fallible<()> {
        if ordinals.first().is_none_or(|ordinal| *ordinal == 0)
            || ordinals.last().is_some_and(|ordinal| *ordinal > self.last)
        {
            return Err("invalid processed proposal cutover ordinals".into());
        }
        self.begin_projection(source_revision, CutoverIntent::ProcessedProposals {
            proposal_group: group, ordinals, terminal_deferred,
        })
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn projection_pending(&self) -> bool {
        self.cutover.is_some()
    }

    #[cfg(any(archive_ledger, mdk_selected_queries))]
    fn begin_projection(&mut self, source_revision: i64, intent: CutoverIntent) -> Fallible<()> {
        if self.cutover.is_some() {
            return Err("message cutover is already pending".into());
        }
        self.cutover = Some(Cutover { intent, source_revision, through: self.last, examined: 0 });
        Ok(())
    }

    fn write_audit(
        &mut self,
        db: &mut Store<'_>,
        owner: &str,
        revision: i64,
        ordinal: u64,
        id: &MessageId,
        source_epoch: u64,
        intent: SupersessionDraft,
    ) -> Fallible<()> {
        let sequence = self
            .audit
            .as_ref()
            .map_or(0, |tip| tip.sequence)
            .checked_add(1)
            .ok_or("replacement forensic sequence exhausted")?;
        let name = audit_path(owner, sequence);
        if db.raw_bounded(&name, 2048)?.is_some() {
            return Err("unreferenced supersession forensic row".into());
        }
        let previous = self.audit.clone();
        let point = db.write(
            &name,
            revision,
            &AuditEntry {
                ordinal,
                id: id.clone(),
                source_epoch,
                intent,
                previous,
            },
        )?;
        self.audit = Some(AuditLink { sequence, point });
        Ok(())
    }

    #[cfg(archive_ledger)]
    pub(super) fn latest_audit(
        &self,
        db: &mut Store<'_>,
        group: &GroupId,
    ) -> Fallible<serde_json::Value> {
        let Some(tip) = &self.audit else {
            return Ok(serde_json::Value::Null);
        };
        let name = audit_path(&group_owner(db.cipher()?, group)?, tip.sequence);
        let entry: AuditEntry = db.read_point(&tip.point, &name)?;
        Ok(
            serde_json::json!({"count":tip.sequence,"lastID":hex::encode(entry.id.as_slice()),
            "lastOrdinal":entry.ordinal,"lastSourceEpoch":entry.source_epoch,
            "welcome":hex::encode(entry.intent.welcome.as_slice()),"discardFork":entry.intent.discard_fork}),
        )
    }

    /// Logical state is already committed. This only rewrites the selected
    /// pre-cutover versions and advances an authenticated examination cursor.
    #[cfg(any(archive_ledger, mdk_selected_queries))]
    pub(super) fn materialize_cutover(
        &mut self,
        db: &mut Store<'_>,
        group: &GroupId,
        revision: i64,
    ) -> Fallible<(usize, usize)> {
        let Some(cutover) = self.cutover.as_ref() else {
            return Ok((0, 0));
        };
        let through = cutover.through;
        let examined = cutover.examined;
        let owner = self.owner(db.cipher()?, group)?;
        let mut query = Query::new(
            &owner,
            group,
            QueryBounds {
                first: examined + 1,
                last: through,
                rows: 4,
                bytes: 256 * 1024,
                refused_floor: None,
                refused_source_revision: None,
                message_query: None,
                excluded: None,
            },
            Some(cutover),
            true,
        );
        if let Some(head) = self.head.as_ref().filter(|_| examined < through) {
            query.visit(db, head, 0, self.root_depth)?;
        }
        let count = query.result.records.len();
        let nodes = query.proof_nodes;
        let next = if query.result.more {
            query.examined_through
        } else {
            through
        };
        if query.result.more && next <= examined {
            return Err("replacement sweep did not advance".into());
        }
        for (ordinal, row) in query.result.records {
            let id = row.id.clone();
            self.edit(db, revision, group, ordinal, Some(&id), Some(&row))?;
        }
        if next == through {
            self.cutover = None;
        } else {
            self.cutover.as_mut().expect("active cutover").examined = next;
        }
        Ok((count, nodes))
    }

    pub(super) fn edit(
        &mut self,
        db: &mut Store<'_>,
        revision: i64,
        group: &GroupId,
        ordinal: u64,
        expected: Option<&MessageId>,
        replacement: Option<&MessageRecord>,
    ) -> Fallible<()> {
        if ordinal == 0
            || replacement.is_some_and(|row| &row.group_id != group)
            || expected
                .zip(replacement)
                .is_some_and(|(id, row)| id != &row.id)
        {
            return Err("invalid scoped message change".into());
        }
        let owner = self.owner(db.cipher()?, group)?;
        let supersession = self.cutover.as_ref()
            .filter(|cutover| expected.is_some() && ordinal > cutover.examined && ordinal <= cutover.through)
            .and_then(|cutover| Some((cutover, cutover.intent.replacement()?)));
        if let Some((cutover, intent)) = supersession {
            let (prior_revision, prior) = self
                .physical_point(db, group, ordinal)?
                .ok_or("replacement write-through lost physical preimage")?;
            if expected != Some(&prior.id) {
                return Err("replacement write-through preimage conflict".into());
            }
            if let Some(epoch) = cutover.source_epoch(ordinal, prior_revision, &prior) {
                let audit_owner = group_owner(db.cipher()?, group)?;
                self.write_audit(
                    db,
                    &audit_owner,
                    revision,
                    ordinal,
                    &prior.id,
                    epoch,
                    intent.clone(),
                )?;
            }
        }
        let change = Change {
            owner: &owner,
            group,
            revision,
            ordinal,
            expected,
            replacement,
        };
        let required = depth_for(ordinal);
        while self.root_depth > required {
            self.root_depth -= 1;
            if let Some(old) = self.head.take() {
                let name = path(&owner, 0, self.root_depth);
                if db.raw_bounded(&name, NODE_BYTES + SEAL_OVERHEAD)?.is_some() {
                    return Err("unreferenced parent during message selector expansion".into());
                }
                let children = BTreeMap::from([(0, old)]);
                let old = &children[&0];
                self.head = Some(write(
                    db,
                    &name,
                    revision,
                    &children,
                    old.replay,
                    old.refused_epoch,
                    NODE_BYTES,
                    old.summary.clone(),
                )?);
            }
        }
        self.head = change.apply(db, self.root_depth, self.head.as_ref())?;
        Ok(())
    }

    pub(super) fn point(
        &self,
        db: &mut Store<'_>,
        group: &GroupId,
        ordinal: u64,
    ) -> Fallible<Option<MessageRecord>> {
        let Some((revision, mut row)) = self.physical_point(db, group, ordinal)? else {
            return Ok(None);
        };
        if let Some(cutover) = &self.cutover {
            cutover.project(ordinal, revision, &mut row)?;
        }
        Ok(Some(row))
    }

    fn physical_point(
        &self,
        db: &mut Store<'_>,
        group: &GroupId,
        ordinal: u64,
    ) -> Fallible<Option<(i64, MessageRecord)>> {
        let owner = self.owner(db.cipher()?, group)?;
        let mut current = self.head.clone();
        if ordinal == 0 || depth_for(ordinal) < self.root_depth {
            if db.raw(&path(&owner, ordinal, DEPTH))?.is_some() {
                return Err("unreferenced message outside the ordered selector range".into());
            }
            return Ok(None);
        }
        for depth in self.root_depth..DEPTH {
            let name = path(&owner, ordinal, depth);
            let Some(link) = current else {
                if db.raw(&name)?.is_some() || db.raw(&path(&owner, ordinal, DEPTH))?.is_some() {
                    return Err("unreferenced message ledger point".into());
                }
                return Ok(None);
            };
            let shift = 4 * (DEPTH - depth - 1);
            let digit = ((ordinal >> shift) & 15) as u8;
            current = branch(db, &name, &link)?.remove(&digit);
        }
        let name = path(&owner, ordinal, DEPTH);
        match current {
            Some(link) => {
                let row: MessageRecord = read(db, &name, &link, LIMIT)?;
                check_leaf(&row, &link, group)?;
                if ordinal == 0 || ordinal > self.last {
                    return Err("invalid scoped message point".into());
                }
                Ok(Some((link.point.revision, row)))
            }
            None if db.raw(&name)?.is_none() => Ok(None),
            None => Err("unreferenced message ledger row".into()),
        }
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn detach(&mut self) {
        // Cleanup deletes the old representation. It does not materialize
        // pending canonical dispositions after the group ceased to be live.
        self.cutover = None;
    }

    #[cfg(mdk_selected_queries)]
    fn all_messages(&self, db: &mut Store<'_>, group: &GroupId, after: u64, rows: usize, nodes: usize) -> Fallible<SelectorPage> {
        let owner = self.owner(db.cipher()?, group)?;
        let query = MessageQuery {group: group.clone(), states: Vec::new(), after_epoch: cgka_traits::EpochId(0),
            through_epoch: None, content: None};
        let mut walk = Query::new(&owner, group, QueryBounds {
            first: after.saturating_add(1), last: self.last, rows, bytes: LIMIT + SEAL_OVERHEAD, refused_floor: None,
            refused_source_revision: None, message_query: Some(&query), excluded: None,
        }, self.cutover.as_ref(), false);
        walk.page_proof_nodes = Some(nodes);
        if let Some(head) = self.head.as_ref().filter(|_| after < self.last) {
            walk.visit(db, head, 0, self.root_depth)?;
        }
        let through = if walk.result.more { walk.examined_through } else { self.last };
        if through <= after && walk.result.more {
            return Err("message image page did not advance".into());
        }
        Ok(SelectorPage { through, selection: walk.result, nodes: walk.proof_nodes, matched_bytes: walk.matched_bytes })
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn terminal_page(&self, db: &mut Store<'_>, group: &GroupId) -> Fallible<Vec<(u64, MessageRecord)>> {
        let page = self.all_messages(db, group, 0, 8, 64)?.selection;
        if self.head.is_some() && page.records.is_empty() {
            return Err("terminal message page did not advance".into());
        }
        Ok(page.records)
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn image_messages(&self, db: &mut Store<'_>, group: &GroupId) -> Fallible<Vec<(u64, MessageRecord)>> {
        // A complete single-record image is limited by its existing byte
        // envelope. Ordinary selector result limits do not describe an image.
        let result = self.all_messages(db, group, 0, usize::MAX, 256)?.selection;
        if result.more || result.records.len() != self.len() {
            return Err("full image requires bounded staging".into());
        }
        Ok(result.records)
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn image_page(&self, db: &mut Store<'_>, group: &GroupId, after: u64) -> Fallible<SelectorPage> {
        self.all_messages(db, group, after, 8, 64)
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn drain_terminal_audit(&mut self, db: &mut Store<'_>, group: &GroupId) -> Fallible<bool> {
        let owner = group_owner(db.cipher()?, group)?;
        for _ in 0..8 {
            let Some(tip) = self.audit.as_ref() else { return Ok(true) };
            let name = audit_path(&owner, tip.sequence);
            let (revision, bytes) = db.raw(&name)?.ok_or("missing detached audit entry")?;
            if revision != tip.point.revision || Sha256::digest(&bytes)[..] != tip.point.digest {
                return Err("detached audit entry conflicts with the authority".into());
            }
            let row: AuditEntry = db.decode_bounded(&name, revision, &bytes, LIMIT, None)?;
            if tip.sequence == 0 || row.intent.group.as_ref() != Some(group)
                || row.previous.as_ref().map_or(0, |row| row.sequence) != tip.sequence - 1
            {
                return Err("invalid detached audit chain".into());
            }
            db.remove_ledger_row(&name)?;
            self.audit = row.previous;
        }
        Ok(self.audit.is_none())
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn buffered_page(
        &self,
        db: &mut Store<'_>,
        group: &GroupId,
        window: cgka_traits::storage::BufferedReplayWindow,
    ) -> Fallible<cgka_traits::storage::BufferedReplayPage> {
        window.validate().map_err(display)?;
        let owner = self.owner(db.cipher()?, group)?;
        let through = window.through.min(self.last);
        let mut walk = Query::new(&owner, group, QueryBounds {
            first: window.after.saturating_add(1), last: through, rows: window.rows,
            bytes: window.bytes, refused_floor: None, refused_source_revision: None,
            message_query: None, excluded: None,
        }, self.cutover.as_ref(), false);
        walk.page_proof_nodes = Some(256);
        if let Some(head) = self.head.as_ref().filter(|_| window.after < through) {
            walk.visit(db, head, 0, self.root_depth)?;
        }
        Ok(cgka_traits::storage::BufferedReplayPage {
            examined_through: if walk.result.more { walk.examined_through } else { window.through },
            more: walk.result.more, records: walk.result.records,
        })
    }

    #[cfg(archive_ledger)]
    pub(super) fn page(
        &self,
        db: &mut Store<'_>,
        group: &GroupId,
        window: BufferedReplayWindow,
    ) -> Fallible<Selection> {
        window.validate().map_err(display)?;
        if window.through > self.last {
            return Err("message replay window exceeds the committed arrival ceiling".into());
        }
        self.select(
            db,
            group,
            QueryBounds {
                first: window.after + 1,
                last: window.through,
                rows: window.rows,
                bytes: window.bytes,
                refused_floor: None,
                refused_source_revision: None,
                message_query: None,
                excluded: None,
            },
        )
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn repair_page(
        &self, db: &mut Store<'_>, group: &GroupId, window: cgka_traits::storage::RefusedRepairWindow,
    ) -> Fallible<cgka_traits::storage::RefusedRepairPage> {
        if window.before == 0 || window.through > self.last || window.source_revision > db.revision {
            return Err("invalid live refused repair scope".into());
        }
        let owner = self.owner(db.cipher()?, group)?;
        let last = window.through.min(window.before - 1);
        let mut walk = Query::new(&owner, group, QueryBounds {
            first: 1, last, rows: window.rows, bytes: window.bytes,
            refused_floor: Some(window.floor.0),
            refused_source_revision: Some(i64::try_from(window.source_revision).map_err(display)?),
            message_query: None, excluded: None,
        }, self.cutover.as_ref(), false);
        walk.page_proof_nodes = Some(256);
        if let Some(head) = self.head.as_ref().filter(|_| last > 0) {
            walk.visit(db, head, 0, self.root_depth)?;
        }
        Ok(cgka_traits::storage::RefusedRepairPage {
            records: walk.result.records, before: walk.resume_before,
        })
    }

    #[cfg(archive_ledger)]
    pub(super) fn refused_page(
        &self,
        db: &mut Store<'_>,
        group: &GroupId,
        window: RefusedRepairWindow,
        source_revision: Option<i64>,
    ) -> Fallible<Selection> {
        if window.before == 0
            || window.through > self.last
            || window.rows == 0
            || window.rows > 64
            || window.bytes == 0
        {
            return Err("invalid refused repair window".into());
        }
        self.select(
            db,
            group,
            QueryBounds {
                first: 1,
                last: window.through.min(window.before - 1),
                rows: window.rows,
                bytes: window.bytes,
                refused_floor: Some(window.floor.0),
                refused_source_revision: source_revision,
                message_query: None,
                excluded: None,
            },
        )
    }

    #[cfg(archive_ledger)]
    pub(super) fn has_replay_after(
        &self,
        db: &mut Store<'_>,
        group: &GroupId,
        after: u64,
    ) -> Fallible<bool> {
        if after >= self.last {
            return Ok(false);
        }
        let page = self.select(
            db,
            group,
            QueryBounds {
                first: after + 1,
                last: self.last,
                rows: 1,
                bytes: LIMIT + SEAL_OVERHEAD,
                refused_floor: None,
                refused_source_revision: None,
                message_query: None,
                excluded: None,
            },
        )?;
        if page.records.is_empty() && page.more {
            return Err("replay existence proof does not cover the remaining range".into());
        }
        Ok(!page.records.is_empty())
    }

    /// Reauthenticate the examined prefix against the current group view.
    /// A later append can alter the ancestors while leaving every fully
    /// covered subtree unchanged. Only the path crossing the boundary opens.
    pub(super) fn prefix_commitment(
        &self,
        db: &mut Store<'_>,
        group: &GroupId,
        through: u64,
    ) -> Fallible<([u8; 32], usize)> {
        if through > self.last || self.root_depth >= DEPTH {
            return Err("selector source changed; restart on the current group view".into());
        }
        let owner = self.owner(db.cipher()?, group)?;
        let mut hash = Sha256::new();
        hash.update(b"marmot-selector-prefix-v1");
        hash.update(through.to_be_bytes());
        hash.update(serde_json::to_vec(&self.cutover).map_err(display)?);
        let mut proof = PrefixProof { owner: &owner, through, hash, nodes: 0 };
        if let Some(head) = &self.head {
            proof.visit(db, head, 0, self.root_depth)?;
        }
        Ok((proof.hash.finalize().into(), proof.nodes))
    }

    /// One prefix of an ascending typed query. The caller must bind `after`
    /// to the same committed ledger and predicate before continuing.
    pub(super) fn typed_page(
        &self,
        db: &mut Store<'_>,
        query: &MessageQuery,
        after: u64,
        excluded: Option<&BTreeSet<u64>>,
        exists: bool,
    ) -> Fallible<SelectorPage> {
        if after > self.last {
            return Err("selector checkpoint exceeds its arrival ceiling".into());
        }
        let owner = self.owner(db.cipher()?, &query.group)?;
        let mut walk = Query::new(&owner, &query.group, QueryBounds {
            first: after.saturating_add(1),
            last: self.last,
            rows: if exists { 1 } else { 64 },
            bytes: 512 * 1024 + SEAL_OVERHEAD,
            refused_floor: None,
            refused_source_revision: None,
            message_query: Some(query),
            excluded,
        }, self.cutover.as_ref(), false);
        // Reserve one boundary path each for checking the old and new
        // prefixes. The traversal and both proofs together stay within 256.
        walk.page_proof_nodes = Some(256 - 2 * usize::from(DEPTH));
        if let Some(head) = &self.head {
            if self.root_depth >= DEPTH {
                return Err("invalid ordered selector authority depth".into());
            }
            if after < self.last {
                walk.visit(db, head, 0, self.root_depth)?;
            }
        }
        let through = if walk.result.more { walk.examined_through } else { self.last };
        if walk.result.more && through <= after {
            return Err("selector page did not advance".into());
        }
        Ok(SelectorPage {
            through,
            selection: walk.result,
            nodes: walk.proof_nodes,
            matched_bytes: walk.matched_bytes,
        })
    }

    #[cfg(archive_ledger)]
    pub(super) fn complete_selection(
        &self,
        db: &mut Store<'_>,
        query: &MessageQuery,
        excluded: &BTreeSet<u64>,
    ) -> Fallible<Vec<(u64, MessageRecord)>> {
        let page = self.select(
            db,
            &query.group,
            QueryBounds {
                first: 1,
                last: self.last,
                rows: 64,
                bytes: 512 * 1024 + SEAL_OVERHEAD,
                refused_floor: None,
                refused_source_revision: None,
                message_query: Some(query),
                excluded: Some(excluded),
            },
        )?;
        if page.more {
            return Err("complete MDK selector exceeds its operation envelope".into());
        }
        Ok(page.records)
    }

    #[cfg(archive_ledger)]
    pub(super) fn witness(
        &self,
        db: &mut Store<'_>,
        query: &MessageQuery,
        excluded: &BTreeSet<u64>,
    ) -> Fallible<Vec<(u64, MessageRecord)>> {
        let page = self.select(
            db,
            &query.group,
            QueryBounds {
                first: 1,
                last: self.last,
                rows: 1,
                bytes: LIMIT + SEAL_OVERHEAD,
                refused_floor: None,
                refused_source_revision: None,
                message_query: Some(query),
                excluded: Some(excluded),
            },
        )?;
        if page.records.is_empty() && page.more {
            return Err("message existence proof does not cover the remaining range".into());
        }
        Ok(page.records)
    }

    #[cfg(archive_ledger)]
    pub(super) fn check_faults(
        &self,
        db: &mut Store<'_>,
        group: &GroupId,
        window: BufferedReplayWindow,
        revision: i64,
    ) -> Fallible<serde_json::Value> {
        let first = self
            .page(db, group, window)?
            .records
            .into_iter()
            .next()
            .ok_or("no dynamic replay record to qualify")?;
        let owner = self.owner(db.cipher()?, group)?;
        let name = path(&owner, first.0, DEPTH);
        let mut cases = Vec::new();
        for remove in [true, false] {
            let mutation = db.sql.transaction(|| {
                if remove {
                    db.sql
                        .exec(
                            "DELETE FROM probe_record WHERE name=?",
                            vec![name.as_str().into()],
                        )
                        .map_err(display)?;
                } else {
                    db.write(&name, revision + 1, &first.1)?;
                }
                let failed = self
                    .page(db, group, window)
                    .err()
                    .ok_or("altered matching row was accepted")?;
                let expected = if remove {
                    "message ledger link is missing"
                } else {
                    "message ledger link conflicts with authority"
                };
                if failed != expected {
                    return Err(failed);
                }
                Err::<(), String>("revert isolated corruption".into())
            });
            if mutation.as_ref().err().map(String::as_str) != Some("revert isolated corruption") {
                return Err(mutation
                    .err()
                    .unwrap_or_else(|| "corruption probe unexpectedly committed".into()));
            }
            cases.push(if remove {
                "omitted-matching-record"
            } else {
                "substituted-matching-record"
            });
        }
        Ok(serde_json::json!({"revision":revision,"refused":cases}))
    }

    #[cfg(archive_ledger)]
    fn select(
        &self,
        db: &mut Store<'_>,
        group: &GroupId,
        bounds: QueryBounds<'_>,
    ) -> Fallible<Selection> {
        let owner = self.owner(db.cipher()?, group)?;
        let mut query = Query::new(&owner, group, bounds, self.cutover.as_ref(), false);
        if let Some(head) = &self.head {
            if self.root_depth >= DEPTH {
                return Err("invalid ordered selector authority depth".into());
            }
            query.visit(db, head, 0, self.root_depth)?;
        }
        Ok(query.result)
    }
}

struct PrefixProof<'a> {
    owner: &'a str,
    through: u64,
    hash: Sha256,
    nodes: usize,
}

#[cfg(mdk_selected_queries)]
struct RingOldest<'a> {
    owner: String,
    excluded: &'a BTreeSet<u64>,
    remaining: usize,
}

#[cfg(mdk_selected_queries)]
impl RingOldest<'_> {
    fn seek(&mut self, db: &mut Store<'_>, link: &Link, base: u64, depth: u8) -> Fallible<Option<u64>> {
        match link.summary.removed_ring_count() {
            Some(0) => return Ok(None),
            Some(_) => (),
            None => return Err("missing removed-copy ring child count".into()),
        }
        if depth == DEPTH {
            return Ok((!self.excluded.contains(&base)).then_some(base));
        }
        self.remaining = self.remaining.checked_sub(1).ok_or("removed-copy ring proof exceeds its operation envelope")?;
        let shift = 4 * (DEPTH - depth - 1);
        for (digit, child) in branch(db, &path(&self.owner, base, depth), link)? {
            if let Some(position) = self.seek(db, &child, base | (u64::from(digit) << shift), depth + 1)? {
                return Ok(Some(position));
            }
        }
        Ok(None)
    }
}

impl PrefixProof<'_> {
    fn visit(&mut self, db: &mut Store<'_>, link: &Link, base: u64, depth: u8) -> Fallible<()> {
        if base > self.through {
            return Ok(());
        }
        let width = 1u128 << (4 * (DEPTH - depth));
        if u128::from(base) + width - 1 <= u128::from(self.through) {
            self.hash.update(base.to_be_bytes());
            self.hash.update([depth]);
            self.hash.update(serde_json::to_vec(link).map_err(display)?);
            return Ok(());
        }
        self.nodes += 1;
        let shift = 4 * (DEPTH - depth - 1);
        for (digit, child) in branch(db, &path(self.owner, base, depth), link)? {
            self.visit(db, &child, base | (u64::from(digit) << shift), depth + 1)?;
        }
        Ok(())
    }
}

struct Change<'a> {
    owner: &'a str,
    group: &'a GroupId,
    revision: i64,
    ordinal: u64,
    expected: Option<&'a MessageId>,
    replacement: Option<&'a MessageRecord>,
}

impl Change<'_> {
    fn apply(&self, db: &mut Store<'_>, depth: u8, link: Option<&Link>) -> Fallible<Option<Link>> {
        let name = path(self.owner, self.ordinal, depth);
        if depth == DEPTH {
            match (link, self.expected) {
                (Some(previous), Some(id)) => {
                    let old: MessageRecord = read(db, &name, previous, LIMIT)?;
                    check_leaf(&old, previous, self.group)?;
                    if &old.id != id {
                        return Err("incorrect message identity".into());
                    }
                }
                (None, None) if db.raw(&name)?.is_none() => (),
                _ => return Err("message mutation conflicts with authenticated presence".into()),
            }
            return self.finish(
                db,
                &name,
                self.replacement,
                self.replacement.is_some_and(eligible),
                self.replacement.and_then(refused_raw_epoch),
                LIMIT,
                self.replacement.map(Summary::row).unwrap_or_default(),
            );
        }
        let mut children = match link {
            Some(link) => branch(db, &name, link)?,
            None if db.raw(&name)?.is_none() => BTreeMap::new(),
            None => return Err("orphaned message selector branch".into()),
        };
        let shift = 4 * (DEPTH - depth - 1);
        let digit = ((self.ordinal >> shift) & 15) as u8;
        match self.apply(db, depth + 1, children.get(&digit))? {
            Some(link) => {
                children.insert(digit, link);
            }
            None => {
                children.remove(&digit);
            }
        }
        let replay = children.values().any(|child| child.replay);
        self.finish(
            db,
            &name,
            (!children.is_empty()).then_some(&children),
            replay,
            children
                .values()
                .filter_map(|child| child.refused_epoch)
                .max(),
            NODE_BYTES,
            summarize(&children),
        )
    }

    fn finish<T: Serialize>(
        &self,
        db: &mut Store<'_>,
        name: &str,
        value: Option<&T>,
        replay: bool,
        refused_epoch: Option<u64>,
        limit: usize,
        summary: Summary,
    ) -> Fallible<Option<Link>> {
        if let Some(value) = value {
            return write(
                db,
                name,
                self.revision,
                value,
                replay,
                refused_epoch,
                limit,
                summary,
            )
            .map(Some);
        }
        db.remove_ledger_row(name)?;
        Ok(None)
    }
}

#[derive(Clone, Copy)]
struct QueryBounds<'a> {
    first: u64,
    last: u64,
    rows: usize,
    bytes: usize,
    refused_floor: Option<u64>,
    refused_source_revision: Option<i64>,
    message_query: Option<&'a MessageQuery>,
    excluded: Option<&'a BTreeSet<u64>>,
}

struct Query<'a> {
    owner: &'a str,
    group: &'a GroupId,
    bounds: QueryBounds<'a>,
    cutover: Option<&'a Cutover>,
    materialize: bool,
    page_proof_nodes: Option<usize>,
    remaining: usize,
    proof_nodes: usize,
    payload_reads: usize,
    matched_bytes: usize,
    examined_through: u64,
    #[cfg(mdk_selected_queries)]
    resume_before: Option<u64>,
    result: Selection,
}

impl<'a> Query<'a> {
    fn new(
        owner: &'a str,
        group: &'a GroupId,
        bounds: QueryBounds<'a>,
        cutover: Option<&'a Cutover>,
        materialize: bool,
    ) -> Self {
        Self {
            owner,
            group,
            bounds,
            cutover,
            materialize,
            page_proof_nodes: None,
            remaining: bounds.bytes,
            proof_nodes: 0,
            payload_reads: 0,
            matched_bytes: 0,
            examined_through: bounds.first.saturating_sub(1),
            #[cfg(mdk_selected_queries)]
            resume_before: None,
            result: Selection {
                records: Vec::new(),
                more: false,
            },
        }
    }

    fn visit(&mut self, db: &mut Store<'_>, link: &Link, base: u64, depth: u8) -> Fallible<()> {
        let width = 1u128 << (4 * (DEPTH - depth));
        let through = (u128::from(base) + width - 1).min(u128::from(self.bounds.last)) as u64;
        if self.result.more || base > self.bounds.last || through < self.bounds.first {
            return Ok(());
        }
        let maybe_superseded = self.cutover.is_some_and(|cutover| {
            base <= cutover.through
                && through > cutover.examined
                && (depth != DEPTH || cutover.includes(base, link.point.revision))
                && cutover.intersects(base, through)
                && cutover.might_change(&link.summary)
        });
        let fully_covered = self.cutover.is_some_and(|cutover| {
            cutover.includes(base.max(self.bounds.first), link.point.revision)
                && through <= cutover.through
        });
        let eligible = if self.materialize {
            maybe_superseded
        } else if let Some(query) = self.bounds.message_query {
            let epoch = self
                .cutover
                .filter(|_| maybe_superseded)
                .and_then(|row| row.intent.replacement()).map(|draft| draft.before_epoch);
            #[cfg(mdk_selected_queries)]
            let projected = maybe_superseded && self.cutover.is_some_and(|cutover| cutover.might_project(&link.summary, query));
            #[cfg(not(mdk_selected_queries))]
            let projected = false;
            projected || link.summary.could_match(query, epoch, fully_covered)
        } else if let Some(floor) = self.bounds.refused_floor {
            link.refused_epoch.is_some_and(|epoch| epoch >= floor)
                && (depth != DEPTH
                    || self
                        .bounds
                        .refused_source_revision
                        .map_or(true, |source| link.point.revision <= source))
        } else {
            // A monotone branch revision commits every occupied descendant.
            // The interval and summary together exclude post-cutover rows,
            // deferred raw input and unclassified legacy payloads.
            link.replay
                && !(fully_covered
                    && self.cutover.and_then(|cutover| cutover.intent.replacement())
                        .is_some_and(|draft| link.summary.all_replay_rows_are_old_commits(draft.before_epoch)))
        };
        if !eligible {
            self.examined_through = through;
            return Ok(());
        }
        let name = path(self.owner, base, depth);
        if depth == DEPTH {
            if self
                .bounds
                .excluded
                .is_some_and(|excluded| excluded.contains(&base))
            {
                self.examined_through = base;
                return Ok(());
            }
            let single_large_row = self.bounds.message_query.is_none()
                && self.payload_reads == 0
                && link.bytes <= LIMIT + SEAL_OVERHEAD;
            if self.result.records.len() == self.bounds.rows
                || (link.bytes > self.remaining && !single_large_row)
            {
                if self.payload_reads == 0 {
                    return Err("authenticated replay row exceeds the query envelope".into());
                }
                self.result.more = true;
                #[cfg(mdk_selected_queries)]
                if self.bounds.refused_floor.is_some() {
                    self.resume_before = Some(base + 1);
                }
                return Ok(());
            }
            let mut row: MessageRecord = read(db, &name, link, LIMIT)?;
            check_leaf(&row, link, self.group)?;
            self.remaining = self.remaining.saturating_sub(link.bytes);
            self.payload_reads += 1;
            self.examined_through = base;
            if let Some(cutover) = self.cutover {
                if !cutover.project(base, link.point.revision, &mut row)? && self.materialize {
                    return Ok(());
                }
            }
            if !self.materialize
                && (self
                    .bounds
                    .message_query
                    .is_some_and(|query| !query.matches(&row))
                    || (self.bounds.message_query.is_none()
                        && self.bounds.refused_floor.is_none()
                        && !self::eligible(&row)))
            {
                return Ok(());
            }
            self.matched_bytes += link.bytes;
            self.result.records.push((base, row));
            return Ok(());
        }
        let proof_limit = self.page_proof_nodes.unwrap_or(if self.materialize { 64 } else { 256 });
        if self.proof_nodes == proof_limit {
            if self.materialize || self.page_proof_nodes.is_some() {
                self.result.more = true;
                #[cfg(mdk_selected_queries)]
                if self.bounds.refused_floor.is_some() {
                    // Reverse traversal has already proved every ordinal
                    // above this unopened branch's clipped upper boundary.
                    self.resume_before = Some(through + 1);
                }
                return Ok(());
            }
            return Err("message query exceeded its authenticated route envelope".into());
        }
        self.proof_nodes += 1;
        let shift = 4 * (DEPTH - depth - 1);
        let mut children = branch(db, &name, link)?.into_iter().collect::<Vec<_>>();
        if self.bounds.refused_floor.is_some() {
            children.reverse();
        }
        for (digit, child) in children {
            self.visit(db, &child, base | (u64::from(digit) << shift), depth + 1)?;
            if self.result.more {
                break;
            }
        }
        Ok(())
    }
}
