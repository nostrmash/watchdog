//! Bounded traversal of one authenticated group view across request retries.
use super::{Fallible as Result, Ledger, Store};
use marmot_worker_runtime::{MessageQuery, OrderedMessage, RecordCipher, RecordScope};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

#[cfg(mdk_selected_queries)]
use cgka_traits::{
    MessageId,
    convergence_pass::{ConvergencePassMember, ConvergencePassMemberRole, ConvergenceSeedInput},
    message::{MessageRecord, MessageState},
    storage::StorageResult,
};

const MAX_CERTIFICATES: usize = 8;
const TOKEN_BYTES: usize = 12 * 1024;
const MAX_ROWS: usize = 64;
const MAX_MATCHED_BYTES: usize = 512 * 1024 + 30;
fn token_scope(generation: u64) -> RecordScope<'static> {
    RecordScope {
        generation,
        revision: 0,
        identity: "account",
        family: "retained_selector_progress_v1",
    }
}

fn invalid_checkpoint() -> String {
    "invalid selector checkpoint".into()
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SelectorProgress {
    scans: BTreeMap<String, Scan>,
    #[cfg(mdk_selected_queries)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ring: Option<RingScan>,
    #[cfg(mdk_selected_queries)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    welcome: Option<WelcomeValidation>,
    #[cfg(mdk_selected_queries)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    convergence_seed: Option<ConvergenceSeed>,
    #[serde(skip)]
    next: Option<ProgressReport>,
    #[serde(skip)]
    recheck_changed_source: bool,
}

#[cfg(mdk_selected_queries)]
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RingScan {
    query: [u8; 32],
    source: [u8; 32],
    through: u64,
    count: usize,
    oldest: Option<u64>,
}

#[cfg(mdk_selected_queries)]
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct WelcomeValidation {
    transition: [u8; 32],
    source: [u8; 32],
    through: u64,
    validated: usize,
}

#[cfg(mdk_selected_queries)]
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ConvergenceSeed {
    query: [u8; 32],
    source: [u8; 32],
    through: u64,
    rows: Vec<SeedMember>,
}

// Native content IDs normally equal the projected wire digest. Keep a
// separate digest for older or differently identified admitted input.
#[cfg(mdk_selected_queries)]
#[derive(Deserialize, Serialize)]
struct SeedMember(
    u64, String, ConvergencePassMemberRole, u64, MessageState, bool,
    #[serde(default, skip_serializing_if = "Option::is_none")] Option<String>,
);

#[cfg(mdk_selected_queries)]
impl SeedMember {
    fn new(ordinal: u64, input: ConvergenceSeedInput) -> Self {
        let member = input.member;
        let id = member.message_id.as_slice();
        Self(ordinal, hex::encode(id), member.role, member.source_epoch, input.state,
            input.own_application, (id != member.payload_digest).then(|| hex::encode(member.payload_digest)))
    }

    fn open(&self) -> Result<(u64, ConvergenceSeedInput)> {
        let decode = |hex: &str| hex::decode(hex).map_err(|_| invalid_checkpoint());
        let id = decode(&self.1)?;
        let digest = match &self.6 {
            Some(digest) => decode(digest)?.try_into().map_err(|_| invalid_checkpoint())?,
            None => id.as_slice().try_into().map_err(|_| invalid_checkpoint())?,
        };
        Ok((self.0, ConvergenceSeedInput {
            member: ConvergencePassMember {message_id: MessageId::new(id), payload_digest: digest,
                role: self.2, source_epoch: self.3},
            state: self.4, own_application: self.5,
        }))
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Scan {
    source: [u8; 32],
    through: u64,
    matches: Vec<u64>,
    matched_bytes: usize,
    complete: bool,
}

struct ProgressReport {
    through: u64,
    count: usize,
    nodes: usize,
    complete: bool,
}

impl Scan {
    fn materialize(
        &self,
        db: &mut Store<'_>,
        ledger: &Ledger,
        query: &MessageQuery,
    ) -> Result<Vec<OrderedMessage>> {
        self.matches
            .iter()
            .map(|&ordinal| {
                let row = ledger
                    .point(db, &query.group, ordinal)?
                    .ok_or_else(invalid_checkpoint)?;
                if !query.matches(&row) {
                    return Err(invalid_checkpoint());
                }
                Ok((ordinal, row))
            })
            .collect()
    }
}

impl SelectorProgress {
    #[cfg(mdk_selected_queries)]
    pub(super) fn validate_welcome(
        &mut self, db: &mut Store<'_>, ledger: &Ledger, draft: &cgka_traits::storage::StagedWelcomeTransition,
        verify: impl FnOnce(&mut Store<'_>, &[OrderedMessage]) -> Result<()>,
    ) -> Result<bool> {
        if self.next.is_some() || ledger.projection_pending() {
            return Err("staged Welcome transition awaits the existing selector or cutover".into());
        }
        let query = super::ledger::welcome_query(draft);
        let transition = Sha256::digest(serde_json::to_vec(draft).map_err(super::display)?).into();
        let mut scan = self.welcome.take().filter(|scan| scan.transition == transition);
        let mut proof_nodes = 0;
        if let Some(previous) = &scan {
            if previous.through > ledger.last() {
                scan = None;
            } else {
                let (source, nodes) = ledger.prefix_commitment(db, &draft.group, previous.through)?;
                proof_nodes = nodes;
                if source != previous.source {
                    scan = None;
                }
            }
        }
        let mut scan = scan.unwrap_or(WelcomeValidation {
            transition, source: [0; 32], through: 0, validated: 0,
        });
        if scan.through == ledger.last() {
            let matched = scan.validated != 0;
            self.welcome = Some(scan);
            return Ok(matched);
        }
        let page = ledger.typed_page(db, &query, scan.through, None, false)?;
        verify(db, &page.selection.records)?;
        for (_, mut row) in page.selection.records {
            if draft.apply(&mut row).map_err(super::display)? {
                if serde_json::to_vec(&row).map_err(super::display)?.len() > super::LIMIT {
                    return Err("promoted Welcome exceeds its record envelope".into());
                }
                scan.validated = scan.validated.checked_add(1).ok_or_else(invalid_checkpoint)?;
            }
        }
        if !page.selection.more && scan.through == 0 && scan.validated == 0 {
            return Ok(false);
        }
        scan.through = page.through;
        let (source, nodes) = ledger.prefix_commitment(db, &draft.group, scan.through)?;
        scan.source = source;
        let report = ProgressReport {
            through: scan.through, count: scan.validated, nodes: proof_nodes + page.nodes + nodes,
            complete: !page.selection.more,
        };
        let matched = scan.validated != 0;
        self.welcome = Some(scan);
        if report.complete {
            return Ok(matched);
        }
        self.next = Some(report);
        Err("staged Welcome validation awaits another request".into())
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn removed_ring_eviction(
        &mut self, db: &mut Store<'_>, ledger: &Ledger, group: &cgka_traits::GroupId,
        minimum: usize, excluded: &BTreeSet<u64>,
    ) -> Result<Option<OrderedMessage>> {
        use cgka_traits::{EpochId, message::MessageState, storage::removed_ring_candidate};
        if self.next.is_some() {
            return Err("removed-copy ring awaits another request".into());
        }
        if let Some(result) = ledger.removed_ring_eviction(db, group, minimum, excluded)? {
            return Ok(result);
        }

        // A pre-summary ledger uses the existing authenticated traversal.
        // Keep only the tally and first ordinal, never a complete result list.
        let query = MessageQuery {group: group.clone(), states: vec![MessageState::Retryable],
            after_epoch: EpochId(0), through_epoch: None, content: None};
        let identity: [u8; 32] = Sha256::digest(format!("{query:?}/{minimum}/{excluded:?}").as_bytes()).into();
        let mut proof_nodes = 0;
        let mut scan = self.ring.take().filter(|scan| scan.query == identity);
        if let Some(previous) = &scan {
            let source = if previous.through <= ledger.last() {
                let (source, nodes) = ledger.prefix_commitment(db, group, previous.through)?;
                proof_nodes = nodes;
                Some(source)
            } else { None };
            if source != Some(previous.source) {
                if !self.recheck_changed_source {
                    return Err("removed-copy ring source changed; restart on the current group view".into());
                }
                scan = None;
            } else if previous.oldest.is_some() && previous.count >= minimum {
                let ordinal = previous.oldest.ok_or_else(invalid_checkpoint)?;
                let row = ledger.point(db, group, ordinal)?
                    .filter(removed_ring_candidate).ok_or_else(invalid_checkpoint)?;
                return Ok(Some((ordinal, row)));
            } else if previous.through == ledger.last() {
                return Ok(None);
            }
        }
        let mut scan = scan.unwrap_or(RingScan {query: identity, source: [0; 32], through: 0, count: 0, oldest: None});
        let page = ledger.typed_page(db, &query, scan.through, None, false)?;
        for (ordinal, row) in page.selection.records {
            if !excluded.contains(&ordinal) && removed_ring_candidate(&row) {
                scan.count += 1;
                scan.oldest.get_or_insert(ordinal);
                if scan.count >= minimum {
                    scan.through = ordinal;
                    break;
                }
            }
        }
        let at_capacity = scan.oldest.is_some() && scan.count >= minimum;
        if !at_capacity {
            scan.through = page.through;
            if !page.selection.more { return Ok(None); }
        }
        let (source, nodes) = ledger.prefix_commitment(db, group, scan.through)?;
        scan.source = source;
        self.next = Some(ProgressReport {through: scan.through, count: scan.count,
            nodes: proof_nodes + page.nodes + nodes, complete: at_capacity});
        self.ring = Some(scan);
        Err("removed-copy ring awaits another request".into())
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn convergence_seed(
        &mut self, db: &mut Store<'_>, ledger: &Ledger, query: &MessageQuery,
        excluded: &BTreeSet<u64>,
        classify: fn(&MessageRecord) -> StorageResult<Option<ConvergenceSeedInput>>,
        verify: impl FnOnce(&mut Store<'_>, &[OrderedMessage]) -> Result<()>,
    ) -> Result<Vec<(u64, ConvergenceSeedInput)>> {
        if self.next.is_some() {
            return Err("convergence seed awaits another request".into());
        }
        let identity = Sha256::digest(format!("{query:?}/{excluded:?}").as_bytes()).into();
        let mut scan = self.convergence_seed.take().filter(|scan| scan.query == identity);
        let mut nodes = 0;
        if let Some(previous) = &scan {
            if previous.through > ledger.last() {
                scan = None;
            } else {
                let (source, proof_nodes) = ledger.prefix_commitment(db, &query.group, previous.through)?;
                nodes = proof_nodes;
                if source != previous.source {
                    scan = None;
                } else if previous.through == ledger.last() {
                    let result = previous.rows.iter().map(SeedMember::open).collect();
                    self.convergence_seed = scan;
                    return result;
                }
            }
        }
        let mut scan = scan.unwrap_or(ConvergenceSeed {
            query: identity, source: [0; 32], through: 0, rows: Vec::new(),
        });
        let page = ledger.typed_page(db, query, scan.through, Some(excluded), false)?;
        verify(db, &page.selection.records)?;
        for (ordinal, row) in page.selection.records {
            if !excluded.contains(&ordinal) {
                if let Some(input) = classify(&row).map_err(super::display)? {
                    scan.rows.push(SeedMember::new(ordinal, input));
                }
            }
        }
        let complete = !page.selection.more;
        if complete && scan.through == 0 {
            return scan.rows.iter().map(SeedMember::open).collect();
        }
        scan.through = page.through;
        let (source, proof_nodes) = ledger.prefix_commitment(db, &query.group, scan.through)?;
        scan.source = source;
        if complete {
            let result = scan.rows.iter().map(SeedMember::open).collect();
            self.convergence_seed = Some(scan);
            return result;
        }
        self.next = Some(ProgressReport {
            through: scan.through, count: scan.rows.len(), nodes: nodes + page.nodes + proof_nodes,
            complete: false,
        });
        self.convergence_seed = Some(scan);
        Err("convergence seed awaits another request".into())
    }

    pub(super) fn open(cipher: &RecordCipher, generation: u64, token: &str) -> Result<Self> {
        if token.len() > (TOKEN_BYTES + 30) * 2 {
            return Err("selector continuation exceeds its envelope".into());
        }
        let bytes = hex::decode(token).map_err(|_| "invalid selector continuation")?;
        let progress: Self = cipher
            .open(token_scope(generation), &bytes, TOKEN_BYTES)
            .map_err(|_| "invalid selector continuation")?;
        if progress.scans.len() > MAX_CERTIFICATES {
            return Err(invalid_checkpoint());
        }
        Ok(progress)
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn recheck_changed_source(&mut self) {
        self.recheck_changed_source = true;
    }

    pub(super) fn pending(&self, cipher: &RecordCipher, generation: u64) -> Result<Option<Value>> {
        let Some(report) = &self.next else {
            return Ok(None);
        };
        let sealed = cipher
            .seal(token_scope(generation), self, TOKEN_BYTES)
            .map_err(|_| invalid_checkpoint())?;
        #[cfg(mdk_selected_queries)]
        let staged_welcome = self.welcome.is_some();
        #[cfg(not(mdk_selected_queries))]
        let staged_welcome = false;
        Ok(Some(json!({
            "selectorPending": true,
            "selectorContinuation": hex::encode(sealed),
            "examinedThrough": report.through,
            "matchedRows": report.count,
            "selectorNodes": report.nodes,
            "proofComplete": report.complete,
            "stagedWelcome": staged_welcome,
            "convergenceSeed": self.projection_in_progress(),
        })))
    }

    fn projection_in_progress(&self) -> bool {
        #[cfg(mdk_selected_queries)]
        { self.convergence_seed.is_some() }
        #[cfg(not(mdk_selected_queries))]
        { false }
    }

    pub(super) fn select(
        &mut self,
        db: &mut Store<'_>,
        ledger: &Ledger,
        query: &MessageQuery,
        excluded: &BTreeSet<u64>,
        exists: bool,
    ) -> Result<Vec<OrderedMessage>> {
        if self.next.is_some() {
            return Err("complete selector awaits another request".into());
        }
        // Debug encoding is internal to this token version. The query contains
        // the group, exact stored-epoch interval, states and wire predicate.
        // Preserve the previous continuation key when there is no overlay.
        let exclusions = (exists || !excluded.is_empty()).then_some(excluded);
        let suffix = if exists { "" } else if excluded.is_empty() { "" } else { "/overlay" };
        let key = hex::encode(Sha256::digest(format!("{query:?}/{exclusions:?}{suffix}").as_bytes()));
        let previous = self.scans.get(&key);
        let mut proof_nodes = 0;
        if let Some(previous) = previous {
            let source_matches = if previous.through > ledger.last() {
                false
            } else {
                let (source, nodes) = ledger.prefix_commitment(db, &query.group, previous.through)?;
                proof_nodes = nodes;
                previous.source == source
            };
            if !source_matches {
                if !self.recheck_changed_source {
                    return Err("selector source changed; restart on the current group view".into());
                }
                self.scans.remove(&key);
            } else if previous.complete
                && (previous.through == ledger.last()
                    || exists && !previous.matches.is_empty())
            {
                return previous.materialize(db, ledger, query);
            }
        }
        let previous = self.scans.get(&key);
        let after = previous.map_or(0, |previous| previous.through);
        let ready_prefix = previous.is_some_and(|previous| previous.complete);
        let page = ledger.typed_page(db, query, after, exclusions, exists)?;
        if exists && !page.selection.records.is_empty() {
            // One authenticated current match proves existence. If this
            // needed continuation, reuse that witness on subsequent retries.
            if let Some(scan) = self.scans.get_mut(&key) {
                let ordinal = page.selection.records[0].0;
                scan.source = ledger.prefix_commitment(db, &query.group, ordinal)?.0;
                scan.through = ordinal;
                scan.matches = vec![ordinal];
                scan.complete = true;
            }
            return Ok(page.selection.records);
        }
        if after == 0 && !page.selection.more {
            return Ok(page.selection.records);
        }
        let (source, nodes) = ledger.prefix_commitment(db, &query.group, page.through)?;
        proof_nodes += nodes + page.nodes;
        if !self.scans.contains_key(&key) && self.scans.len() == MAX_CERTIFICATES {
            return Err("selector retry exceeds its query envelope".into());
        }
        let scan = self.scans.entry(key).or_insert_with(|| Scan {
            source,
            through: 0,
            matches: Vec::new(),
            matched_bytes: 0,
            complete: false,
        });
        if scan.matches.len() + page.selection.records.len() > MAX_ROWS
            || scan.matched_bytes + page.matched_bytes > MAX_MATCHED_BYTES
        {
            return Err("complete MDK selector exceeds its operation envelope".into());
        }
        scan.matches.extend(
            page.selection
                .records
                .into_iter()
                .map(|(ordinal, _)| ordinal),
        );
        scan.matched_bytes += page.matched_bytes;
        scan.through = page.through;
        scan.source = source;
        scan.complete = !page.selection.more;
        if ready_prefix && scan.complete {
            // Finish on this authority even if a small append arrived between
            // requests. Requiring a quiet request here could starve the proof.
            return scan.materialize(db, ledger, query);
        }
        // Even a completed scan resumes in a fresh request, leaving its full
        // read allowance available for the canonical operation and its writes.
        self.next = Some(ProgressReport {
            through: scan.through,
            count: scan.matches.len(),
            nodes: proof_nodes,
            complete: scan.complete,
        });
        Err("complete selector awaits another request".into())
    }
}
