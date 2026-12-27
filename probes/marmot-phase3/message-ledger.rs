//! Scratch-only authenticated arrival index for persisted MDK message rows.
use super::{display, Fallible, Pointer, Store, LIMIT};
use cgka_traits::message::{MessageRecord, MessageState, StoredMessagePayload};
use cgka_traits::storage::{
    BufferedReplayPage, BufferedReplayWindow, RefusedRepairWindow, BUFFERED_REPLAY_STATES,
};
use cgka_traits::{GroupId, MessageId};
use marmot_worker_runtime::{
    message_content, replacement_superseded_source_epoch, MessageContent, MessageQuery,
    SupersessionDraft,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

const WIDTH: u8 = 16;
const DEPTH: u8 = 16;
const SEAL_OVERHEAD: usize = 30;
const NODE_BYTES: usize = 16 * 1024;
const MAX_LINK_JSON_BYTES: usize = 832;
const _: () = assert!(16 * (MAX_LINK_JSON_BYTES + 8) + 2 < NODE_BYTES);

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
            cutover: None,
            audit: None,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cutover {
    intent: SupersessionDraft,
    source_revision: i64,
    through: u64,
    examined: u64,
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

    fn source_epoch(&self, ordinal: u64, revision: i64, row: &MessageRecord) -> Option<u64> {
        if !self.includes(ordinal, revision) {
            return None;
        }
        replacement_superseded_source_epoch(row, self.intent.before_epoch)
    }

    fn project(&self, ordinal: u64, revision: i64, row: &mut MessageRecord) {
        if self.source_epoch(ordinal, revision, row).is_some() {
            row.state = MessageState::EpochInvalidated;
            row.deferred_peel = None;
        }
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
    state_epochs: [Option<(u64, u64)>; 8],
    state_content: [u8; 8],
    application_epochs: Option<(u64, u64)>,
    convergence_epochs: Option<(u64, u64)>,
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
        let mut summary = Self::default();
        summary.state_epochs[row.state as usize] = Some((row.epoch.0, row.epoch.0));
        summary.state_content[row.state as usize] = 1 << (content as u8);
        match content {
            MessageContent::Application => summary.application_epochs = Some((epoch, epoch)),
            MessageContent::Commit | MessageContent::Proposal => {
                summary.convergence_epochs = Some((epoch, epoch))
            }
            _ => (),
        }
        summary
    }

    fn could_match(&self, query: &MessageQuery) -> bool {
        STATES.into_iter().any(|state| {
            let Some((from, through)) = self.state_epochs[state as usize] else {
                return false;
            };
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
                query.could_match(state, through, from, content, low, high)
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

    fn project_old_commit_states(&self, before_epoch: u64) -> Self {
        let mut effective = self.clone();
        if self
            .convergence_epochs
            .is_some_and(|(_, high)| high < before_epoch)
        {
            let terminal = MessageState::EpochInvalidated as usize;
            for state in SUPERSEDED_STATES.map(|state| state as usize) {
                if self.state_content[state] == 1 << (MessageContent::Commit as u8) {
                    let epochs = effective.state_epochs[state].take();
                    union(&mut effective.state_epochs[terminal], epochs);
                    let content = std::mem::take(&mut effective.state_content[state]);
                    effective.state_content[terminal] |= content;
                }
            }
        }
        effective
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

    fn definite_superseded_leaf(&self, before_epoch: u64) -> bool {
        self.convergence_epochs
            .is_some_and(|(lo, hi)| lo == hi && hi < before_epoch)
            && SUPERSEDED_STATES.into_iter().any(|state| {
                self.state_content[state as usize] == 1 << (MessageContent::Commit as u8)
            })
    }

    fn invalidated_leaf(&self) -> Self {
        let mut summary = self.plus_effective_invalidations();
        for state in SUPERSEDED_STATES {
            summary.state_epochs[state as usize] = None;
            summary.state_content[state as usize] = 0;
        }
        summary
    }

    fn plus_effective_invalidations(&self) -> Self {
        let mut summary = self.clone();
        let terminal = MessageState::EpochInvalidated as usize;
        for state in SUPERSEDED_STATES {
            union(
                &mut summary.state_epochs[terminal],
                self.state_epochs[state as usize],
            );
            summary.state_content[terminal] |= self.state_content[state as usize]
                & ((1 << MessageContent::Commit as u8) | (1 << MessageContent::Unclassified as u8));
        }
        summary
    }

    fn merge(&mut self, other: &Self) {
        for state in 0..STATES.len() {
            union(&mut self.state_epochs[state], other.state_epochs[state]);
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
            state_epochs: [epochs; 8],
            state_content: [31; 8],
            application_epochs: epochs,
            convergence_epochs: epochs,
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
    if &row.group_id != group
        || eligible(row) != link.replay
        || refused_raw_epoch(row) != link.refused_epoch
        || link.summary != Summary::row(row)
    {
        return Err("message differs from the selector commitment".into());
    }
    Ok(())
}

fn scope(db: &Store<'_>, group: &GroupId) -> Fallible<String> {
    db.cipher()?
        .operation_key(&format!("mdk-messages\0{}", hex::encode(group.as_slice())))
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
    let (revision, sealed) = db
        .raw_bounded(name, link.bytes)?
        .ok_or("message ledger link is missing")?;
    if sealed.len() != link.bytes
        || revision != link.point.revision
        || Sha256::digest(&sealed)[..] != link.point.digest
    {
        return Err("message ledger link conflicts with authority".into());
    }
    db.decode(name, revision, &sealed)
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

    pub(super) fn cutover_pending(&self) -> bool {
        self.cutover.is_some()
    }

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
        self.cutover = Some(Cutover {
            intent,
            source_revision,
            through: self.last,
            examined: 0,
        });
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

    pub(super) fn latest_audit(
        &self,
        db: &mut Store<'_>,
        group: &GroupId,
    ) -> Fallible<serde_json::Value> {
        let Some(tip) = &self.audit else {
            return Ok(serde_json::Value::Null);
        };
        let name = audit_path(&scope(db, group)?, tip.sequence);
        let entry: AuditEntry = db.read_point(&tip.point, &name)?;
        Ok(
            serde_json::json!({"count":tip.sequence,"lastID":hex::encode(entry.id.as_slice()),
            "lastOrdinal":entry.ordinal,"lastSourceEpoch":entry.source_epoch,
            "welcome":hex::encode(entry.intent.welcome.as_slice()),"discardFork":entry.intent.discard_fork}),
        )
    }

    /// Logical state is already committed. This only rewrites the selected
    /// pre-cutover versions and advances an authenticated examination cursor.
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
        let owner = scope(db, group)?;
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
        for (ordinal, mut row) in query.result.records {
            row.state = MessageState::EpochInvalidated;
            row.deferred_peel = None;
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
        let owner = scope(db, group)?;
        if let Some(cutover) = self.cutover.as_ref().filter(|cutover| {
            expected.is_some() && ordinal > cutover.examined && ordinal <= cutover.through
        }) {
            let (prior_revision, prior) = self
                .physical_point(db, group, ordinal)?
                .ok_or("replacement write-through lost physical preimage")?;
            if expected != Some(&prior.id) {
                return Err("replacement write-through preimage conflict".into());
            }
            if let Some(epoch) = cutover.source_epoch(ordinal, prior_revision, &prior) {
                self.write_audit(
                    db,
                    &owner,
                    revision,
                    ordinal,
                    &prior.id,
                    epoch,
                    cutover.intent.clone(),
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
            cutover.project(ordinal, revision, &mut row);
        }
        Ok(Some(row))
    }

    fn physical_point(
        &self,
        db: &mut Store<'_>,
        group: &GroupId,
        ordinal: u64,
    ) -> Fallible<Option<(i64, MessageRecord)>> {
        let owner = scope(db, group)?;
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

    pub(super) fn page(
        &self,
        db: &mut Store<'_>,
        group: &GroupId,
        window: BufferedReplayWindow,
    ) -> Fallible<BufferedReplayPage> {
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

    pub(super) fn refused_page(
        &self,
        db: &mut Store<'_>,
        group: &GroupId,
        window: RefusedRepairWindow,
        source_revision: Option<i64>,
    ) -> Fallible<BufferedReplayPage> {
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

    pub(super) fn complete_selection(
        &self,
        db: &mut Store<'_>,
        query: &MessageQuery,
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
                excluded: None,
            },
        )?;
        if page.more {
            return Err("complete MDK selector exceeds its operation envelope".into());
        }
        Ok(page.records)
    }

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
        let owner = scope(db, group)?;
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

    fn select(
        &self,
        db: &mut Store<'_>,
        group: &GroupId,
        bounds: QueryBounds<'_>,
    ) -> Fallible<BufferedReplayPage> {
        let owner = scope(db, group)?;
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
        db.sql
            .exec("DELETE FROM probe_record WHERE name=?", vec![name.into()])
            .map_err(display)?;
        db.io
            .entry(super::family(name).into())
            .or_default()
            .rows_deleted += 1;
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
    remaining: usize,
    proof_nodes: usize,
    payload_reads: usize,
    examined_through: u64,
    result: BufferedReplayPage,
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
            remaining: bounds.bytes,
            proof_nodes: 0,
            payload_reads: 0,
            examined_through: bounds.first.saturating_sub(1),
            result: BufferedReplayPage {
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
                && link.summary.may_be_superseded(cutover.intent.before_epoch)
        });
        let definite_leaf = depth == DEPTH
            && maybe_superseded
            && self.cutover.is_some_and(|cutover| {
                link.summary
                    .definite_superseded_leaf(cutover.intent.before_epoch)
            });
        let eligible = if self.materialize {
            maybe_superseded
        } else if definite_leaf {
            self.bounds
                .message_query
                .is_some_and(|query| link.summary.invalidated_leaf().could_match(query))
        } else if let Some(query) = self.bounds.message_query {
            if let Some(cutover) = self.cutover.filter(|cutover| {
                cutover.includes(base.max(self.bounds.first), link.point.revision)
                    && through <= cutover.through
            }) {
                let effective = link
                    .summary
                    .project_old_commit_states(cutover.intent.before_epoch);
                effective.could_match(query)
                    || (effective.may_be_superseded(cutover.intent.before_epoch)
                        && effective.plus_effective_invalidations().could_match(query))
            } else {
                link.summary.could_match(query)
                    || (maybe_superseded
                        && link
                            .summary
                            .plus_effective_invalidations()
                            .could_match(query))
            }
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
                && !self.cutover.is_some_and(|cutover| {
                    cutover.includes(base.max(self.bounds.first), link.point.revision)
                        && through <= cutover.through
                        && link
                            .summary
                            .all_replay_rows_are_old_commits(cutover.intent.before_epoch)
                })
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
                return Ok(());
            }
            let mut row: MessageRecord = read(db, &name, link, LIMIT)?;
            check_leaf(&row, link, self.group)?;
            self.remaining = self.remaining.saturating_sub(link.bytes);
            self.payload_reads += 1;
            self.examined_through = base;
            if let Some(cutover) = self.cutover {
                if self.materialize {
                    if cutover
                        .source_epoch(base, link.point.revision, &row)
                        .is_none()
                    {
                        return Ok(());
                    }
                } else {
                    cutover.project(base, link.point.revision, &mut row);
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
            self.result.records.push((base, row));
            return Ok(());
        }
        if self.proof_nodes == if self.materialize { 64 } else { 256 } {
            if self.materialize {
                self.result.more = true;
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
