//! Close expired application delivery without resending the alert or claiming
//! relay acceptance. Only locally committed application messages qualify.
use super::*;

// Ordinary alert usefulness follows the D1 outbox settlement window.
const CHAT_DELIVERY_WINDOW_MS: u64 = 900_000;
const MAX_CANDIDATES: usize = 8;
const MAX_CANDIDATE_BYTES: usize = 2 * 1024 * 1024;
const MAX_RETIREMENTS: usize = 2;

#[derive(Default)]
struct CandidateBudget {
    examined: usize,
    bytes: usize,
}

impl CandidateBudget {
    fn take(&mut self, entry: &Entry) -> Result<bool> {
        let prepared = entry.prepared.sealed_bytes;
        let receipt = entry.receipt.sealed_bytes;
        if prepared > RECORD_LIMIT + 30 || receipt > RECORD_LIMIT + 30 {
            return Err(corrupt());
        }
        let bytes = self.bytes + prepared + receipt;
        if self.examined == MAX_CANDIDATES || bytes > MAX_CANDIDATE_BYTES {
            return Ok(false);
        }
        self.examined += 1;
        self.bytes = bytes;
        Ok(true)
    }
}

pub(super) struct RetirementCandidate {
    pub(super) slot: usize,
    pub(super) entry: Entry,
    pub(super) material: Map<String, Value>,
    pub(super) receipt: Receipt,
    pub(super) publication: PreparedPublication,
}

enum Due {
    Chat(RetirementCandidate),
    Push(RetirementCandidate),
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

/// A pending conversation transition owns its test publication. Read the
/// binding only if a scan encounters one of these derived IDs.
pub(super) struct TransitionEvidence<'a> {
    row: &'a Row,
    project: &'a str,
    key: &'a [u8; 32],
    operations: Option<std::collections::BTreeSet<String>>,
}

impl<'a> TransitionEvidence<'a> {
    pub(super) fn new(row: &'a Row, project: &'a str, key: &'a [u8; 32]) -> Self {
        Self { row, project, key, operations: None }
    }

    pub(super) fn owns(&mut self, store: &mut Store<'_>, head: &Head, operation: &str) -> Result<bool> {
        if !operation.starts_with("roster-test:") && !operation.starts_with("migration-test:") {
            return Ok(false);
        }
        if self.operations.is_none() {
            let binding = self.binding(store, head)?;
            let roster = binding.roster_transitions.iter().filter(|(_, row)| row.pending())
                .map(|(id, _)| marmot_worker_runtime::roster_test_id(id));
            let migrations = binding.migrations.iter().filter(|(_, row)| row.pending())
                .map(|(id, _)| migration_test_id(id));
            self.operations = Some(roster.chain(migrations).collect());
        }
        Ok(self.operations.as_ref().is_some_and(|ids| ids.contains(operation)))
    }

    fn binding(&self, store: &mut Store<'_>, head: &Head) -> Result<marmot_worker_runtime::AccountBinding> {
        #[cfg(mdk_selected_queries)]
        if head.retained_images.is_some() {
            return Ok(store.retained_sync_state(self.row, head)?.binding);
        }
        let session = store.open_protocol(self.row, head, self.key, self.project, Vec::new())?;
        session.binding().map_err(|error| error.to_string())
    }
}

fn open_candidate(store: &mut Store<'_>, slot: usize, entry: Entry) -> Result<RetirementCandidate> {
    let material = store.prepared_fields(&entry)?;
    preparation_schema(&material)?;
    let receipt: Receipt = store.read_receipt(&entry)?;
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
    if store.cipher.operation_key(&publication.alert_id).map_err(|_| corrupt())? != entry.key {
        return Err(corrupt());
    }
    Ok(RetirementCandidate { slot, entry, material, receipt, publication })
}

fn due(
    store: &mut Store<'_>, head: &Head, transitions: &mut TransitionEvidence<'_>,
    slot: usize, entry: Entry, now: u64,
) -> Result<Option<Due>> {
    let candidate = open_candidate(store, slot, entry)?;
    let receipt = &candidate.receipt;
    let publication = &candidate.publication;
    if candidate.entry.unresolved_since != Some(publication.started_at_ms) {
        return Err(corrupt());
    }
    if store.sql.publication_in_flight(&publication.alert_id) {
        return Ok(None);
    }
    if publication.operation_kind == "chat" && publication.message_phase == "relay_accepted"
        && now.saturating_sub(publication.started_at_ms) >= MAX_PUSH_AGE_MS
    {
        if let Some(tree) = &receipt.attempts {
            let acceptance = receipt.acceptance.as_ref().ok_or_else(corrupt)?;
            let outcomes = receipt.outcomes.as_ref().ok_or_else(corrupt)?;
            outcomes.validate()?;
            if !tree.is_indexed() || acceptance.has_push != (outcomes.summary.tally.targets > 0)
                || outcomes.summary.tally.settled(publication)
            {
                return Err(corrupt());
            }
        } else if publication.settled() {
            return Err(corrupt());
        }
        // Keep the operation live after expiry. A delayed acknowledgement of
        // its original trigger may still settle on an authenticated attempt.
        return Ok(Some(Due::Push(candidate)));
    }
    if !window_elapsed(publication, now) || transitions.owns(store, head, &publication.alert_id)? {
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
    Ok(Some(Due::Chat(candidate)))
}

// Only D1 alerts that have already lost retry eligibility through the
// existing successful retirement path can omit the extra archive copy.
fn can_omit_prepared_archive(publication: &PreparedPublication) -> bool {
    // Match the existing D1 UUIDv4 naming convention. Roster and migration
    // tests and native-generated operations have their own identities.
    let Some(id) = publication.alert_id.strip_prefix("alt_") else {
        return false;
    };
    let id = id.as_bytes();
    if id.len() != 36 || id[14] != b'4' || !matches!(id[19], b'8' | b'9' | b'a' | b'b') {
        return false;
    }
    let canonical_id = id.iter().enumerate().all(|(index, byte)| match index {
        8 | 13 | 18 | 23 => *byte == b'-',
        _ => byte.is_ascii_digit() || (b'a'..=b'f').contains(byte),
    });
    canonical_id
        && publication.operation_kind == "chat"
        && publication.message_phase == "relay_accepted"
        && matches!(publication.push_phase.as_str(), "relay_accepted" | "not_required")
        && publication.pending_ref.is_none()
        && !publication.needs_mdk_confirm
        && publication.welcomes.is_empty()
}

/// Preserve the original ordered attempt archive and terminal outcomes.
/// An eligible settled alert can retire without another copy of its payload.
fn archive_candidate(
    store: &mut Store<'_>,
    history: &mut history::History,
    work: RetirementCandidate,
    fact: &OperationTombstone,
    next: u64,
    fault: Option<&str>,
    omit_preparation: bool,
) -> Result<()> {
    let owner = &work.entry.key;
    history::check_absent(store, "retired_prepared", owner)?;
    history::check_absent(store, "retired_receipt", owner)?;
    let prepared = (!omit_preparation)
        .then(|| store.write("retired_prepared", owner, next, &work.material, RECORD_LIMIT))
        .transpose()?;
    let tree = match work.receipt.attempts {
        Some(tree) => Some(tree),
        None => {
            let records = work.receipt.fields.get("publications").and_then(Value::as_array).ok_or_else(corrupt)?;
            attempts::Attempts::write(store, owner, next, None, &[], records, true)?
        }
    };
    let archive = tree.map(|tree| store.write("retired_receipt", owner, next, &tree, attempts::ARCHIVE_LIMIT)).transpose()?;
    let terminal_outcomes = work.receipt.outcomes.filter(|index| index.summary.tally.targets != 0);
    history.insert_retirement(store, next, fact, archive, prepared, terminal_outcomes)?;
    if fault == Some("after_index_insert") {
        return Err("crash_injected:after_index_insert".into());
    }
    let deleted = store.sql.exec(
        "DELETE FROM marmot_granular WHERE generation=? AND name=? AND family IN ('prepared','receipt')",
        vec![(GENERATION as i64).into(), owner.as_str().into()],
    ).map_err(|error| error.to_string())?.rows_written();
    if deleted != 2 {
        return Err(corrupt());
    }
    Ok(())
}

pub(super) fn retire_under_pressure(
    store: &mut Store<'_>,
    head: &mut Head,
    row: &Row,
    project: &str,
    key: &[u8; 32],
    next: u64,
    protected: Option<&str>,
    incoming: usize,
    fault: Option<&str>,
) -> Result<()> {
    let limit = (head.active + incoming).saturating_sub(TARGET).min(MAX_RETIREMENTS);
    if limit == 0 || head.retirable == 0 {
        head.pressure_slot = None;
        return Ok(());
    }
    let mut directory = store.directory(head)?;
    let mut pages = (0..PAGES).map(|index| store.page(head, index)).collect::<Result<Vec<_>>>()?;
    let package_slots = [marmot_worker_runtime::KEY_PACKAGE_OPERATION, marmot_worker_runtime::KEY_PACKAGE_RECOVERY]
        .map(|id| store.cipher.operation_key(id).map_err(|_| corrupt()));
    let [canonical, recovery] = package_slots;
    let (canonical, recovery) = (canonical?, recovery?);
    let start = head.pressure_slot.and_then(|slot| {
        directory.order.iter().position(|key| directory.slots.get(key).copied() == Some(slot))
    }).unwrap_or(0);
    let mut next_slot = None;
    let mut selected = Vec::new();
    let mut budget = CandidateBudget::default();
    let mut transitions = TransitionEvidence::new(row, project, key);
    for identity in directory.order.iter().skip(start) {
        if Some(identity.as_str()) == protected || identity == &canonical || identity == &recovery {
            continue;
        }
        let slot = usize::from(*directory.slots.get(identity).ok_or_else(corrupt)?);
        let entry = pages.get(slot / WIDTH).and_then(|page| page[slot % WIDTH].as_ref())
            .filter(|entry| &entry.key == identity).ok_or_else(corrupt)?;
        if entry.unresolved_since.is_some() || entry.welcome_records != 0 {
            continue;
        }
        if selected.len() == limit || !budget.take(entry)? {
            next_slot = Some(slot as u8);
            break;
        }
        let work = open_candidate(store, slot, entry.clone())?;
        let publication = &work.publication;
        if matches!(publication.operation_kind.as_str(), "welcome" | "key_package")
            || (!publication.confirmed && (publication.pending_ref.is_some() || publication.needs_mdk_confirm))
            || store.sql.publication_in_flight(&publication.alert_id)
            || transitions.owns(store, head, &publication.alert_id)?
        {
            continue;
        }
        let settled = if let Some(tree) = &work.receipt.attempts {
            let outcomes = work.receipt.outcomes.as_ref().ok_or_else(corrupt)?;
            outcomes.validate()?;
            let acceptance = work.receipt.acceptance.as_ref().ok_or_else(corrupt)?;
            if !tree.is_indexed() || acceptance.has_push != (outcomes.summary.tally.targets > 0) {
                return Err(corrupt());
            }
            if acceptance.has_push && protected.is_some() {
                // Carry indexed terminal outcomes forward in the scheduled
                // batch. Receipt and admission transactions stay scoped.
                continue;
            }
            outcomes.summary.tally.settled(publication)
        } else {
            publication.settled()
        };
        if !settled {
            return Err(corrupt());
        }
        selected.push(work);
    }
    head.pressure_slot = next_slot;
    if selected.is_empty() {
        return Ok(());
    }
    let mut history = head.adaptive.take().ok_or_else(corrupt)?;
    let mut changed_pages = std::collections::BTreeSet::new();
    for work in selected {
        let slot = work.slot;
        let owner = work.entry.key.clone();
        let fact = stamp_tombstone(
            marmot_worker_runtime::publication_tombstone(&work.publication, project),
            key, project, &row.account_hex, next, &head.writer,
        ).map_err(|error| error.to_string())?;
        let omit_preparation = store.sql.compact_settled_chat_projects.iter().any(|id| id == project)
            && head.live_protocol.is_some()
            && work.receipt.attempts.is_some()
            && can_omit_prepared_archive(&work.publication)
            && work.receipt.acceptance.as_ref().is_some_and(|acceptance| {
                acceptance.messages.contains(
                    &marmot_worker_runtime::Session::message_id_hex(&work.publication.message))
            });
        if omit_preparation {
            store.trace.omitted_retired_preparation_bytes += work.entry.prepared.sealed_bytes;
        }
        archive_candidate(store, &mut history, work, &fact, next, fault, omit_preparation)?;
        directory.slots.remove(&owner).ok_or_else(corrupt)?;
        directory.order.retain(|key| key != &owner);
        pages[slot / WIDTH][slot % WIDTH] = None;
        changed_pages.insert(slot / WIDTH);
        head.active = head.active.checked_sub(1).ok_or_else(corrupt)?;
        head.retirable = head.retirable.checked_sub(1).ok_or_else(corrupt)?;
    }
    for index in changed_pages {
        store.write_page(head, index, next, &pages[index])?;
    }
    head.directory = store.write("directory", ACCOUNT, next, &directory, DIRECTORY_LIMIT)?;
    head.retired = history.facts;
    head.adaptive = Some(history);
    Ok(())
}

/// Aged settlement and pressure each open at most eight candidates and 2 MiB
/// of candidate ciphertext. Pressure runs only if no aged operation settles,
/// so a combined invocation opens at most 16 candidates and retires up to two.
/// Each cursor and retirement advances in the same authority transaction.
pub(in crate::durable) fn settle_due(
    sql: &AccountSql,
    key: [u8; 32],
    project: &str,
    row: &Row,
    command: &Command,
    now: u64,
    fault: Option<&str>,
    _allow_loopback: bool,
) -> Result<Value> {
    #[cfg(mdk_selected_queries)]
    let retained = retained_runtime(row, _allow_loopback);
    #[cfg(not(mdk_selected_queries))]
    let retained = false;
    if !row.sealed.starts_with(OUTCOMES_MAGIC) && !retained {
        return Ok(json!({"ok":true,"settled":0}));
    }
    let mut store = Store::new(sql, &key, project, row)?;
    let mut head = if retained { store.retained_rehearsal_head(row)? } else { store.head(row)? };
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
    let mut budget = CandidateBudget::default();
    let mut cursor = None;
    let mut transitions = TransitionEvidence::new(row, project, &key);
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
        if selected.len() == MAX_RETIREMENTS || !budget.take(entry)? {
            cursor = Some(slot as u8);
            break;
        }
        store.attempt_owner = Some(entry.key.clone());
        if let Some(work) = due(&mut store, &head, &mut transitions, slot, entry.clone(), now)? {
            selected.push(work);
        }
    }

    let count = selected.iter().filter(|work| matches!(work, Due::Chat(_))).count();
    let push_expired = selected.len() - count;
    let settlement_changed = !selected.is_empty() || cursor != head.settlement_slot;
    // A denied admission cannot publish a cursor or advance the authority.
    // The existing per-project scheduler can continue a pressure scan
    // independently when this invocation did not settle aged debt.
    let pressure_due = selected.is_empty() && head.active > TARGET && head.retirable > 0;
    let mut pressure_retired = 0;
    let mut retired_source_bytes = 0;
    let source_due = retained && head.unresolved == 0 && !settlement_changed && !pressure_due
        && sql.retire_mwg5_source_projects.iter().any(|id| id == project);
    if settlement_changed || pressure_due || source_due {
        head.settlement_slot = cursor;
        let next = next_revision(row)?;
        head.writer = writer_id()?;
        head.committed_at_ms = marmot_worker_runtime::clock::unix_ms();
        let mut history = head.adaptive.take().ok_or_else(corrupt)?;
        sql.transaction(|| {
            let mut changed_pages = std::collections::BTreeSet::new();
            for work in selected {
                let work = match work {
                    Due::Chat(work) => work,
                    Due::Push(work) => {
                        let index = work.slot / WIDTH;
                        pages[index] = scoped::expire_selected_push(&mut store, &mut head, pages[index].clone(), work, next, now, fault)?;
                        continue;
                    }
                };
                let owner = work.entry.key.clone();
                let slot = work.slot;
                let mut fact = marmot_worker_runtime::publication_tombstone(&work.publication, project);
                fact.message_phase = "completion_unknown".into();
                fact.push_phase = "expired".into();
                fact.updated_at_ms = fact.updated_at_ms.max(now);
                let fact = stamp_tombstone(fact, &key, project, &row.account_hex, next, &head.writer)
                    .map_err(|error| error.to_string())?;
                archive_candidate(&mut store, &mut history, work, &fact, next, fault, false)?;
                directory.slots.remove(&owner).ok_or_else(corrupt)?;
                directory.order.retain(|key| key != &owner);
                changed_pages.insert(slot / WIDTH);
                pages[slot / WIDTH][slot % WIDTH] = None;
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
            let pressure_before = head.pressure_slot;
            if pressure_due {
                let active = head.active;
                retire_under_pressure(
                    &mut store, &mut head, row, project, &key, next, None, 0, fault,
                )?;
                pressure_retired = active.checked_sub(head.active).ok_or_else(corrupt)?;
            }
            if source_due {
                retired_source_bytes = scoped::retire_source_archive(&mut store, &head)?;
            }
            if settlement_changed || pressure_retired != 0 || pressure_before != head.pressure_slot
                || retired_source_bytes != 0
            {
                if fault == Some("before_head") {
                    return Err("crash_injected:before_head".into());
                }
                store.set_head(row, next, &row.floors, &head)?;
            }
            if retired_source_bytes != 0 {
                let (allocated, reserve) = resources(sql, &head)?;
                if allocated.saturating_add(reserve) > head.admission_budget.ok_or_else(corrupt)? {
                    return Err(ELECTIVE_CAPACITY.into());
                }
            }
            Ok(())
        })?;
    }
    Ok(json!({"ok":true,"settled":count,"pushExpired":push_expired,"moreDue":cursor.is_some(),
        "pressureRetired":pressure_retired,"morePressure":head.pressure_slot.is_some(),
        "retiredMwg5SourceBytes":retired_source_bytes,"trace":store.trace}))
}

pub(in crate::durable) fn settled_preparation(
    sql: &AccountSql,
    key: [u8; 32],
    project: &str,
    row: &Row,
    id: &str,
) -> Result<Value> {
    let mut store = Store::new(sql, &key, project, row)?;
    let head = if retained_runtime(row, true) {
        store.retained_rehearsal_head(row)?
    } else {
        store.head(row)?
    };
    let fact = retired_fact(&mut store, row, &head, project, &key, id)?.ok_or_else(corrupt)?;
    let prepared = head.adaptive.ok_or_else(corrupt)?.archived_preparation(&mut store, id)?;
    Ok(json!({"message":prepared.and_then(|mut row| row.remove("message")),"messagePhase":fact.message_phase}))
}
