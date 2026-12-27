//! Scratch route that commits canonical MDK replay with the message index and wake.
use super::{
    display,
    message_identities::{IdIndex, Location},
    message_ledger::Ledger,
    AccountSql, Authority, Fallible, MlsIndex, Pointer, Session, Store,
};
use cgka_traits::message::{MessageState, StoredMessagePayload};
use cgka_traits::storage::{
    BufferedReplayProgress, BufferedReplayWindow, GroupStorage, MessageStorage,
    RefusedRepairWindow, BUFFERED_REPLAY_STATES,
};
use cgka_traits::{
    EpochId, GroupId, MessageId, StorageError, StorageProvider, StorageResult, TransportMessage,
};
use marmot_worker_runtime::{with_message_reader, MessageRead, OrderedMessage};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{cell::RefCell, future::Future, rc::Rc};

const DRIVER: &str = "mdk-replay/control";
const OUTPUT: &str = "mdk-replay/output";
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

fn release_name(position: u64) -> String {
    format!("mdk-release/{position:016x}")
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
    identities: IdIndex,
    pass: Option<Pass>,
    repair: Option<Repair>,
    released: Option<ReleasePointer>,
    release_next: u64,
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
    welcome_id: MessageId,
}

#[derive(Deserialize)]
struct RemovedSource {
    account: String,
    group: GroupId,
    sealed: Vec<u8>,
}

pub(super) fn seed_removed(
    sql: &AccountSql,
    master: &[u8; 32],
    project: &str,
    input: Option<&str>,
) -> Fallible<Value> {
    let source: RemovedSource =
        serde_json::from_str(input.ok_or("missing sealed removed copy")?).map_err(display)?;
    let session =
        Session::open_publications(master, project, &source.account, &source.sealed, Vec::new())
            .map_err(display)?;
    let record = session
        .storage()
        .get_group(&source.group)
        .map_err(display)?;
    if !record.removed {
        return Err("sealed fixture must be a removed group copy".into());
    }
    let mut root = Authority {
        group: hex::encode(source.group.as_slice()),
        expected: Default::default(),
        message_ledger: true,
    };
    let mut db = Store {
        sql,
        master,
        project,
        account: source.account,
        generation: 1,
        io: Default::default(),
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
            return Err("removed recipient has an unexpected publication".into());
        }
        db.activate(0, &root)
    })?;
    Ok(json!({"revision":1,"removed":true,"epoch":record.epoch.0,"messages":messages}))
}

pub(super) fn read(db: &mut Store<'_>, root: &Authority) -> Fallible<Control> {
    if !root.message_ledger {
        return Err("operation requires authoritative granular messages".into());
    }
    db.read(root, DRIVER)
}

pub(super) fn write_control(
    db: &mut Store<'_>,
    root: &mut Authority,
    revision: i64,
    control: &Control,
) -> Fallible<()> {
    db.put(root, DRIVER, revision, control)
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
    let mut control = Control::default();
    for row in &source {
        let ordinal = control.ledger.append(db, revision, group, row)?;
        control.identities.edit(
            db,
            revision,
            &row.id,
            None,
            Some(Location {
                group: group.clone(),
                ordinal,
            }),
        )?;
    }
    write_control(db, root, revision, &control)?;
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
    db.check_message_revision(revision.checked_sub(1).ok_or("invalid message revision")?)?;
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
            control
                .identities
                .edit(db, revision, id, old_location.as_ref(), new_location)?;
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
        let ticket = release_ticket(&row)?;
        let position = control
            .release_next
            .checked_add(1)
            .ok_or("exact release queue exhausted")?;
        let entry = ReleaseEntry {
            ticket,
            previous: control.released.take(),
        };
        let point = db.write(&release_name(position), revision, &entry)?;
        control.released = Some(ReleasePointer { position, point });
        control.release_next = position;
    }
    control.ledger.advance_to(last)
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
    io: std::collections::BTreeMap<String, super::Counts>,
}

pub(super) struct MessageScope(Rc<RefCell<MessageReader>>);

impl MessageScope {
    pub(super) fn bind(
        db: &Store<'_>,
        root: &Authority,
        revision: i64,
        control: &Control,
        session: &Session,
    ) -> Fallible<Self> {
        let group = GroupId::new(hex::decode(&root.group).map_err(display)?);
        session
            .storage()
            .bind_message_ledger(group.clone(), control.ledger.last())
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
            identities: control.identities.clone(),
            reads: 0,
            decoded_bytes: 0,
            io: Default::default(),
        }))))
    }

    pub(super) async fn run<T>(&self, session: &Session, future: impl Future<Output = T>) -> T {
        let reader = self.0.clone();
        with_message_reader(
            session.storage(),
            move |query| {
                reader
                    .try_borrow_mut()
                    .map_err(|_| StorageError::Backend("recursive message reader".into()))?
                    .read(query)
            },
            future,
        )
        .await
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
    fn read(&mut self, query: MessageRead) -> StorageResult<Vec<OrderedMessage>> {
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
        };
        let result = (|| {
            db.check_message_revision(self.revision)?;
            match query {
                MessageRead::Point(id) => {
                    let Some(at) = self.identities.find(&mut db, &id)? else {
                        return Ok(Vec::new());
                    };
                    if at.group != self.group {
                        return Err("native ID belongs to an unloaded group".into());
                    }
                    let row = self
                        .ledger
                        .point(&mut db, &at.group, at.ordinal)?
                        .ok_or("identity index refers to a missing message")?;
                    if row.id != id {
                        return Err("identity and arrival indexes disagree".into());
                    }
                    Ok(vec![(at.ordinal, row)])
                }
                MessageRead::Select(query) => {
                    if query.group != self.group {
                        return Err("message query outside its authenticated scope".into());
                    }
                    let selected = self.ledger.complete_selection(&mut db, &query)?;
                    verify_selected(&self.identities, &mut db, &self.group, &selected)?;
                    Ok(selected)
                }
            }
        })();
        self.io = db.io;
        let result: Vec<OrderedMessage> = result.map_err(StorageError::Backend)?;
        self.decoded_bytes = self.decoded_bytes.saturating_add(
            result
                .iter()
                .map(|(_, row)| row.payload.len())
                .sum::<usize>(),
        );
        let proof_bytes = self
            .io
            .values()
            .map(|counts| counts.sealed_bytes_read)
            .sum::<usize>();
        if self.decoded_bytes > 2 * 1024 * 1024 || proof_bytes > 8 * 1024 * 1024 {
            return Err(StorageError::Capacity(
                "message operation exceeded its verified working-set allowance".into(),
            ));
        }
        Ok(result)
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
    let group = GroupId::new(hex::decode(&root.group).map_err(display)?);
    let mut control = read(db, root)?;
    let next = revision.checked_add(1).ok_or("replay revision exhausted")?;
    let pending: Option<Output> = db.maybe_read(root, OUTPUT)?;
    if action == "ack" {
        let expected = input.and_then(|token| token.parse::<i64>().ok());
        if pending.as_ref().map(|output| output.revision) != expected || expected.is_none() {
            return Err("stale replay output acknowledgement".into());
        }
        db.sql.transaction(|| {
            let removed = db
                .sql
                .exec("DELETE FROM probe_record WHERE name=?", vec![OUTPUT.into()])
                .map_err(display)?
                .rows_written();
            if removed != 1 || root.expected.remove(OUTPUT).is_none() {
                return Err("committed replay output is missing".into());
            }
            db.activate(revision, root)
        })?;
        return Ok(json!({"revision":next}));
    }
    if matches!(
        action,
        "point" | "missing_identity_proof" | "overlay_checks"
    ) {
        let id =
            MessageId::new(hex::decode(input.ok_or("missing exact message ID")?).map_err(display)?);
        if action == "missing_identity_proof" {
            control.identities.check_missing_proof(db, &id)?;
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
        let point = scope
            .run(&session, async { storage.get_message(&id) })
            .await;
        storage.require_probe_coverage().map_err(display)?;
        let state = match point {
            Ok(row) => Some(row.state),
            Err(StorageError::NotFound) => None,
            Err(error) => return Err(display(error)),
        };
        scope.collect(db)?;
        return Ok(
            json!({"revision":revision,"present":state.is_some(),"state":state,"trace":db.io}),
        );
    }
    if action == "ingest" {
        let message: TransportMessage =
            serde_json::from_str(input.ok_or("missing native peer input")?).map_err(display)?;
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
    if matches!(action, "replace" | "replace_abort") {
        if control.repair.is_some() {
            return Err("finish the already committed replacement repair first".into());
        }

        let welcome: TransportMessage =
            serde_json::from_str(input.ok_or("missing replacement Welcome")?).map_err(display)?;
        let (session, index, before) = db.hydrate(root, false)?;
        session
            .storage()
            .enable_probe_replay_wakes()
            .map_err(display)?;
        let scope = MessageScope::bind(db, root, revision, &control, &session)?;
        scope
            .run(&session, session.join_welcome(welcome))
            .await
            .map_err(display)?;
        scope.collect(db)?;
        let (woken_group, floor) = session
            .storage()
            .probe_refused_repair()
            .map_err(display)?
            .ok_or("replacement Welcome did not atomically stage required raw repair")?;
        if woken_group != group
            || session.storage().probe_replay_wake().map_err(display)? != Some(group.clone())
        {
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
        let ceiling = control.ledger.last();
        control.pass = Some(Pass {
            after: 0,
            through: ceiling,
            wake_revision: next,
            revisit: false,
            parked: false,
        });
        control.repair = Some(Repair {
            before: ceiling + 1,
            ceiling,
            floor,
            remaining: 64,
            installed_epoch,
            admission_generation: admission.generation,
            welcome_id,
        });
        let result = db.sql.transaction(|| {
            commit_messages(db, next, &group, &mut control, &session)?;
            db.save_protocol(root, next, &session, index, &before)?;
            db.put(root, DRIVER, next, &control)?;
            if action == "replace_abort" {
                return Err("injected abort before replacement authority".into());
            }
            db.activate(revision, root)
        });
        if action == "replace_abort"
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
            json!({"revision":next,"epoch":installed_epoch.0,"repairPending":true,"floor":floor.0}),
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
        let page = control.ledger.refused_page(db, &group, window)?;
        verify_selected(&control.identities, db, &group, &page.records)?;
        let (session, index, before) = db.hydrate(root, false)?;
        let installed = session.storage().get_group(&group).map_err(display)?;
        let admission = session
            .storage()
            .invitation_admission(&group)
            .map_err(display)?;
        if installed.removed
            || installed.unrecoverable
            || installed.local_copy_install_epoch != repair.installed_epoch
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
            db.put(root, DRIVER, next, &control)?;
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
            "remaining":progress.reopen_remaining,"repairPending":control.repair.is_some(),"released":progress.released,"releasePending":control.released.is_some()
        }));
    }
    if action == "rediscover" {
        return rediscover(db, root, revision, input, control).await;
    }
    if matches!(
        action,
        "fixture_refuse" | "fixture_reopen" | "fixture_release"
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
        let release = action == "fixture_release";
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
            let page = control.ledger.refused_page(db, &group, window)?;
            if page.records.len() != 1 || page.records[0].0 != ordinal {
                return Err("wrong refused fixture row selected".into());
            }
            verify_selected(&control.identities, db, &group, &page.records)?;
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
        if release {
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
            db.put(root, DRIVER, next, &control)?;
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
    verify_selected(&control.identities, db, &group, &page.records)?;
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
            db.put(root, OUTPUT, next, output)?;
        }
        if action == "abort" {
            return Err("injected abort before replay progress".into());
        }
        db.put(root, DRIVER, next, &control)?;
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

async fn rediscover(
    db: &mut Store<'_>,
    root: &mut Authority,
    revision: i64,
    input: Option<&str>,
    mut control: Control,
) -> Fallible<Value> {
    if let Some(output) = db.maybe_read::<Output>(root, OUTPUT)? {
        if output.rediscovered {
            return Ok(json!({
                "revision":revision,"behindCursor":true,"output":output,
                "releasePending":false,"reopenedOutput":true,"trace":db.io
            }));
        }
        return Err("finish the earlier committed replay output first".into());
    }
    let Some(pointer) = control.released.take() else {
        return Ok(json!({"complete":true,"revision":revision}));
    };
    let path = release_name(pointer.position);
    let entry: ReleaseEntry = db.read_point(&pointer.point, &path)?;
    if pointer.position > control.release_next
        || entry.previous.as_ref().is_some_and(|previous| {
            previous.position >= pointer.position
                || previous.point.revision > pointer.point.revision
        })
    {
        return Err("invalid exact release continuation".into());
    }
    let ticket = entry.ticket;
    if ticket.group != root.group
        || ticket.id.len() != 64
        || !ticket.id.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err("invalid scope of authorized exact rediscovery".into());
    }
    let url = url::Url::parse(input.ok_or("missing isolated relay URL")?).map_err(display)?;
    if url.scheme() != "ws" || url.host_str() != Some("127.0.0.1") {
        return Err("isolated rediscovery only accepts a loopback relay".into());
    }
    let relays = vec![url.to_string()];
    let (session, index, before) = db.hydrate(root, false)?;
    let cursors = session.storage().sync_cursors().map_err(display)?;
    let cursor = cursors
        .iter()
        .find(|cursor| cursor.stream == "group-445")
        .ok_or("missing main sync cursor")?;
    if cursor.since <= ticket.stamp {
        return Err("fixture did not advance beyond the released wrapper".into());
    }
    let ordinary_filter = super::super::cursor_filter(
        json!({"ids":[ticket.id],"limit":1}),
        cursor.since,
        cursor.until,
    );
    let ordinary = super::super::relay::fetch_events(&relays, ordinary_filter, true).await?;
    if !ordinary.is_empty() {
        return Err("ordinary cursor unexpectedly discovered the older event".into());
    }
    let exact =
        super::super::relay::fetch_events(&relays, json!({"ids":[ticket.id],"limit":1}), true)
            .await?;
    let Some(event) = exact
        .into_iter()
        .find(|event| event["id"].as_str() == Some(ticket.id.as_str()))
    else {
        return Ok(json!({"releasePending":true,"revision":revision,"behindCursor":true}));
    };
    let scope = MessageScope::bind(db, root, revision, &control, &session)?;
    let chats = scope
        .run(&session, session.ingest_event(event))
        .await
        .map_err(display)?;
    scope.collect(db)?;
    let group = GroupId::new(hex::decode(&root.group).map_err(display)?);
    if chats.len() != 1 {
        return Err(
            "rediscovered wrapper did not produce the expected canonical projection".into(),
        );
    }
    let next = revision
        .checked_add(1)
        .ok_or("rediscovery revision exhausted")?;
    let output = Output {
        revision: next,
        chats,
        rediscovered: true,
    };
    control.released = entry.previous;
    db.sql.transaction(|| {
        commit_messages(db, next, &group, &mut control, &session)?;
        write_control(db, root, next, &control)?;
        db.save_protocol(root, next, &session, index, &before)?;
        db.put(root, OUTPUT, next, &output)?;
        let rows = db
            .sql
            .exec(
                "DELETE FROM probe_record WHERE name=?",
                vec![path.as_str().into()],
            )
            .map_err(display)?
            .rows_written();
        if rows != 1 {
            return Err("missing committed rediscovery obligation".into());
        }
        db.activate(revision, root)
    })?;
    for hook in session.take_commit_hooks() {
        hook();
    }
    Ok(
        json!({"revision":next,"behindCursor":true,"output":output,"releasePending":control.released.is_some()}),
    )
}
