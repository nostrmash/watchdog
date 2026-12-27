//! Scratch-only authenticated arrival index for persisted MDK message rows.
use super::{display, Fallible, Pointer, Store, LIMIT};
use cgka_traits::message::{MessageRecord, MessageState, StoredMessagePayload};
use cgka_traits::storage::{
    BufferedReplayPage, BufferedReplayWindow, RefusedRepairWindow, BUFFERED_REPLAY_STATES,
};
use cgka_traits::{GroupId, MessageId};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const WIDTH: u8 = 16;
const DEPTH: u8 = 8;
const SEAL_OVERHEAD: usize = 30;
const NODE_BYTES: usize = 8 * 1024;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Link {
    point: Pointer,
    bytes: usize,
    replay: bool,
    refused_epoch: Option<u64>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Ledger {
    head: Option<Link>,
    last: u32,
}

type Children = BTreeMap<u8, Link>;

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

fn path(owner: &str, position: u32, depth: u8) -> String {
    if depth == DEPTH {
        return format!("mdk-message/{owner}/{position:08x}");
    }
    let prefix = format!("{position:08x}");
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
    {
        return Err("invalid message selector branch".into());
    }
    Ok(children)
}

impl Ledger {
    pub(super) fn last(&self) -> u32 {
        self.last
    }

    pub(super) fn append(
        &mut self,
        db: &mut Store<'_>,
        revision: i64,
        group: &GroupId,
        row: &MessageRecord,
    ) -> Fallible<u32> {
        let ordinal = self
            .last
            .checked_add(1)
            .ok_or("message arrival ordinal exhausted")?;
        self.edit(db, revision, group, ordinal, None, Some(row))?;
        self.last = ordinal;
        Ok(ordinal)
    }

    pub(super) fn edit(
        &mut self,
        db: &mut Store<'_>,
        revision: i64,
        group: &GroupId,
        ordinal: u32,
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
        self.head = change.apply(db, 0, self.head.as_ref())?;
        Ok(())
    }

    pub(super) fn point(
        &self,
        db: &mut Store<'_>,
        group: &GroupId,
        ordinal: u32,
    ) -> Fallible<Option<MessageRecord>> {
        let owner = scope(db, group)?;
        let mut current = self.head.clone();
        for depth in 0..DEPTH {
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
        if window.through > u64::from(self.last) {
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
            || window.through > u64::from(self.last)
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
            },
        )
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
        let name = path(&owner, u32::try_from(first.0).map_err(display)?, DEPTH);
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
        bounds: QueryBounds,
    ) -> Fallible<BufferedReplayPage> {
        let owner = scope(db, group)?;
        let mut query = Query {
            owner: &owner,
            group,
            bounds,
            remaining: bounds.bytes,
            result: BufferedReplayPage {
                records: Vec::new(),
                more: false,
            },
        };
        if let Some(head) = &self.head {
            query.visit(db, head, 0, 0)?;
        }
        Ok(query.result)
    }
}

struct Change<'a> {
    owner: &'a str,
    group: &'a GroupId,
    revision: i64,
    ordinal: u32,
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
    ) -> Fallible<Option<Link>> {
        if let Some(value) = value {
            return write(db, name, self.revision, value, replay, refused_epoch, limit).map(Some);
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
struct QueryBounds {
    first: u64,
    last: u64,
    rows: usize,
    bytes: usize,
    refused_floor: Option<u64>,
}

struct Query<'a> {
    owner: &'a str,
    group: &'a GroupId,
    bounds: QueryBounds,
    remaining: usize,
    result: BufferedReplayPage,
}

impl Query<'_> {
    fn visit(&mut self, db: &mut Store<'_>, link: &Link, base: u32, depth: u8) -> Fallible<()> {
        let width = 1u64 << (4 * (DEPTH - depth));
        let eligible = self.bounds.refused_floor.map_or(link.replay, |floor| {
            link.refused_epoch.is_some_and(|epoch| epoch >= floor)
        });
        if !eligible
            || self.result.more
            || u64::from(base) > self.bounds.last
            || u64::from(base) + width <= self.bounds.first
        {
            return Ok(());
        }
        let name = path(self.owner, base, depth);
        if depth == DEPTH {
            if self.result.records.len() == self.bounds.rows || link.bytes > self.remaining {
                if self.result.records.is_empty() {
                    return Err("authenticated replay row exceeds the query envelope".into());
                }
                self.result.more = true;
                return Ok(());
            }
            let row: MessageRecord = read(db, &name, link, LIMIT)?;
            check_leaf(&row, link, self.group)?;
            self.remaining -= link.bytes;
            self.result.records.push((u64::from(base), row));
            return Ok(());
        }
        let shift = 4 * (DEPTH - depth - 1);
        let mut children = branch(db, &name, link)?.into_iter().collect::<Vec<_>>();
        if self.bounds.refused_floor.is_some() {
            children.reverse();
        }
        for (digit, child) in children {
            self.visit(db, &child, base | (u32::from(digit) << shift), depth + 1)?;
            if self.result.more {
                break;
            }
        }
        Ok(())
    }
}
