//! Bounded traversal of one authenticated group view across request retries.
use super::{Fallible as Result, Ledger, Store};
use marmot_worker_runtime::{MessageQuery, OrderedMessage, RecordCipher, RecordScope};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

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
    #[serde(skip)]
    next: Option<ProgressReport>,
    #[serde(skip)]
    recheck_changed_source: bool,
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
        Ok(Some(json!({
            "selectorPending": true,
            "selectorContinuation": hex::encode(sealed),
            "examinedThrough": report.through,
            "matchedRows": report.count,
            "selectorNodes": report.nodes,
            "proofComplete": report.complete,
        })))
    }

    pub(super) fn select(
        &mut self,
        db: &mut Store<'_>,
        ledger: &Ledger,
        query: &MessageQuery,
        excluded: Option<&BTreeSet<u64>>,
    ) -> Result<Vec<OrderedMessage>> {
        if self.next.is_some() {
            return Err("complete selector awaits another request".into());
        }
        // Debug encoding is internal to this token version. The query contains
        // the group, exact stored-epoch interval, states and wire predicate.
        let key = hex::encode(Sha256::digest(format!("{query:?}/{excluded:?}").as_bytes()));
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
                    || excluded.is_some() && !previous.matches.is_empty())
            {
                return previous.materialize(db, ledger, query);
            }
        }
        let previous = self.scans.get(&key);
        let after = previous.map_or(0, |previous| previous.through);
        let ready_prefix = previous.is_some_and(|previous| previous.complete);
        let page = ledger.typed_page(db, query, after, excluded)?;
        if excluded.is_some() && !page.selection.records.is_empty() {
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
