//! The receipt authenticates a fixed-size outcome aggregate and index root.
//! Each indexed event retains its effective member by original attempt position.
//! The ordered attempt tree remains the authority for exact individual attempts.
use super::{history::IndexScope, *};
use marmot_worker_runtime::{push_outcome_precedes, PublicationRecord, PushOutcomeTally};

const FAMILY: &str = "push_outcome";
const LIMIT: usize = 16 * 1024;

pub(super) fn validate_inline_migration(records: &[Value]) -> Result<()> {
    let events = Outcomes::from_records(records)?;
    OutcomeSummary::from_events(&events)?;
    for (id, event) in events {
        if !valid_name(&id) || serde_json::to_vec(&event).map_err(|_| corrupt())?.len() > LIMIT {
            return Err("push outcome exceeds the supported indexed envelope".into());
        }
    }
    Ok(())
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Outcomes {
    root: history::History,
    pub(super) summary: OutcomeSummary,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    push_expired_at_revision: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct OutcomeSummary {
    pub(super) tally: PushOutcomeTally,
    pub(super) first_accepted: Option<(u32, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct EventOutcome {
    position: u32,
    record: ScopedEventRecord,
    pub(super) network_attempts: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct ScopedEventRecord {
    #[serde(flatten)]
    value: PublicationRecord,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    first_position: Option<u32>,
}

impl EventOutcome {
    pub(super) fn accepted(&self) -> bool {
        self.record.value.phase == "relay_accepted"
    }

    pub(super) fn phase(&self) -> &str {
        &self.record.value.phase
    }

    pub(super) fn terminal_state(self) -> Result<(String, String)> {
        let record = self.record.value;
        if !marmot_worker_runtime::is_terminal_push_target(&record.phase, &record.reason) {
            return Err(corrupt());
        }
        Ok((record.phase, record.reason))
    }

    pub(super) fn observe(
        prior: Option<Self>,
        position: u32,
        record: PublicationRecord,
        appended: bool,
    ) -> Result<Self> {
        if record.role != "push" {
            return Err(corrupt());
        }
        let count = u32::from(appended && !record.attempt_id.starts_with("target:"));
        let Some(mut prior) = prior else {
            if !appended {
                return Err(corrupt());
            }
            return Ok(Self {
                position,
                record: ScopedEventRecord { value: record, first_position: Some(position) },
                network_attempts: count,
            });
        };
        prior.network_attempts = prior
            .network_attempts
            .checked_add(count)
            .ok_or_else(corrupt)?;
        if push_outcome_precedes(
            u64::from(prior.position),
            &prior.record.value.phase,
            u64::from(position),
            &record.phase,
        ) {
            prior.position = position;
            prior.record.value = record;
        }
        Ok(prior)
    }
}

pub(super) struct EventProof {
    pointer: Pointer,
    pub(super) event: EventOutcome,
}

fn name(store: &Store<'_>, owner: &str, event: &str) -> Result<String> {
    let tag = store
        .cipher
        .operation_key(&format!("receipt-outcome\0{event}"))
        .map_err(|_| corrupt())?;
    Ok(format!("{owner}:{tag}"))
}

impl Outcomes {
    pub(super) fn validate(&self) -> Result<()> {
        if self.root.facts != self.summary.tally.targets
            || !self
                .summary
                .tally
                .valid(self.summary.first_accepted.is_some())
        {
            return Err(corrupt());
        }
        Ok(())
    }

    pub(super) fn from_records(records: &[Value]) -> Result<BTreeMap<String, EventOutcome>> {
        let mut events = BTreeMap::new();
        for (index, record) in records
            .iter()
            .enumerate()
            .filter(|(_, row)| row["role"] == "push")
        {
            let record: PublicationRecord =
                serde_json::from_value(record.clone()).map_err(|_| corrupt())?;
            let id = record.event_id.clone();
            let prior = events.remove(&id);
            let position = u32::try_from(index).map_err(|_| corrupt())?;
            events.insert(id, EventOutcome::observe(prior, position, record, true)?);
        }
        Ok(events)
    }

    pub(super) fn event(
        &self,
        store: &mut Store<'_>,
        owner: &str,
        id: &str,
        len: u32,
    ) -> Result<Option<EventProof>> {
        let name = name(store, owner, id)?;
        match self
            .root
            .lookup_pointer(store, IndexScope::PushOutcomes(owner), id)?
        {
            Some(pointer) => {
                let event = self.read_event(store, &name, &pointer, id, len)?;
                Ok(Some(EventProof { pointer, event }))
            }
            None => {
                history::check_absent(store, FAMILY, &name)?;
                Ok(None)
            }
        }
    }

    fn read_event(&self, store: &mut Store<'_>, name: &str, pointer: &Pointer, id: &str, len: u32) -> Result<EventOutcome> {
        let mut event: EventOutcome = store.read(FAMILY, name, pointer, LIMIT)?;
        if event.record.value.event_id != id || event.record.value.role != "push" || event.position >= len
            || event.network_attempts > len || event.record.first_position.is_some_and(|first| first > event.position)
        {
            return Err(corrupt());
        }
        if self.push_expired_at_revision.is_some_and(|revision| pointer.revision <= revision) {
            event.record.value.expire_push();
        }
        Ok(event)
    }

    pub(super) fn expiry_revision(&self) -> Option<u64> {
        self.push_expired_at_revision
    }

    pub(super) fn expire_push(&mut self, revision: u64) {
        self.push_expired_at_revision = Some(revision);
        self.summary.tally.expire();
    }

    /// Keep diagnostic detail bounded independently of delivery status and
    /// historical attempts. Larger sets remain addressable through their
    /// authenticated index and ordered archive.
    pub(super) fn visible_records(
        &self, store: &mut Store<'_>, owner: &str, len: u32,
    ) -> Result<Option<Vec<PublicationRecord>>> {
        const LIVE_TARGET_LIMIT: usize = 32;
        let Some(pointers) = self.root.bounded_pointers(store, IndexScope::PushOutcomes(owner), LIVE_TARGET_LIMIT)? else {
            return Ok(None);
        };
        let mut records = Vec::with_capacity(pointers.len());
        for (id, pointer) in pointers {
            let name = name(store, owner, &id)?;
            let event = self.read_event(store, &name, &pointer, &id, len)?;
            records.push((event.record.first_position.unwrap_or(event.position), event.record.value));
        }
        records.sort_by_key(|(position, _)| *position);
        Ok(Some(records.into_iter().map(|(_, record)| record).collect()))
    }

    pub(super) fn put(
        &mut self,
        store: &mut Store<'_>,
        owner: &str,
        revision: u64,
        previous: Option<EventProof>,
        next: EventOutcome,
    ) -> Result<()> {
        let id = next.record.value.event_id.as_str();
        let name = name(store, owner, id)?;
        let scope = IndexScope::PushOutcomes(owner);
        if let Some(previous) = &previous {
            if previous.event == next {
                return Ok(());
            }
        } else {
            history::check_absent(store, FAMILY, &name)?;
        }
        self.summary
            .change(previous.as_ref().map(|proof| &proof.event), &next)?;
        let pointer = store.write(FAMILY, &name, revision, &next, LIMIT)?;
        if let Some(previous) = previous {
            self.root
                .replace_pointer(store, scope, revision, id, &previous.pointer, pointer)?;
        } else {
            self.root
                .insert_pointer(store, scope, revision, id, pointer)?;
        }
        self.validate()
    }

    pub(super) fn qualify_index(
        &self,
        store: &mut Store<'_>,
        owner: &str,
        len: u32,
        present: &str,
        absent: &str,
    ) -> Result<Value> {
        let expected = self
            .event(store, owner, present, len)?
            .ok_or_else(corrupt)?;
        if self.event(store, owner, absent, len)?.is_some() {
            return Err(corrupt());
        }
        let identity = name(store, owner, present)?;
        let orphan = name(store, owner, absent)?;
        let revision = expected.pointer.revision;
        let mut results = Map::new();
        const ROLLBACK: &str = "rollback outcome index qualification";
        for case in ["missing", "stale", "substitution", "orphan"] {
            let mut denied = false;
            let rollback: Result<()> = store.sql.transaction(|| {
                match case {
                    "missing" => {
                        store.sql.exec(
                            "DELETE FROM marmot_granular WHERE generation=? AND family=? AND name=?",
                            vec![(GENERATION as i64).into(), FAMILY.into(), identity.as_str().into()],
                        ).map_err(|error| error.to_string())?;
                    }
                    "stale" => {
                        store.write(FAMILY, &identity, revision.checked_sub(1).ok_or_else(corrupt)?, &expected.event, LIMIT)?;
                    }
                    "substitution" => {
                        let mut wrong = expected.event.clone();
                        wrong.record.value.destination.push_str("-substituted");
                        store.write(FAMILY, &identity, revision, &wrong, LIMIT)?;
                    }
                    "orphan" => {
                        let mut unexpected = expected.event.clone();
                        unexpected.record.value.event_id = absent.into();
                        store.write(FAMILY, &orphan, revision, &unexpected, LIMIT)?;
                    }
                    _ => return Err(corrupt()),
                }
                let selected = if case == "orphan" { absent } else { present };
                // Legitimate absence was already observed outside the injected transaction.
                denied = self.event(store, owner, selected, len).err().as_deref() == Some(INTEGRITY);
                Err(ROLLBACK.into())
            });
            if rollback.err().as_deref() != Some(ROLLBACK) {
                return Err(corrupt());
            }
            results.insert(case.into(), json!(denied));
        }
        results.insert(
            "presenceRestored".into(),
            json!(self
                .event(store, owner, present, len)?
                .as_ref()
                .is_some_and(|found| found.event == expected.event)),
        );
        results.insert(
            "absenceRestored".into(),
            json!(self.event(store, owner, absent, len)?.is_none()),
        );
        Ok(results.into())
    }

    pub(super) fn write_complete(
        store: &mut Store<'_>,
        owner: &str,
        revision: u64,
        prior: Option<&Self>,
        before: &[Value],
        after: &[Value],
    ) -> Result<Self> {
        let mut result = prior.cloned().unwrap_or_default();
        let previous = if prior.is_some() {
            Self::from_records(before)?
        } else {
            BTreeMap::new()
        };
        let current = Self::from_records(after)?;
        if result.summary.tally.targets != previous.len()
            || previous.keys().any(|id| !current.contains_key(id))
        {
            return Err(corrupt());
        }
        let old_len = u32::try_from(before.len()).map_err(|_| corrupt())?;
        for (id, next) in current {
            if previous.get(&id) == Some(&next) {
                continue;
            }
            let point = result.event(store, owner, &id, old_len)?;
            if point.as_ref().map(|proof| &proof.event) != previous.get(&id) {
                return Err(corrupt());
            }
            result.put(store, owner, revision, point, next)?;
        }
        result.validate()?;
        Ok(result)
    }
}

impl OutcomeSummary {
    pub(super) fn from_events(events: &BTreeMap<String, EventOutcome>) -> Result<Self> {
        let mut summary = Self::default();
        for event in events.values() {
            summary.change(None, event)?;
        }
        Ok(summary)
    }

    pub(super) fn change(
        &mut self,
        previous: Option<&EventOutcome>,
        next: &EventOutcome,
    ) -> Result<()> {
        let id = &next.record.value.event_id;
        if let Some(previous) = previous {
            if previous.record.value.event_id != *id || (previous.accepted() && !next.accepted()) {
                return Err(corrupt());
            }
            self.tally
                .remove(&previous.record.value.phase, &previous.record.value.reason)
                .ok_or_else(corrupt)?;
        }
        self.tally.add(&next.record.value.phase, &next.record.value.reason);
        if next.accepted()
            && self
                .first_accepted
                .as_ref()
                .is_none_or(|(position, _)| next.position < *position)
        {
            self.first_accepted = Some((next.position, id.clone()));
        }
        Ok(())
    }
}
