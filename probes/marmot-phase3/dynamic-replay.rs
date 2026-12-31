//! Scratch route that commits canonical MDK replay with the message index and wake.
use super::{
    display,
    message_identities::{IdIndex, Location},
    message_ledger::Ledger,
    selector_progress::SelectorProgress,
    AccountSql, Authority, Fallible, MlsIndex, Pointer, Session, Store,
};
use cgka_traits::ingest::IngestOutcome;
use cgka_traits::message::{MessageState, StoredMessagePayload};
use cgka_traits::storage::{
    BufferedReplayProgress, BufferedReplayWindow, GroupStorage, MessageStorage,
    OpenMlsContentFilter, RefusedRepairWindow, BUFFERED_REPLAY_STATES,
};
use cgka_traits::{
    EpochId, GroupId, MessageId, StorageError, StorageProvider, StorageResult, TransportMessage,
};
use marmot_worker_runtime::{
    with_message_reader, MessageQuery, MessageRead, MessageReadResult, OrderedMessage, SupersessionDraft,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{cell::RefCell, future::Future, rc::Rc};

const ACCOUNT_MESSAGES: &str = "mdk-replay/account-messages";

fn group_path(db: &Store<'_>, group: &GroupId, kind: &str) -> Fallible<String> {
    let owner = db
        .cipher()?
        .operation_key(&format!(
            "mdk-work-group\0{}",
            hex::encode(group.as_slice())
        ))
        .map_err(display)?;
    Ok(format!("mdk-replay/{kind}/{owner}"))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ReleasePointer {
    position: u64,
    point: Pointer,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ReleaseEntry {
    ticket: Released,
    previous: Option<ReleasePointer>,
}

fn release_name(db: &Store<'_>, group: &GroupId, position: u64) -> Fallible<String> {
    let base = group_path(db, group, "release")?;
    Ok(format!("{base}/{position:016x}"))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Released {
    group: String,
    id: String,
    stamp: u64,
}

const ROWS: usize = 2;
const BYTES: usize = 256 * 1024;

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Control {
    ledger: Ledger,
    #[serde(skip)]
    account: AccountMessages,
    #[serde(skip)]
    group: Option<GroupId>,
    pass: Option<Pass>,
    repair: Option<Repair>,
    released: Option<ReleasePointer>,
    deferred_release: Option<ReleasePointer>,
    release_next: u64,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct AccountMessages {
    identities: IdIndex,
    last: u64,
}

impl Control {
    fn group(&self) -> Fallible<&GroupId> {
        self.group
            .as_ref()
            .ok_or_else(|| "missing replay control group".into())
    }
}
#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Pass {
    after: u64,
    through: u64,
    wake_revision: i64,
    revisit: bool,
    parked: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Output {
    revision: i64,
    chats: Vec<String>,
    rediscovered: bool,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Repair {
    before: u64,
    ceiling: u64,
    floor: EpochId,
    remaining: usize,
    installed_epoch: EpochId,
    admission_generation: [u8; 32],
    source_revision: i64,
    welcome_id: MessageId,
}

#[derive(Deserialize)]
struct ReplacementSource {
    account: String,
    group: GroupId,
    sealed_hex: String,
}

pub(super) fn seed_replacement_source(
    sql: &AccountSql,
    master: &[u8; 32],
    project: &str,
    input: Option<&str>,
    removed: bool,
) -> Fallible<Value> {
    let source: ReplacementSource =
        serde_json::from_str(input.ok_or("missing sealed removed copy")?).map_err(display)?;
    let session = Session::open_publications(
        master,
        project,
        &source.account,
        &hex::decode(&source.sealed_hex).map_err(display)?,
        Vec::new(),
    )
    .map_err(display)?;
    let record = session
        .storage()
        .get_group(&source.group)
        .map_err(display)?;
    if record.removed != removed {
        return Err("sealed fixture does not match the requested replacement source".into());
    }
    let mut root = Authority {
        group: hex::encode(source.group.as_slice()),
        expected: Default::default(),
        message_ledger: true,
        secondary: None,
    };
    let mut db = Store {
        sql,
        master,
        project,
        account: source.account,
        generation: 1,
        io: Default::default(),
        read_budget: None,
    };
    let mut messages = 0;
    sql.transaction(|| {
        sql.exec(
            "INSERT INTO probe_head VALUES (1, ?, 1, 0)",
            vec![db.account.as_str().into()],
        )
        .map_err(display)?;
        messages = import_messages(&mut db, &mut root, 1, &source.group, &session)?;
        let journal = db.save_protocol(&mut root, 1, &session, MlsIndex::default(), &[])?;
        if journal.as_array().is_none_or(|journal| !journal.is_empty()) {
            return Err("replacement recipient has an unexpected publication".into());
        }
        db.activate(0, &root)
    })?;
    Ok(json!({"revision":1,"removed":removed,"epoch":record.epoch.0,"messages":messages}))
}

pub(super) fn read(db: &mut Store<'_>, root: &Authority, group: &GroupId) -> Fallible<Control> {
    if !root.message_ledger {
        return Err("operation requires authoritative granular messages".into());
    }
    let mut control: Control = db.read(root, &group_path(db, group, "control")?)?;
    control.group = Some(group.clone());
    control.account = db.read(root, ACCOUNT_MESSAGES)?;
    if control.account.last < control.ledger.last() {
        return Err("group arrival ceiling exceeds the account authority".into());
    }
    Ok(control)
}

pub(super) fn write_control(
    db: &mut Store<'_>,
    root: &mut Authority,
    revision: i64,
    control: &Control,
) -> Fallible<()> {
    db.put(
        root,
        &group_path(db, control.group()?, "control")?,
        revision,
        control,
    )?;
    db.put(root, ACCOUNT_MESSAGES, revision, &control.account)
}

pub(super) fn import_messages(
    db: &mut Store<'_>,
    root: &mut Authority,
    revision: i64,
    group: &GroupId,
    session: &Session,
) -> Fallible<usize> {
    let source = session
        .storage()
        .take_probe_import_messages()
        .map_err(display)?;
    let mut account = AccountMessages::default();
    let mut controls = std::collections::BTreeMap::new();
    controls.insert(
        hex::encode(group.as_slice()),
        Control {
            group: Some(group.clone()),
            ..Default::default()
        },
    );
    if let Some(secondary) = &root.secondary {
        controls.insert(
            secondary.clone(),
            Control {
                group: Some(GroupId::new(hex::decode(secondary).map_err(display)?)),
                ..Default::default()
            },
        );
    }
    for row in &source {
        let control = controls
            .get_mut(&hex::encode(row.group_id.as_slice()))
            .ok_or("source contains an unauthorized group")?;
        account.last += 1;
        let ordinal = account.last;
        control
            .ledger
            .edit(db, revision, &row.group_id, ordinal, None, Some(row))?;
        control.ledger.advance_to(ordinal)?;
        account.identities.edit(
            db,
            revision,
            &row.id,
            None,
            Some(Location {
                group: row.group_id.clone(),
                ordinal,
            }),
        )?;
    }
    for control in controls.values() {
        db.put(
            root,
            &group_path(db, control.group()?, "control")?,
            revision,
            control,
        )?;
    }
    db.put(root, ACCOUNT_MESSAGES, revision, &account)?;
    Ok(source.len())
}
pub(super) fn stage_wake(
    control: &mut Control,
    revision: i64,
    group: &GroupId,
    wake: Option<GroupId>,
) -> Fallible<()> {
    if wake.as_ref() != Some(group) {
        return Err("protocol confirmation lacks a scoped replay wake".into());
    }
    control.pass = Some(Pass {
        after: 0,
        through: control.ledger.last(),
        wake_revision: revision,
        revisit: false,
        parked: false,
    });
    Ok(())
}

fn release_ticket(row: &cgka_traits::message::MessageRecord) -> Fallible<Released> {
    let payload = StoredMessagePayload::decode(&row.payload).map_err(display)?;
    let wire = payload
        .as_raw_transport()
        .ok_or("released row has no raw wrapper")?;
    let event: Value = serde_json::from_slice(&wire.payload).map_err(display)?;
    let id = hex::encode(row.id.as_slice());
    if event["id"].as_str() != Some(id.as_str()) || wire.id != row.id {
        return Err("released exact ID conflicts with native signed wrapper".into());
    }
    let stamp = event["created_at"]
        .as_u64()
        .ok_or("native wrapper has no timestamp")?;
    Ok(Released {
        group: hex::encode(row.group_id.as_slice()),
        id,
        stamp,
    })
}

pub(super) fn commit_messages(
    db: &mut Store<'_>,
    revision: i64,
    group: &GroupId,
    control: &mut Control,
    session: &Session,
) -> Fallible<()> {
    let (last, changes) = session.storage().message_mutations().map_err(display)?;
    if changes.len() > 64 {
        return Err("message delta exceeds its qualified transaction envelope".into());
    }
    let source_revision = revision.checked_sub(1).ok_or("invalid message revision")?;
    db.check_message_revision(source_revision)?;
    if let Some(draft) = session
        .storage()
        .probe_supersession_draft()
        .map_err(display)?
    {
        control.ledger.begin_cutover(source_revision, draft)?;
    }
    for change in changes {
        let previous = change.previous.as_ref();
        let current = change.current.as_ref();
        let id = previous
            .or(current)
            .map(|(_, row)| &row.id)
            .ok_or("empty message delta")?;
        let location = |(ordinal, row): &OrderedMessage| Location {
            group: row.group_id.clone(),
            ordinal: *ordinal,
        };
        let old_location = previous.map(location);
        let new_location = current.map(location);
        if previous
            .into_iter()
            .chain(current)
            .any(|(_, row)| &row.group_id != group || &row.id != id)
        {
            return Err("message delta conflicts with its bound scope".into());
        }
        if old_location != new_location {
            control.account.identities.edit(
                db,
                revision,
                id,
                old_location.as_ref(),
                new_location,
            )?;
        }
        if let Some((ordinal, old)) = previous {
            if current.is_none_or(|(new_ordinal, _)| ordinal != new_ordinal) {
                control
                    .ledger
                    .edit(db, revision, group, *ordinal, Some(&old.id), None)?;
            }
        }
        if let Some((ordinal, row)) = current {
            control.ledger.edit(
                db,
                revision,
                group,
                *ordinal,
                previous
                    .filter(|(prior, _)| prior == ordinal)
                    .map(|(_, row)| &row.id),
                Some(row),
            )?;
            if BUFFERED_REPLAY_STATES.contains(&row.state)
                && previous.is_none_or(|(_, old)| !BUFFERED_REPLAY_STATES.contains(&old.state))
            {
                if let Some(pass) = control.pass.as_mut() {
                    pass.revisit |= *ordinal <= pass.after;
                }
            }
        }
    }
    for row in session.storage().message_releases().map_err(display)? {
        queue_released(db, revision, control, release_ticket(&row)?, false)?;
    }
    control.account.last = last;
    control.ledger.advance_to(last)
}

fn queue_released(
    db: &mut Store<'_>,
    revision: i64,
    control: &mut Control,
    ticket: Released,
    deferred: bool,
) -> Fallible<()> {
    let position = control
        .release_next
        .checked_add(1)
        .ok_or("exact release queue exhausted")?;
    let head = if deferred {
        &mut control.deferred_release
    } else {
        &mut control.released
    };
    let entry = ReleaseEntry {
        ticket,
        previous: head.take(),
    };
    let point = db.write(
        &release_name(
            db,
            &GroupId::new(hex::decode(&entry.ticket.group).map_err(display)?),
            position,
        )?,
        revision,
        &entry,
    )?;
    *head = Some(ReleasePointer { position, point });
    control.release_next = position;
    Ok(())
}

fn delete_release_node(db: &mut Store<'_>, path: &str) -> Fallible<()> {
    let rows = db
        .sql
        .exec("DELETE FROM probe_record WHERE name=?", vec![path.into()])
        .map_err(display)?
        .rows_written();
    if rows != 1 {
        return Err("missing committed rediscovery obligation".into());
    }
    Ok(())
}

struct MessageReader {
    sql: AccountSql,
    master: [u8; 32],
    project: String,
    account: String,
    generation: u64,
    revision: i64,
    group: GroupId,
    ledger: Ledger,
    identities: IdIndex,
    reads: usize,
    decoded_bytes: usize,
    remaining_proof_bytes: usize,
    io: std::collections::BTreeMap<String, super::Counts>,
}

pub(super) struct MessageScope(Rc<RefCell<MessageReader>>);

impl MessageScope {
    pub(super) fn bind(
        db: &Store<'_>,
        _root: &Authority,
        revision: i64,
        control: &Control,
        session: &Session,
    ) -> Fallible<Self> {
        let group = control.group()?.clone();
        session
            .storage()
            .bind_message_ledger(
                group.clone(),
                control.ledger.len(),
                control.account.last,
                control.ledger.cutover_pending(),
            )
            .map_err(display)?;
        Ok(Self(Rc::new(RefCell::new(MessageReader {
            sql: db.sql.clone(),
            master: *db.master,
            project: db.project.to_owned(),
            account: db.account.clone(),
            generation: db.generation,
            revision,
            group,
            ledger: control.ledger.clone(),
            identities: control.account.identities.clone(),
            reads: 0,
            decoded_bytes: 0,
            remaining_proof_bytes: 8 * 1024 * 1024,
            io: Default::default(),
        }))))
    }

    pub(super) async fn run<T, E: std::fmt::Display>(
        &self,
        session: &Session,
        future: impl Future<Output = Result<T, E>>,
    ) -> Fallible<T> {
        let reader = self.0.clone();
        with_message_reader(
            session.storage(),
            move |query, draft| {
                reader
                    .try_borrow_mut()
                    .map_err(|_| StorageError::Backend("recursive message reader".into()))?
                    .read(query, draft)
            },
            future,
        )
        .await
        .map_err(display)?
        .map_err(display)
    }

    pub(super) fn collect(&self, db: &mut Store<'_>) -> Fallible<()> {
        let mut reader = self.0.try_borrow_mut().map_err(display)?;
        for (family, reads) in std::mem::take(&mut reader.io) {
            let count = db.io.entry(family).or_default();
            count.rows_read += reads.rows_read;
            count.sealed_bytes_read += reads.sealed_bytes_read;
        }
        Ok(())
    }
}

impl Store<'_> {
    fn check_message_revision(&self, revision: i64) -> Fallible<()> {
        let current = self.sql.exec(
            "SELECT revision FROM probe_head WHERE id=1 AND revision=? AND generation=? AND account=?",
            vec![revision.into(), i64::try_from(self.generation).map_err(display)?.into(), self.account.as_str().into()],
        ).map_err(display)?.raw().next().transpose().map_err(display)?;
        if current.is_none() {
            return Err("message authority changed during execution".into());
        }
        Ok(())
    }
}

impl MessageReader {
    fn read(
        &mut self,
        query: MessageRead,
        draft: Option<SupersessionDraft>,
    ) -> StorageResult<MessageReadResult> {
        let (query, deferred) = match query {
            MessageRead::Deferred(group) => (MessageRead::Select {
                query: MessageQuery {
                    group, states: vec![MessageState::PeelDeferred], after_epoch: EpochId(0), through_epoch: None, content: None,
                },
                excluded: Default::default(),
            }, true),
            other => (other, false),
        };
        self.reads += 1;
        if self.reads > 128 {
            return Err(StorageError::Capacity(
                "message operation exceeded its authenticated read allowance".into(),
            ));
        }
        let mut db = Store {
            sql: &self.sql,
            master: &self.master,
            project: &self.project,
            account: self.account.clone(),
            generation: self.generation,
            io: std::mem::take(&mut self.io),
            read_budget: Some(self.remaining_proof_bytes),
        };
        let result = (|| {
            db.check_message_revision(self.revision)?;
            let mut candidate;
            let ledger = if let Some(draft) = draft {
                candidate = self.ledger.clone();
                candidate.begin_cutover(self.revision, draft)?;
                &candidate
            } else {
                &self.ledger
            };
            match query {
                MessageRead::Deferred(_) => unreachable!("archive metadata is projected from the qualified ledger"),
                MessageRead::ProcessedTransport(_) | MessageRead::Ingress(_) => return Err("archive does not bind live transport evidence".into()),
                MessageRead::Point(id) => {
                    let Some(at) = self.identities.find(&mut db, &id)? else {
                        return Ok(Vec::new());
                    };
                    if at.group != self.group {
                        return Err("native ID belongs to an unloaded group".into());
                    }
                    let row = ledger
                        .point(&mut db, &at.group, at.ordinal)?
                        .ok_or("identity index refers to a missing message")?;
                    if row.id != id {
                        return Err("identity and arrival indexes disagree".into());
                    }
                    Ok(vec![(at.ordinal, row)])
                }
                MessageRead::Exists { query, excluded } => {
                    if query.group != self.group {
                        return Err(
                            "message existence query outside its authenticated scope".into()
                        );
                    }
                    let witness = ledger.witness(&mut db, &query, &excluded)?;
                    verify_selected(&self.identities, &mut db, &self.group, &witness)?;
                    Ok(witness)
                }
                MessageRead::Select { query, excluded } => {
                    if query.group != self.group {
                        return Err("message query outside its authenticated scope".into());
                    }
                    let selected = ledger.complete_selection(&mut db, &query, &excluded)?;
                    verify_selected(&self.identities, &mut db, &self.group, &selected)?;
                    Ok(selected)
                }
            }
        })();
        self.remaining_proof_bytes = db.read_budget.expect("bound message proof budget");
        self.io = db.io;
        let result: Vec<OrderedMessage> = result.map_err(StorageError::Backend)?;
        self.decoded_bytes = self.decoded_bytes.saturating_add(
            result
                .iter()
                .map(|(_, row)| row.payload.len())
                .sum::<usize>(),
        );
        if self.decoded_bytes > 2 * 1024 * 1024 {
            return Err(StorageError::Capacity(
                "message operation exceeded its verified working-set allowance".into(),
            ));
        }
        Ok(if deferred {
            MessageReadResult::Deferred(result.into_iter().map(|(ordinal, row)| (ordinal, row.into())).collect())
        } else {
            MessageReadResult::Records(result)
        })
    }
}

fn verify_selected(
    identities: &IdIndex,
    db: &mut Store<'_>,
    group: &GroupId,
    rows: &[OrderedMessage],
) -> Fallible<()> {
    for (ordinal, row) in rows {
        if identities.find(db, &row.id)?
            != Some(Location {
                group: group.clone(),
                ordinal: *ordinal,
            })
        {
            return Err("authenticated selector and message identity index disagree".into());
        }
    }
    Ok(())
}

pub(super) async fn run(
    db: &mut Store<'_>,
    root: &mut Authority,
    revision: i64,
    action: &str,
    input: Option<&str>,
) -> Fallible<Value> {
    let (group, action) = if let Some(action) = action.strip_prefix("secondary_") {
        let secondary = root
            .secondary
            .as_ref()
            .ok_or("missing admitted secondary group")?;
        (
            GroupId::new(hex::decode(secondary).map_err(display)?),
            action,
        )
    } else {
        (
            GroupId::new(hex::decode(&root.group).map_err(display)?),
            action,
        )
    };
    let mut control = read(db, root, &group)?;
    let output_path = group_path(db, &group, "output")?;
    let next = revision.checked_add(1).ok_or("replay revision exhausted")?;
    let pending: Option<Output> = db.maybe_read(root, &output_path)?;
    if action == "ack" {
        let expected = input.and_then(|token| token.parse::<i64>().ok());
        if pending.as_ref().map(|output| output.revision) != expected || expected.is_none() {
            return Err("stale replay output acknowledgement".into());
        }
        db.sql.transaction(|| {
            let removed = db
                .sql
                .exec(
                    "DELETE FROM probe_record WHERE name=?",
                    vec![output_path.as_str().into()],
                )
                .map_err(display)?
                .rows_written();
            if removed != 1 || root.expected.remove(&output_path).is_none() {
                return Err("committed replay output is missing".into());
            }
            db.activate(revision, root)
        })?;
        return Ok(json!({"revision":next}));
    }
    if action == "scope_fence" {
        use std::{
            future::poll_fn,
            task::{Context, Poll, Waker},
        };
        let id =
            MessageId::new(hex::decode(input.ok_or("missing scope fixture ID")?).map_err(display)?);
        let fresh = MessageId::new([251; 32]);
        let (first, _, _) = db.hydrate(root, false)?;
        let (second, _, _) = db.hydrate(root, false)?;
        let (third, _, _) = db.hydrate(root, false)?;
        let first_scope = MessageScope::bind(db, root, revision, &control, &first)?;
        let second_scope = MessageScope::bind(db, root, revision, &control, &second)?;
        let third_scope = MessageScope::bind(db, root, revision, &control, &third)?;
        let mut started = false;
        let mut future = std::pin::pin!(first_scope.run(
            &first,
            poll_fn(|_| {
                if started {
                    return Poll::Ready(first.storage().get_message(&fresh));
                }
                if let Err(error) = first.storage().get_message(&id) {
                    return Poll::Ready(Err(error));
                }
                started = true;
                Poll::Pending
            })
        ));
        let mut cx = Context::from_waker(Waker::noop());
        if !matches!(future.as_mut().poll(&mut cx), Poll::Pending) {
            return Err("message read scope did not suspend after its first proof".into());
        }
        let other = second_scope
            .run(&second, async { second.storage().get_message(&id) })
            .await?;
        if other.id != id {
            return Err("independent provider returned another identity".into());
        }
        let nested = second_scope
            .run(&second, async {
                let refused = third_scope
                    .run(&third, async { third.storage().get_message(&id) })
                    .await;
                if !refused
                    .as_ref()
                    .is_err_and(|error| error.contains("overlapping message read scopes"))
                {
                    return Err("overlapping scope was not refused".to_owned());
                }
                second.storage().get_message(&id).map_err(display)
            })
            .await?;
        if nested.id != id || third.storage().require_probe_coverage().is_ok() {
            return Err("nested scope disrupted the owning provider or escaped refusal".into());
        }
        first.storage().require_probe_coverage().map_err(display)?;

        // Separate overlap from stale proof refusal. The pending scope now
        // wakes after a newer authority was committed by another operation.
        db.sql.transaction(|| db.activate(revision, root))?;
        let stale = future.as_mut().poll(&mut cx);
        if !matches!(stale, Poll::Ready(Err(error)) if error.contains("message authority changed during execution"))
        {
            return Err("an older read proof survived the authority advance".into());
        }
        if db.check_message_revision(revision).is_ok()
            || first.storage().require_probe_coverage().is_ok()
        {
            return Err("the older operation could still commit".into());
        }
        return Ok(
            json!({"revision":next,"separateScope":true,"nestedRefused":true,"staleRefused":true}),
        );
    }
    if matches!(
        action,
        "point" | "missing_identity_proof" | "overlay_checks"
    ) {
        let id =
            MessageId::new(hex::decode(input.ok_or("missing exact message ID")?).map_err(display)?);
        if action == "missing_identity_proof" {
            control.account.identities.check_missing_proof(db, &id)?;
            return Ok(json!({"revision":revision,"refused":true}));
        }
        let (session, _, _) = db.hydrate(root, false)?;
        let scope = MessageScope::bind(db, root, revision, &control, &session)?;
        let storage = session.storage();
        if action == "overlay_checks" {
            scope
                .run(&session, async {
                    let prior = storage.get_message(&id)?;
                    let aborted = storage.with_transaction(|nested| -> StorageResult<()> {
                        nested.delete_message(&id)?;
                        assert!(matches!(
                            nested.get_message(&id),
                            Err(StorageError::NotFound)
                        ));
                        nested.put_message(&prior)?;
                        assert_eq!(nested.get_message(&id)?, prior);
                        Err(StorageError::Backend(
                            "injected nested message rollback".into(),
                        ))
                    });
                    assert!(aborted.is_err());
                    assert_eq!(storage.get_message(&id)?, prior);
                    assert!(storage.message_mutations()?.1.is_empty());
                    let caught = storage.with_read_snapshot(|readonly| -> StorageResult<()> {
                        assert!(readonly
                            .update_message_state(&id, MessageState::Failed)
                            .is_err());
                        Ok(())
                    });
                    assert!(caught.is_ok());
                    assert!(storage.require_probe_coverage().is_err());
                    assert_eq!(storage.get_message(&id)?, prior);
                    Ok::<(), StorageError>(())
                })
                .await
                .map_err(display)?;
            return Ok(json!({"revision":revision,"rolledBack":true,"sticky":true}));
        }
        let state = scope
            .run(&session, async {
                match storage.get_message(&id) {
                    Ok(row) => Ok(Some(row.state)),
                    Err(StorageError::NotFound) => Ok(None),
                    Err(error) => Err(error),
                }
            })
            .await?;
        storage.require_probe_coverage().map_err(display)?;
        let processed = storage.has_processed_transport_id(&id).map_err(display)?;
        scope.collect(db)?;
        return Ok(
            json!({"revision":revision,"present":state.is_some(),"state":state,"processedTransport":processed,"trace":db.io}),
        );
    }
    if action == "history" {
        let amount = input
            .and_then(|number| number.parse::<u64>().ok())
            .filter(|number| (1..=64).contains(number))
            .ok_or("invalid synthetic history batch")?;
        let source = control
            .ledger
            .witness(
                db,
                &MessageQuery {
                    group: group.clone(),
                    states: vec![MessageState::Processed],
                    after_epoch: EpochId(0),
                    through_epoch: None,
                    content: Some(OpenMlsContentFilter::ApplicationsAt(EpochId(1)).into()),
                },
                &Default::default(),
            )?
            .pop()
            .ok_or("synthetic history requires a real processed application")?
            .1;
        db.sql.transaction(|| {
            for number in 0..amount {
                let mut row = source.clone();
                let mut digest = Sha256::new();
                digest.update(b"workerd-terminal-history");
                digest.update(revision.to_be_bytes());
                digest.update(number.to_be_bytes());
                row.id = MessageId::new(digest.finalize().to_vec());
                control.account.last += 1;
                let ordinal = control.account.last;
                control
                    .ledger
                    .edit(db, next, &group, ordinal, None, Some(&row))?;
                control.ledger.advance_to(ordinal)?;
                control.account.identities.edit(
                    db,
                    next,
                    &row.id,
                    None,
                    Some(Location {
                        group: group.clone(),
                        ordinal,
                    }),
                )?;
            }
            write_control(db, root, next, &control)?;
            db.activate(revision, root)
        })?;
        return Ok(
            json!({"revision":next,"seeded":amount,"databaseBytes":db.sql.database_bytes()?}),
        );
    }
    if action == "cold_send" {
        let operation = input
            .filter(|name| matches!(*name, "alert" | "alert-scale"))
            .ok_or("invalid isolated cold-send operation")?;
        let (session, index, before) = db.hydrate(root, false)?;
        let scope = MessageScope::bind(db, root, revision, &control, &session)?;
        scope
            .run(
                &session,
                session.send_chat(operation, &group, "isolated authority cold send"),
            )
            .await?;
        scope.collect(db)?;
        db.sql.transaction(|| {
            commit_messages(db, next, &group, &mut control, &session)?;
            write_control(db, root, next, &control)?;
            let journal = db.save_protocol(root, next, &session, index, &before)?;
            let prepared = journal
                .as_array()
                .and_then(|rows| rows.iter().find(|row| row["alert_id"] == operation))
                .ok_or("missing canonical cold-send preparation")?;
            db.put(root, &format!("prepared/{operation}"), next, prepared)?;
            db.put(
                root,
                &format!("receipt/{operation}"),
                next,
                &json!({"operation":operation,"accepted":false}),
            )?;
            db.activate(revision, root)
        })?;
        for hook in session.take_commit_hooks() {
            hook();
        }
        return Ok(
            json!({"revision":next,"databaseBytes":db.sql.database_bytes()?,"maxSelectorNodeJsonBytes":super::message_ledger::maximum_node_encoding()?,"trace":db.io}),
        );
    }
    if matches!(action, "native_output_seed" | "native_output_project") {
        let (session, index, before) = db.hydrate(root, false)?;
        let scope = MessageScope::bind(db, root, revision, &control, &session)?;
        let chats = scope
            .run(&session, async {
                if action == "native_output_seed" {
                    let message = serde_json::from_str(input.ok_or("missing native peer input")?)
                        .map_err(display)?;
                    session
                        .probe_stage_native_application(message)
                        .await
                        .map_err(display)?;
                    Ok::<_, String>(Vec::new())
                } else {
                    session
                        .probe_project_native_application(&group)
                        .map_err(display)
                }
            })
            .await?;
        scope.collect(db)?;
        let output = (!chats.is_empty()).then_some(Output {
            revision: next,
            chats,
            rediscovered: false,
        });
        db.sql.transaction(|| {
            if pending.is_some() {
                return Err("finish the earlier committed output first".into());
            }
            commit_messages(db, next, &group, &mut control, &session)?;
            write_control(db, root, next, &control)?;
            db.save_protocol(root, next, &session, index, &before)?;
            if let Some(output) = &output {
                db.put(root, &output_path, next, output)?;
            }
            db.activate(revision, root)
        })?;
        for hook in session.take_commit_hooks() {
            hook();
        }
        return Ok(json!({"revision":next,"output":output}));
    }
    if matches!(action, "ingest" | "ingest_event") {
        let input = input.ok_or("missing native peer input")?;
        let message: TransportMessage = if action == "ingest_event" {
            // The test sends the signed event itself to fit the ordinary HTTP
            // envelope. MDK receives the same native transport bytes.
            Session::probe_parse_transport_event(serde_json::from_str(input).map_err(display)?)
                .map_err(display)?
        } else {
            serde_json::from_str(input).map_err(display)?
        };
        let id = message.id.clone();
        let (session, index, before) = db.hydrate(root, false)?;
        let scope = MessageScope::bind(db, root, revision, &control, &session)?;
        let row = scope
            .run(&session, async {
                match session.storage().get_message(&id) {
                    Ok(_) => return Err("duplicate input already present in provider".into()),
                    Err(StorageError::NotFound) => (),
                    Err(error) => return Err(display(error)),
                }
                let chats = session.ingest(message).await.map_err(display)?;
                let row = session.storage().get_message(&id).map_err(display)?;
                if !chats.is_empty()
                    || !BUFFERED_REPLAY_STATES.contains(&row.state)
                    || row.group_id != group
                {
                    return Err("MDK did not buffer the native input for this group".into());
                }
                Ok::<_, String>(row)
            })
            .await?;
        scope.collect(db)?;
        let ordinal = db.sql.transaction(|| {
            commit_messages(db, next, &group, &mut control, &session)?;
            let ordinal = control
                .account
                .identities
                .find(db, &id)?
                .ok_or("ingested message has no authoritative location")?
                .ordinal;
            db.save_protocol(root, next, &session, index, &before)?;
            write_control(db, root, next, &control)?;
            db.activate(revision, root)?;
            Ok(ordinal)
        })?;
        for hook in session.take_commit_hooks() {
            hook();
        }
        return Ok(json!({"revision":next,"ordinal":ordinal,"state":row.state,"trace":db.io}));
    }
    if action == "group_payload_sizes" {
        let fields: std::collections::BTreeMap<String, Value> =
            db.read(root, &format!("protocol-group/{}", root.group))?;
        let plain = serde_json::to_vec(&fields).map_err(display)?.len();
        let sizes = fields
            .iter()
            .map(|(name, value)| {
                let bytes = serde_json::to_vec(value).map_err(display)?.len();
                Ok((name, bytes))
            })
            .collect::<Fallible<std::collections::BTreeMap<_, _>>>()?;
        return Ok(json!({"revision":revision,"plainBytes":plain,"byField":sizes,"trace":db.io}));
    }
    if action == "supersession_collision_matches" {
        let ids: [String; 2] = serde_json::from_str(input.ok_or("missing synthetic selector IDs")?)
            .map_err(display)?;
        db.sql.transaction(|| {
            for id in ids {
                let id = MessageId::new(hex::decode(id).map_err(display)?);
                let at = control.account.identities.find(db, &id)?.ok_or("missing synthetic selector row")?;
                let mut row = control.ledger.point(db, &group, at.ordinal)?.ok_or("missing synthetic selector row")?;
                row.epoch = EpochId(49);
                row.state = MessageState::EpochInvalidated;
                control.ledger.edit(db, next, &group, at.ordinal, Some(&id), Some(&row))?;
            }
            write_control(db, root, next, &control)?;
            db.activate(revision, root)
        })?;
        return Ok(json!({"revision":next}));
    }
    if action == "supersession_collision_append" {
        let source = MessageId::new(hex::decode(input.ok_or("missing synthetic selector ID")?).map_err(display)?);
        let at = control.account.identities.find(db, &source)?.ok_or("missing synthetic selector row")?;
        let mut row = control.ledger.point(db, &group, at.ordinal)?.ok_or("missing synthetic selector row")?;
        row.id = MessageId::new([0x9a_u8; 32]);
        db.sql.transaction(|| {
            // Other groups can consume the intervening account ordinals.
            // Cross the next radix boundary to exercise root expansion.
            control.account.last = control.account.last.max(4095) + 1;
            let ordinal = control.account.last;
            control.ledger.edit(db, next, &group, ordinal, None, Some(&row))?;
            control.ledger.advance_to(ordinal)?;
            control.account.identities.edit(db, next, &row.id, None, Some(Location {group: group.clone(), ordinal}))?;
            write_control(db, root, next, &control)?;
            db.activate(revision, root)
        })?;
        return Ok(json!({"revision":next,"id":hex::encode(row.id.as_slice()),"ordinal":control.account.last}));
    }
    if action == "supersession_selector_retry" {
        let (epoch, token): (u64, Option<String>) =
            serde_json::from_str(input.ok_or("missing selector request")?).map_err(display)?;
        let cipher = db.cipher()?;
        let mut progress = token.as_deref().map(|token| SelectorProgress::open(&cipher, db.generation, token))
            .transpose()?.unwrap_or_default();
        let query = MessageQuery {
            group: group.clone(), states: vec![MessageState::EpochInvalidated],
            after_epoch: EpochId(epoch), through_epoch: Some(EpochId(epoch)), content: None,
        };
        let selected = progress.select(db, &control.ledger, &query, &Default::default(), false);
        if let Some(mut page) = progress.pending(&cipher, db.generation)? {
            page["trace"] = serde_json::to_value(&db.io).map_err(display)?;
            return Ok(page);
        }
        let selected = selected?;
        verify_selected(&control.account.identities, db, &group, &selected)?;
        let ids = selected.into_iter().map(|(_, row)| hex::encode(row.id.as_slice())).collect::<Vec<_>>();
        return Ok(json!({"selectorPending":false,"range":ids,"trace":db.io}));
    }
    if matches!(action, "supersession_scale_seed" | "supersession_sparse_seed" | "supersession_single_state_seed" | "supersession_collision_seed") {
        let (start, count): (u32, u32) =
            serde_json::from_str(input.ok_or("missing isolated scale limits")?).map_err(display)?;
        if count == 0 || count > 64 || start.checked_add(count).map_or(true, |end| end > 3970) {
            return Err("invalid synthetic cutover scale batch".into());
        }
        let source = control
            .ledger
            .witness(
                db,
                &MessageQuery {
                    group: group.clone(),
                    states: vec![MessageState::Sent],
                    after_epoch: EpochId(0),
                    through_epoch: None,
                    content: Some(OpenMlsContentFilter::Commits.into()),
                },
                &Default::default(),
            )?
            .pop()
            .ok_or("isolated scale fixture lacks a retained native commit")?
            .1;
        db.sql.transaction(|| {
            for number in start..start + count {
                let mut row = source.clone();
                let mut synthetic = [100u8; 32];
                synthetic[..4].copy_from_slice(&number.to_be_bytes());
                row.id = MessageId::new(synthetic);
                row.epoch = if action == "supersession_collision_seed" {
                    EpochId(48 + 65 * u64::from(number % 2))
                } else if action != "supersession_scale_seed" {
                    EpochId(48 + 2 * u64::from(number % 2))
                } else {
                    EpochId(50 + u64::from(number))
                };
                row.state = if number % 2 == 0 || matches!(action, "supersession_single_state_seed" | "supersession_collision_seed") {
                    MessageState::Created
                } else {
                    MessageState::Retryable
                };
                control.account.last += 1;
                let ordinal = control.account.last;
                control
                    .ledger
                    .edit(db, next, &group, ordinal, None, Some(&row))?;
                control.ledger.advance_to(ordinal)?;
                control.account.identities.edit(
                    db,
                    next,
                    &row.id,
                    None,
                    Some(Location {
                        group: group.clone(),
                        ordinal,
                    }),
                )?;
            }
            write_control(db, root, next, &control)?;
            db.activate(revision, root)
        })?;
        return Ok(json!({"revision":next,"seeded":count}));
    }
    if action == "supersession_scale_move_raw" {
        let id = MessageId::new(
            hex::decode(input.ok_or("missing exact refused input")?).map_err(display)?,
        );
        let (session, _, _) = db.hydrate(root, false)?;
        let scope = MessageScope::bind(db, root, revision, &control, &session)?;
        scope
            .run(&session, async {
                let row = session.storage().get_message(&id)?;
                if row.state != MessageState::Failed
                    || !StoredMessagePayload::decode(&row.payload).is_ok_and(|payload| {
                        payload.as_raw_transport().is_some_and(|wire| wire.id == id)
                    })
                {
                    return Err(StorageError::Backend(
                        "fixture requires a refused native wrapper".into(),
                    ));
                }
                session.storage().delete_message(&id)?;
                session.storage().put_message(&row)
            })
            .await?;
        scope.collect(db)?;
        db.sql.transaction(|| {
            commit_messages(db, next, &group, &mut control, &session)?;
            write_control(db, root, next, &control)?;
            db.activate(revision, root)
        })?;
        return Ok(json!({"revision":next}));
    }
    if action == "supersession_replay_tail" {
        let page = control.ledger.page(
            db,
            &group,
            BufferedReplayWindow {
                after: 0,
                through: control.ledger.last(),
                rows: ROWS,
                bytes: BYTES,
            },
        )?;
        let any = control.ledger.has_replay_after(db, &group, 0)?;
        verify_selected(&control.account.identities, db, &group, &page.records)?;
        let ids = page
            .records
            .iter()
            .map(|(_, row)| hex::encode(row.id.as_slice()))
            .collect::<Vec<_>>();
        let replay_trace = serde_json::to_value(&db.io).map_err(display)?;
        let (session, _, _) = db.hydrate(root, false)?;
        let scope = MessageScope::bind(db, root, revision, &control, &session)?;
        let (typed_exists, typed_selection, typed_absent) = scope
            .run(&session, async {
                let storage = session.storage();
                let present =
                    storage.has_messages_in_states(&group, &BUFFERED_REPLAY_STATES, EpochId(0))?;
                let rows =
                    storage.list_messages_in_states(&group, &BUFFERED_REPLAY_STATES, EpochId(0))?;
                let absent = !storage.has_messages_in_states(
                    &group,
                    &[MessageState::Created],
                    EpochId(50),
                )?;
                Ok::<_, StorageError>((present, rows, absent))
            })
            .await?;
        scope.collect(db)?;
        let typed_ids = typed_selection
            .iter()
            .map(|row| hex::encode(row.id.as_slice()))
            .collect::<Vec<_>>();
        return Ok(
            json!({"ids":ids,"any":any,"more":page.more,"trace":replay_trace,
            "typedExists":typed_exists,"typedIds":typed_ids,"typedAbsent":typed_absent,"combinedTrace":db.io}),
        );
    }
    if action == "replay_owner" {
        return Ok(
            json!({"revision":revision,"replayOwns":control.pass.is_some(),
            "releasePending":control.released.is_some() || control.deferred_release.is_some()}),
        );
    }
    if action == "supersession_status" {
        return Ok(
            json!({"revision":revision,"pending":control.ledger.cutover_pending(),
            "audit":control.ledger.latest_audit(db, &group)?}),
        );
    }
    if matches!(action, "supersession_materialize" | "supersession_abort") {
        if !control.ledger.cutover_pending() {
            return Ok(json!({"revision":revision,"pending":false,"rows":0,"nodes":0}));
        }
        let result = db.sql.transaction(|| {
            db.check_message_revision(revision)?;
            let progress = control.ledger.materialize_cutover(db, &group, next)?;
            write_control(db, root, next, &control)?;
            if action == "supersession_abort" {
                return Err("injected supersession interruption".into());
            }
            db.activate(revision, root)?;
            Ok(progress)
        });
        if result
            .as_ref()
            .err()
            .is_some_and(|error| error == "injected supersession interruption")
        {
            return Ok(json!({"revision":revision,"rolledBack":true}));
        }
        let (rows, nodes) = result?;
        return Ok(
            json!({"revision":next,"pending":control.ledger.cutover_pending(),"rows":rows,
            "nodes":nodes,"trace":db.io}),
        );
    }
    if matches!(
        action,
        "supersession_reinsert" | "supersession_upsert" | "supersession_witness"
    ) {
        let (session, _, _) = db.hydrate(root, false)?;
        let scope = MessageScope::bind(db, root, revision, &control, &session)?;
        if action == "supersession_witness" {
            let epoch = EpochId(
                input
                    .and_then(|text| text.parse().ok())
                    .ok_or("missing range epoch")?,
            );
            let (witness, rows) = scope
                .run(&session, async {
                    let states = [MessageState::EpochInvalidated];
                    let witness = session
                        .storage()
                        .has_messages_in_states(&group, &states, epoch)?;
                    let rows = session
                        .storage()
                        .list_messages_in_states_at_epoch(&group, &states, epoch)?;
                    Ok::<_, StorageError>((witness, rows))
                })
                .await?;
            scope.collect(db)?;
            let range = rows
                .into_iter()
                .map(|row| hex::encode(row.id.as_slice()))
                .collect::<Vec<_>>();
            return Ok(json!({"revision":revision,"witness":witness,"range":range,"trace":db.io}));
        }
        let id = MessageId::new(
            hex::decode(input.ok_or("missing supersession fixture ID")?).map_err(display)?,
        );
        scope
            .run(&session, async {
                let mut row = session.storage().get_message(&id)?;
                if row.state != MessageState::EpochInvalidated {
                    return Err(StorageError::Backend(
                        "expected the effective invalidated preimage".into(),
                    ));
                }
                if action == "supersession_reinsert" {
                    session.storage().delete_message(&id)?;
                    if !matches!(
                        session.storage().get_message(&id),
                        Err(StorageError::NotFound)
                    ) {
                        return Err(StorageError::Backend(
                            "supersession deletion was not visible".into(),
                        ));
                    }
                }
                row.state = MessageState::Sent;
                session.storage().put_message(&row)
            })
            .await?;
        scope.collect(db)?;
        let ordinal = db.sql.transaction(|| {
            commit_messages(db, next, &group, &mut control, &session)?;
            write_control(db, root, next, &control)?;
            db.activate(revision, root)?;
            Ok(control
                .account
                .identities
                .find(db, &id)?
                .ok_or("missing updated identity")?
                .ordinal)
        })?;
        return Ok(json!({"revision":next,"ordinal":ordinal}));
    }
    if matches!(action, "consent_offer" | "consent_converge") {
        let input: TransportMessage =
            serde_json::from_str(input.ok_or("missing native protocol fixture")?)
                .map_err(display)?;
        let (session, index, before) = db.hydrate(root, false)?;
        let scope = MessageScope::bind(db, root, revision, &control, &session)?;
        let result = scope
            .run(&session, async {
                if action == "consent_offer" {
                    let token = session
                        .probe_rejoin_offer(&group, input)
                        .await
                        .map_err(display)?;
                    Ok::<_, String>(json!({"token":token}))
                } else {
                    let epoch = session
                        .probe_converge_rejoin(&group, input)
                        .await
                        .map_err(display)?;
                    Ok::<_, String>(json!({"epoch":epoch.0}))
                }
            })
            .await?;
        scope.collect(db)?;
        db.sql.transaction(|| {
            commit_messages(db, next, &group, &mut control, &session)?;
            db.save_protocol(root, next, &session, index, &before)?;
            write_control(db, root, next, &control)?;
            db.activate(revision, root)
        })?;
        for hook in session.take_commit_hooks() {
            hook();
        }
        return Ok(json!({"revision":next,"result":result}));
    }
    if matches!(
        action,
        "replace" | "replace_abort" | "consent_install" | "consent_abort"
    ) {
        let consent = matches!(action, "consent_install" | "consent_abort");
        let abort = matches!(action, "replace_abort" | "consent_abort");
        if control.repair.is_some() || control.ledger.cutover_pending() {
            return Err("finish the already committed replacement repair and cutover first".into());
        }

        let input = input.ok_or("missing replacement Welcome")?;
        let (session, index, before) = db.hydrate(root, false)?;
        session
            .storage()
            .enable_probe_replay_wakes()
            .map_err(display)?;
        let scope = MessageScope::bind(db, root, revision, &control, &session)?;
        scope
            .run(&session, async {
                if consent {
                    let (welcome, token): (MessageId, Vec<u8>) =
                        serde_json::from_str(input).map_err(display)?;
                    session
                        .probe_confirm_rejoin(&group, &welcome, &token)
                        .await
                        .map_err(display)
                } else {
                    let welcome: TransportMessage = serde_json::from_str(input).map_err(display)?;
                    session.join_welcome(welcome).await.map_err(display)
                }
            })
            .await?;
        scope.collect(db)?;
        let staged_repair = session.storage().probe_refused_repair().map_err(display)?;
        let floor = match staged_repair {
            Some((woken_group, floor)) if woken_group == group && !consent => Some(floor),
            None if consent => None,
            _ => return Err("replacement Welcome staged the wrong raw repair scope".into()),
        };
        if session.storage().probe_replay_wake().map_err(display)? != Some(group.clone()) {
            return Err("replacement Welcome staged the wrong group scope".into());
        }
        let installed = session.storage().get_group(&group).map_err(display)?;
        let installed_epoch = installed.local_copy_install_epoch;
        let admission = session
            .storage()
            .invitation_admission(&group)
            .map_err(display)?
            .ok_or("missing canonical replacement admission")?;
        let welcome_id = admission
            .via_welcome
            .ok_or("installation has no exact Welcome identity")?;
        if installed.removed || installed.unrecoverable || installed.epoch != installed_epoch {
            return Err("replacement did not install a healthy local copy".into());
        }
        let staged = session
            .storage()
            .probe_supersession_draft()
            .map_err(display)?
            .ok_or("native replacement did not stage supersession at its canonical boundary")?;
        if staged.welcome != welcome_id
            || staged.discard_fork != consent
            || staged.before_epoch != if consent { u64::MAX } else { installed_epoch.0 }
        {
            return Err("replacement cutover disagrees with the committed installation".into());
        }
        let ceiling = control.ledger.last();
        control.pass = Some(Pass {
            after: 0,
            through: ceiling,
            wake_revision: next,
            revisit: false,
            parked: false,
        });
        control.repair = floor.map(|floor| Repair {
            before: ceiling + 1,
            ceiling,
            floor,
            remaining: 64,
            installed_epoch,
            admission_generation: admission.generation,
            source_revision: revision,
            welcome_id,
        });
        let result = db.sql.transaction(|| {
            commit_messages(db, next, &group, &mut control, &session)?;
            db.save_protocol(root, next, &session, index, &before)?;
            write_control(db, root, next, &control)?;
            if abort {
                return Err("injected abort before replacement authority".into());
            }
            db.activate(revision, root)
        });
        if abort
            && result.as_ref().err().map(String::as_str)
                == Some("injected abort before replacement authority")
        {
            return Ok(json!({"revision":revision,"rolledBack":true}));
        }
        result?;
        for hook in session.take_commit_hooks() {
            hook();
        }
        return Ok(
            json!({"revision":next,"epoch":installed_epoch.0,"repairPending":control.repair.is_some(),"supersessionPending":control.ledger.cutover_pending(),"floor":floor.map(|floor| floor.0)}),
        );
    }
    if matches!(
        action,
        "repair_fixture_remove" | "repair_fixture_key_package" | "repair_fixture_late_refuse"
    ) {
        let (session, index, before) = db.hydrate(root, false)?;
        let scope = MessageScope::bind(db, root, revision, &control, &session)?;
        let package = scope
            .run(&session, async {
                if action == "repair_fixture_remove" {
                    let commit =
                        serde_json::from_str(input.ok_or("missing native removal commit")?)
                            .map_err(display)?;
                    session
                        .probe_realize_removal(&group, commit)
                        .await
                        .map_err(display)?;
                    Ok::<_, String>(None)
                } else if action == "repair_fixture_late_refuse" {
                    let id = MessageId::new(
                        hex::decode(input.ok_or("missing exact late refusal")?).map_err(display)?,
                    );
                    let row = session.storage().get_message(&id).map_err(display)?;
                    if row.group_id != group
                        || row.state != MessageState::Retryable
                        || !StoredMessagePayload::decode(&row.payload)
                            .is_ok_and(|payload| payload.as_raw_transport().is_some())
                    {
                        return Err(
                            "late-refusal fixture requires an existing retryable raw row".into(),
                        );
                    }
                    session
                        .storage()
                        .update_message_state(&id, MessageState::Failed)
                        .map_err(display)?;
                    Ok(None)
                } else {
                    session.fresh_key_package().await.map(Some).map_err(display)
                }
            })
            .await?;
        scope.collect(db)?;
        let installed = session.storage().get_group(&group).map_err(display)?;
        db.sql.transaction(|| {
            commit_messages(db, next, &group, &mut control, &session)?;
            db.save_protocol(root, next, &session, index, &before)?;
            write_control(db, root, next, &control)?;
            db.activate(revision, root)
        })?;
        for hook in session.take_commit_hooks() {
            hook();
        }
        return Ok(
            json!({"revision":next,"keyPackage":package,"removed":installed.removed,
            "epoch":installed.epoch.0,"oldRepairPending":control.repair.is_some()}),
        );
    }
    if matches!(action, "repair" | "repair_abort") {
        let Some(mut repair) = control.repair.take() else {
            return Ok(json!({"revision":revision,"complete":true}));
        };
        let window = RefusedRepairWindow {
            floor: repair.floor,
            before: repair.before,
            through: repair.ceiling,
            rows: ROWS,
            bytes: BYTES,
            reopen_remaining: repair.remaining,
        };
        let page = control
            .ledger
            .refused_page(db, &group, window, Some(repair.source_revision))?;
        verify_selected(&control.account.identities, db, &group, &page.records)?;
        let (session, index, before) = db.hydrate(root, false)?;
        let installed = session.storage().get_group(&group).map_err(display)?;
        let admission = session
            .storage()
            .invitation_admission(&group)
            .map_err(display)?;
        // This continuation only resolves the authenticated inventory owed by
        // the prior install. Removal parks application replay independently.
        if installed.local_copy_install_epoch != repair.installed_epoch
            || repair.source_revision >= revision
            || !admission.is_some_and(|admission| {
                admission.generation == repair.admission_generation
                    && admission.via_welcome.as_ref() == Some(&repair.welcome_id)
            })
        {
            return Err("refused repair lost the replacement installation fence".into());
        }
        let scope = MessageScope::bind(db, root, revision, &control, &session)?;
        session
            .storage()
            .bind_probe_refused_page(group.clone(), window, page)
            .map_err(display)?;
        let progress = scope
            .run(&session, async {
                session.probe_advance_refused_repair(&group, window)
            })
            .await
            .map_err(display)?;
        scope.collect(db)?;
        control.repair = progress.before.map(|before| {
            repair.remaining = progress.reopen_remaining;
            repair.before = before;
            repair
        });
        let result = db.sql.transaction(|| {
            commit_messages(db, next, &group, &mut control, &session)?;
            db.save_protocol(root, next, &session, index, &before)?;
            write_control(db, root, next, &control)?;
            if action == "repair_abort" {
                return Err("injected abort before repair authority".into());
            }
            db.activate(revision, root)
        });
        if action == "repair_abort"
            && result.as_ref().err().map(String::as_str)
                == Some("injected abort before repair authority")
        {
            return Ok(json!({"revision":revision,"rolledBack":true}));
        }
        result?;
        for hook in session.take_commit_hooks() {
            hook();
        }
        return Ok(json!({
            "revision":next,"reopened":progress.reopened,"before":progress.before,
            "remaining":progress.reopen_remaining,"repairPending":control.repair.is_some(),"released":progress.released,"releasePending":control.released.is_some(),"copyRemoved":installed.removed
        }));
    }
    if matches!(action, "rediscover" | "rediscover_abort") {
        return rediscover(
            db,
            root,
            revision,
            input,
            control,
            action == "rediscover_abort",
            None,
        )
        .await;
    }
    if matches!(
        action,
        "fixture_refuse" | "fixture_reopen" | "fixture_release" | "fixture_release_keep_cursor"
    ) {
        // Only the qualification harness can inject a refused legacy input.
        // This is a raw wrapper MDK retained before opening any payload.
        let ordinal = input
            .and_then(|value| value.parse::<u64>().ok())
            .ok_or("missing fixture ordinal")?;
        let old = control
            .ledger
            .point(db, &group, ordinal)?
            .ok_or("fixture row absent")?;
        let raw = StoredMessagePayload::decode(&old.payload).map_err(display)?;
        let release = matches!(action, "fixture_release" | "fixture_release_keep_cursor");
        let expected = if action == "fixture_refuse" {
            MessageState::Retryable
        } else {
            MessageState::Failed
        };
        if raw.as_raw_transport().is_none()
            || (old.state != expected
                && !(expected == MessageState::Retryable && old.state == MessageState::Created))
        {
            return Err("not an unprocessed raw fixture row".into());
        }
        let (session, index, before) = db.hydrate(root, false)?;
        let scope = MessageScope::bind(db, root, revision, &control, &session)?;
        let changed = if expected == MessageState::Failed {
            MessageState::Retryable
        } else {
            MessageState::Failed
        };
        if changed == MessageState::Retryable {
            let window = RefusedRepairWindow {
                floor: old.epoch,
                before: ordinal + 1,
                through: ordinal,
                rows: ROWS,
                bytes: BYTES,
                reopen_remaining: if release { 0 } else { 64 },
            };
            let page = control.ledger.refused_page(db, &group, window, None)?;
            if page.records.len() != 1 || page.records[0].0 != ordinal {
                return Err("wrong refused fixture row selected".into());
            }
            verify_selected(&control.account.identities, db, &group, &page.records)?;
            session
                .storage()
                .bind_probe_refused_page(group.clone(), window, page)
                .map_err(display)?;
            let repaired = scope
                .run(&session, async {
                    session.probe_advance_refused_repair(&group, window)
                })
                .await
                .map_err(display)?;
            if (
                repaired.reopened,
                repaired.released,
                repaired.reopen_remaining,
            ) != if release { (0, 1, 0) } else { (1, 0, 63) }
            {
                return Err("canonical refused row repair did not settle exactly one row".into());
            }
        } else {
            scope
                .run(&session, async {
                    session.storage().update_message_state(&old.id, changed)
                })
                .await
                .map_err(display)?;
        }
        scope.collect(db)?;
        if action == "fixture_release" {
            let ticket = release_ticket(&old)?;
            let beyond = ticket
                .stamp
                .checked_add(1)
                .ok_or("fixture cursor overflow")?;
            session
                .note_sync_page("group-445", &[(beyond, ticket.id)], 20, true)
                .map_err(display)?;
        }
        if changed == MessageState::Retryable && !release {
            if let Some(pass) = control.pass.as_mut() {
                pass.revisit |= ordinal <= pass.after;
            } else {
                control.pass = Some(Pass {
                    after: 0,
                    through: control.ledger.last(),
                    wake_revision: next,
                    revisit: false,
                    parked: false,
                });
            }
        }
        db.sql.transaction(|| {
            commit_messages(db, next, &group, &mut control, &session)?;
            db.save_protocol(root, next, &session, index, &before)?;
            write_control(db, root, next, &control)?;
            db.activate(revision, root)
        })?;
        return Ok(json!({
            "revision":next,"ordinal":ordinal,"state":changed,
            "calls":session.storage().probe_calls().map_err(display)?,"releasePending":control.released.is_some()
        }));
    }
    if !matches!(action, "step" | "abort" | "omit" | "faults") {
        return Err("unknown dynamic replay operation".into());
    }
    if let Some(output) = pending {
        return Ok(
            json!({"revision":revision,"output":output,"reopenedOutput":true,"trace":db.io}),
        );
    }
    if control.repair.is_some() {
        return Ok(json!({"revision":revision,"repairPending":true}));
    }
    let Some(mut pass) = control.pass else {
        return Ok(json!({"revision":revision,"complete":true,"trace":db.io}));
    };
    if pass.parked {
        return Ok(json!({"revision":revision,"parked":true,"after":pass.after,"trace":db.io}));
    }
    if pass.wake_revision > revision || pass.after > pass.through {
        return Err("invalid replay wake authority".into());
    }
    let window = BufferedReplayWindow {
        after: pass.after,
        through: pass.through,
        rows: ROWS,
        bytes: BYTES,
    };
    if action == "faults" {
        return control.ledger.check_faults(db, &group, window, revision);
    }
    let page = control.ledger.page(db, &group, window)?;
    verify_selected(&control.account.identities, db, &group, &page.records)?;
    let (session, index, before) = db.hydrate(root, false)?;
    let scope = MessageScope::bind(db, root, revision, &control, &session)?;
    if action != "omit" {
        session
            .storage()
            .bind_probe_replay_page(group.clone(), window, page)
            .map_err(display)?;
    }
    let replayed = scope
        .run(
            &session,
            session.probe_advance_buffered_replay(&group, window),
        )
        .await;
    let (progress, chats) = replayed.map_err(|error| {
        let calls = session.storage().probe_calls().ok();
        format!("{error} (provider calls: {calls:?})")
    })?;
    scope.collect(db)?;
    let mutation_count = session
        .storage()
        .message_mutations()
        .map_err(display)?
        .1
        .len();
    let calls = session.storage().probe_calls().map_err(display)?;
    let completed_pass = matches!(&progress, BufferedReplayProgress::Complete);
    let (examined, parked, forked) = match progress {
        BufferedReplayProgress::More { after } => {
            pass.after = after;
            control.pass = Some(pass);
            (after, false, false)
        }
        BufferedReplayProgress::Complete => {
            pass.after = pass.through;
            control.pass = Some(pass);
            (pass.through, false, false)
        }
        BufferedReplayProgress::Parked { after, forked } => {
            pass.after = after;
            pass.parked = true;
            control.pass = Some(pass);
            (after, true, forked)
        }
    };
    let output = (!chats.is_empty()).then_some(Output {
        revision: next,
        chats,
        rediscovered: false,
    });
    let mutation = db.sql.transaction(|| {
        commit_messages(db, next, &group, &mut control, &session)?;
        if completed_pass {
            let finished = control
                .pass
                .take()
                .ok_or("replay checkpoint missing at completion")?;
            if finished.revisit
                || control
                    .ledger
                    .has_replay_after(db, &group, finished.through)?
            {
                control.pass = Some(Pass {
                    after: if finished.revisit {
                        0
                    } else {
                        finished.through
                    },
                    through: control.ledger.last(),
                    wake_revision: next,
                    revisit: false,
                    parked: false,
                });
            }
        }
        db.save_protocol(root, next, &session, index, &before)?;
        if let Some(output) = &output {
            db.put(root, &output_path, next, output)?;
        }
        if action == "abort" {
            return Err("injected abort before replay progress".into());
        }
        write_control(db, root, next, &control)?;
        db.activate(revision, root)
    });
    if action == "abort"
        && mutation.as_ref().err().map(String::as_str)
            == Some("injected abort before replay progress")
    {
        return Ok(json!({"revision":revision,"rolledBack":true,"trace":db.io}));
    }
    mutation?;
    for hook in session.take_commit_hooks() {
        hook();
    }
    Ok(json!({
        "revision":next,"examined":examined,"output":output,
        "workPending":control.pass.is_some(),"parked":parked,"forked":forked,"trace":db.io,"calls":calls,"messageMutations":mutation_count
    }))
}

fn read_release(
    db: &mut Store<'_>,
    group: &GroupId,
    control: &Control,
    pointer: &ReleasePointer,
) -> Fallible<ReleaseEntry> {
    let entry: ReleaseEntry =
        db.read_point(&pointer.point, &release_name(db, group, pointer.position)?)?;
    if pointer.position > control.release_next
        || entry.previous.as_ref().is_some_and(|previous| {
            previous.position >= pointer.position
                || previous.point.revision > pointer.point.revision
        })
        || entry.ticket.group != hex::encode(group.as_slice())
        || entry.ticket.id.len() != 64
        || !entry.ticket.id.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err("invalid exact release continuation or scope".into());
    }
    Ok(entry)
}

pub(super) fn planned_recovery(
    db: &mut Store<'_>,
    root: &Authority,
    group: &GroupId,
) -> Fallible<Option<(u64, String)>> {
    let control = read(db, root, group)?;
    let Some(pointer) = control
        .released
        .as_ref()
        .or(control.deferred_release.as_ref())
    else {
        return Ok(None);
    };
    let entry = read_release(db, group, &control, pointer)?;
    Ok(Some((pointer.position, entry.ticket.id)))
}

pub(super) async fn ingest_planned_recovery(
    db: &mut Store<'_>,
    root: &mut Authority,
    revision: i64,
    group: &GroupId,
    position: u64,
    events: Vec<Value>,
) -> Fallible<Value> {
    let control = read(db, root, group)?;
    rediscover(
        db,
        root,
        revision,
        None,
        control,
        false,
        Some((position, events)),
    )
    .await
}

fn rearm_raw_replay(control: &mut Control, revision: i64) {
    if let Some(pass) = control.pass.as_mut() {
        pass.revisit = true;
    } else {
        control.pass = Some(Pass {
            after: 0,
            through: control.ledger.last(),
            wake_revision: revision,
            revisit: false,
            parked: false,
        });
    }
}

async fn apply_signed_ingress(
    session: &Session,
    group: &GroupId,
    id: &MessageId,
    event: Value,
) -> Fallible<(IngestOutcome, Vec<String>, bool)> {
    let (disposition, chats) = session
        .probe_ingest_released(event, group)
        .await
        .map_err(display)?;
    let raw_handoff = if matches!(&disposition, IngestOutcome::Buffered { group_id, .. } if group_id == group)
    {
        match session.storage().get_message(id) {
            Ok(row) if &row.group_id == group && BUFFERED_REPLAY_STATES.contains(&row.state) => {
                StoredMessagePayload::decode(&row.payload).is_ok_and(|payload| {
                    payload
                        .as_raw_transport()
                        .is_some_and(|wire| &wire.id == id)
                })
            }
            Ok(_) | Err(StorageError::NotFound) => false,
            Err(error) => return Err(display(error)),
        }
    } else {
        false
    };
    Ok((disposition, chats, raw_handoff))
}

pub(super) async fn ingest_ordinary_sync(
    db: &mut Store<'_>,
    root: &mut Authority,
    revision: i64,
    stream: &str,
    events: Vec<Value>,
) -> Fallible<Value> {
    // The test only admits normal group ingress for the main route. The real
    // planner still uses its ordinary stream/cursor expressions.
    if !matches!(stream, "group-445" | "group-gossip") {
        return if events.is_empty() {
            Ok(json!({"stream":stream,"ingested":0,"failed":false}))
        } else {
            Err("ordinary ingress outside the qualified sync group".into())
        };
    }
    if events.is_empty() {
        return Ok(json!({"stream":stream,"ingested":0,"failed":false}));
    }
    let group = GroupId::new(hex::decode(&root.group).map_err(display)?);
    let mut control = read(db, root, &group)?;
    if control.released.is_none() {
        control.released = control.deferred_release.take();
    }
    let mut head = control
        .released
        .as_ref()
        .map(|pointer| read_release(db, &group, &control, pointer))
        .transpose()?;
    let mut retired = None;
    let mut replay = false;
    let mut chats = Vec::new();
    let mut processed = Vec::new();
    let (session, index, before) = db.hydrate(root, false)?;
    let scope = MessageScope::bind(db, root, revision, &control, &session)?;
    scope
        .run(&session, async {
            for event in events {
                let id = event["id"]
                    .as_str()
                    .ok_or("missing ordinary exact identity")?
                    .to_owned();
                let stamp = event["created_at"]
                    .as_u64()
                    .ok_or("missing ordinary sync timestamp")?;
                let message_id = MessageId::new(hex::decode(&id).map_err(display)?);
                let (disposition, output, raw_handoff) =
                    apply_signed_ingress(&session, &group, &message_id, event).await?;
                replay |= raw_handoff;
                chats.extend(output);
                if head.as_ref().is_some_and(|entry| entry.ticket.id == id)
                    && (disposition == IngestOutcome::Processed || raw_handoff)
                {
                    let pointer = control
                        .released
                        .take()
                        .ok_or("missing ordinary release ownership")?;
                    retired = Some(release_name(db, &group, pointer.position)?);
                    control.released = head.take().and_then(|entry| entry.previous);
                }
                processed.push((stamp, id));
            }
            Ok::<(), String>(())
        })
        .await?;
    scope.collect(db)?;
    session
        .note_sync_page(stream, &processed, 20, true)
        .map_err(display)?;
    let next = revision
        .checked_add(1)
        .ok_or("sync authority revision exhausted")?;
    db.sql.transaction(|| {
        commit_messages(db, next, &group, &mut control, &session)?;
        if replay {
            rearm_raw_replay(&mut control, next);
        }
        if let Some(path) = &retired {
            delete_release_node(db, path)?;
        }
        db.save_protocol(root, next, &session, index, &before)?;
        write_control(db, root, next, &control)?;
        db.activate(revision, root)
    })?;
    for hook in session.take_commit_hooks() {
        hook();
    }
    Ok(
        json!({"stream":stream,"ingested":processed.len(),"chats":chats,"failed":false,
        "ordinaryRetiredTicket":retired.is_some(),"rawReplayOwns":replay}),
    )
}

async fn rediscover(
    db: &mut Store<'_>,
    root: &mut Authority,
    revision: i64,
    input: Option<&str>,
    mut control: Control,
    abort: bool,
    planned: Option<(u64, Vec<Value>)>,
) -> Fallible<Value> {
    let group = control.group()?.clone();
    let output_path = group_path(db, &group, "output")?;
    if let Some(output) = db.maybe_read::<Output>(root, &output_path)? {
        if output.rediscovered {
            return Ok(json!({
                "revision":revision,"behindCursor":true,"output":output,
                "releasePending":control.released.is_some() || control.deferred_release.is_some(),
                "reopenedOutput":true,"trace":db.io
            }));
        }
        return Err("finish the earlier committed replay output first".into());
    }
    if control.released.is_none() {
        control.released = control.deferred_release.take();
    }
    let Some(pointer) = control.released.take() else {
        return Ok(json!({"complete":true,"revision":revision}));
    };
    if planned
        .as_ref()
        .is_some_and(|(position, _)| *position != pointer.position)
    {
        return Ok(json!({"revision":revision,"stalePlan":true,"releasePending":true}));
    }
    let path = release_name(db, &group, pointer.position)?;
    let entry = read_release(db, &group, &control, &pointer)?;
    let ticket = entry.ticket;
    let (session, index, before) = db.hydrate(root, false)?;
    let cursors = session.storage().sync_cursors().map_err(display)?;
    let cursor = cursors.iter().find(|cursor| cursor.stream == "group-445");
    let behind = cursor.is_some_and(|cursor| cursor.since > ticket.stamp);
    let exact = if let Some((_, events)) = planned {
        events
    } else {
        let url = url::Url::parse(input.ok_or("missing isolated relay URL")?).map_err(display)?;
        if url.scheme() != "ws" || url.host_str() != Some("127.0.0.1") {
            return Err("isolated rediscovery only accepts a loopback relay".into());
        }
        let relays = vec![url.to_string()];
        let cursor = cursor
            .filter(|_| behind)
            .ok_or("fixture did not advance beyond the released wrapper")?;
        let ordinary_filter = super::super::cursor_filter(
            json!({"ids":[ticket.id],"limit":1}),
            cursor.since,
            cursor.until,
        );
        if !super::super::relay::fetch_events(&relays, ordinary_filter, true)
            .await?
            .is_empty()
        {
            return Err("ordinary cursor unexpectedly discovered the older event".into());
        }
        super::super::relay::fetch_events(&relays, json!({"ids":[ticket.id],"limit":1}), true)
            .await?
    };
    let Some(event) = exact
        .into_iter()
        .find(|event| event["id"].as_str() == Some(ticket.id.as_str()))
    else {
        let next_candidate = entry.previous.or_else(|| control.deferred_release.take());
        if let Some(next_candidate) = next_candidate {
            let next = revision
                .checked_add(1)
                .ok_or("rediscovery revision exhausted")?;
            control.released = Some(next_candidate);
            db.sql.transaction(|| {
                db.check_message_revision(revision)?;
                queue_released(db, next, &mut control, ticket, true)?;
                write_control(db, root, next, &control)?;
                delete_release_node(db, &path)?;
                db.activate(revision, root)
            })?;
            return Ok(
                json!({"releasePending":true,"revision":next,"behindCursor":behind,"deferred":true}),
            );
        }
        return Ok(json!({"releasePending":true,"revision":revision,"behindCursor":behind}));
    };
    let scope = MessageScope::bind(db, root, revision, &control, &session)?;
    let id = MessageId::new(hex::decode(&ticket.id).map_err(display)?);
    let (disposition, chats, raw_handoff) = scope
        .run(&session, apply_signed_ingress(&session, &group, &id, event))
        .await?;
    scope.collect(db)?;
    if disposition != IngestOutcome::Processed && !raw_handoff {
        return Ok(json!({"releasePending":true,"revision":revision,"disposition":disposition}));
    }
    let next = revision
        .checked_add(1)
        .ok_or("rediscovery revision exhausted")?;
    let output = (!chats.is_empty()).then_some(Output {
        revision: next,
        chats,
        rediscovered: true,
    });
    control.released = entry.previous;
    let transaction = db.sql.transaction(|| {
        commit_messages(db, next, &group, &mut control, &session)?;
        if raw_handoff {
            rearm_raw_replay(&mut control, next);
        }
        write_control(db, root, next, &control)?;
        db.save_protocol(root, next, &session, index, &before)?;
        if let Some(output) = &output {
            db.put(root, &output_path, next, output)?;
        }
        delete_release_node(db, &path)?;
        if abort {
            return Err("injected exact recovery ownership interruption".into());
        }
        db.activate(revision, root)
    });
    if transaction
        .as_ref()
        .err()
        .is_some_and(|error| error == "injected exact recovery ownership interruption")
    {
        return Ok(json!({"revision":revision,"rolledBack":true}));
    }
    transaction?;
    for hook in session.take_commit_hooks() {
        hook();
    }
    Ok(
        json!({"revision":next,"behindCursor":behind,"output":output,"disposition":disposition,"rawReplayOwns":raw_handoff,"releasePending":control.released.is_some() || control.deferred_release.is_some()}),
    )
}
