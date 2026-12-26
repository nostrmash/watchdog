//! Close expired application delivery without resending the alert or claiming
//! relay acceptance. Only locally committed application messages qualify.
use super::*;

// Ordinary alert usefulness follows the D1 outbox settlement window.
const CHAT_DELIVERY_WINDOW_MS: u64 = 900_000;
const MAX_CANDIDATES: usize = 8;
const MAX_RETIREMENTS: usize = 2;

struct ExpiredChat {
    slot: usize,
    entry: Entry,
    material: Map<String, Value>,
    receipt: Receipt,
    publication: PreparedPublication,
}

fn elapsed(started: u64, now: u64) -> bool {
    started != 0 && now.saturating_sub(started) > CHAT_DELIVERY_WINDOW_MS
}

fn independent_chat(publication: &PreparedPublication) -> bool {
    publication.operation_kind == "chat"
        && publication.pending_ref.is_none()
        && !publication.needs_mdk_confirm
        && publication.welcomes.is_empty()
        && publication.push_trigger.is_none()
        && publication.push_phase == "not_attempted"
        && matches!(
            publication.message_phase.as_str(),
            "accepted_pending" | "prepared" | "completion_unknown"
        )
}

pub(super) fn window_elapsed(publication: &PreparedPublication, now: u64) -> bool {
    elapsed(publication.started_at_ms, now) && independent_chat(publication)
}

fn expired(
    store: &mut Store<'_>,
    slot: usize,
    entry: Entry,
    now: u64,
) -> Result<Option<ExpiredChat>> {
    let material: Map<String, Value> =
        store.read("prepared", &entry.key, &entry.prepared, RECORD_LIMIT)?;
    preparation_schema(&material)?;
    if material["operation_kind"] != "chat" {
        return Ok(None);
    }
    let receipt: Receipt = store.read("receipt", &entry.key, &entry.receipt, RECORD_LIMIT)?;
    let mut fields = receipt.fields.clone();
    if receipt.attempts.is_some() && fields.insert("publications".into(), json!([])).is_some() {
        return Err(corrupt());
    }
    let projection = Receipt {
        fields,
        push_phases: receipt.push_phases.clone(),
        attempts: None,
        acceptance: None,
        outcomes: None,
    };
    let publication = join(&material, &projection)?;
    if store
        .cipher
        .operation_key(&publication.alert_id)
        .map_err(|_| corrupt())?
        != entry.key
        || entry.unresolved_since != Some(publication.started_at_ms)
    {
        return Err(corrupt());
    }
    if !window_elapsed(&publication, now) || store.sql.publication_in_flight(&publication.alert_id) {
        return Ok(None);
    }
    if let Some(tree) = &receipt.attempts {
        let acceptance = receipt.acceptance.as_ref().ok_or_else(corrupt)?;
        let outcomes = receipt.outcomes.as_ref().ok_or_else(corrupt)?;
        outcomes.validate()?;
        if !tree.is_indexed()
            || acceptance.has_push
            || !acceptance.messages.is_empty()
            || outcomes.summary.tally.targets != 0
        {
            return Err(corrupt());
        }
    } else {
        let attempts = receipt
            .fields
            .get("publications")
            .and_then(Value::as_array)
            .ok_or_else(corrupt)?;
        let acceptance = AttemptAcceptance::from_records(attempts)?;
        if acceptance.has_push || !acceptance.messages.is_empty() {
            return Err(corrupt());
        }
    }
    Ok(Some(ExpiredChat {
        slot,
        entry,
        material,
        receipt,
        publication,
    }))
}

/// Read the authenticated fixed-size directory and at most eight candidate
/// publications. Save the next slot with the same CAS as any retirement.
pub(in crate::durable) fn settle_due(
    sql: &AccountSql,
    key: [u8; 32],
    project: &str,
    row: &Row,
    command: &Command,
    now: u64,
    fault: Option<&str>,
) -> Result<Value> {
    if !row.sealed.starts_with(OUTCOMES_MAGIC) {
        return Ok(json!({"ok":true,"settled":0}));
    }
    let mut store = Store::new(sql, &key, project, row)?;
    let mut head = store.head(row)?;
    let Readiness { body, .. } = store.read("readiness", ACCOUNT, &head.readiness, RECORD_LIMIT)?;
    if command
        .sender_pubkey
        .as_ref()
        .is_some_and(|sender| sender != &row.account_hex)
    {
        return Err("sender identity mismatch".into());
    }
    if command
        .recipient
        .as_ref()
        .is_some_and(|recipient| body["recipient"].as_str() != Some(recipient))
    {
        return Err("recipient identity mismatch".into());
    }

    let mut directory = store.directory(&head)?;
    let mut pages = (0..PAGES)
        .map(|index| store.page(&head, index))
        .collect::<Result<Vec<_>>>()?;
    let start = usize::from(head.settlement_slot.unwrap_or(0));
    if start >= ACTIVE
        || pages
            .iter()
            .flatten()
            .filter(|entry| entry.is_some())
            .count()
            != head.active
    {
        return Err(corrupt());
    }
    let mut selected = Vec::new();
    let mut examined = 0;
    let mut cursor = None;
    for offset in 0..ACTIVE {
        let slot = (start + offset) % ACTIVE;
        let Some(entry) = &pages[slot / WIDTH][slot % WIDTH] else {
            continue;
        };
        if directory.slots.get(&entry.key).copied().map(usize::from) != Some(slot) {
            return Err(corrupt());
        }
        if !entry
            .unresolved_since
            .is_some_and(|started| elapsed(started, now))
        {
            continue;
        }
        if examined == MAX_CANDIDATES || selected.len() == MAX_RETIREMENTS {
            cursor = Some(slot as u8);
            break;
        }
        examined += 1;
        store.attempt_owner = Some(entry.key.clone());
        if let Some(work) = expired(&mut store, slot, entry.clone(), now)? {
            selected.push(work);
        }
    }

    let count = selected.len();
    if count != 0 || cursor != head.settlement_slot {
        head.settlement_slot = cursor;
        let next = next_revision(row)?;
        head.writer = writer_id()?;
        head.committed_at_ms = marmot_worker_runtime::clock::unix_ms();
        let mut history = head.adaptive.take().ok_or_else(corrupt)?;
        sql.transaction(|| {
            let mut changed_pages = std::collections::BTreeSet::new();
            for work in selected {
                let owner = &work.entry.key;
                history::check_absent(&mut store, "retired_prepared", owner)?;
                history::check_absent(&mut store, "retired_receipt", owner)?;
                let prepared = store.write("retired_prepared", owner, next, &work.material, RECORD_LIMIT)?;
                let tree = match work.receipt.attempts {
                    Some(tree) => Some(tree),
                    None => {
                        let records = work.receipt.fields.get("publications").and_then(Value::as_array).ok_or_else(corrupt)?;
                        attempts::Attempts::write(&mut store, owner, next, None, &[], records, true)?
                    }
                };
                let archive = tree.map(|tree| store.write("retired_receipt", owner, next, &tree, attempts::ARCHIVE_LIMIT)).transpose()?;
                let mut fact = marmot_worker_runtime::publication_tombstone(&work.publication, project);
                fact.message_phase = "completion_unknown".into();
                fact.push_phase = "expired".into();
                fact.updated_at_ms = fact.updated_at_ms.max(now);
                let fact = stamp_tombstone(fact, &key, project, &row.account_hex, next, &head.writer)
                    .map_err(|error| error.to_string())?;
                history.insert_retirement(&mut store, next, &fact, archive, Some(prepared))?;
                if fault == Some("after_index_insert") {
                    return Err("crash_injected:after_index_insert".into());
                }
                sql.exec("DELETE FROM marmot_granular WHERE generation=? AND name=? AND family IN ('prepared','receipt')",
                    vec![(GENERATION as i64).into(), owner.as_str().into()]).map_err(|error| error.to_string())?;
                directory.slots.remove(owner).ok_or_else(corrupt)?;
                let index = directory.order.iter().position(|key| key == owner).ok_or_else(corrupt)?;
                directory.order.remove(index);
                changed_pages.insert(work.slot / WIDTH);
                pages[work.slot / WIDTH][work.slot % WIDTH] = None;
            }
            head.active = head.active.checked_sub(count).ok_or_else(corrupt)?;
            head.unresolved = head.unresolved.checked_sub(count).ok_or_else(corrupt)?;
            head.retired = history.facts;
            head.adaptive = Some(history);
            for index in changed_pages {
                store.write_page(&mut head, index, next, &pages[index])?;
            }
            if count != 0 {
                head.directory = store.write("directory", ACCOUNT, next, &directory, DIRECTORY_LIMIT)?;
            }
            store.set_head(row, next, &row.floors, &head)
        })?;
    }
    Ok(json!({"ok":true,"settled":count,"moreDue":cursor.is_some(),"trace":store.trace}))
}

pub(in crate::durable) fn settled_preparation(
    sql: &AccountSql,
    key: [u8; 32],
    project: &str,
    row: &Row,
    id: &str,
) -> Result<Value> {
    let mut store = Store::new(sql, &key, project, row)?;
    let head = store.head(row)?;
    let fact = retired_fact(&mut store, row, &head, project, &key, id)?.ok_or_else(corrupt)?;
    let prepared = head
        .adaptive
        .ok_or_else(corrupt)?
        .archived_preparation(&mut store, id)?
        .ok_or_else(corrupt)?;
    Ok(json!({"message":prepared["message"],"messagePhase":fact.message_phase}))
}
