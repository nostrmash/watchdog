//! Phase 2A. `marmot_account` remains the only write authority.
use super::*;
use marmot_worker_runtime::{
    split_sealed, verify_split_protocol, PreparedPublication, RecordCipher, RecordCommitment, RecordScope,
    SealBinding,
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Map;

mod attempts;
mod history;
mod scoped;
mod outcomes;
mod prepared;
mod settlement;
pub(super) use settlement::{settle_due, settled_preparation};

pub(super) use scoped::{mutate_attempt, retained_rehearsal, ScopedAccount, ScopedPush};
#[cfg(mdk_selected_queries)]
pub(super) use scoped::{ingest_direct, ingest_sync, recover, rejoin, retained_sync_metadata};
#[cfg(all(mdk_selected_queries, marmot_compatible_reader))]
pub(super) use scoped::retained_migration;

const MAGIC: &[u8] = b"MWGP";
const ADAPTIVE_MAGIC: &[u8] = b"MWG2";
const SEGMENTED_MAGIC: &[u8] = b"MWG3";
const INDEXED_MAGIC: &[u8] = b"MWG4";
const OUTCOMES_MAGIC: &[u8] = b"MWG5";
// The inactive workerd rehearsal has a distinct envelope. Only its explicit
// loopback entry point accepts this marker.
#[cfg(mdk_selected_queries)]
const LIVE_REHEARSAL_MAGIC: &[u8] = b"MWIL\x05";
#[cfg(mdk_selected_queries)]
const LIVE_REHEARSAL_SCOPE: &str = "head_live_rehearsal_v5";
#[cfg(mdk_selected_queries)]
const SEGMENTED_WELCOME_MAGIC: &[u8] = b"MWIL\x06";
#[cfg(mdk_selected_queries)]
const SEGMENTED_WELCOME_SCOPE: &str = "head_live_rehearsal_v6";
#[cfg(not(mdk_selected_queries))]
const LIVE_REHEARSAL_MAGIC: &[u8] = b"MWIL\x03";
#[cfg(not(mdk_selected_queries))]
const LIVE_REHEARSAL_SCOPE: &str = "head_live_rehearsal_v3";
// Earlier MWG5 experiments never served an authoritative production account.
// The authenticated head pins the supported attempt and expiry evidence shape.
const OUTCOME_EVIDENCE_SCHEMA: u8 = 1;
const OUTCOME_HEAD_SCOPE: &str = "head_outcome_evidence_v1";
const GENERATION: u64 = 1;
const ACTIVE: usize = 128;
const TARGET: usize = 64;
// Preserve the highest exercised ordinary debt count from the 96 MB trial
// when a larger ceiling leaves room for more history.
#[cfg(all(mdk_selected_queries, marmot_compatible_reader))]
const INTERMEDIATE_CAPACITY_BYTES: u64 = 96_000_000;
const EXPANDED_CAPACITY_BYTES: u64 = 1_000_000_000;
const EXPANDED_ELECTIVE_DEBT_LIMIT: usize = 19;
const WIDTH: usize = 8;
const PAGES: usize = ACTIVE / WIDTH;
const HEAD_LIMIT: usize = 4096;
const PAGE_LIMIT: usize = 4096;
// The ordered keys and slot map both hold all 128 64-character tags.
const DIRECTORY_LIMIT: usize = 24 * 1024;
const HISTORY_LIMIT: usize = 32 * 1024;
#[cfg(mdk_selected_queries)]
pub(super) fn is_retained_rehearsal(row: &Row) -> bool {
    retained_envelope(&row.sealed).is_some()
}
pub(super) fn retained_runtime(row: &Row, allow_loopback: bool) -> bool {
    cfg!(mdk_selected_queries)
        && (allow_loopback || cfg!(marmot_compatible_reader))
        && retained_envelope(&row.sealed).is_some()
}
fn retained_envelope(sealed: &[u8]) -> Option<(&'static [u8], &'static str)> {
    #[cfg(mdk_selected_queries)]
    if sealed.starts_with(SEGMENTED_WELCOME_MAGIC) {
        return Some((SEGMENTED_WELCOME_MAGIC, SEGMENTED_WELCOME_SCOPE));
    }
    sealed.starts_with(LIVE_REHEARSAL_MAGIC).then_some((LIVE_REHEARSAL_MAGIC, LIVE_REHEARSAL_SCOPE))
}
const RECORD_LIMIT: usize = 512 * 1024;
const PROTOCOL_LIMIT: usize = 1_900_000;
pub(super) const INTEGRITY: &str = "granular account integrity check failed";
// Everything outside these two explicit sets requires a format decision.
const PREPARATION_FIELDS: &[&str] = &[
    "alert_id",
    "recipient_hex",
    "authorized_recipients",
    "membership_generation",
    "device_authorization",
    "operation_kind",
    "payload_sha256",
    "group_id",
    "message",
    "needs_mdk_confirm",
    "welcomes",
    "push_trigger",
    "started_at_ms",
];

fn preparation_schema(fields: &Map<String, Value>) -> Result<()> {
    if fields.len() != PREPARATION_FIELDS.len()
        || PREPARATION_FIELDS
            .iter()
            .any(|field| !fields.contains_key(*field))
    {
        return Err(corrupt());
    }
    Ok(())
}

const RECEIPT_FIELDS: &[&str] = &[
    "confirmed",
    "message_phase",
    "pending_ref",
    "push_published",
    "push_phase",
    "push_event_id",
    "updated_at_ms",
    "message_attempts",
    "message_publication_attempts",
    "message_reconcile_attempts",
    "unknown_attempts",
    "token_wait_attempts",
    "push_publication_attempts",
    "unobservable_attempts",
    "push_attempts",
    "publications",
];

type Result<T> = std::result::Result<T, String>;

type Pointer = RecordCommitment;

#[derive(Clone, Serialize, Deserialize)]
struct Head {
    generation: u64,
    writer: String,
    protocol: Pointer,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    retained_images: Option<Pointer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    live_protocol: Option<Pointer>,
    history: Pointer,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    adaptive: Option<history::History>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    admission_budget: Option<u64>,
    #[serde(default, skip_serializing_if = "is_false")]
    segmented: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    indexed_attempts: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    indexed_outcomes: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    outcome_evidence: Option<u8>,
    readiness: Pointer,
    directory: Pointer,
    pages: [Option<Pointer>; PAGES],
    active: usize,
    retirable: usize,
    unresolved: usize,
    retired: usize,
    history_peak: usize,
    committed_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    settlement_slot: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pressure_slot: Option<u8>,
    activation: Option<Pointer>,
    // Bound the protocol floor metadata without putting a per-group table in the head.
    floors_digest: String,
}

fn is_false(value: &bool) -> bool {
    !value
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

#[derive(Serialize, Deserialize)]
struct Readiness {
    body: Value,
    profile: Option<ConversationConfig>,
    capacity: Map<String, Value>,
}

#[derive(Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Directory {
    order: Vec<String>,
    slots: BTreeMap<String, u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    key: String,
    prepared: Pointer,
    receipt: Pointer,
    unresolved_since: Option<u64>,
    welcome_records: usize,
    logical_bytes: usize,
}

impl Entry {
    fn set_summary(&mut self, publication: &PreparedPublication) -> Result<()> {
        self.set_summary_with_attempt_bytes(publication, None)
    }

    fn set_summary_with_attempt_bytes(&mut self, publication: &PreparedPublication, attempt_bytes: Option<usize>) -> Result<()> {
        self.unresolved_since = (!publication.settled()).then_some(publication.started_at_ms);
        self.welcome_records = if publication.operation_kind == "welcome" {
            publication.welcomes.len().max(1)
        } else {
            0
        };
        self.logical_bytes = publication_bytes(publication, attempt_bytes)?;
        Ok(())
    }
}

/// Count the serialized publication plus retained raw attempt evidence.
/// Expiry can change the effective view without rewriting old attempts.
fn publication_bytes(row: &PreparedPublication, attempt_bytes: Option<usize>) -> Result<usize> {
    let size = serde_json::to_vec(row).map_err(|_| corrupt())?.len();
    let Some(attempt_bytes) = attempt_bytes else { return Ok(size); };
    let encoded = serde_json::to_vec(&row.publications).map_err(|_| corrupt())?.len();
    size.checked_sub(encoded.checked_sub(2).ok_or_else(corrupt)?)
        .and_then(|bytes| bytes.checked_add(attempt_bytes)).ok_or_else(corrupt)
}

type Page = [Option<Entry>; WIDTH];

#[derive(Serialize, Deserialize)]
struct Receipt {
    fields: Map<String, Value>,
    // The positions refer to the unchanged prepared envelope array.
    push_phases: Option<Vec<Option<String>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    attempts: Option<attempts::Attempts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    acceptance: Option<AttemptAcceptance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    outcomes: Option<outcomes::Outcomes>,
}

impl Receipt {
    fn validate_final_inline(&self) -> Result<()> {
        let records = self.fields.get("publications").and_then(Value::as_array).ok_or_else(corrupt)?;
        attempts::validate_inline_migration(records)?;
        outcomes::validate_inline_migration(records)
    }
}

#[derive(Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AttemptAcceptance {
    messages: std::collections::BTreeSet<String>,
    has_push: bool,
}

impl AttemptAcceptance {
    fn from_records(records: &[Value]) -> Result<Self> {
        let mut result = Self::default();
        for record in records {
            if record["role"] == "push" {
                result.has_push = true;
            } else if record["phase"] == "relay_accepted" {
                result.messages.insert(record["event_id"].as_str().ok_or_else(corrupt)?.to_owned());
            }
        }
        Ok(result)
    }
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Trace {
    record_reads: usize,
    point_absence_checks: usize,
    payload_read: usize,
    payload_written: usize,
    records_written: usize,
    prepared_writes: usize,
    #[serde(skip_serializing_if = "is_zero")]
    omitted_retired_preparation_bytes: usize,
    protocol_hydrations: usize,
    protocol_serializations: usize,
    protocol_writes: usize,
    authority_bytes: usize,
    reads_by_family: BTreeMap<String, usize>,
    read_bytes_by_family: BTreeMap<String, usize>,
    writes_by_family: BTreeMap<String, usize>,
    write_bytes_by_family: BTreeMap<String, usize>,
    unrelated_attempt_reads: usize,
    selected_message_reads: usize,
    unrelated_message_reads: usize,
    selected_openmls_reads: usize,
    unrelated_openmls_reads: usize,
}

struct Store<'a> {
    sql: &'a AccountSql,
    cipher: RecordCipher,
    trace: Trace,
    attempt_owner: Option<String>,
    indexed_outcomes: bool,
    segmented_welcomes: bool,
}

impl Trace {
    fn merge_records(&mut self, other: Self) {
        self.record_reads += other.record_reads;
        self.payload_read += other.payload_read;
        self.records_written += other.records_written;
        self.selected_message_reads += other.selected_message_reads;
        self.unrelated_message_reads += other.unrelated_message_reads;
        self.payload_written += other.payload_written;
        for (key, count) in other.reads_by_family {
            *self.reads_by_family.entry(key).or_default() += count;
        }
        for (key, bytes) in other.read_bytes_by_family {
            *self.read_bytes_by_family.entry(key).or_default() += bytes;
        }
        for (key, count) in other.writes_by_family {
            *self.writes_by_family.entry(key).or_default() += count;
        }
        for (key, bytes) in other.write_bytes_by_family {
            *self.write_bytes_by_family.entry(key).or_default() += bytes;
        }
    }

    pub(super) fn legacy_write(bytes: usize) -> Self {
        Self {
            payload_written: bytes,
            records_written: 1,
            protocol_serializations: 1,
            protocol_writes: 1,
            ..Self::default()
        }
    }

    pub(super) fn snapshot_open(&mut self, sealed_bytes: usize) {
        self.protocol_hydrations += 1;
        self.payload_read += sealed_bytes;
    }

    pub(super) fn include_open(&mut self, trace: Self) {
        self.payload_read += trace.payload_read;
        self.record_reads += trace.record_reads;
        self.point_absence_checks += trace.point_absence_checks;
        self.protocol_hydrations += trace.protocol_hydrations;
        self.unrelated_attempt_reads += trace.unrelated_attempt_reads;
        for (family, reads) in trace.reads_by_family {
            *self.reads_by_family.entry(family).or_default() += reads;
        }
        for (family, bytes) in trace.read_bytes_by_family {
            *self.read_bytes_by_family.entry(family).or_default() += bytes;
        }
    }
}

fn corrupt() -> String {
    INTEGRITY.into()
}
fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}
fn empty_page() -> Page {
    std::array::from_fn(|_| None)
}
fn retirable(row: &PreparedPublication) -> bool {
    row.operation_kind != "welcome" && row.settled()
}

pub(super) fn is_granular(row: &Row) -> bool {
    row.sealed.starts_with(MAGIC)
        || row.sealed.starts_with(ADAPTIVE_MAGIC)
        || row.sealed.starts_with(SEGMENTED_MAGIC)
        || row.sealed.starts_with(INDEXED_MAGIC) || row.sealed.starts_with(OUTCOMES_MAGIC)
}

pub(super) fn is_outcomes(row: &Row) -> bool {
    row.sealed.starts_with(OUTCOMES_MAGIC)
}

fn is_adaptive_marker(bytes: &[u8]) -> bool {
    matches!(bytes.get(..4), Some(ADAPTIVE_MAGIC | SEGMENTED_MAGIC | INDEXED_MAGIC | OUTCOMES_MAGIC))
}

pub(super) fn format(row: &Row) -> Result<bool> {
    if is_granular(row) {
        Ok(true)
    } else if row.sealed.starts_with(b"MWDO") {
        Ok(false)
    } else {
        Err(corrupt())
    }
}

fn create(sql: &AccountSql) -> Result<()> {
    // A rowid table keeps typical sealed facts inline. With a WITHOUT ROWID
    // composite key, the same payload spills to mostly empty overflow pages.
    // Existing tables keep their layout and the same logical primary key.
    sql.exec(
        "CREATE TABLE IF NOT EXISTS marmot_granular (
            generation INTEGER NOT NULL, family TEXT NOT NULL, name TEXT NOT NULL,
            revision INTEGER NOT NULL, sealed BLOB NOT NULL,
            PRIMARY KEY (generation, family, name)
        )",
        None,
    )
    .map_err(|error| error.to_string())?;
    Ok(())
}

fn table_exists(sql: &AccountSql) -> Result<bool> {
    let schema = sql
        .exec(
            "SELECT 1 FROM sqlite_schema WHERE name='marmot_granular' AND type='table'",
            None,
        )
        .map_err(|error| error.to_string())?
        .raw()
        .next()
        .transpose()
        .map_err(|error| error.to_string())?;
    Ok(schema.is_some())
}

pub(super) fn has_staging(sql: &AccountSql) -> Result<bool> {
    if !table_exists(sql)? {
        return Ok(false);
    }
    Ok(sql
        .exec("SELECT 1 FROM marmot_granular LIMIT 1", None)
        .map_err(|error| error.to_string())?
        .raw()
        .next()
        .transpose()
        .map_err(|error| error.to_string())?
        .is_some())
}

pub(super) fn legacy_guard(sql: &AccountSql) -> Result<()> {
    if table_exists(sql)? && sql.exec("SELECT 1 FROM marmot_granular WHERE generation=? AND family='activation' AND name=?",
        vec![(GENERATION as i64).into(), ACCOUNT.into()]).map_err(|error| error.to_string())?
        .raw().next().transpose().map_err(|error| error.to_string())?.is_some() {
        return Err(corrupt());
    }
    Ok(())
}

impl<'a> Store<'a> {
    fn scoped_records(&self) -> Self {
        Self {
            sql: self.sql,
            cipher: self.cipher.clone(),
            trace: Trace::default(),
            attempt_owner: None,
            indexed_outcomes: self.indexed_outcomes,
            segmented_welcomes: self.segmented_welcomes,
        }
    }

    fn new(sql: &'a AccountSql, key: &[u8; 32], project: &str, row: &Row) -> Result<Self> {
        let cipher = RecordCipher::new(
            key,
            SealBinding {
                project_id: project,
                account_hex: &row.account_hex,
            },
        )
        .map_err(|_| corrupt())?;
        Ok(Self {
            sql,
            cipher,
            trace: Trace::default(),
            attempt_owner: None,
            indexed_outcomes: row.sealed.starts_with(OUTCOMES_MAGIC),
            segmented_welcomes: retained_envelope(&row.sealed)
                .is_some_and(|(marker, _)| marker != LIVE_REHEARSAL_MAGIC),
        })
    }

    fn scope<'b>(family: &'b str, name: &'b str, revision: u64) -> RecordScope<'b> {
        RecordScope {
            generation: GENERATION,
            family,
            identity: name,
            revision,
        }
    }

    fn raw(&mut self, family: &str, name: &str, limit: usize) -> Result<Option<(u64, Vec<u8>)>> {
        let row = self
            .sql
            .exec(
                "SELECT revision, CASE WHEN length(sealed) <= ? THEN sealed END
             FROM marmot_granular WHERE generation = ? AND family = ? AND name = ?",
                vec![
                    (limit as i64).into(),
                    (GENERATION as i64).into(),
                    family.into(),
                    name.into(),
                ],
            )
            .map_err(|error| error.to_string())?
            .raw()
            .next()
            .transpose()
            .map_err(|error| error.to_string())?;
        row.map(|values| {
            let revision = u64::try_from(sql_i64(&values[0])?).map_err(|_| corrupt())?;
            let bytes = sql_blob(&values[1]).map_err(|_| corrupt())?;
            self.trace.record_reads += 1;
            self.trace.payload_read += bytes.len();
            *self.trace.reads_by_family.entry(family.into()).or_default() += 1;
            *self.trace.read_bytes_by_family.entry(family.into()).or_default() += bytes.len();
            if matches!(family, "attempt_page" | "attempt_index" | "attempt_index_node" | "push_outcome" | "push_index_node")
                && name.split_once(':').map(|(owner, _)| owner) != self.attempt_owner.as_deref()
            {
                self.trace.unrelated_attempt_reads += 1;
            }
            Ok((revision, bytes))
        })
        .transpose()
    }

    fn bytes(
        &mut self,
        family: &str,
        name: &str,
        point: &Pointer,
        limit: usize,
    ) -> Result<Vec<u8>> {
        let (revision, bytes) = self.raw(family, name, limit)?.ok_or_else(corrupt)?;
        if !point.matches(revision, &bytes) {
            return Err(corrupt());
        }
        Ok(bytes)
    }

    fn read<T: DeserializeOwned>(
        &mut self,
        family: &str,
        name: &str,
        point: &Pointer,
        limit: usize,
    ) -> Result<T> {
        let bytes = self.bytes(family, name, point, limit + 30)?;
        self.cipher
            .open(Self::scope(family, name, point.revision), &bytes, limit)
            .map_err(|_| corrupt())
    }

    fn write_raw(
        &mut self,
        family: &str,
        name: &str,
        revision: u64,
        bytes: Vec<u8>,
    ) -> Result<Pointer> {
        let point = Pointer::from_sealed(revision, &bytes);
        self.trace.payload_written += bytes.len();
        self.trace.records_written += 1;
        *self.trace.writes_by_family.entry(family.into()).or_default() += 1;
        *self.trace.write_bytes_by_family.entry(family.into()).or_default() += bytes.len();
        self.trace.prepared_writes += usize::from(family == "prepared");
        self.trace.protocol_writes += usize::from(matches!(family, "protocol" | "retained_metadata"));
        self.sql.exec(
            "INSERT INTO marmot_granular VALUES (?, ?, ?, ?, ?)
             ON CONFLICT(generation, family, name) DO UPDATE SET revision=excluded.revision,sealed=excluded.sealed",
            vec![(GENERATION as i64).into(), family.into(), name.into(), (revision as i64).into(), bytes.into()],
        ).map_err(|error| error.to_string())?;
        Ok(point)
    }

    fn write<T: Serialize>(
        &mut self,
        family: &str,
        name: &str,
        revision: u64,
        value: &T,
        limit: usize,
    ) -> Result<Pointer> {
        let bytes = self
            .cipher
            .seal(Self::scope(family, name, revision), value, limit)
            .map_err(|error| error.to_string())?;
        self.write_raw(family, name, revision, bytes)
    }

    fn head(&mut self, row: &Row) -> Result<Head> {
        self.decode_head(row, false)
    }

    fn retained_rehearsal_head(&mut self, row: &Row) -> Result<Head> {
        let head = self.decode_head(row, true)?;
        self.indexed_outcomes = true;
        Ok(head)
    }

    fn decode_head(&mut self, row: &Row, retained: bool) -> Result<Head> {
        let outcomes = retained || row.sealed.starts_with(OUTCOMES_MAGIC);
        let indexed = outcomes || row.sealed.starts_with(INDEXED_MAGIC);
        let segmented = indexed || row.sealed.starts_with(SEGMENTED_MAGIC);
        let adaptive = segmented || row.sealed.starts_with(ADAPTIVE_MAGIC);
        let (marker, scope) = if retained {
            retained_envelope(&row.sealed).ok_or_else(corrupt)?
        } else if outcomes {
            (OUTCOMES_MAGIC, OUTCOME_HEAD_SCOPE)
        } else if indexed {
            (INDEXED_MAGIC, "head")
        } else if segmented {
            (SEGMENTED_MAGIC, "head")
        } else if adaptive {
            (ADAPTIVE_MAGIC, "head")
        } else {
            (MAGIC, "head")
        };
        let sealed = row.sealed.strip_prefix(marker).ok_or_else(corrupt)?;
        self.trace.record_reads += 1;
        *self.trace.reads_by_family.entry("head".into()).or_default() += 1;
        self.trace.read_bytes_by_family.insert("head".into(), row.sealed.len());
        self.trace.payload_read += row.sealed.len();
        self.trace.authority_bytes = row.sealed.len();
        let head: Head = self
            .cipher
            .open(
                Self::scope(scope, ACCOUNT, row.revision as u64),
                sealed,
                HEAD_LIMIT,
            )
            .map_err(|_| corrupt())?;
        if retained != head.retained_images.is_some()
            || retained != head.live_protocol.is_some()
            || outcomes != head.indexed_outcomes
            || head.outcome_evidence != outcomes.then_some(OUTCOME_EVIDENCE_SCHEMA)
            || indexed != head.indexed_attempts
            || segmented != head.segmented
            || adaptive != head.adaptive.is_some()
            || head
                .adaptive
                .as_ref()
                .is_some_and(|tree| tree.facts != head.retired)
            || (!adaptive && head.admission_budget.is_some())
            || head.generation != GENERATION
            || head.writer != row.writer
            || head.active > ACTIVE
            || head.retirable > head.active
            || head.unresolved > head.active
            || head.pressure_slot.is_some_and(|slot| usize::from(slot) >= ACTIVE)
            || head.floors_digest != digest(row.floors.as_bytes())
        {
            return Err(corrupt());
        }
        let activation: u64 = self.read(
            "activation",
            ACCOUNT,
            head.activation.as_ref().ok_or_else(corrupt)?,
            64,
        )?;
        if activation == 0 || activation > row.revision as u64 {
            return Err(corrupt());
        }
        verify_history_hold(self.sql)?;
        Ok(head)
    }

    fn directory(&mut self, head: &Head) -> Result<Directory> {
        let directory: Directory =
            self.read("directory", ACCOUNT, &head.directory, DIRECTORY_LIMIT)?;
        if directory.order.len() != head.active || directory.slots.len() != head.active {
            return Err(corrupt());
        }
        Ok(directory)
    }

    fn page(&mut self, head: &Head, index: usize) -> Result<Page> {
        match &head.pages[index] {
            Some(point) => self.read("page", &index.to_string(), point, PAGE_LIMIT),
            None => {
                if self
                    .raw("page", &index.to_string(), PAGE_LIMIT + 30)?
                    .is_some()
                {
                    return Err(corrupt());
                }
                Ok(empty_page())
            }
        }
    }

    fn history(&mut self, head: &Head) -> Result<HistoryManifest> {
        self.read("history", ACCOUNT, &head.history, HISTORY_LIMIT)
    }

    fn write_receipt(
        &mut self,
        name: &str,
        revision: u64,
        mut receipt: Receipt,
        previous: Option<&Receipt>,
        segmented: bool,
        indexed: bool,
        limit: usize,
    ) -> Result<(Pointer, Option<usize>)> {
        if segmented {
            let records = receipt.fields.remove("publications").ok_or_else(corrupt)?;
            let records = records.as_array().ok_or_else(corrupt)?;
            if indexed {
                receipt.acceptance = Some(AttemptAcceptance::from_records(records)?);
            }
            let old = previous.and_then(|receipt| receipt.attempts.as_ref());
            let previous_records = previous
                .and_then(|receipt| receipt.fields.get("publications"))
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default();
            if self.indexed_outcomes {
                receipt.outcomes = Some(outcomes::Outcomes::write_complete(
                    self, name, revision, previous.and_then(|receipt| receipt.outcomes.as_ref()), previous_records, records,
                )?);
            }
            receipt.attempts =
                attempts::Attempts::write(self, name, revision, old, previous_records, records, indexed)?;
            if receipt.attempts.is_none() {
                receipt
                    .fields
                    .insert("publications".into(), Value::Array(Vec::new()));
            }
        }
        let attempt_bytes = if self.indexed_outcomes {
            receipt.attempts.as_ref().map(attempts::Attempts::logical_array_bytes).transpose()?
        } else {
            None
        };
        let pointer = self.write("receipt", name, revision, &receipt, limit)
            .map_err(|error| {
                if limit == RECORD_LIMIT && error == "storage capacity exhausted" {
                    "receipt exceeds the supported granular envelope".into()
                } else {
                    error
                }
            })?;
        Ok((pointer, attempt_bytes))
    }

    fn read_receipt(&mut self, entry: &Entry) -> Result<Receipt> {
        let receipt: Receipt = self.read("receipt", &entry.key, &entry.receipt, RECORD_LIMIT)?;
        let attempts = receipt.attempts.as_ref().and_then(attempts::Attempts::expiry_revision);
        let outcomes = receipt.outcomes.as_ref().and_then(outcomes::Outcomes::expiry_revision);
        if attempts != outcomes || attempts.is_some_and(|revision| revision == 0 || revision > entry.receipt.revision) {
            return Err(corrupt());
        }
        Ok(receipt)
    }

    fn journal_row(
        &mut self,
        entry: &Entry,
    ) -> Result<(Map<String, Value>, Receipt, PreparedPublication)> {
        let material = self.prepared_fields(entry)?;
        let receipt: Receipt =
            self.read_receipt(entry)?;
        self.complete_publication(entry, material, receipt)
    }

    fn complete_publication(&mut self, entry: &Entry, material: Map<String, Value>, mut receipt: Receipt) -> Result<(Map<String, Value>, Receipt, PreparedPublication)> {
        if let Some(attempts) = &receipt.attempts {
            if receipt.fields.contains_key("publications") {
                return Err(corrupt());
            }
            let records = attempts.restore(self, &entry.key)?;
            if let Some(expected) = &receipt.acceptance {
                if *expected != AttemptAcceptance::from_records(&records)? {
                    return Err(corrupt());
                }
            }
            receipt
                .fields
                .insert("publications".into(), Value::Array(records));
        }
        let publication = join(&material, &receipt)?;
        if self
            .cipher
            .operation_key(&publication.alert_id)
            .map_err(|_| corrupt())?
            != entry.key
        {
            return Err(corrupt());
        }
        Ok((material, receipt, publication))
    }

    fn set_head(&mut self, previous: &Row, next: u64, floors: &str, head: &Head) -> Result<()> {
        verify_history_hold(self.sql)?;
        let (marker, scope) = if head.retained_images.is_some() {
            #[cfg(mdk_selected_queries)]
            let envelope = if self.segmented_welcomes {
                (SEGMENTED_WELCOME_MAGIC, SEGMENTED_WELCOME_SCOPE)
            } else {
                (LIVE_REHEARSAL_MAGIC, LIVE_REHEARSAL_SCOPE)
            };
            #[cfg(not(mdk_selected_queries))]
            let envelope = (LIVE_REHEARSAL_MAGIC, LIVE_REHEARSAL_SCOPE);
            envelope
        } else if head.indexed_outcomes {
            (OUTCOMES_MAGIC, OUTCOME_HEAD_SCOPE)
        } else if head.indexed_attempts {
            (INDEXED_MAGIC, "head")
        } else if head.segmented {
            (SEGMENTED_MAGIC, "head")
        } else if head.adaptive.is_some() {
            (ADAPTIVE_MAGIC, "head")
        } else {
            (MAGIC, "head")
        };
        let mut bytes = marker.to_vec();
        bytes.extend(
            self.cipher
                .seal(Self::scope(scope, ACCOUNT, next), head, HEAD_LIMIT)
                .map_err(|error| error.to_string())?,
        );
        self.trace.authority_bytes = bytes.len();
        self.trace.payload_written += bytes.len();
        self.trace.records_written += 1;
        *self.trace.writes_by_family.entry("head".into()).or_default() += 1;
        *self.trace.write_bytes_by_family.entry("head".into()).or_default() += bytes.len();
        let rows = self
            .sql
            .exec(
                "UPDATE marmot_account SET revision=?, writer=?, floors=?, sealed=?
             WHERE id=? AND revision=? AND writer=?",
                vec![
                    (next as i64).into(),
                    head.writer.as_str().into(),
                    floors.into(),
                    bytes.into(),
                    ACCOUNT.into(),
                    previous.revision.into(),
                    previous.writer.as_str().into(),
                ],
            )
            .map_err(|error| error.to_string())?
            .rows_written();
        if rows != 1 {
            return Err("revision_conflict".into());
        }
        Ok(())
    }
}

fn publication_envelope_error(error: String) -> String {
    if error == "storage capacity exhausted" {
        "prepared publication exceeds the supported granular envelope".into()
    } else {
        error
    }
}

pub(super) fn verify_history_hold(sql: &AccountSql) -> Result<()> {
    if sql
        .exec("SELECT 1 FROM marmot_history_bucket WHERE bucket=-1", None)
        .map_err(|error| error.to_string())?
        .raw()
        .next()
        .transpose()
        .map_err(|error| error.to_string())?
        .is_some()
    {
        return Err("account history integrity check failed".into());
    }
    Ok(())
}

fn split(publication: &PreparedPublication) -> Result<(Map<String, Value>, Receipt)> {
    let Value::Object(mut material) = serde_json::to_value(publication).map_err(|_| corrupt())?
    else {
        return Err(corrupt());
    };
    let fields = RECEIPT_FIELDS
        .iter()
        .map(|field| {
            Ok((
                (*field).into(),
                material.remove(*field).ok_or_else(corrupt)?,
            ))
        })
        .collect::<Result<_>>()?;
    preparation_schema(&material)?;
    Ok((
        material,
        Receipt {
            fields,
            push_phases: None,
            attempts: None,
            acceptance: None,
            outcomes: None,
        },
    ))
}

fn join(material: &Map<String, Value>, receipt: &Receipt) -> Result<PreparedPublication> {
    preparation_schema(material)?;
    let mut row = material.clone();
    if receipt.fields.len() != RECEIPT_FIELDS.len()
        || receipt
            .fields
            .keys()
            .any(|key| !RECEIPT_FIELDS.contains(&key.as_str()))
    {
        return Err(corrupt());
    }
    for (field, value) in &receipt.fields {
        if row.insert(field.clone(), value.clone()).is_some() {
            return Err(corrupt());
        }
    }
    if let Some(phases) = &receipt.push_phases {
        let mut envelope = envelope(row.get("push_trigger").ok_or_else(corrupt)?)?;
        if phases.len() != envelope.len() {
            return Err(corrupt());
        }
        for (item, phase) in envelope.iter_mut().zip(phases) {
            if let Some(phase) = phase {
                item.insert("phase".into(), json!(phase));
            } else {
                item.remove("phase");
            }
        }
        row.insert(
            "push_trigger".into(),
            json!(serde_json::to_vec(&envelope).map_err(|_| corrupt())?),
        );
    }
    serde_json::from_value(Value::Object(row)).map_err(|_| corrupt())
}

fn envelope(bytes: &Value) -> Result<Vec<Map<String, Value>>> {
    let bytes: Vec<u8> = serde_json::from_value(bytes.clone()).map_err(|_| corrupt())?;
    serde_json::from_slice(&bytes).map_err(|_| corrupt())
}

fn unchanged_preparation(
    previous: &Map<String, Value>,
    candidate: &Map<String, Value>,
    receipt: &mut Receipt,
) -> bool {
    if previous == candidate {
        return true;
    }
    if previous
        .iter()
        .any(|(key, value)| key != "push_trigger" && candidate.get(key) != Some(value))
    {
        return false;
    }
    let Some((before, after)) = previous
        .get("push_trigger")
        .zip(candidate.get("push_trigger"))
    else {
        return false;
    };
    let (Ok(mut before), Ok(mut after)) = (envelope(before), envelope(after)) else {
        return false;
    };
    let mut phases = Vec::with_capacity(after.len());
    for item in &mut after {
        let phase = match item.remove("phase") {
            Some(Value::String(phase)) => Some(phase),
            None => None,
            _ => return false,
        };
        phases.push(phase);
    }
    for item in &mut before {
        item.remove("phase");
    }
    if before != after {
        return false;
    }
    receipt.push_phases = Some(phases);
    true
}

impl Store<'_> {
    fn slot(
        &mut self,
        head: &Head,
        directory: &Directory,
        key: &str,
    ) -> Result<Option<(usize, Page)>> {
        let Some(slot) = directory.slots.get(key).copied() else {
            for family in ["prepared", "receipt"] {
                if self.raw(family, key, RECORD_LIMIT + 30)?.is_some() {
                    return Err(corrupt());
                }
            }
            return Ok(None);
        };
        let slot = usize::from(slot);
        if slot >= ACTIVE {
            return Err(corrupt());
        }
        let page = self.page(head, slot / WIDTH)?;
        if page[slot % WIDTH]
            .as_ref()
            .is_none_or(|entry| entry.key != key)
        {
            return Err(corrupt());
        }
        Ok(Some((slot, page)))
    }

    fn write_page(
        &mut self,
        head: &mut Head,
        index: usize,
        revision: u64,
        page: &Page,
    ) -> Result<()> {
        // Keep authenticated empty pages after retirement. They are bounded by PAGES.
        head.pages[index] =
            Some(self.write("page", &index.to_string(), revision, page, PAGE_LIMIT)?);
        Ok(())
    }

    fn open_snapshot(
        &mut self,
        row: &Row,
        head: &Head,
        key: &[u8; 32],
        project: &str,
    ) -> Result<Session> {
        let directory = self.directory(head)?;
        let mut pages = Vec::with_capacity(PAGES);
        for index in 0..PAGES {
            pages.push(self.page(head, index)?);
        }
        if pages.iter().flatten().filter(|cell| cell.is_some()).count() != head.active {
            return Err(corrupt());
        }
        let mut journal = Vec::with_capacity(head.active);
        let mut seen = std::collections::BTreeSet::new();
        for key in directory.order {
            if !seen.insert(key.clone()) {
                return Err(corrupt());
            }
            let slot = usize::from(*directory.slots.get(&key).ok_or_else(corrupt)?);
            let entry = pages
                .get(slot / WIDTH)
                .and_then(|page| page[slot % WIDTH].as_ref())
                .ok_or_else(corrupt)?;
            if entry.key != key {
                return Err(corrupt());
            }
            journal.push(self.journal_row(entry)?.2);
        }
        if journal.iter().filter(|row| retirable(row)).count() != head.retirable {
            return Err(corrupt());
        }
        let session = self.open_protocol(row, head, key, project, journal)?;
        if head.indexed_attempts {
            session.storage().capture_retired_attempts().map_err(|error| error.to_string())?;
            session.storage().track_publication_changes().map_err(|error| error.to_string())?;
        }
        Ok(session)
    }

    fn open_protocol(&mut self, row: &Row, head: &Head, key: &[u8; 32], project: &str, journal: Vec<PreparedPublication>) -> Result<Session> {
        let history = self.history(head)?;
        let protocol = self.bytes("protocol", ACCOUNT, &head.protocol, PROTOCOL_LIMIT)?;
        self.trace.protocol_hydrations += 1;
        let session =
            Session::open_publications(key, project, &row.account_hex, &protocol, journal)
                .map_err(|error| error.to_string())?;
        let embedded = session
            .storage()
            .history_manifest()
            .map_err(|error| error.to_string())?
            .ok_or_else(corrupt)?;
        if embedded.revision != history.revision
            || embedded.writer != history.writer
            || embedded.buckets != history.buckets
            || parse_floors(&row.floors)? != floor_map(&session)?
        {
            return Err(corrupt());
        }
        #[cfg(mdk_selected_queries)]
        let session = if is_outcomes(row) { session.use_mwg5_convergence() } else { session };
        hydrate(&session)?;
        self.sql.protect_in_flight_publications(&session)?;
        Ok(session)
    }

    fn validate_outcomes_source(&mut self, row: &Row, head: &Head, key: &[u8; 32], project: &str) -> Result<()> {
        self.open_protocol(row, head, key, project, Vec::new())?;
        self.read::<Readiness>("readiness", ACCOUNT, &head.readiness, RECORD_LIMIT)?;
        let directory = self.directory(head)?;
        let order: std::collections::BTreeSet<_> = directory.order.iter().collect();
        if order.len() != head.active || !directory.slots.keys().all(|key| order.contains(key)) {
            return Err(corrupt());
        }
        // A bounded scan of the live record families rejects orphaned rows
        // without walking the carried retirement archive or any index tree.
        for family in ["prepared", "receipt"] {
            let count = self.sql.exec(
                "SELECT COUNT(*) FROM (
                    SELECT 1 FROM marmot_granular WHERE generation=? AND family=? LIMIT ?
                )",
                vec![(GENERATION as i64).into(), family.into(), ((ACTIVE + 1) as i64).into()],
            ).map_err(|error| error.to_string())?.raw().next().transpose()
                .map_err(|error| error.to_string())?.ok_or_else(corrupt)?;
            if sql_i64(count.first().ok_or_else(corrupt)?)? != head.active as i64 {
                return Err(corrupt());
            }
        }
        let mut active = 0;
        let mut unresolved = 0;
        for index in 0..PAGES {
            for (offset, cell) in self.page(head, index)?.iter().enumerate() {
                let Some(entry) = cell else { continue };
                active += 1;
                if directory.slots.get(&entry.key).copied().map(usize::from) != Some(index * WIDTH + offset) {
                    return Err(corrupt());
                }
                let (_, receipt, publication) = self.journal_row(entry)?;
                if receipt.attempts.is_some() || receipt.outcomes.is_some()
                    || entry.unresolved_since != (!publication.settled()).then_some(publication.started_at_ms)
                    || (matches!(publication.alert_id.as_str(), marmot_worker_runtime::KEY_PACKAGE_OPERATION | marmot_worker_runtime::KEY_PACKAGE_RECOVERY)
                        && publication.operation_kind != "key_package")
                {
                    return Err(corrupt());
                }
                let mut computed = entry.clone();
                computed.set_summary(&publication)?;
                if computed.logical_bytes != entry.logical_bytes || computed.welcome_records != entry.welcome_records {
                    return Err(corrupt());
                }
                unresolved += usize::from(computed.unresolved_since.is_some());
                receipt.validate_final_inline()?;
            }
        }
        if active != head.active || unresolved != head.unresolved {
            return Err(corrupt());
        }
        Ok(())
    }

    fn has_key_package_slot(&self, directory: &Directory) -> Result<bool> {
        use marmot_worker_runtime::{KEY_PACKAGE_OPERATION, KEY_PACKAGE_RECOVERY};
        let canonical = self.cipher.operation_key(KEY_PACKAGE_OPERATION).map_err(|_| corrupt())?;
        let recovery = self.cipher.operation_key(KEY_PACKAGE_RECOVERY).map_err(|_| corrupt())?;
        Ok(directory.order.contains(&canonical) || directory.order.contains(&recovery))
    }

    fn write_journal(
        &mut self,
        head: &mut Head,
        revision: u64,
        mut changes: marmot_worker_runtime::PublicationChanges,
        previous: Option<Directory>,
    ) -> Result<bool> {
        let mut assigned = Vec::with_capacity(changes.order.len());
        for operation in changes.order {
            let key = self.cipher.operation_key(&operation).map_err(|_| corrupt())?;
            assigned.push((key, changes.edited.remove(&operation)));
        }
        if !changes.edited.is_empty() {
            return Err(corrupt());
        }
        head.retirable = changes.retirable;
        head.unresolved = changes.unresolved;
        self.write_journal_by_key(head, revision, assigned, previous)
    }

    fn write_journal_by_key(
        &mut self,
        head: &mut Head,
        revision: u64,
        assigned: Vec<(String, Option<PreparedPublication>)>,
        previous: Option<Directory>,
    ) -> Result<bool> {
        if assigned.len() > ACTIVE {
            return Err("publication journal exceeded its bound".into());
        }
        let mut pages = Vec::with_capacity(PAGES);
        for index in 0..PAGES {
            pages.push(self.page(head, index)?);
        }
        let before = pages.clone();
        let mut directory = Directory {
            order: assigned.iter().map(|(key, _)| key.clone()).collect(),
            slots: BTreeMap::new(),
        };
        let mut occupied = [false; ACTIVE];
        if let Some(previous) = &previous {
            for (key, slot) in &previous.slots {
                let slot = usize::from(*slot);
                let entry = pages
                    .get(slot / WIDTH)
                    .and_then(|page| page[slot % WIDTH].as_ref())
                    .ok_or_else(corrupt)?;
                if entry.key != *key {
                    return Err(corrupt());
                }
                if directory.order.contains(key) {
                    directory.slots.insert(key.clone(), slot as u8);
                    occupied[slot] = true;
                } else {
                    if head.segmented && !head.indexed_attempts {
                        let receipt: Receipt =
                            self.read("receipt", key, &entry.receipt, RECORD_LIMIT)?;
                        if let Some(attempts) = receipt.attempts {
                            self.write("retired_receipt", key, revision, &attempts, 1024)?;
                        }
                    }
                    self.delete_preparation_parts(entry)?;
                    self.sql.exec("DELETE FROM marmot_granular WHERE generation=? AND name=? AND family IN ('prepared','receipt')",
                        vec![(GENERATION as i64).into(), key.as_str().into()]).map_err(|error| error.to_string())?;
                    pages[slot / WIDTH][slot % WIDTH] = None;
                }
            }
        }
        // The authenticated prior directory is the admission boundary. All
        // new operation identities are elective except the required repair of
        // the one canonical key-package publication. Existing operations
        // already own their settlement allowance.
        let new_elective = previous.as_ref().is_some_and(|prior| {
            assigned.iter().any(|(key, row)| {
                !prior.slots.contains_key(key)
                    && !row.as_ref().is_some_and(|row| matches!(row.alert_id.as_str(), marmot_worker_runtime::KEY_PACKAGE_OPERATION | marmot_worker_runtime::KEY_PACKAGE_RECOVERY) && row.operation_kind == "key_package")
            })
        });
        if head.indexed_outcomes && new_elective && assigned.len() == ACTIVE
            && !self.has_key_package_slot(&directory)?
        {
            return Err(KEY_PACKAGE_SLOT_CAPACITY.into());
        }
        head.active = assigned.len();
        let split_welcome = cfg!(mdk_selected_queries) && head.retained_images.is_some() && head.indexed_outcomes;
        for (key, publication) in assigned {
            let existing_slot = directory.slots.get(&key).copied().map(usize::from);
            let Some(publication) = publication else {
                if existing_slot.is_none() {
                    return Err(corrupt());
                }
                continue;
            };
            let slot = existing_slot
                .or_else(|| occupied.iter().position(|used| !used))
                .ok_or_else(corrupt)?;
            occupied[slot] = true;
            directory.slots.insert(key.clone(), slot as u8);
            let cell = &mut pages[slot / WIDTH][slot % WIDTH];
            let (material, mut receipt) = split(&publication)?;
            let mut prior_receipt = None;
            let prepared = if let Some(old) = cell.as_ref() {
                let (prior, old_receipt, prior_row) = self.journal_row(old)?;
                prior_receipt = Some(old_receipt);
                if serde_json::to_value(&prior_row).map_err(|_| corrupt())?
                    == serde_json::to_value(&publication).map_err(|_| corrupt())?
                {
                    continue;
                }
                if PREPARATION_FIELDS.iter().any(|field| {
                    *field != "push_trigger" && prior.get(*field) != material.get(*field)
                }) {
                    return Err("immutable publication preparation changed".into());
                }
                if unchanged_preparation(&prior, &material, &mut receipt)
                    && serde_json::to_value(join(&prior, &receipt)?).map_err(|_| corrupt())?
                        == serde_json::to_value(&publication).map_err(|_| corrupt())?
                {
                    old.prepared.clone()
                } else {
                    let (_, exact) = split(&publication)?;
                    receipt = exact;
                    self.delete_preparation_parts(old)?;
                    self.write_preparation(&key, revision, &material, split_welcome)?
                }
            } else {
                if self.raw("prepared", &key, RECORD_LIMIT + 30)?.is_some()
                    || self.raw("receipt", &key, RECORD_LIMIT + 30)?.is_some()
                {
                    return Err(corrupt());
                }
                self.write_preparation(&key, revision, &material, split_welcome)?
            };
            let (receipt, attempt_bytes) = self.write_receipt(
                &key,
                revision,
                receipt,
                prior_receipt.as_ref(),
                head.segmented,
                head.indexed_attempts,
                RECORD_LIMIT,
            )?;
            let mut entry = Entry {
                key,
                prepared,
                receipt,
                unresolved_since: None,
                welcome_records: 0,
                logical_bytes: 0,
            };
            entry.set_summary_with_attempt_bytes(&publication, attempt_bytes)?;
            *cell = Some(entry);
        }
        if directory.slots.len() != directory.order.len() {
            return Err(corrupt());
        }
        for (index, page) in pages.iter().enumerate() {
            if page != &before[index] {
                self.write_page(head, index, revision, page)?;
            }
        }
        if previous.as_ref() != Some(&directory) {
            head.directory =
                self.write("directory", ACCOUNT, revision, &directory, DIRECTORY_LIMIT)?;
        }
        Ok(new_elective)
    }

    fn write_readiness(
        &mut self,
        session: &Session,
        project: &str,
        revision: u64,
    ) -> Result<Pointer> {
        let readiness = self.compute_readiness(session, project, None)?;
        self.write("readiness", ACCOUNT, revision, &readiness, RECORD_LIMIT)
    }

    fn compute_readiness(&self, session: &Session, project: &str, publications: Option<&commands::ReadinessPublications>) -> Result<Readiness> {
        let (body, profile) = commands::readiness_with_publications(session, project, &ConversationConfig::default(), publications)?;
        let capacity = session
            .storage()
            .capacity_usage()
            .map_err(|error| error.to_string())?
            .into_iter()
            .map(|(name, reading)| (name.to_owned(), json!(reading)))
            .collect();
        Ok(Readiness { body, profile, capacity })
    }

    fn save_snapshot(
        &mut self,
        head: &mut Head,
        session: &Session,
        key: &[u8; 32],
        project: &str,
        rev: u64,
        history: &HistoryManifest,
        previous: Option<Directory>,
    ) -> Result<bool> {
        let (protocol, journal) = if head.indexed_attempts {
            let journal = session.storage().publication_changes().map_err(|error| error.to_string())?.ok_or_else(corrupt)?;
            let protocol = session.seal_protocol_state(key, project).map_err(|error| error.to_string())?;
            (protocol, journal)
        } else {
            let (protocol, rows) = session.seal_protocol(key, project).map_err(|error| error.to_string())?;
            (protocol, marmot_worker_runtime::PublicationChanges::all(rows))
        };
        self.trace.protocol_serializations += 1;
        if protocol.len() > PROTOCOL_LIMIT {
            return Err("granular protocol capacity exhausted".into());
        }
        head.protocol = self.write_raw("protocol", ACCOUNT, rev, protocol)?;
        if head.adaptive.is_none() {
            head.history = self.write("history", ACCOUNT, rev, history, HISTORY_LIMIT)?;
        }
        head.readiness = self.write_readiness(session, project, rev)?;
        self.write_journal(head, rev, journal, previous)
    }
}

pub(super) fn open(sql: &AccountSql, key: [u8; 32], project: &str, row: &Row) -> Result<Session> {
    let mut store = Store::new(sql, &key, project, row)?;
    let head = store.head(row)?;
    store.open_snapshot(row, &head, &key, project)
}

pub(super) fn open_traced(sql: &AccountSql, key: [u8; 32], project: &str, row: &Row, selected: &str) -> Result<(Session, Trace)> {
    let mut store = Store::new(sql, &key, project, row)?;
    store.attempt_owner = Some(store.cipher.operation_key(selected).map_err(|_| corrupt())?);
    let head = store.head(row)?;
    let session = store.open_snapshot(row, &head, &key, project)?;
    Ok((session, store.trace))
}

pub(super) fn commit(
    sql: &AccountSql,
    key: [u8; 32],
    project: &str,
    previous: &Row,
    session: &Session,
    next: u64,
    writer: &str,
    floors: &HashMap<String, u64>,
    history: &HistoryManifest,
    retired: usize,
    touched_bucket_peak: usize,
) -> Result<Trace> {
    let mut store = Store::new(sql, &key, project, previous)?;
    let mut head = store.head(previous)?;
    let directory = store.directory(&head)?;
    let floors = serde_json::to_string(floors).map_err(|error| error.to_string())?;
    head.retired = head.retired.checked_add(retired).ok_or_else(corrupt)?;
    head.history_peak = head.history_peak.max(touched_bucket_peak);
    head.writer = writer.into();
    head.committed_at_ms = marmot_worker_runtime::clock::unix_ms();
    head.floors_digest = digest(floors.as_bytes());
    store.save_snapshot(
        &mut head,
        session,
        &key,
        project,
        next,
        history,
        Some(directory),
    )?;
    store.set_head(previous, next, &floors, &head)?;
    Ok(store.trace)
}

fn retired_fact(
    store: &mut Store<'_>,
    row: &Row,
    head: &Head,
    project: &str,
    key: &[u8; 32],
    operation: &str,
) -> Result<Option<OperationTombstone>> {
    if let Some(tree) = &head.adaptive {
        let verified = (|| {
            let retired = tree.lookup(store, operation).map_err(|error| {
                if error == INTEGRITY {
                    HistoryReadError::Corrupt("account history integrity check failed")
                } else {
                    HistoryReadError::storage(error)
                }
            })?;
            if let Some(fact) = &retired {
                let authority = HistoryManifest {
                    revision: row.revision as u64,
                    writer: head.writer.clone(),
                    ..HistoryManifest::default()
                };
                verify_tombstone(fact, key, project, &row.account_hex, &authority)
                    .map_err(|_| HistoryReadError::Corrupt("account history integrity check failed"))?;
            }
            Ok(retired)
        })();
        guard_history_lookup(store.sql, verified)
    } else {
        let history = store.history(head).map_err(HistoryReadError::from_granular);
        let verified = history.and_then(|history| {
            verified_operation(store.sql, &row.account_hex, project, key, operation, &history)
        });
        guard_history_lookup(store.sql, verified)
    }
}

pub(super) fn validate_outcomes_source(sql: &AccountSql, key: &[u8; 32], project: &str, row: &Row) -> Result<()> {
    let mut store = Store::new(sql, key, project, row)?;
    let head = store.head(row)?;
    store.validate_outcomes_source(row, &head, key, project)
}

pub(super) fn lookup_adaptive(
    sql: &AccountSql,
    key: &[u8; 32],
    project: &str,
    operation: &str,
) -> Result<Option<Option<OperationTombstone>>> {
    if !adaptive_active(sql)? {
        return Ok(None);
    }
    let row = load(sql)?.ok_or_else(corrupt)?;
    let mut store = Store::new(sql, key, project, &row)?;
    let head = store.head(&row)?;
    Ok(Some(retired_fact(
        &mut store, &row, &head, project, key, operation,
    )?))
}

pub(super) fn history_status(
    sql: &AccountSql,
    key: &[u8; 32],
    project: &str,
    row: &Row,
) -> Result<Option<Value>> {
    if !is_adaptive_marker(&row.sealed) {
        return Ok(None);
    }
    let head = Store::new(sql, key, project, row)?.head(row)?;
    Ok(Some(head.adaptive.ok_or_else(corrupt)?.stats()))
}

// Conservative local candidate bytes, anchored to the actual SQL size at
// the transaction boundary. These reservations are not a physical quota.
pub(super) const ELECTIVE_CAPACITY: &str = "granular elective admission capacity exhausted";
pub(super) const KEY_PACKAGE_SLOT_CAPACITY: &str = "granular elective admission capacity exhausted: KeyPackage slot reserved";
const SHARED_PROGRESS_BYTES: u64 = 2 * (PROTOCOL_LIMIT as u64 + HEAD_LIMIT as u64);
const SETTLEMENT_BYTES_PER_DEBT: u64 =
    RECORD_LIMIT as u64 + PAGE_LIMIT as u64 + HEAD_LIMIT as u64 + history::MUTATION_ENVELOPE;

fn resources(sql: &AccountSql, head: &Head) -> Result<(u64, u64)> {
    let sqlite_size = sql.database_bytes()?;
    let required = SHARED_PROGRESS_BYTES + head.unresolved as u64 * SETTLEMENT_BYTES_PER_DEBT;
    Ok((sqlite_size, required))
}

pub(super) fn adaptive_active(sql: &AccountSql) -> Result<bool> {
    let result = sql
        .exec(
            "SELECT substr(sealed,1,4) FROM marmot_account WHERE id=?",
            vec![ACCOUNT.into()],
        )
        .map_err(|error| error.to_string())?
        .raw()
        .next()
        .transpose()
        .map_err(|error| error.to_string())?;
    result
        .map(|row| {
            Ok(matches!(
                sql_blob(&row[0])?.as_slice(),
                ADAPTIVE_MAGIC | SEGMENTED_MAGIC | INDEXED_MAGIC | OUTCOMES_MAGIC
            ))
        })
        .transpose()
        .map(Option::unwrap_or_default)
}

// Runs inside the same transaction that handles canonical retirement, protocol
// persistence, journal removal and the final authority CAS.
pub(super) fn commit_adaptive(
    sql: &AccountSql,
    key: [u8; 32],
    project: &str,
    previous: &Row,
    session: &Session,
    next: u64,
    writer: &str,
    floors: &HashMap<String, u64>,
    stamped: &[OperationTombstone],
    fault: Option<&str>,
) -> Result<Trace> {
    let mut store = Store::new(sql, &key, project, previous)?;
    let mut head = store.head(previous)?;
    let frozen_legacy_history = store.history(&head)?;
    let directory = store.directory(&head)?;
    let mut tree = head.adaptive.take().ok_or_else(corrupt)?;
    let mut retired_attempts = session.storage().take_retired_attempts()
        .map_err(|error| error.to_string())?;
    for fact in stamped {
        let archive = if head.indexed_attempts {
            let identity = store.cipher.operation_key(&fact.alert_id).map_err(|_| corrupt())?;
            history::check_absent(&mut store, "retired_receipt", &identity)?;
            let final_records = retired_attempts.remove(&fact.alert_id).ok_or_else(corrupt)?;
            let final_records = match serde_json::to_value(final_records).map_err(|_| corrupt())? {
                Value::Array(records) => records,
                _ => return Err(corrupt()),
            };
            let mut prior = None;
            let mut previous = Vec::new();
            if let Some((slot, page)) = store.slot(&head, &directory, &identity)? {
                let entry = page[slot % WIDTH].as_ref().ok_or_else(corrupt)?;
                let receipt: Receipt = store.read("receipt", &identity, &entry.receipt, RECORD_LIMIT)?;
                if let Some(attempts) = receipt.attempts {
                    previous = attempts.restore(&mut store, &identity)?;
                    prior = Some(attempts);
                } else {
                    previous = receipt.fields.get("publications").and_then(Value::as_array).cloned().ok_or_else(corrupt)?;
                }
            }
            attempts::Attempts::write(&mut store, &identity, next, prior.as_ref(), &previous, &final_records, true)?
                .map(|evidence| store.write("retired_receipt", &identity, next, &evidence, attempts::ARCHIVE_LIMIT))
                .transpose()?
        } else {
            None
        };
        tree.insert_with_archive(&mut store, next, fact, archive)?;
    }
    if !retired_attempts.is_empty() {
        return Err(corrupt());
    }
    if fault == Some("after_index_insert") {
        return Err("crash_injected:after_index_insert".into());
    }
    head.retired = tree.facts;
    head.adaptive = Some(tree);
    head.writer = writer.into();
    head.committed_at_ms = marmot_worker_runtime::clock::unix_ms();
    let floors = serde_json::to_string(floors).map_err(|error| error.to_string())?;
    head.floors_digest = digest(floors.as_bytes());
    let new_elective = store.save_snapshot(
        &mut head,
        session,
        &key,
        project,
        next,
        &frozen_legacy_history,
        Some(directory),
    )?;
    store.set_head(previous, next, &floors, &head)?;
    if let Some(budget) = head.admission_budget.filter(|_| new_elective) {
        let (used, reserve) = resources(sql, &head)?;
        if used.saturating_add(reserve) > budget {
            return Err(ELECTIVE_CAPACITY.into());
        }
    }
    Ok(store.trace)
}

pub(super) use history::convert as convert_history;

fn find_operation(
    store: &mut Store<'_>,
    account: &Row,
    head: &Head,
    project: &str,
    key: &[u8; 32],
    operation: &str,
) -> Result<(Option<(usize, Page)>, Option<OperationTombstone>)> {
    let directory = store.directory(head).map_err(HistoryReadError::from_granular);
    let directory = guard_history_lookup(store.sql, directory)?;
    let identity = store
        .cipher
        .operation_key(operation)
        .map_err(|_| corrupt())?;
    let selected = store.slot(head, &directory, &identity).map_err(HistoryReadError::from_granular);
    let selected = guard_history_lookup(store.sql, selected)?;
    let retired = retired_fact(store, account, head, project, key, operation)?;
    if retired.is_some() && selected.is_some() {
        return guard_history_lookup(store.sql, Err(HistoryReadError::Corrupt(INTEGRITY)));
    }
    Ok((selected, retired))
}

/// Resolve the operation from the authenticated directory and history. For
/// MWG5 reconciliation, load only the live preparation and receipt. The
/// acknowledgement and push-preparation stages own any subsequent mutation.
pub(super) fn reconcile_operation(
    sql: &AccountSql,
    key: [u8; 32],
    project: &str,
    row: &Row,
    command: &Command,
    allow_loopback: bool,
) -> std::result::Result<Option<Gate>, GateFailure> {
    let retained = retained_runtime(row, allow_loopback);
    if !retained && !format(row).map_err(GateFailure::at(Stage::VerifyHistory))? { return Ok(None); }
    if command.sender_pubkey.as_ref().is_some_and(|sender| sender != &row.account_hex) {
        return Err("sender identity mismatch".into());
    }
    let id = command.operation_id.as_deref().or(command.operation_id_camel.as_deref()).ok_or("operationId is required")?;
    let history_error = GateFailure::at(Stage::VerifyHistory);
    let mut store = Store::new(sql, &key, project, row).map_err(history_error)?;
    let head = if retained { store.retained_rehearsal_head(row) } else { store.head(row) }.map_err(history_error)?;
    let (active, retired) = find_operation(&mut store, row, &head, project, &key, id).map_err(history_error)?;
    if let Some((slot, page)) = active {
        if head.indexed_outcomes && command.op == "inspect_operation" {
            let entry = page[slot % WIDTH].as_ref().ok_or_else(corrupt).map_err(history_error)?;
            let (mut projection, group) = project_selected(&mut store, &head, entry, project, id)
                .map_err(history_error)?;
            projection["admission"] = json!("admitted");
            projection["conversationId"] = json!(hex::encode(group.as_slice()));
            projection["checkedAt"] = json!(marmot_worker_runtime::clock::unix_ms());
            return Ok(Some(response_gate(projection)));
        }
        if !head.indexed_outcomes || command.op != "reconcile" || command.fault.is_some() {
            return Ok(None);
        }
        let entry = page[slot % WIDTH].as_ref().ok_or_else(corrupt).map_err(history_error)?;
        let material: Map<String, Value> = store.prepared_fields(entry).map_err(history_error)?;
        preparation_schema(&material).map_err(history_error)?;
        if material["alert_id"].as_str() != Some(id) {
            return Err(history_error(corrupt()));
        }
        let receipt: Receipt = store.read_receipt(&entry).map_err(history_error)?;
        let field = |name| receipt.fields.get(name).ok_or_else(corrupt).map_err(history_error);
        let evidence = serde_json::from_value(json!({
            "message": material["message"],
            "started_at_ms": material["started_at_ms"],
            "message_phase": field("message_phase")?,
            "push_phase": field("push_phase")?,
            "push_event_id": field("push_event_id")?,
            "message_attempts": field("message_attempts")?,
            "push_attempts": field("push_attempts")?,
        })).map_err(|_| history_error(corrupt()))?;
        let mut response = commands::reconciliation_outcome(id, evidence);
        let publish = publish_job(|| {
            if retained {
                return store.retained_sync_state(row, &head).map(|state| state.binding.relays);
            }
            let session = store.open_protocol(row, &head, &key, project, Vec::new())?;
            session.binding().map_err(|error| error.to_string()).map(|binding| binding.relays)
        }, command, &response, allow_loopback).map_err(GateFailure::at(Stage::PublishMessage))?;
        response.as_object_mut().ok_or_else(corrupt).map_err(history_error)?.remove("message");
        return Ok(Some(Gate { response, publish, pull: None, hide: false, follow_push: true }));
    }
    let mut body = if let Some(fact) = &retired {
        match command.op.as_str() {
            "inspect_operation" => {
                let mut value = marmot_worker_runtime::project_retired_publication(fact, project, id);
                value["admission"] = json!("admitted");
                value["conversationId"] = json!(hex::encode(fact.group_id.as_slice()));
                value
            }
            _ => retired_outcome_fact(fact),
        }
    } else {
        json!({"admission":"absent","disposition":"reconcile"})
    };
    body["ok"] = json!(true);
    body["projectId"] = json!(project);
    body["operationId"] = json!(id);
    if command.op == "inspect_operation" {
        body["checkedAt"] = json!(marmot_worker_runtime::clock::unix_ms());
    }
    Ok(Some(response_gate(body)))
}

pub(super) fn project(
    sql: &AccountSql,
    key: [u8; 32],
    project: &str,
    account: &Row,
    operation: &str,
    allow_loopback: bool,
) -> Result<Option<(Value, Trace)>> {
    let retained = retained_runtime(account, allow_loopback);
    if !retained && !format(account)? {
        return Ok(None);
    }
    let mut store = Store::new(sql, &key, project, account)?;
    let head = if retained { store.retained_rehearsal_head(account)? } else { store.head(account)? };
    let (selected, retired) = find_operation(&mut store, account, &head, project, &key, operation)?;
    if let Some((slot, page)) = selected {
        let entry = page[slot % WIDTH].as_ref().ok_or_else(corrupt)?;
        let (projection, _) = project_selected(&mut store, &head, entry, project, operation)?;
        return Ok(Some((projection, store.trace)));
    }
    let retired = retired.ok_or("publication is missing")?;
    Ok(Some((marmot_worker_runtime::project_retired_publication(
        &retired, project, operation,
    ), store.trace)))
}

fn project_selected(
    store: &mut Store<'_>,
    head: &Head,
    entry: &Entry,
    project: &str,
    operation: &str,
) -> Result<(Value, cgka_traits::GroupId)> {
    if head.indexed_outcomes {
        use marmot_worker_runtime::{LivePublicationEvidence, project_publication_evidence};
        store.attempt_owner = Some(entry.key.clone());
        let material = store.prepared_fields(entry)?;
        let mut receipt: Receipt = store.read_receipt(&entry)?;
        let Some(tree) = receipt.attempts.take() else {
            let publication = join(&material, &receipt)?;
            if publication.alert_id != operation || publication.settled() == entry.unresolved_since.is_some() {
                return Err(corrupt());
            }
            return Ok((marmot_worker_runtime::project_live_publication(&publication, project, operation), publication.group_id));
        };
        let outcomes = receipt.outcomes.take().ok_or_else(corrupt)?;
        let acceptance = receipt.acceptance.as_ref().ok_or_else(corrupt)?;
        outcomes.validate()?;
        if !tree.is_indexed() || acceptance.has_push != (outcomes.summary.tally.targets > 0)
            || outcomes.summary.tally.targets > tree.len() as usize
            || receipt.fields.insert("publications".into(), json!([])).is_some()
        {
            return Err(corrupt());
        }
        let publication = join(&material, &receipt)?;
        let tally = &outcomes.summary.tally;
        if publication.alert_id != operation || tally.settled(&publication) == entry.unresolved_since.is_some() {
            return Err(corrupt());
        }
        let targets = outcomes.visible_records(store, &entry.key, tree.len())?;
        let body = project_publication_evidence(&publication, project, operation, LivePublicationEvidence {
            attempts: &tree.projection()?,
            targets: targets.as_deref(),
            has_accepted_push: outcomes.summary.first_accepted.is_some(),
            push_terminal: publication.push_targets_terminal(tally.targets, tally.all_terminal()),
        });
        return Ok((body, publication.group_id));
    }
    let publication = if head.indexed_attempts {
        let material: Map<String, Value> = store.prepared_fields(entry)?;
        let mut receipt: Receipt = store.read_receipt(&entry)?;
        if receipt.fields.get("message_phase").and_then(Value::as_str) != Some("completion_unknown")
            && receipt.acceptance.as_ref().is_some_and(|summary| !summary.has_push)
            && receipt.attempts.as_ref().is_some_and(attempts::Attempts::is_indexed)
        {
            // This projection only needs attempts for push evidence and
            // completion-unknown timeout classification.
            if receipt.fields.insert("publications".into(), json!([])).is_some() {
                return Err(corrupt());
            }
            join(&material, &receipt)?
        } else {
            store.journal_row(entry)?.2
        }
    } else {
        store.journal_row(entry)?.2
    };
    if publication.alert_id != operation {
        return Err(corrupt());
    }
    let body = marmot_worker_runtime::project_live_publication(&publication, project, operation);
    Ok((body, publication.group_id))
}

// A known ordinary message attempt needs just its authenticated page. The
// runtime's canonical transition acts on that exact attempt. Welcome, push and
// reconciliation cases have additional evidence dependencies and use mutate.
pub(super) fn settle_indexed_message(
    sql: &AccountSql,
    key: [u8; 32],
    project: &str,
    account: &Row,
    operation: &str,
    event_id: &str,
    destination: &str,
    attempt_id: &str,
    reason: &str,
) -> Result<Option<(String, Trace)>> {
    if !account.sealed.starts_with(SEGMENTED_MAGIC) {
        return Ok(None);
    }
    let mut store = Store::new(sql, &key, project, account)?;
    let mut head = store.head(account)?;
    let (selected, _) = find_operation(&mut store, account, &head, project, &key, operation)?;
    let Some((slot, mut page)) = selected else {
        return Ok(None);
    };
    let mut entry = page[slot % WIDTH].clone().ok_or_else(corrupt)?;
    let material: Map<String, Value> =
        store.prepared_fields(&entry)?;
    let mut receipt: Receipt = store.read_receipt(&entry)?;
    if material.get("operation_kind").and_then(Value::as_str) != Some("chat")
        || receipt.fields.get("message_phase").and_then(Value::as_str) == Some("relay_accepted")
        || receipt.fields.get("push_phase").and_then(Value::as_str) != Some("not_attempted")
        || !material.get("push_trigger").is_some_and(Value::is_null)
        || entry.unresolved_since.is_none()
        || head.retirable != 0 && head.active > TARGET
    {
        return Ok(None);
    }
    let Some(mut attempts) = receipt.attempts.take() else {
        return Ok(None);
    };
    if receipt.fields.contains_key("publications") {
        return Err(corrupt());
    }
    let Some((index, records)) = attempts.indexed_page(&mut store, &entry.key, attempt_id)? else {
        return Ok(None);
    };
    let selected = records[index as usize % attempts::WIDTH].clone();
    receipt
        .fields
        .insert("publications".into(), Value::Array(vec![selected]));
    let mut publication = join(&material, &receipt)?;
    if publication.alert_id != operation || publication.settled() || publication.needs_mdk_confirm {
        return Err(corrupt());
    }
    let previous_bytes = serde_json::to_vec(&publication)
        .map_err(|_| corrupt())?
        .len();
    let applied = marmot_worker_runtime::apply_message_receipt(
        &mut publication,
        "relay_accepted",
        event_id,
        destination,
        attempt_id,
        reason,
    )
    .map_err(|error| error.to_string())?;
    if applied != Some(false) || publication.settled() {
        return Ok(None);
    }
    let (changed_preparation, mut updated) = split(&publication)?;
    if !unchanged_preparation(&material, &changed_preparation, &mut updated) {
        return Err(corrupt());
    }
    let changed = updated
        .fields
        .remove("publications")
        .and_then(|value| {
            let mut value = value;
            value
                .as_array_mut()
                .filter(|items| items.len() == 1)
                .and_then(Vec::pop)
        })
        .ok_or_else(corrupt)?;
    entry.logical_bytes = entry
        .logical_bytes
        .checked_sub(previous_bytes)
        .ok_or_else(corrupt)?
        + serde_json::to_vec(&publication)
            .map_err(|_| corrupt())?
            .len();
    let next = next_revision(account)?;
    head.writer = writer_id()?;
    head.committed_at_ms = marmot_worker_runtime::clock::unix_ms();
    sql.transaction(|| {
        attempts.replace_indexed(&mut store, &entry.key, next, index, records, changed)?;
        updated.attempts = Some(attempts);
        entry.receipt = store.write("receipt", &entry.key, next, &updated, RECORD_LIMIT)?;
        page[slot % WIDTH] = Some(entry);
        store.write_page(&mut head, slot / WIDTH, next, &page)?;
        store.set_head(account, next, &account.floors, &head)
    })?;
    Ok(Some((publication.message_phase, store.trace)))
}

pub(super) enum Mutation<T> {
    /// A protocol or retirement transaction must apply the canonical transition.
    Combined,
    Unchanged(T),
    Receipt(T),
}

#[derive(Clone, Copy)]
pub(super) enum AttemptMutation<'a> {
    Start,
    Receipt { outcome: &'a str, reason: &'a str },
}

pub(super) fn qualify_attempt_index(
    sql: &AccountSql, key: [u8; 32], project: &str, account: &Row, operation: &str,
    present: &str, absent: &str,
) -> Result<Value> {
    let mut store = Store::new(sql, &key, project, account)?;
    let head = store.head(account)?;
    if !head.indexed_attempts { return Err(corrupt()); }
    let (selected, _) = find_operation(&mut store, account, &head, project, &key, operation)?;
    let (slot, page) = selected.ok_or_else(corrupt)?;
    let entry = page[slot % WIDTH].as_ref().ok_or_else(corrupt)?;
    let receipt: Receipt = store.read_receipt(&entry)?;
    receipt.attempts.ok_or_else(corrupt)?.qualify_index(&mut store, &entry.key, present, absent)
}

pub(super) fn qualify_push_index(
    sql: &AccountSql, key: [u8; 32], project: &str, account: &Row, operation: &str,
    present: &str, absent: &str,
) -> Result<Value> {
    let mut store = Store::new(sql, &key, project, account)?;
    let head = store.head(account)?;
    if !head.indexed_outcomes { return Err(corrupt()); }
    let (selected, _) = find_operation(&mut store, account, &head, project, &key, operation)?;
    let (slot, page) = selected.ok_or_else(corrupt)?;
    let entry = page[slot % WIDTH].as_ref().ok_or_else(corrupt)?;
    let receipt: Receipt = store.read_receipt(&entry)?;
    let len = receipt.attempts.ok_or_else(corrupt)?.len();
    receipt.outcomes.ok_or_else(corrupt)?.qualify_index(&mut store, &entry.key, len, present, absent)
}

pub(super) enum AttemptMutationResult {
    PendingSelector(Value),
    Start(bool),
    Receipt(String),
}

/// One bounded receipt transition. The final transaction writes a single receipt,
/// its fixed-width page, and the head. No snapshot is loaded by this function.
pub(super) fn mutate<T>(
    sql: &AccountSql,
    key: [u8; 32],
    project: &str,
    account: &Row,
    operation: &str,
    mutate: impl FnOnce(&mut PreparedPublication) -> Result<Mutation<T>>,
    fault: Option<&str>,
) -> Result<Option<(T, Trace)>> {
    if !format(account)? {
        return Ok(None);
    }
    let mut store = Store::new(sql, &key, project, account)?;
    let mut head = store.head(account)?;
    let (selected, retired) = find_operation(&mut store, account, &head, project, &key, operation)?;
    let (slot, mut page) = selected.ok_or(if retired.is_some() {
        "publication is retired"
    } else {
        "publication is missing"
    })?;
    let entry = page[slot % WIDTH].as_ref().ok_or_else(corrupt)?;
    let mut entry = entry.clone();
    let (previous, prior_receipt, mut publication) = store.journal_row(&entry)?;
    let was_retirable = usize::from(retirable(&publication));
    let was_unresolved = usize::from(!publication.settled());
    let readiness_dependency = matches!(
        publication.operation_kind.as_str(),
        "key_package" | "welcome"
    );
    let result = match mutate(&mut publication)? {
        Mutation::Combined => return Ok(None),
        Mutation::Unchanged(value) => return Ok(Some((value, store.trace))),
        Mutation::Receipt(value) => value,
    };
    if readiness_dependency || (head.active > TARGET && head.retirable > was_retirable) {
        return Ok(None);
    }
    head.retirable = head
        .retirable
        .checked_sub(was_retirable)
        .ok_or_else(corrupt)?
        + usize::from(retirable(&publication));
    head.unresolved = head
        .unresolved
        .checked_sub(was_unresolved)
        .ok_or_else(corrupt)?
        + usize::from(!publication.settled());
    let (material, mut receipt) = split(&publication)?;
    if !unchanged_preparation(&previous, &material, &mut receipt) {
        return Err(corrupt());
    }
    // Compare the reconstruction before committing, including exact transport and trigger bytes.
    if serde_json::to_value(join(&previous, &receipt)?).map_err(|_| corrupt())?
        != serde_json::to_value(&publication).map_err(|_| corrupt())?
    {
        return Err(corrupt());
    }
    let next = next_revision(account)?;
    head.writer = writer_id()?;
    head.committed_at_ms = marmot_worker_runtime::clock::unix_ms();
    entry.set_summary(&publication)?;
    let status = sql.transaction(|| {
        let limit = if fault == Some("capacity_candidate") {
            1
        } else {
            RECORD_LIMIT
        };
        let (receipt, attempt_bytes) = store.write_receipt(
            &entry.key,
            next,
            receipt,
            Some(&prior_receipt),
            head.segmented,
            head.indexed_attempts,
            limit,
        )?;
        if fault == Some("after_receipt") {
            return Err("crash_injected:after_receipt".into());
        }
        entry.receipt = receipt;
        entry.logical_bytes = publication_bytes(&publication, attempt_bytes)?;
        page[slot % WIDTH] = Some(entry.clone());
        store.write_page(&mut head, slot / WIDTH, next, &page)?;
        if fault == Some("before_head") {
            return Err("crash_injected:before_head".into());
        }
        if fault == Some("sqlite_full") {
            return Err("SQLITE_FULL: injected quota failure".into());
        }
        store.set_head(account, next, &account.floors, &head)
    });
    if let Err(error) = &status {
        let kind = if error == "storage capacity exhausted" {
            Some("application_capacity")
        } else if error.contains("SQLITE_FULL") || error.contains("database or disk is full") {
            Some("sqlite_full_provider_error_text")
        } else {
            None
        };
        if let Some(kind) = kind {
            console_warn!(
                "{}",
                json!({"event": "marmot_granular_receipt_failed", "project": project,
                "committedRevision": account.revision, "kind": kind})
            );
        }
    }
    status?;
    Ok(Some((result, store.trace)))
}

fn next_revision(row: &Row) -> Result<u64> {
    let next = row
        .revision
        .checked_add(1)
        .ok_or("account revision exhausted")?;
    // Cloudflare exposes SQL numbers through JavaScript's safe integer range.
    if !(1..(1i64 << 53)).contains(&next) {
        return Err("account revision exhausted".into());
    }
    Ok(next as u64)
}

#[derive(Serialize, Deserialize)]
struct StagePlan {
    source_digest: String,
    source_writer: String,
    head: Head,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    history_validation: Option<history::LegacyProgress>,
}

/// Called only by the authenticated loopback qualification command. A staged
/// generation is invisible until the existing legacy head is replaced by CAS.
pub(super) fn abort_legacy_staging(sql: &AccountSql, original: &Row) -> Result<Value> {
    if format(original)? {
        return Err("cannot abort the active publication authority".into());
    }
    legacy_guard(sql)?;
    if !table_exists(sql)? {
        return Ok(json!({"abortPending":false}));
    }
    sql.transaction(|| {
        let row = load_account_row(sql, false)?.ok_or("account is not initialized")?;
        if format(&row)? || row.revision != original.revision || row.writer != original.writer {
            return Err("revision_conflict".into());
        }
        sql.exec(
            "DELETE FROM marmot_granular WHERE generation=? AND (family,name) IN (
                SELECT family,name FROM marmot_granular WHERE generation=? ORDER BY family,name LIMIT 128)",
            vec![(GENERATION as i64).into(), (GENERATION as i64).into()],
        ).map_err(|error| error.to_string())?;
        let left = has_staging(sql)?;
        Ok(json!({"abortPending": left}))
    })
}

// Planning allowances. database_bytes() remains the authoritative occupancy
// check inside each staging or promotion transaction.
const PROMOTION_ALLOWANCE: u64 = 128 * 1024;
const STAGE_FIXED_ALLOWANCE: u64 = 512 * 1024;
const ESTIMATED_HISTORY_BYTES_PER_FACT: u64 = 8_192;

fn estimated_history_staging(facts: usize) -> u64 {
    (facts as u64).saturating_mul(ESTIMATED_HISTORY_BYTES_PER_FACT)
}

fn staged_publication_bytes(store: &mut Store<'_>, plan: &StagePlan) -> Result<u64> {
    let head = &plan.head;
    let mut total = (head.protocol.sealed_bytes
        + head.readiness.sealed_bytes
        + head.history.sealed_bytes
        + head.directory.sealed_bytes) as u64;
    for (index, point) in head.pages.iter().enumerate() {
        if let Some(point) = point {
            total += point.sealed_bytes as u64;
            for entry in store.page(head, index)?.into_iter().flatten() {
                total += (entry.prepared.sealed_bytes + entry.receipt.sealed_bytes) as u64;
            }
        }
    }
    Ok(total)
}

fn migration_room(
    sql: &AccountSql,
    budget: Option<u64>,
    unresolved: usize,
    remaining: u64,
) -> Result<()> {
    if let Some(budget) = budget {
        let used = sql.database_bytes()?;
        if used.saturating_add(settlement_allowance(unresolved)).saturating_add(remaining) > budget {
            return Err("migration_reserve_deficit".into());
        }
    }
    Ok(())
}

fn settlement_allowance(debt: usize) -> u64 {
    SHARED_PROGRESS_BYTES + debt as u64 * SETTLEMENT_BYTES_PER_DEBT
}

pub(super) fn activation_preflight(
    sql: &AccountSql,
    key: [u8; 32],
    project: &str,
    row: &Row,
    budget: u64,
    verify_small_history: bool,
) -> Result<Value> {
    let sqlite_size = sql.database_bytes()?;
    let mut store = Store::new(sql, &key, project, row)?;
    let (generation, debt, publication_stage, history_stage, staged_sealed, eligible, history_facts, protocol_bytes, history_verified) = if format(row)? {
        let head = store.head(row)?;
        if head.active == ACTIVE && head.retirable == 0 {
            let directory = store.directory(&head)?;
            if !store.has_key_package_slot(&directory)? {
                return Err(KEY_PACKAGE_SLOT_CAPACITY.into());
            }
        }
        let (imported, staged_sealed) = history::staged_progress(&mut store, row, &head)?;
        let history_verified = verify_small_history && head.retired <= 128;
        if history_verified {
            let manifest = store.history(&head)?;
            let (facts, _) = verify_all_history(sql, &row.account_hex, project, &key, &manifest)?;
            if facts != head.retired {
                return Err(corrupt());
            }
        }
        (
            head.generation,
            head.unresolved,
            0,
            estimated_history_staging(head.retired.checked_sub(imported).ok_or_else(corrupt)?),
            staged_sealed,
            head.active,
            head.retired,
            head.protocol.sealed_bytes,
            history_verified,
        )
    } else {
        legacy_guard(sql)?;
        verify_history_hold(sql)?;
        let binding = SealBinding { project_id: project, account_hex: &row.account_hex };
        let (protocol, journal, manifest) = split_sealed(&key, binding, &row.sealed).map_err(|error| error.to_string())?;
        if manifest.revision != row.revision as u64 || manifest.writer != row.writer {
            return Err(corrupt());
        }
        if protocol.len() > PROTOCOL_LIMIT {
            return Err("granular protocol capacity exhausted".into());
        }
        if journal.len() > ACTIVE {
            return Err("publication journal exceeded the migration envelope".into());
        }
        if journal.len() == ACTIVE
            && !journal.iter().any(|row| row.operation_kind == "key_package" || retirable(row))
        {
            return Err(KEY_PACKAGE_SLOT_CAPACITY.into());
        }
        let mut sealed = protocol.len() as u64;
        let mut debt = 0;
        for publication in &journal {
            let (prepared, receipt) = split(publication)?;
            let prepare_size = serde_json::to_vec(&prepared).map_err(|_| corrupt())?.len();
            let receipt_size = serde_json::to_vec(&receipt).map_err(|_| corrupt())?.len();
            if prepare_size > RECORD_LIMIT {
                return Err("prepared publication exceeds the supported granular envelope".into());
            }
            if receipt_size > RECORD_LIMIT {
                return Err("receipt exceeds the supported granular envelope".into());
            }
            if matches!(publication.alert_id.as_str(), KEY_PACKAGE_OPERATION | KEY_PACKAGE_RECOVERY)
                && publication.operation_kind != "key_package"
            {
                return Err("reserved KeyPackage identity occupied by another publication".into());
            }
            receipt.validate_final_inline()?;
            sealed += (prepare_size + receipt_size + 60) as u64;
            debt += usize::from(!publication.settled());
        }
        let retired = usize::try_from(count_operations(sql)?).map_err(|_| corrupt())?;
        let history_verified = verify_small_history && retired <= 128;
        if history_verified {
            verify_all_history(sql, &row.account_hex, project, &key, &manifest)?;
        }
        let (remaining, staged) = if has_staging(sql)? {
            let plan = staged_plan(&mut store, row, next_revision(row)?)?;
            if plan.source_digest != digest(&row.sealed) {
                return Err("revision_conflict".into());
            }
            validate_staging_inventory(sql, &plan.head)?;
            (0, staged_publication_bytes(&mut store, &plan)?)
        } else {
            (sealed.saturating_mul(2).saturating_add(STAGE_FIXED_ALLOWANCE), 0)
        };
        (0, debt, remaining, estimated_history_staging(retired), staged, journal.len(), retired, protocol.len(), history_verified)
    };
    let staging_estimate = publication_stage.saturating_add(history_stage);
    let reserve = settlement_allowance(debt);
    let fits = sqlite_size
        .saturating_add(reserve)
        .saturating_add(staging_estimate)
        .saturating_add(PROMOTION_ALLOWANCE)
        <= budget;
    Ok(json!({
        "generation":generation, "sqliteDatabaseBytes":sqlite_size, "unresolved":debt,
        "estimatedSettlementBytes":reserve, "estimatedRemainingStagingBytes":staging_estimate,
        "estimatedPromotionBytes":PROMOTION_ALLOWANCE, "inactiveStagedSealedBytes":staged_sealed,
        "eligiblePublications":eligible, "historyFacts":history_facts,
        "historyVerification":if history_verified { "authenticated" } else { "bounded_staging_required" },
        "estimatedRemainingPublicationStagingBytes":publication_stage,
        "estimatedRemainingHistoryStagingBytes":history_stage,
        "protocolSealedBytes":protocol_bytes, "protocolLimitBytes":PROTOCOL_LIMIT,
        "approvedBudgetBytes":budget, "withinBudget":fits,
    }))
}

#[cfg(all(mdk_selected_queries, marmot_compatible_reader))]
pub(super) fn raise_admission_budget(
    sql: &AccountSql, key: [u8; 32], project: &str, identity: &Row, expected: u64, approved: u64,
) -> Result<Value> {
    // The total allocation ceiling does not change record or execution limits.
    let supported = match approved {
        INTERMEDIATE_CAPACITY_BYTES => (27_500_000..INTERMEDIATE_CAPACITY_BYTES).contains(&expected),
        EXPANDED_CAPACITY_BYTES => matches!(expected, 27_500_000 | INTERMEDIATE_CAPACITY_BYTES),
        _ => false,
    };
    if !supported {
        return Err("unsupported capacity envelope".into());
    }
    sql.transaction(|| {
        let metadata = sql.exec("SELECT length(sealed) FROM marmot_account WHERE id=? AND revision=? AND writer=?",
            vec![ACCOUNT.into(), identity.revision.into(), identity.writer.as_str().into()])
            .map_err(|error| error.to_string())?.raw().next().transpose()
            .map_err(|error| error.to_string())?.ok_or("revision_conflict")?;
        if sql_i64(&metadata[0])? > (HEAD_LIMIT + 35) as i64 {
            return Err(corrupt());
        }
        let row = load(sql)?.ok_or_else(corrupt)?;
        if !retained_runtime(&row, false) || row.account_hex != identity.account_hex {
            return Err(corrupt());
        }
        let next = next_revision(&row)?;
        let mut store = Store::new(sql, &key, project, &row)?;
        let mut head = store.retained_rehearsal_head(&row)?;
        if head.admission_budget != Some(expected) {
            return Err("revision_conflict".into());
        }
        head.admission_budget = Some(approved);
        head.writer = writer_id()?;
        head.committed_at_ms = marmot_worker_runtime::clock::unix_ms();
        store.set_head(&row, next, &row.floors, &head)?;
        let (used, reserve) = resources(sql, &head)?;
        if used.saturating_add(reserve) > approved {
            return Err(ELECTIVE_CAPACITY.into());
        }
        Ok(json!({"revision":next,"admissionBudgetBytes":approved,
            "sqliteDatabaseBytes":used,"settlementReserveBytes":reserve}))
    })
}

pub(super) fn activation_marker(row: &Row) -> Result<&'static str> {
    match row.sealed.get(..4) {
        Some(b"MWIL") if cfg!(all(mdk_selected_queries, marmot_compatible_reader)) => Ok("MWIL"),
        Some(b"MWDO") => Ok("MWDO"),
        Some(MAGIC) => Ok("MWGP"),
        Some(ADAPTIVE_MAGIC) => Ok("MWG2"),
        Some(SEGMENTED_MAGIC) => Ok("MWG3"),
        Some(INDEXED_MAGIC) => Ok("MWG4"),
        Some(OUTCOMES_MAGIC) => Ok("MWG5"),
        _ => Err(corrupt()),
    }
}

fn staged_plan(store: &mut Store<'_>, row: &Row, next: u64) -> Result<StagePlan> {
    if !table_exists(store.sql)? {
        return Err("staging generation is incomplete".into());
    }
    let (revision, bytes) = store
        .raw("stage", ACCOUNT, HEAD_LIMIT + 542)?
        .ok_or("staging generation is incomplete")?;
    if revision != next {
        return Err("revision_conflict".into());
    }
    let plan: StagePlan = store
        .cipher
        .open(
            Store::scope("stage", ACCOUNT, next),
            &bytes,
            HEAD_LIMIT + 512,
        )
        .map_err(|_| corrupt())?;
    if plan.source_writer != row.writer
        || plan.head.floors_digest != digest(row.floors.as_bytes())
        || plan.head.generation != GENERATION
    {
        return Err("revision_conflict".into());
    }
    Ok(plan)
}

fn validate_legacy_history_step(sql: &AccountSql, key: [u8; 32], project: &str, budget: Option<u64>) -> Result<Value> {
    // The full source snapshot was authenticated when staging wrote its
    // history commitment. A validation step reads only the source fence and
    // that authenticated commitment. Promotion independently reopens the full
    // source and verifies its sealed digest and equivalence before CAS.
    sql.transaction(|| {
        let row = load_account_row(sql, false)?.ok_or("account is not initialized")?;
        if format(&row)? {
            return Err("revision_conflict".into());
        }
        verify_history_hold(sql)?;
        let mut store = Store::new(sql, &key, project, &row)?;
        let next = next_revision(&row)?;
        let mut plan = staged_plan(&mut store, &row, next)?;
        let history = store.history(&plan.head)?;
        if history.revision != row.revision as u64 || history.writer != row.writer {
            return Err(corrupt());
        }
        let progress = plan.history_validation.get_or_insert_with(Default::default);
        progress.advance(sql, &row, project, &key, &history, |fact| history::validate_legacy_encoding(&fact))?;
        let validated = progress.facts;
        let done = progress.done();
        store.write("stage", ACCOUNT, next, &plan, HEAD_LIMIT + 512)?;
        migration_room(sql, budget, plan.head.unresolved,
            PROMOTION_ALLOWANCE + estimated_history_staging(plan.head.retired))?;
        Ok(json!({
            "validatedFacts": validated, "historyReady": done, "protocolBytesRead": 0,
            "trace": store.trace
        }))
    })
}

pub(super) fn migrate(
    sql: &AccountSql,
    key: [u8; 32],
    project: &str,
    action: &str,
    budget: Option<u64>,
) -> Result<Value> {
    if action == "validate_history" {
        return validate_legacy_history_step(sql, key, project, budget);
    }
    let row = load(sql)?.ok_or("account is not initialized")?;
    if format(&row)? {
        let _ = open(sql, key, project, &row)?;
        return Ok(json!({"format": "granular", "revision": row.revision}));
    }
    let session = open_committed(sql, key, project, &row)?;
    let history = session
        .storage()
        .history_manifest()
        .map_err(|error| error.to_string())?
        .ok_or_else(corrupt)?;
    let mut store = Store::new(sql, &key, project, &row)?;
    let next = next_revision(&row)?;
    if matches!(action, "stage" | "partial") {
        create(sql)?;
        if action == "stage" {
            if let Ok(plan) = staged_plan(&mut store, &row, next) {
                if plan.source_digest == digest(&row.sealed) {
                    return Ok(json!({
                        "format":"legacy", "sourceRevision":row.revision,
                        "staged":true, "resumed":true, "trace":store.trace
                    }));
                }
            }
        }
        let placeholder = Pointer {
            revision: 0,
            digest: String::new(),
            sealed_bytes: 0,
        };
        let mut head = Head {
            generation: GENERATION,
            writer: row.writer.clone(),
            protocol: placeholder.clone(),
            retained_images: None,
            live_protocol: None,
            history: placeholder.clone(),
            adaptive: None,
            admission_budget: None,
            segmented: false,
            indexed_attempts: false,
            indexed_outcomes: false,
            outcome_evidence: None,
            readiness: placeholder.clone(),
            directory: placeholder,
            pages: std::array::from_fn(|_| None),
            active: 0,
            retirable: 0,
            settlement_slot: None,
            pressure_slot: None,
            unresolved: 0,
            retired: count_operations(sql)?.try_into().map_err(|_| corrupt())?,
            history_peak: history_peak(sql)?,
            committed_at_ms: 0,
            activation: None,
            floors_digest: digest(row.floors.as_bytes()),
        };
        sql.transaction(|| {
            let current = load(sql)?.ok_or_else(corrupt)?;
            if current.revision != row.revision
                || current.writer != row.writer
                || current.sealed != row.sealed
            {
                return Err("revision_conflict".into());
            }
            sql.exec(
                "DELETE FROM marmot_granular WHERE generation=?",
                vec![(GENERATION as i64).into()],
            )
            .map_err(|error| error.to_string())?;
            let binding = SealBinding {
                project_id: project,
                account_hex: &row.account_hex,
            };
            let (protocol, journal, _) =
                split_sealed(&key, binding, &row.sealed).map_err(|error| error.to_string())?;
            if protocol.len() > PROTOCOL_LIMIT {
                return Err("granular protocol capacity exhausted".into());
            }
            head.protocol = store.write_raw("protocol", ACCOUNT, next, protocol)?;
            if action == "partial" {
                return Ok(());
            }
            head.history = store.write("history", ACCOUNT, next, &history, HISTORY_LIMIT)?;
            head.readiness = store.write_readiness(&session, project, next)?;
            store.write_journal(&mut head, next, marmot_worker_runtime::PublicationChanges::all(journal), None)?;
            let plan = StagePlan {
                source_digest: digest(&row.sealed),
                source_writer: row.writer.clone(),
                head: head.clone(),
                history_validation: None,
            };
            store.write("stage", ACCOUNT, next, &plan, HEAD_LIMIT + 512)?;
            migration_room(sql, budget, head.unresolved,
                PROMOTION_ALLOWANCE + estimated_history_staging(head.retired))?;
            Ok(())
        })?;
        return Ok(
            json!({"format": "legacy", "sourceRevision": row.revision, "staged": action == "stage", "trace": store.trace}),
        );
    }
    if !matches!(action, "promote" | "abort_promotion") {
        return Err("unknown publication migration action".into());
    }
    let mut plan = staged_plan(&mut store, &row, next)?;
    if plan.source_digest != digest(&row.sealed) {
        return Err(corrupt());
    }
    validate_staging_inventory(sql, &plan.head)?;
    let promoted = store.open_snapshot(&row, &plan.head, &key, project)?;
    store.read::<Readiness>("readiness", ACCOUNT, &plan.head.readiness, RECORD_LIMIT)?;
    let protocol = store.bytes("protocol", ACCOUNT, &plan.head.protocol, PROTOCOL_LIMIT)?;
    let original = verify_split_protocol(
        &key,
        SealBinding {
            project_id: project,
            account_hex: &row.account_hex,
        },
        &row.sealed,
        &protocol,
    )
    .map_err(|_| corrupt())?;
    let copied = promoted
        .storage()
        .publications()
        .map_err(|error| error.to_string())?;
    if serde_json::to_vec(&original).map_err(|_| corrupt())?
        != serde_json::to_vec(&copied).map_err(|_| corrupt())?
    {
        return Err(corrupt());
    }
    let (retired, peak) = if plan.head.retired <= 128 {
        verify_all_history(sql, &row.account_hex, project, &key, &history)?
    } else {
        let progress = plan
            .history_validation
            .as_ref()
            .filter(|progress| progress.done())
            .ok_or("bounded legacy history validation is incomplete")?;
        if count_operations(sql)? != progress.facts as i64 {
            return Err(corrupt());
        }
        (progress.facts, progress.peak)
    };
    if retired != plan.head.retired || peak != plan.head.history_peak {
        return Err(corrupt());
    }
    plan.head.writer = writer_id()?;
    plan.head.committed_at_ms = marmot_worker_runtime::clock::unix_ms();
    sql.transaction(|| {
        plan.head.activation = Some(store.write("activation", ACCOUNT, next, &next, 64)?);
        store.set_head(&row, next, &row.floors, &plan.head)?;
        if action == "abort_promotion" {
            return Err("crash_injected:promotion".into());
        }
        sql.exec(
            "DELETE FROM marmot_granular WHERE generation=? AND family='stage'",
            vec![(GENERATION as i64).into()],
        )
        .map_err(|error| error.to_string())?;
        migration_room(sql, budget, plan.head.unresolved,
            PROMOTION_ALLOWANCE + estimated_history_staging(plan.head.retired))?;
        Ok(())
    })?;
    Ok(json!({"format": "granular", "revision": next, "trace": store.trace}))
}

fn validate_staging_inventory(sql: &AccountSql, head: &Head) -> Result<()> {
    let mut expected = BTreeMap::from([
        ("directory".to_owned(), 1),
        ("history".to_owned(), 1),
        ("protocol".to_owned(), 1),
        ("readiness".to_owned(), 1),
        ("stage".to_owned(), 1),
    ]);
    if head.active != 0 {
        expected.insert("prepared".into(), head.active as i64);
        expected.insert("receipt".into(), head.active as i64);
        expected.insert("page".into(), head.pages.iter().flatten().count() as i64);
    }
    let cursor = sql.exec("SELECT family,COUNT(*) FROM marmot_granular WHERE generation=? GROUP BY family LIMIT 9",
        vec![(GENERATION as i64).into()]).map_err(|error| error.to_string())?;
    for row in cursor.raw() {
        let row = row.map_err(|error| error.to_string())?;
        if expected.remove(&sql_string(&row[0])?) != Some(sql_i64(&row[1])?) {
            return Err(corrupt());
        }
    }
    if !expected.is_empty() {
        return Err(corrupt());
    }
    Ok(())
}

fn verify_all_history(
    sql: &AccountSql,
    account: &str,
    project: &str,
    key: &[u8; 32],
    manifest: &HistoryManifest,
) -> Result<(usize, usize)> {
    let mut expected = 0;
    let mut peak = 0;
    for bucket_id in 0..=u8::MAX {
        let bucket = history_bucket(sql, manifest, bucket_id)?;
        peak = peak.max(bucket.len());
        expected += bucket.len();
        for (id, hash) in bucket {
            let raw = read_operation(sql, &id)?.ok_or_else(corrupt)?;
            let stone: OperationTombstone = serde_json::from_str(&raw).map_err(|_| corrupt())?;
            if stone.alert_id != id || bucket_for(&id) != bucket_id || history_digest(&raw) != hash
            {
                return Err(corrupt());
            }
            verify_tombstone(&stone, key, project, account, manifest).map_err(|_| corrupt())?;
            history::validate_legacy_encoding(&stone)?;
        }
    }
    if count_operations(sql)? != expected as i64 {
        return Err(corrupt());
    }
    Ok((expected, peak))
}

pub(super) fn active(sql: &AccountSql) -> Result<bool> {
    let row = sql
        .exec(
            "SELECT substr(sealed,1,4) FROM marmot_account WHERE id=?",
            vec![ACCOUNT.into()],
        )
        .map_err(|error| error.to_string())?
        .raw()
        .next()
        .transpose()
        .map_err(|error| error.to_string())?;
    let Some(row) = row else {
        return Ok(false);
    };
    match sql_blob(&row[0])?.as_slice() {
        MAGIC | ADAPTIVE_MAGIC | SEGMENTED_MAGIC | INDEXED_MAGIC | OUTCOMES_MAGIC => Ok(true),
        b"MWDO" => Ok(false),
        _ => Err(corrupt()),
    }
}

pub(super) fn qualify_corruption(
    sql: &AccountSql,
    key: [u8; 32],
    project_id: &str,
    operation: &str,
) -> Result<Value> {
    let row = load(sql)?.ok_or("account is not initialized")?;
    let mut store = Store::new(sql, &key, project_id, &row)?;
    let head = store.head(&row)?;
    let (selected, _) = find_operation(&mut store, &row, &head, project_id, &key, operation)?;
    let (slot, page) = selected.ok_or_else(corrupt)?;
    let entry = page[slot % WIDTH].as_ref().ok_or_else(corrupt)?;
    let mut results = Map::new();
    let (mut material, receipt, publication) = store.journal_row(entry)?;
    results.insert(
        "schemaRoundTrip".into(),
        json!(
            serde_json::to_value(join(&material, &receipt)?).map_err(|_| corrupt())?
                == serde_json::to_value(&publication).map_err(|_| corrupt())?
        ),
    );
    material.insert("unknown_prepared_field".into(), json!(true));
    results.insert(
        "unknownPreparationField".into(),
        json!(join(&material, &receipt).err().as_deref() == Some(INTEGRITY)),
    );
    let orphan = "phase2a-absent";
    let absent =
        |store: &mut Store<'_>| find_operation(store, &row, &head, project_id, &key, orphan);
    results.insert(
        "authenticatedAbsence".into(),
        json!(matches!(absent(&mut store), Ok((None, None)))),
    );
    for test in [
        "missing",
        "wrong_revision",
        "substitution",
        "oversized",
        "orphan",
    ] {
        let mut rejected = false;
        let result: Result<()> = sql.transaction(|| {
            let query = match test {
                "missing" => "DELETE FROM marmot_granular WHERE generation=1 AND family='receipt' AND name=?",
                "wrong_revision" => "UPDATE marmot_granular SET revision=revision-1 WHERE generation=1 AND family='receipt' AND name=?",
                "substitution" => "UPDATE marmot_granular AS r SET sealed=(SELECT sealed FROM marmot_granular WHERE generation=1 AND family='prepared' AND name=r.name) WHERE generation=1 AND family='receipt' AND name=?",
                "oversized" => "UPDATE marmot_granular SET sealed=zeroblob(524319) WHERE generation=1 AND family='receipt' AND name=?",
                _ => "INSERT INTO marmot_granular VALUES (1,'receipt',?,1,x'01')",
            };
            let orphan_key = store.cipher.operation_key(orphan).map_err(|_| corrupt())?;
            sql.exec(query, vec![(if test == "orphan" { &orphan_key } else { &entry.key }).as_str().into()])
                .map_err(|error| error.to_string())?;
            rejected = if test == "orphan" {
                absent(&mut store).err().as_deref() == Some(INTEGRITY)
            } else {
                project(sql, key, project_id, &row, operation, false).err().as_deref() == Some(INTEGRITY)
            };
            Err("rollback integrity qualification".into())
        });
        if result.err().as_deref() != Some("rollback integrity qualification") {
            return Err("qualification failed before reading record".into());
        }
        results.insert(test.into(), json!(rejected));
    }
    results.insert(
        "absenceAfterRollback".into(),
        json!(matches!(absent(&mut store), Ok((None, None)))),
    );
    let mut scoped_integrity = false;
    let rollback: Result<()> = sql.transaction(|| {
        sql.exec(
            "UPDATE marmot_granular SET sealed=zeroblob(length(sealed)) WHERE generation=? AND family='protocol' AND name=?",
            vec![(GENERATION as i64).into(), ACCOUNT.into()],
        ).map_err(|error| error.to_string())?;
        let command: Command = serde_json::from_value(json!({"op":"readiness"})).map_err(|_| corrupt())?;
        let projected = readiness(sql, key, project_id, &row, &command, false)?.ok_or_else(corrupt)?;
        scoped_integrity = projected["storageIntegrity"] == "authenticated_projection"
            && store.bytes("protocol", ACCOUNT, &head.protocol, PROTOCOL_LIMIT).err().as_deref() == Some(INTEGRITY);
        Err("rollback protocol integrity qualification".into())
    });
    if rollback.err().as_deref() != Some("rollback protocol integrity qualification") {
        return Err(corrupt());
    }
    results.insert("protocolCiphertextOutsideReadinessScope".into(), json!(scoped_integrity));
    let mut no_hold = false;
    let rollback: Result<()> = sql.transaction(|| {
        let unavailable = if head.adaptive.is_some() {
            "ALTER TABLE marmot_granular RENAME TO fixture_unavailable_history"
        } else {
            "ALTER TABLE marmot_operation RENAME TO fixture_unavailable_history"
        };
        sql.exec(unavailable, None).map_err(|error| error.to_string())?;
        let failure = retired_fact(&mut store, &row, &head, project_id, &key, operation);
        no_hold = failure.is_err() && verify_history_hold(sql).is_ok();
        Err("rollback history storage fault qualification".into())
    });
    if rollback.err().as_deref() != Some("rollback history storage fault qualification") {
        return Err(corrupt());
    }
    results.insert("historyStorageErrorDidNotLatchHold".into(), json!(no_hold));
    let incompatible = Session::open(&key, project_id, &row.account_hex, &row.sealed).is_err();
    results.insert("legacyReaderRejected".into(), json!(incompatible));
    for (name, revision, writer) in [
        (
            "staleRevisionRejected",
            row.revision - 1,
            row.writer.clone(),
        ),
        ("staleWriterRejected", row.revision, writer_id()?),
    ] {
        let expected = Row {
            revision,
            writer,
            account_hex: row.account_hex.clone(),
            floors: row.floors.clone(),
            sealed: row.sealed.clone(),
        };
        let stale = sql
            .transaction(|| store.set_head(&expected, row.revision as u64 + 1, &row.floors, &head));
        results.insert(
            name.into(),
            json!(stale.err().as_deref() == Some("revision_conflict")),
        );
    }
    Ok(Value::Object(results))
}

/// Answer readiness from the committed protocol projection and the exact
/// receipt counters in the current head. SQL checks the expected protocol
/// revision and length without fetching the protocol BLOB.
pub(super) fn readiness(
    sql: &AccountSql,
    key: [u8; 32],
    project_id: &str,
    row: &Row,
    command: &Command,
    allow_loopback: bool,
) -> Result<Option<Value>> {
    let retained = retained_runtime(row, allow_loopback);
    if !retained && !format(row)? {
        return Ok(None);
    }
    let mut store = Store::new(sql, &key, project_id, row)?;
    let head = if retained { store.retained_rehearsal_head(row)? } else { store.head(row)? };
    let family = if retained { "retained_metadata" } else { "protocol" };
    let protocol = sql.exec("SELECT revision,length(sealed) FROM marmot_granular WHERE generation=? AND family=? AND name=?",
        vec![(GENERATION as i64).into(), family.into(), ACCOUNT.into()]).map_err(|error| error.to_string())?
        .raw().next().transpose().map_err(|error| error.to_string())?.ok_or_else(corrupt)?;
    if sql_i64(&protocol[0])? != head.protocol.revision as i64
        || sql_i64(&protocol[1])? != head.protocol.sealed_bytes as i64
    {
        return Err(corrupt());
    }
    let Readiness {
        mut body,
        profile,
        mut capacity,
    } = store.read("readiness", ACCOUNT, &head.readiness, RECORD_LIMIT)?;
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
    if body["keyPackagePublished"] == true {
        let expiry = body.get("recoveryKeyPackageExpiresAt");
        let old_recovery_projection = if expiry.is_none() {
            let directory = store.directory(&head)?;
            let recovery = store.cipher.operation_key(KEY_PACKAGE_RECOVERY).map_err(|_| corrupt())?;
            directory.slots.contains_key(&recovery)
        } else {
            false
        };
        let deadline = match expiry {
            None | Some(Value::Null) => Ok(None),
            Some(value) => value.as_u64().map(Some).ok_or(()),
        };
        body["keyPackagePublished"] = json!(crate::readiness::key_package_projection_available(
            deadline, old_recovery_projection, marmot_worker_runtime::clock::unix_secs(),
        ));
    }
    body["configuredConversationMode"] = json!(command.conversation.mode);
    body["migrationRequired"] = json!(profile
        .as_ref()
        .is_some_and(|current| current != &command.conversation));
    capacity.insert(
        "activeJournal".into(),
        json!(CapacityReading::new(head.active, ACTIVE)),
    );
    capacity.insert(
        "unresolvedJournal".into(),
        json!(CapacityReading::new(head.unresolved, ACTIVE)),
    );
    if retained && head.admission_budget == Some(EXPANDED_CAPACITY_BYTES) {
        capacity.insert("electivePublicationDebtLimit".into(), json!(EXPANDED_ELECTIVE_DEBT_LIMIT));
    }
    capacity.insert(
        "targetJournal".into(),
        json!(CapacityReading::new(head.active, TARGET)),
    );
    capacity.insert(
        "granularProtocolSealedBytes".into(),
        json!(CapacityReading::new(
            head.protocol.sealed_bytes,
            PROTOCOL_LIMIT
        )),
    );
    capacity.insert(
        "granularAuthorityBytes".into(),
        json!(CapacityReading::new(row.sealed.len(), HEAD_LIMIT + 34)),
    );
    capacity.insert(
        "granularDirectoryBytes".into(),
        json!(CapacityReading::new(
            head.directory.sealed_bytes,
            DIRECTORY_LIMIT + 30
        )),
    );
    capacity.insert("sqliteDatabaseBytes".into(), json!(sql.database_bytes()?));
    if retained {
        let (source, retired) = scoped::source_archive(&mut store, &head)?;
        capacity.insert("archivedMwg5SourceSealedBytes".into(), json!(if retired { 0 } else { source.sealed_bytes }));
        capacity.insert("mwg5SourceRetired".into(), json!(retired));
        capacity.insert("retentionPolicy".into(), json!({
            "compactSettledChat": sql.compact_settled_chat_projects.iter().any(|id| id == project_id),
            "retireMwg5Source": sql.retire_mwg5_source_projects.iter().any(|id| id == project_id),
            "pressureRetirableJournalEntries": head.retirable,
        }));
    }
    capacity.insert("retiredOperations".into(), json!(head.retired));
    if let Some(tree) = &head.adaptive {
        capacity.remove("historyRecordsPerBucket");
        capacity.insert("authenticatedHistory".into(), tree.stats());
        let (used, reserve) = resources(sql, &head)?;
        capacity.insert("settlementReserveBytes".into(), json!(reserve));
        if let Some(budget) = head.admission_budget {
            let committed = used.saturating_add(reserve);
            capacity.insert("granularAdmissionBytes".into(), json!({"used": committed, "limit": budget}));
            capacity.insert("remainingElectiveBytes".into(), json!(budget.saturating_sub(committed)));
            capacity.insert("settlementReserveDeficitBytes".into(), json!(committed.saturating_sub(budget)));
        }
    } else {
        capacity.insert(
            "historyRecordsPerBucket".into(),
            json!(CapacityReading::new(head.history_peak, MAX_HISTORY_BUCKET)),
        );
    }
    if let Some(schema) = head.outcome_evidence {
        capacity.insert("outcomeEvidenceSchema".into(), json!(schema));
    }
    capacity.insert("activeGeneration".into(), json!(head.generation));
    capacity.insert("committedRevision".into(), json!(row.revision));
    capacity.insert(
        "sampledAtMs".into(),
        json!(marmot_worker_runtime::clock::unix_ms()),
    );
    capacity.insert(
        "lastAuthoritativeWriteAtMs".into(),
        json!(head.committed_at_ms),
    );
    let mut unresolved = 0;
    let mut unresolved_bytes = 0;
    let mut oldest = None;
    let mut welcome_records = 0;
    let mut welcome_operations = 0;
    let mut welcome_bytes = 0;
    let mut prepared_sealed_bytes = 0;
    let mut receipt_sealed_bytes = 0;
    let mut publication_logical_bytes = 0;
    let mut prepared_peak = 0;
    let mut receipt_peak = 0;
    for index in 0..PAGES {
        for entry in store.page(&head, index)?.into_iter().flatten() {
            prepared_sealed_bytes += entry.prepared.sealed_bytes;
            receipt_sealed_bytes += entry.receipt.sealed_bytes;
            publication_logical_bytes += entry.logical_bytes;
            prepared_peak = prepared_peak.max(entry.prepared.sealed_bytes);
            receipt_peak = receipt_peak.max(entry.receipt.sealed_bytes);
            if let Some(started) = entry.unresolved_since {
                unresolved += 1;
                unresolved_bytes += entry.logical_bytes;
                if started != 0 {
                    oldest = oldest.max(Some(
                        marmot_worker_runtime::clock::unix_ms().saturating_sub(started),
                    ));
                }
            }
            if entry.welcome_records > 0 {
                welcome_operations += 1;
                welcome_records += entry.welcome_records;
                welcome_bytes += entry.logical_bytes;
            }
        }
    }
    if head.unresolved != unresolved {
        return Err(corrupt());
    }
    capacity.insert(
        "granularJournalSealedBytes".into(),
        json!(prepared_sealed_bytes + receipt_sealed_bytes),
    );
    capacity.insert("granularPublicationLogicalBytes".into(), json!(publication_logical_bytes));
    capacity.insert(
        "granularPreparedSealedBytes".into(),
        json!(prepared_sealed_bytes),
    );
    capacity.insert(
        "granularReceiptsSealedBytes".into(),
        json!(receipt_sealed_bytes),
    );
    capacity.insert(
        "granularPreparedRecordBytes".into(),
        json!(CapacityReading::new(prepared_peak, RECORD_LIMIT + 30)),
    );
    capacity.insert(
        "granularReceiptRecordBytes".into(),
        json!(CapacityReading::new(receipt_peak, RECORD_LIMIT + 30)),
    );
    capacity.insert("publicationDebt".into(), json!({
        "unresolvedBytes": unresolved_bytes, "oldestUnresolvedAgeMs": oldest,
        "welcomeRecords": welcome_records, "welcomeOperations": welcome_operations, "welcomeOperationBytes": welcome_bytes,
    }));
    let mut warnings = capacity.iter()
        .filter_map(|(name, value)| {
            let used = value["used"].as_u64()?;
            let limit = value["limit"].as_u64()?;
            (used.saturating_mul(5) >= limit.saturating_mul(4)).then_some(name.as_str())
        }).collect::<Vec<_>>();
    if capacity.get("settlementReserveDeficitBytes").and_then(Value::as_u64).is_some_and(|bytes| bytes > 0) {
        warnings.push("settlementReserveDeficitBytes");
    }
    if oldest.is_some_and(|age| age >= MAX_PUSH_AGE_MS) {
        warnings.push("oldestUnresolvedAgeMs");
    }
    let warnings = json!(warnings);
    capacity.insert("warnings".into(), warnings);
    body["storageFormat"] = json!(if retained {
        "granular_live_v5_inactive"
    } else if head.indexed_outcomes {
        "granular_publications_v5_outcomes"
    } else if head.indexed_attempts {
        "granular_publications_v4_indexed_attempts"
    } else if head.segmented {
        "granular_publications_v3_attempts"
    } else if head.adaptive.is_some() {
        "granular_publications_v2_history"
    } else {
        "granular_publications_v1"
    });
    if retained {
        let (magic, _) = retained_envelope(&row.sealed).ok_or_else(corrupt)?;
        body["storageFormatVersion"] = json!(magic[4]);
    }
    body["storageIntegrity"] = json!("authenticated_projection");
    body["storageIntegrityScope"] =
        json!("head, readiness, publication pages and protocol row metadata");
    body["storageCapacity"] = Value::Object(capacity);
    Ok(Some(body))
}
