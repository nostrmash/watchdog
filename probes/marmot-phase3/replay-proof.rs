//! Scratch-only proof of a committed input batch and application output handoff.
use super::{display, Authority, Fallible, Pointer, Store};
use cgka_traits::TransportMessage;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const CHECKPOINT: &str = "probe-replay/checkpoint";
const ROWS_PER_PAGE: usize = 2;
const MAX_INPUTS: usize = 64;

#[derive(Clone, Deserialize, Serialize)]
struct Checkpoint {
    group: String,
    batch: i64,
    upper: usize,
    cursor: usize,
    next: Option<Pointer>,
    pending: Option<Pointer>,
}

#[derive(Deserialize, Serialize)]
struct Page {
    first: usize,
    messages: Vec<TransportMessage>,
    next: Option<Pointer>,
}

#[derive(Deserialize, Serialize)]
struct Output {
    token: String,
    chats: Vec<String>,
}

fn page_name(state: &Checkpoint) -> String {
    format!(
        "probe-replay-page/{}/{}/{}",
        state.group, state.batch, state.cursor
    )
}

fn output_name(state: &Checkpoint) -> String {
    format!(
        "probe-replay-output/{}/{}/{}",
        state.group, state.batch, state.cursor
    )
}

fn page_at(db: &mut Store<'_>, state: &Checkpoint) -> Fallible<Option<Page>> {
    let name = page_name(state);
    let remaining = state
        .upper
        .checked_sub(state.cursor)
        .ok_or("invalid replay bounds")?;
    if !(1..=MAX_INPUTS).contains(&state.upper) {
        return Err("invalid replay upper bound".into());
    }
    let Some(pointer) = &state.next else {
        if remaining != 0 || db.raw(&name)?.is_some() {
            return Err("incomplete replay commitment".into());
        }
        return Ok(None);
    };
    if pointer.revision != state.batch {
        return Err("replay page belongs to a different batch".into());
    }
    let page: Page = db.read_point(pointer, &name)?;
    let count = remaining.min(ROWS_PER_PAGE);
    if count == 0
        || page.first != state.cursor
        || page.messages.len() != count
        || page.next.is_some() != (remaining > count)
    {
        return Err("invalid replay page boundaries".into());
    }
    Ok(Some(page))
}

pub(super) async fn run(
    db: &mut Store<'_>,
    root: &mut Authority,
    revision: i64,
    action: &str,
    input: Option<&str>,
) -> Fallible<Value> {
    if action == "seed" {
        if root.expected.contains_key(CHECKPOINT) {
            return Err("fixture already has a committed input batch".into());
        }
        let messages: Vec<TransportMessage> =
            serde_json::from_str(input.ok_or("missing input")?).map_err(display)?;
        if !(1..=MAX_INPUTS).contains(&messages.len()) {
            return Err("invalid replay batch size".into());
        }
        let mut state = Checkpoint {
            batch: revision + 1,
            group: root.group.clone(),
            upper: messages.len(),
            cursor: 0,
            next: None,
            pending: None,
        };
        db.sql.transaction(|| {
            for (page, messages) in messages.chunks(ROWS_PER_PAGE).enumerate().rev() {
                state.cursor = page * ROWS_PER_PAGE;
                state.next = Some(db.write(
                    &page_name(&state),
                    state.batch,
                    &Page {
                        first: state.cursor,
                        messages: messages.to_vec(),
                        next: state.next.take(),
                    },
                )?);
            }
            db.put(root, CHECKPOINT, state.batch, &state)?;
            db.activate(revision, root)
        })?;
        return Ok(json!({"revision": state.batch, "count": state.upper}));
    }

    if !matches!(action, "ack" | "faults" | "step" | "abort") {
        return Err("unknown replay fixture action".into());
    }
    let mut state: Checkpoint = db.read(root, CHECKPOINT)?;
    if state.group != root.group || state.batch <= 0 || state.batch > revision {
        return Err("replay checkpoint has an invalid scope".into());
    }
    let pending = state
        .pending
        .as_ref()
        .map(|point| db.read_point::<Output>(point, &output_name(&state)))
        .transpose()?;
    if pending
        .as_ref()
        .is_some_and(|output| output.token != format!("{}:{}", state.batch, state.cursor))
    {
        return Err("invalid replay output token".into());
    }
    if action == "ack" {
        if pending.as_ref().map(|output| output.token.as_str()) != input || pending.is_none() {
            return Err("stale replay acknowledgement".into());
        }
        state.pending = None;
        db.sql.transaction(|| {
            db.put(root, CHECKPOINT, revision + 1, &state)?;
            db.activate(revision, root)
        })?;
        return Ok(json!({"revision":revision + 1, "cursor":state.cursor}));
    }
    if action == "faults" {
        return verify_refusals(db, &state);
    }
    if let Some(output) = pending {
        return Ok(
            json!({"revision":revision, "cursor":state.cursor, "output":output,
            "reopenedOutput":true, "trace":db.io}),
        );
    }
    let Some(page) = page_at(db, &state)? else {
        return Ok(
            json!({"revision":revision, "cursor":state.cursor, "complete":true, "trace":db.io}),
        );
    };
    let (session, index, before) = db.hydrate(root, false)?;
    let mut chats = Vec::new();
    for message in page.messages {
        chats.extend(session.ingest(message).await.map_err(display)?);
    }
    let count = (state.upper - state.cursor).min(ROWS_PER_PAGE);
    state.cursor += count;
    state.next = page.next;
    let output = Output {
        token: format!("{}:{}", state.batch, state.cursor),
        chats,
    };
    let commit = db.sql.transaction(|| {
        db.save_protocol(root, revision + 1, &session, index, &before)?;
        state.pending = Some(db.write(&output_name(&state), revision + 1, &output)?);
        db.put(root, CHECKPOINT, revision + 1, &state)?;
        if action == "abort" {
            return Err("injected replay abort".into());
        }
        db.activate(revision, root)
    });
    if commit
        .as_ref()
        .err()
        .is_some_and(|error| error == "injected replay abort")
    {
        return Ok(json!({"revision":revision, "rolledBack":true}));
    }
    commit?;
    for callback in session.take_commit_hooks() {
        callback();
    }
    Ok(
        json!({"revision":revision + 1, "cursor":state.cursor, "count":count,
        "output":output, "trace":db.io}),
    )
}

fn verify_refusals(db: &mut Store<'_>, state: &Checkpoint) -> Fallible<Value> {
    let name = page_name(state);
    let original = page_at(db, state)?.ok_or("fixture expects a page")?;
    let mut outcomes = Vec::new();
    for mode in [
        "missing",
        "stale",
        "stale-linked",
        "wrong-scope",
        "truncated",
        "wrong-range",
        "missing-next",
    ] {
        let mut candidate = state.clone();
        let result = db.sql.transaction(|| {
            let mut page: Page =
                db.read_point(state.next.as_ref().ok_or("fixture missing page")?, &name)?;
            match mode {
                "missing" => {
                    db.sql
                        .exec(
                            "DELETE FROM probe_record WHERE name = ?",
                            vec![name.as_str().into()],
                        )
                        .map_err(display)?;
                }
                "stale" => {
                    db.write(&name, state.batch - 1, &original)?;
                }
                "stale-linked" => {
                    candidate.next = Some(db.write(&name, state.batch - 1, &original)?);
                }
                "wrong-scope" => {
                    candidate.group.push('0');
                }
                "truncated" => {
                    page.messages.pop();
                    candidate.next = Some(db.write(&name, state.batch, &page)?);
                }
                "wrong-range" => {
                    page.first += 1;
                    candidate.next = Some(db.write(&name, state.batch, &page)?);
                }
                "missing-next" => {
                    page.next = None;
                    candidate.next = Some(db.write(&name, state.batch, &page)?);
                }
                _ => return Err("unknown replay fixture".into()),
            }
            outcomes.push((mode, page_at(db, &candidate).is_err()));
            Err::<(), _>("restore replay fixture".into())
        });
        if result
            .as_ref()
            .err()
            .is_none_or(|error| error != "restore replay fixture")
        {
            result?;
        }
    }
    Ok(json!({"refused":outcomes, "trace":db.io}))
}
