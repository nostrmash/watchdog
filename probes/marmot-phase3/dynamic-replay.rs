//! Scratch route that commits canonical MDK replay with the message index and wake.
use super::{
    display, message_ledger::Ledger, AccountSql, Authority, Fallible, MlsIndex, Session, Store,
};
use cgka_traits::message::{MessageState, StoredMessagePayload};
use cgka_traits::storage::{
    BufferedReplayProgress, BufferedReplayWindow, GroupStorage, MessageStorage,
    RefusedRepairWindow, BUFFERED_REPLAY_STATES,
};
use cgka_traits::{EpochId, GroupId, MessageId, TransportMessage};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const DRIVER: &str = "mdk-replay/control";
const OUTPUT: &str = "mdk-replay/output";
const RELEASE: &str = "mdk-release/exact";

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
struct Control {
    ledger: Ledger,
    pass: Option<Pass>,
    repair: Option<Repair>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Pass {
    after: u32,
    through: u32,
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
    ceiling: u32,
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
    };
    let mut db = Store {
        sql,
        master,
        project,
        account: source.account,
        generation: 1,
        io: Default::default(),
    };
    let mut control = Control::default();
    let messages = session
        .storage()
        .list_messages(&source.group, EpochId(0))
        .map_err(display)?;
    sql.transaction(|| {
        sql.exec(
            "INSERT INTO probe_head VALUES (1, ?, 1, 0)",
            vec![db.account.as_str().into()],
        )
        .map_err(display)?;
        for row in &messages {
            control.ledger.append(&mut db, 1, &source.group, row)?;
        }
        let journal = db.save_protocol(&mut root, 1, &session, MlsIndex::default(), &[])?;
        if journal.as_array().is_none_or(|journal| !journal.is_empty()) {
            return Err("removed recipient has an unexpected publication".into());
        }
        db.put(&mut root, DRIVER, 1, &control)?;
        db.activate(0, &root)
    })?;
    Ok(json!({"revision":1,"removed":true,"epoch":record.epoch.0,"messages":messages.len()}))
}

fn read(db: &mut Store<'_>, root: &Authority) -> Fallible<Control> {
    Ok(db.maybe_read(root, DRIVER)?.unwrap_or_default())
}

pub(super) fn stage_wake(
    db: &mut Store<'_>,
    root: &mut Authority,
    revision: i64,
    group: &GroupId,
    wake: Option<GroupId>,
) -> Fallible<()> {
    if wake.as_ref() != Some(group) {
        return Err("protocol confirmation lacks a scoped replay wake".into());
    }
    let mut control = read(db, root)?;
    control.pass = Some(Pass {
        after: 0,
        through: control.ledger.last(),
        wake_revision: revision,
        revisit: false,
        parked: false,
    });
    db.put(root, DRIVER, revision, &control)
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
    if action == "ingest" {
        let message: TransportMessage =
            serde_json::from_str(input.ok_or("missing native peer input")?).map_err(display)?;
        let id = message.id.clone();
        let (session, index, before) = db.hydrate(root, false)?;
        if session.storage().get_message(&id).is_ok() {
            return Err("duplicate input already present in provider".into());
        }
        let chats = session.ingest(message).await.map_err(display)?;
        let row = session.storage().get_message(&id).map_err(display)?;
        if !chats.is_empty()
            || !BUFFERED_REPLAY_STATES.contains(&row.state)
            || row.group_id != group
        {
            return Err("MDK did not buffer the native input for this group".into());
        }
        let ordinal = db.sql.transaction(|| {
            let ordinal = control.ledger.append(db, next, &group, &row)?;
            db.save_protocol(root, next, &session, index, &before)?;
            db.put(root, DRIVER, next, &control)?;
            db.activate(revision, root)?;
            Ok(ordinal)
        })?;
        for hook in session.take_commit_hooks() {
            hook();
        }
        return Ok(json!({"revision":next,"ordinal":ordinal,"state":row.state}));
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
        session.join_welcome(welcome).await.map_err(display)?;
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
            before: u64::from(ceiling) + 1,
            ceiling,
            floor,
            remaining: 64,
            installed_epoch,
            admission_generation: admission.generation,
            welcome_id,
        });
        let result = db.sql.transaction(|| {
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
            through: u64::from(repair.ceiling),
            rows: ROWS,
            bytes: BYTES,
            reopen_remaining: repair.remaining,
        };
        let page = control.ledger.refused_page(db, &group, window)?;
        let selected = page.records.clone();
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
        for (_, row) in &selected {
            if session.storage().get_message(&row.id).map_err(display)? != *row {
                return Err("refused repair input diverged from committed scope".into());
            }
        }
        session
            .storage()
            .bind_probe_refused_page(group.clone(), window, page)
            .map_err(display)?;
        let progress = session
            .probe_advance_refused_repair(&group, window)
            .map_err(display)?;
        if progress.released != 0 {
            return Err("replacement fixture exceeds its reopen-only repair scope".into());
        }
        control.repair = progress.before.map(|before| {
            repair.remaining = progress.reopen_remaining;
            repair.before = before;
            repair
        });
        let result = db.sql.transaction(|| {
            for (ordinal, old) in &selected {
                let revised = session.storage().get_message(&old.id).map_err(display)?;
                control.ledger.edit(
                    db,
                    next,
                    &group,
                    u32::try_from(*ordinal).map_err(display)?,
                    Some(&old.id),
                    Some(&revised),
                )?;
            }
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
            "remaining":progress.reopen_remaining,"repairPending":control.repair.is_some()
        }));
    }
    if action == "rediscover" {
        return rediscover(db, root, revision, input).await;
    }
    if matches!(
        action,
        "fixture_refuse" | "fixture_reopen" | "fixture_release"
    ) {
        // Only the qualification harness can inject a refused legacy input.
        // This is a raw wrapper MDK retained before opening any payload.
        let ordinal = input
            .and_then(|value| value.parse::<u32>().ok())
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
        if session.storage().get_message(&old.id).map_err(display)? != old {
            return Err("fixture state conflicts with the scoped ledger".into());
        }
        let changed = if expected == MessageState::Failed {
            MessageState::Retryable
        } else {
            MessageState::Failed
        };
        if release && db.maybe_read::<Released>(root, RELEASE)?.is_some() {
            return Err("unsettled exact release fixture".into());
        }
        if changed == MessageState::Retryable {
            let window = RefusedRepairWindow {
                floor: old.epoch,
                before: u64::from(ordinal) + 1,
                through: u64::from(ordinal),
                rows: ROWS,
                bytes: BYTES,
                reopen_remaining: if release { 0 } else { 64 },
            };
            let page = control.ledger.refused_page(db, &group, window)?;
            if page.records.len() != 1 || page.records[0].0 != u64::from(ordinal) {
                return Err("wrong refused fixture row selected".into());
            }
            session
                .storage()
                .bind_probe_refused_page(group.clone(), window, page)
                .map_err(display)?;
            let repaired = session
                .probe_advance_refused_repair(&group, window)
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
            session
                .storage()
                .update_message_state(&old.id, changed)
                .map_err(display)?;
        }
        let replacement = match session.storage().get_message(&old.id) {
            Ok(value) if !release => Some(value),
            Err(cgka_traits::storage::StorageError::NotFound) if release => None,
            _ => return Err("refused row was not canonically reopened or released".into()),
        };
        let ticket = if release {
            let wire = raw
                .as_raw_transport()
                .ok_or("missing released raw wrapper")?;
            let event: Value = serde_json::from_slice(&wire.payload).map_err(display)?;
            let id = hex::encode(old.id.as_slice());
            if event["id"].as_str() != Some(id.as_str()) {
                return Err("released exact ID conflicts with native signed wrapper".into());
            }
            let stamp = event["created_at"]
                .as_u64()
                .ok_or("native wrapper has no timestamp")?;
            let beyond = stamp.checked_add(1).ok_or("fixture cursor overflow")?;
            session
                .note_sync_page("group-445", &[(beyond, id.clone())], 20, true)
                .map_err(display)?;
            Some(Released {
                group: root.group.clone(),
                id,
                stamp,
            })
        } else {
            None
        };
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
            control.ledger.edit(
                db,
                next,
                &group,
                ordinal,
                Some(&old.id),
                replacement.as_ref(),
            )?;
            db.save_protocol(root, next, &session, index, &before)?;
            if let Some(ticket) = &ticket {
                db.put(root, RELEASE, next, ticket)?;
            }
            db.put(root, DRIVER, next, &control)?;
            db.activate(revision, root)
        })?;
        return Ok(json!({
            "revision":next,"ordinal":ordinal,"state":changed,
            "calls":session.storage().probe_calls().map_err(display)?,"releasePending":ticket.is_some()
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
        after: u64::from(pass.after),
        through: u64::from(pass.through),
        rows: ROWS,
        bytes: BYTES,
    };
    if action == "faults" {
        return control.ledger.check_faults(db, &group, window, revision);
    }
    let page = control.ledger.page(db, &group, window)?;
    let selected = page
        .records
        .iter()
        .map(|(ordinal, row)| (*ordinal, row.clone()))
        .collect::<Vec<_>>();
    let (session, index, before) = db.hydrate(root, false)?;
    for (_, row) in &selected {
        if session.storage().get_message(&row.id).map_err(display)? != *row {
            return Err("staged message snapshot conflicts with authenticated replay row".into());
        }
    }
    if action != "omit" {
        session
            .storage()
            .bind_probe_replay_page(group.clone(), window, page)
            .map_err(display)?;
    }
    let (progress, chats) = session
        .probe_advance_buffered_replay(&group, window)
        .await
        .map_err(display)?;
    let calls = session.storage().probe_calls().map_err(display)?;
    let (examined, parked, forked) = match progress {
        BufferedReplayProgress::More { after } => {
            pass.after = u32::try_from(after).map_err(display)?;
            control.pass = Some(pass);
            (after, false, false)
        }
        BufferedReplayProgress::Complete => {
            control.pass = (pass.revisit || control.ledger.last() > pass.through).then(|| Pass {
                after: if pass.revisit { 0 } else { pass.through },
                through: control.ledger.last(),
                wake_revision: next,
                revisit: false,
                parked: false,
            });
            (u64::from(pass.through), false, false)
        }
        BufferedReplayProgress::Parked { after, forked } => {
            pass.after = u32::try_from(after).map_err(display)?;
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
        // A parking disposition can change the stopping row itself. Commit
        // changes to the authenticated selection even when the cursor stops
        // short of it, so a later valid wake does not misread its disposition.
        for (ordinal, old) in &selected {
            let replacement = match session.storage().get_message(&old.id) {
                Ok(value) => Some(value),
                Err(cgka_traits::storage::StorageError::NotFound) => None,
                Err(error) => return Err(display(error)),
            };
            if replacement.as_ref() != Some(old) {
                control.ledger.edit(
                    db,
                    next,
                    &group,
                    u32::try_from(*ordinal).map_err(display)?,
                    Some(&old.id),
                    replacement.as_ref(),
                )?;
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
        "workPending":control.pass.is_some(),"parked":parked,"forked":forked,"trace":db.io,"calls":calls
    }))
}

async fn rediscover(
    db: &mut Store<'_>,
    root: &mut Authority,
    revision: i64,
    input: Option<&str>,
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
    let Some(ticket) = db.maybe_read::<Released>(root, RELEASE)? else {
        return Ok(json!({"complete":true,"revision":revision}));
    };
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
    let chats = session.ingest_event(event).await.map_err(display)?;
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
    db.sql.transaction(|| {
        db.save_protocol(root, next, &session, index, &before)?;
        db.put(root, OUTPUT, next, &output)?;
        let rows = db
            .sql
            .exec(
                "DELETE FROM probe_record WHERE name=?",
                vec![RELEASE.into()],
            )
            .map_err(display)?
            .rows_written();
        if rows != 1 || root.expected.remove(RELEASE).is_none() {
            return Err("missing committed rediscovery obligation".into());
        }
        db.activate(revision, root)
    })?;
    for hook in session.take_commit_hooks() {
        hook();
    }
    Ok(json!({"revision":next,"behindCursor":true,"output":output,"releasePending":false}))
}
