//! Scratch-only authenticated arrival index for persisted MDK message rows.
use super::{display, Fallible, Pointer, Store, LIMIT};
use cgka_traits::message::{MessageRecord, MessageState, StoredMessagePayload};
use cgka_traits::storage::{
    BufferedReplayPage, BufferedReplayWindow, RefusedRepairWindow, BUFFERED_REPLAY_STATES,
};
use cgka_traits::{GroupId, MessageId};
use marmot_worker_runtime::{message_content, MessageContent, MessageQuery};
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
}

impl Default for Ledger {
    fn default() -> Self {
        Self {
            head: None,
            last: 0,
            root_depth: DEPTH - 1,
        }
    }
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

    pub(super) fn append(
        &mut self,
        db: &mut Store<'_>,
        revision: i64,
        group: &GroupId,
        row: &MessageRecord,
    ) -> Fallible<u64> {
        let ordinal = self
            .last
            .checked_add(1)
            .ok_or("message arrival ordinal exhausted")?;
        self.edit(db, revision, group, ordinal, None, Some(row))?;
        self.last = ordinal;
        Ok(ordinal)
    }

    pub(super) fn advance_to(&mut self, ordinal: u64) -> Fallible<()> {
        if ordinal < self.last || ordinal > i64::MAX as u64 {
            return Err("invalid message insertion high-water mark".into());
        }
        self.last = ordinal;
        Ok(())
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
                Ok(Some(row))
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
                message_query: None,
                excluded: None,
            },
        )?;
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
                message_query: Some(query),
                excluded: Some(excluded),
            },
        )?;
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
        let mut query = Query {
            owner: &owner,
            group,
            bounds,
            remaining: bounds.bytes,
            proof_nodes: 0,
            result: BufferedReplayPage {
                records: Vec::new(),
                more: false,
            },
        };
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
    message_query: Option<&'a MessageQuery>,
    excluded: Option<&'a BTreeSet<u64>>,
}

struct Query<'a> {
    owner: &'a str,
    group: &'a GroupId,
    bounds: QueryBounds<'a>,
    remaining: usize,
    proof_nodes: usize,
    result: BufferedReplayPage,
}

impl Query<'_> {
    fn visit(&mut self, db: &mut Store<'_>, link: &Link, base: u64, depth: u8) -> Fallible<()> {
        let width = 1u128 << (4 * (DEPTH - depth));
        let eligible = if let Some(query) = self.bounds.message_query {
            link.summary.could_match(query)
        } else if let Some(floor) = self.bounds.refused_floor {
            link.refused_epoch.is_some_and(|epoch| epoch >= floor)
        } else {
            link.replay
        };
        if !eligible
            || self.result.more
            || base > self.bounds.last
            || u128::from(base) + width <= u128::from(self.bounds.first)
        {
            return Ok(());
        }
        let name = path(self.owner, base, depth);
        if depth == DEPTH {
            if self
                .bounds
                .excluded
                .is_some_and(|excluded| excluded.contains(&base))
            {
                return Ok(());
            }
            let single_large_row = self.bounds.message_query.is_none()
                && self.result.records.is_empty()
                && link.bytes <= LIMIT + SEAL_OVERHEAD;
            if self.result.records.len() == self.bounds.rows
                || (link.bytes > self.remaining && !single_large_row)
            {
                if self.result.records.is_empty() {
                    return Err("authenticated replay row exceeds the query envelope".into());
                }
                self.result.more = true;
                return Ok(());
            }
            let row: MessageRecord = read(db, &name, link, LIMIT)?;
            check_leaf(&row, link, self.group)?;
            self.remaining = self.remaining.saturating_sub(link.bytes);
            self.result.records.push((base, row));
            return Ok(());
        }
        let shift = 4 * (DEPTH - depth - 1);
        self.proof_nodes += 1;
        if self.proof_nodes > 256 {
            return Err("message query exceeded its authenticated route envelope".into());
        }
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
