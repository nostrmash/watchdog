//! Authenticated, path-compressed prefix pages for exact retirement facts.
use super::*;

const FACT: &str = "history_fact";
const NODE: &str = "history_node";
const STAGE: &str = "history_build";
const FACT_LIMIT: usize = 64 * 1024;

pub(super) fn validate_legacy_encoding(fact: &OperationTombstone) -> Result<()> {
    if !valid_name(&fact.alert_id) || serde_json::to_vec(fact).map_err(|_| corrupt())?.len() > FACT_LIMIT {
        return Err("retired operation exceeds the supported adaptive envelope".into());
    }
    Ok(())
}
const PAGE_LIMIT: usize = 12 * 1024;
const LEAF_LIMIT: usize = 16;
const ROUTE_LIMIT: usize = 64 + 2 * 128 + 1;
pub(super) const MUTATION_ENVELOPE: u64 =
    ((ROUTE_LIMIT + 17) * (PAGE_LIMIT + 30) + FACT_LIMIT + 30) as u64;
const BATCH_FACTS: usize = 32;
const BATCH_BUCKETS: u16 = 16;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct History {
    root: Option<Pointer>,
    pub(super) facts: usize,
    pages: usize,
    fact_bytes: usize,
    page_bytes: usize,
    splits: usize,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Node {
    Leaf(BTreeMap<String, Pointer>),
    Branch {
        prefix: String,
        children: BTreeMap<u8, Pointer>,
    },
}

#[derive(Clone, Copy)]
pub(super) enum IndexScope<'a> {
    History,
    Attempts(&'a str),
    PushOutcomes(&'a str),
}

impl IndexScope<'_> {
    fn node_family(self) -> &'static str {
        match self {
            Self::History => NODE,
            Self::Attempts(_) => "attempt_index_node",
            Self::PushOutcomes(_) => "push_index_node",
        }
    }

    fn node_name(self, path: &str) -> String {
        match self {
            Self::History => path.into(),
            Self::Attempts(owner) | Self::PushOutcomes(owner) => format!("{owner}:{path}"),
        }
    }

    fn route(self, store: &Store<'_>, id: &str) -> Result<String> {
        if !valid_name(id) {
            return Err(corrupt());
        }
        let context = match self {
            Self::History => format!("history-route\0{id}"),
            Self::Attempts(owner) => format!("attempt-route\0{owner}\0{id}"),
            Self::PushOutcomes(owner) => format!("push-outcome-route\0{owner}\0{id}"),
        };
        let tag = store
            .cipher
            .operation_key(&context)
            .map_err(|_| corrupt())?;
        Ok(route_with_tag(&tag, id))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stage {
    source: String,
    source_revision: u64,
    validation: bool,
    source_facts: usize,
    bucket: u16,
    after: Option<String>,
    tree: History,
}

#[derive(Serialize, Deserialize)]
struct RetirementRecord {
    #[serde(flatten)]
    fact: OperationTombstone,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    attempt_archive: Option<Pointer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    prepared_archive: Option<Pointer>,
    // This commitment serves exact per-event terminal evidence for indexed
    // receipts. Older facts keep their authenticated inline terminal map.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    terminal_outcomes: Option<outcomes::Outcomes>,
}

fn nibble(byte: u8) -> bool {
    byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase() || byte == b'g'
}

fn key(prefix: &str, digit: u8) -> String {
    format!("{prefix}{}", char::from(digit))
}

fn common<'a>(route: &'a str, other: &str) -> &'a str {
    let count = route
        .bytes()
        .zip(other.bytes())
        .take_while(|(left, right)| left == right)
        .count();
    &route[..count]
}

fn route_with_tag(tag: &str, id: &str) -> String {
    // The non-hex terminator distinguishes identities with a shared prefix.
    format!("{tag}{}g", hex::encode(id))
}

pub(super) fn check_absent(store: &mut Store<'_>, family: &str, identity: &str) -> Result<()> {
    store.trace.point_absence_checks += 1;
    let present = store
        .sql
        .exec(
            "SELECT 1 FROM marmot_granular WHERE generation=? AND family=? AND name=?",
            vec![(GENERATION as i64).into(), family.into(), identity.into()],
        )
        .map_err(|error| error.to_string())?
        .raw()
        .next()
        .transpose()
        .map_err(|error| error.to_string())?
        .is_some();
    if present {
        return Err(corrupt());
    }
    Ok(())
}

fn read_node(store: &mut Store<'_>, path: &str, pointer: &Pointer) -> Result<Node> {
    read_index_node(store, IndexScope::History, path, pointer)
}

fn read_index_node(
    store: &mut Store<'_>,
    scope: IndexScope<'_>,
    path: &str,
    pointer: &Pointer,
) -> Result<Node> {
    let node = store.read(
        scope.node_family(),
        &scope.node_name(path),
        pointer,
        PAGE_LIMIT,
    )?;
    let valid = match &node {
        Node::Leaf(facts) => {
            !facts.is_empty() && facts.len() <= LEAF_LIMIT && facts.keys().all(|id| valid_name(id))
        }
        Node::Branch { prefix, children } => {
            prefix.starts_with(path)
                && prefix.len() < ROUTE_LIMIT
                && prefix.bytes().all(|byte| nibble(byte) && byte != b'g')
                && (2..=17).contains(&children.len())
                && children.keys().copied().all(nibble)
        }
    };
    if !valid {
        return Err(corrupt());
    }
    Ok(node)
}

impl History {
    pub(super) fn stats(&self) -> Value {
        json!({
            "facts": self.facts, "pages": self.pages, "splits": self.splits,
            "factSealedBytes": self.fact_bytes, "pageSealedBytes": self.page_bytes,
            "maxFactSealedBytes": FACT_LIMIT + 30, "maxPageSealedBytes": PAGE_LIMIT + 30,
            "rootSealedBytes": self.root.as_ref().map_or(0, |root| root.sealed_bytes),
        })
    }

    pub(super) fn lookup(
        &self,
        store: &mut Store<'_>,
        id: &str,
    ) -> Result<Option<OperationTombstone>> {
        let Some(retired) = self.retirement_record(store, id)? else {
            return Ok(None);
        };
        if let Some(pointer) = retired.attempt_archive {
            let owner = store.cipher.operation_key(id).map_err(|_| corrupt())?;
            let archive: attempts::Attempts =
                store.read("retired_receipt", &owner, &pointer, attempts::ARCHIVE_LIMIT)?;
            if retired.terminal_outcomes.as_ref().is_some_and(|outcomes|
                outcomes.summary.tally.targets > archive.len() as usize
            ) {
                return Err(corrupt());
            }
        }
        Ok(Some(retired.fact))
    }

    fn retirement_record(
        &self,
        store: &mut Store<'_>,
        id: &str,
    ) -> Result<Option<RetirementRecord>> {
        if let Some(expected) = self.lookup_pointer(store, IndexScope::History, id)? {
            let retired: RetirementRecord = store.read(FACT, id, &expected, FACT_LIMIT)?;
            if retired.fact.alert_id != id {
                return Err(corrupt());
            }
            if let Some(outcomes) = &retired.terminal_outcomes {
                outcomes.validate()?;
                if retired.attempt_archive.is_none() || !retired.fact.terminal_pushes.is_empty()
                    || outcomes.summary.tally.targets == 0 || !outcomes.summary.tally.all_terminal()
                {
                    return Err(corrupt());
                }
            }
            return Ok(Some(retired));
        }
        check_absent(store, FACT, id)?;
        Ok(None)
    }

    pub(super) fn archived_preparation(
        &self, store: &mut Store<'_>, id: &str,
    ) -> Result<Option<Map<String, Value>>> {
        let owner = store.cipher.operation_key(id).map_err(|_| corrupt())?;
        let Some(pointer) = self.retirement_record(store, id)?.and_then(|retired| retired.prepared_archive) else {
            check_absent(store, "retired_prepared", &owner)?;
            return Ok(None);
        };
        let row: Map<String, Value> = store.read("retired_prepared", &owner, &pointer, RECORD_LIMIT)?;
        if row.get("alert_id").and_then(Value::as_str) != Some(id) {
            return Err(corrupt());
        }
        Ok(Some(row))
    }

    fn archive_page(
        &self,
        store: &mut Store<'_>,
        id: &str,
        page: u64,
    ) -> Result<Option<(u32, Vec<Value>)>> {
        let Some(pointer) = self
            .retirement_record(store, id)?
            .and_then(|retired| retired.attempt_archive)
        else {
            return Ok(None);
        };
        let owner = store.cipher.operation_key(id).map_err(|_| corrupt())?;
        let archive: attempts::Attempts =
            store.read("retired_receipt", &owner, &pointer, attempts::ARCHIVE_LIMIT)?;
        Ok(Some((archive.len(), archive.page(store, &owner, page)?)))
    }

    fn archived_push_outcome(
        &self, store: &mut Store<'_>, id: &str, event: &str,
    ) -> Result<Option<(String, String)>> {
        let Some(retired) = self.retirement_record(store, id)? else {
            return Ok(None);
        };
        let Some(index) = retired.terminal_outcomes else {
            return Ok(retired.fact.terminal_pushes.get(event).cloned());
        };
        let owner = store.cipher.operation_key(id).map_err(|_| corrupt())?;
        let pointer = retired.attempt_archive.ok_or_else(corrupt)?;
        let archive: attempts::Attempts =
            store.read("retired_receipt", &owner, &pointer, attempts::ARCHIVE_LIMIT)?;
        index.event(store, &owner, event, archive.len())?
            .map(|proof| proof.event.terminal_state()).transpose()
    }

    pub(super) fn lookup_pointer(
        &self,
        store: &mut Store<'_>,
        scope: IndexScope<'_>,
        id: &str,
    ) -> Result<Option<Pointer>> {
        let route = scope.route(store, id)?;
        let mut path = String::new();
        let mut pointer = self.root.clone();
        while let Some(point) = pointer {
            match read_index_node(store, scope, &path, &point)? {
                Node::Leaf(facts) => {
                    return Ok(facts.get(id).cloned());
                }
                Node::Branch { prefix, children } => {
                    if !route.starts_with(&prefix) {
                        break;
                    }
                    let digit = *route.as_bytes().get(prefix.len()).ok_or_else(corrupt)?;
                    path = key(&prefix, digit);
                    pointer = children.get(&digit).cloned();
                    if pointer.is_none() {
                        check_absent(store, scope.node_family(), &scope.node_name(&path))?;
                    }
                }
            }
        }
        if self.root.is_none() {
            check_absent(store, scope.node_family(), &scope.node_name(""))?;
        }
        Ok(None)
    }

    pub(super) fn bounded_pointers(
        &self, store: &mut Store<'_>, scope: IndexScope<'_>, maximum: usize,
    ) -> Result<Option<BTreeMap<String, Pointer>>> {
        if self.facts > maximum {
            return Ok(None);
        }
        let mut pending = Vec::new();
        if let Some(root) = &self.root {
            pending.push((String::new(), root.clone()));
        }
        let mut remaining = self.facts.saturating_mul(2).saturating_sub(1);
        let mut pointers = BTreeMap::new();
        while let Some((path, point)) = pending.pop() {
            remaining = remaining.checked_sub(1).ok_or_else(corrupt)?;
            match read_index_node(store, scope, &path, &point)? {
                Node::Leaf(records) => {
                    for (id, pointer) in records {
                        if !scope.route(store, &id)?.starts_with(&path)
                            || pointers.len() == self.facts
                            || pointers.insert(id, pointer).is_some()
                        {
                            return Err(corrupt());
                        }
                    }
                }
                Node::Branch { prefix, children } => {
                    pending.extend(children.into_iter().map(|(digit, child)| (key(&prefix, digit), child)));
                }
            }
        }
        if pointers.len() != self.facts {
            return Err(corrupt());
        }
        Ok(Some(pointers))
    }

    pub(super) fn insert(
        &mut self,
        store: &mut Store<'_>,
        revision: u64,
        fact: &OperationTombstone,
    ) -> Result<()> {
        self.insert_with_archive(store, revision, fact, None)
    }

    pub(super) fn insert_with_archive(
        &mut self,
        store: &mut Store<'_>,
        revision: u64,
        fact: &OperationTombstone,
        archive: Option<Pointer>,
    ) -> Result<()> {
        self.insert_retirement(store, revision, fact, archive, None, None)
    }

    pub(super) fn insert_retirement(
        &mut self,
        store: &mut Store<'_>,
        revision: u64,
        fact: &OperationTombstone,
        archive: Option<Pointer>,
        prepared: Option<Pointer>,
        terminal_outcomes: Option<outcomes::Outcomes>,
    ) -> Result<()> {
        let id = &fact.alert_id;
        if self.lookup(store, id)?.is_some() {
            return Err("retired operation already recorded".into());
        }
        let pointer = if archive.is_some() || prepared.is_some() || terminal_outcomes.is_some() {
            store.write(
                FACT,
                id,
                revision,
                &RetirementRecord {
                    fact: fact.clone(),
                    attempt_archive: archive,
                    prepared_archive: prepared,
                    terminal_outcomes,
                },
                FACT_LIMIT,
            )?
        } else {
            store.write(FACT, id, revision, fact, FACT_LIMIT)?
        };
        self.insert_pointer(store, IndexScope::History, revision, id, pointer)
    }

    pub(super) fn insert_pointer(
        &mut self,
        store: &mut Store<'_>,
        scope: IndexScope<'_>,
        revision: u64,
        id: &str,
        pointer: Pointer,
    ) -> Result<()> {
        let route = scope.route(store, id)?;
        self.fact_bytes += pointer.sealed_bytes;
        let root = self.root.clone();
        self.root = Some(self.insert_at(
            store,
            scope,
            revision,
            "",
            root.as_ref(),
            &route,
            id,
            pointer,
        )?);
        self.facts += 1;
        Ok(())
    }

    pub(super) fn replace_pointer(
        &mut self, store: &mut Store<'_>, scope: IndexScope<'_>, revision: u64,
        id: &str, expected: &Pointer, pointer: Pointer,
    ) -> Result<()> {
        let route = scope.route(store, id)?;
        let root = self.root.clone().ok_or_else(corrupt)?;
        let bytes = self.fact_bytes.checked_sub(expected.sealed_bytes).ok_or_else(corrupt)?
            + pointer.sealed_bytes;
        self.root = Some(self.replace_at(store, scope, revision, "", &root, &route, id, expected, pointer)?);
        self.fact_bytes = bytes;
        Ok(())
    }

    fn replace_at(
        &mut self, store: &mut Store<'_>, scope: IndexScope<'_>, revision: u64,
        path: &str, current: &Pointer, route: &str, id: &str, expected: &Pointer, pointer: Pointer,
    ) -> Result<Pointer> {
        let mut node = read_index_node(store, scope, path, current)?;
        match &mut node {
            Node::Leaf(facts) => {
                let old = facts.get_mut(id).filter(|old| &**old == expected).ok_or_else(corrupt)?;
                *old = pointer;
            }
            Node::Branch { prefix, children } => {
                let digit = *route.strip_prefix(prefix.as_str()).and_then(|tail| tail.as_bytes().first()).ok_or_else(corrupt)?;
                let child = children.get_mut(&digit).ok_or_else(corrupt)?;
                let child_path = key(prefix, digit);
                *child = self.replace_at(store, scope, revision, &child_path, child, route, id, expected, pointer)?;
            }
        }
        self.write_node(store, scope, revision, path, Some(current), &node)
    }

    fn write_node(
        &mut self,
        store: &mut Store<'_>,
        scope: IndexScope<'_>,
        revision: u64,
        path: &str,
        old: Option<&Pointer>,
        node: &Node,
    ) -> Result<Pointer> {
        if old.is_none() {
            check_absent(store, scope.node_family(), &scope.node_name(path))?;
        }
        let point = store.write(
            scope.node_family(),
            &scope.node_name(path),
            revision,
            node,
            PAGE_LIMIT,
        )?;
        self.pages += usize::from(old.is_none());
        self.page_bytes = self
            .page_bytes
            .checked_sub(old.map_or(0, |previous| previous.sealed_bytes))
            .ok_or_else(corrupt)?
            + point.sealed_bytes;
        Ok(point)
    }

    fn insert_at(
        &mut self,
        store: &mut Store<'_>,
        scope: IndexScope<'_>,
        revision: u64,
        path: &str,
        old: Option<&Pointer>,
        destination: &str,
        id: &str,
        fact: Pointer,
    ) -> Result<Pointer> {
        let updated = match old
            .map(|point| read_index_node(store, scope, path, point))
            .transpose()?
        {
            None => Node::Leaf(BTreeMap::from([(id.into(), fact)])),
            Some(Node::Leaf(mut facts)) => {
                if facts.insert(id.into(), fact).is_some() {
                    return Err(corrupt());
                }
                if facts.len() <= LEAF_LIMIT {
                    Node::Leaf(facts)
                } else {
                    let mut shared = destination;
                    let mut routed = Vec::with_capacity(facts.len());
                    for (id, point) in facts {
                        let location = scope.route(store, &id)?;
                        shared = common(shared, &location);
                        routed.push((location, id, point));
                    }
                    if !shared.starts_with(path) {
                        return Err(corrupt());
                    }
                    let mut groups = BTreeMap::<u8, BTreeMap<_, _>>::new();
                    for (location, id, point) in routed {
                        let digit = *location.as_bytes().get(shared.len()).ok_or_else(corrupt)?;
                        groups.entry(digit).or_default().insert(id, point);
                    }
                    let mut children = BTreeMap::new();
                    for (digit, facts) in groups {
                        let child = key(shared, digit);
                        let point = self.write_node(
                            store,
                            scope,
                            revision,
                            &child,
                            None,
                            &Node::Leaf(facts),
                        )?;
                        children.insert(digit, point);
                    }
                    self.splits += 1;
                    Node::Branch {
                        prefix: shared.into(),
                        children,
                    }
                }
            }
            Some(Node::Branch {
                prefix,
                mut children,
            }) => {
                let shared = common(destination, &prefix);
                let digit = *destination
                    .as_bytes()
                    .get(shared.len())
                    .ok_or_else(corrupt)?;
                if shared.len() == prefix.len() {
                    let child = key(&prefix, digit);
                    let point = self.insert_at(
                        store,
                        scope,
                        revision,
                        &child,
                        children.get(&digit),
                        destination,
                        id,
                        fact,
                    )?;
                    children.insert(digit, point);
                    Node::Branch { prefix, children }
                } else {
                    let old_digit = prefix.as_bytes()[shared.len()];
                    let old_child = key(shared, old_digit);
                    let old_point = self.write_node(
                        store,
                        scope,
                        revision,
                        &old_child,
                        None,
                        &Node::Branch { prefix, children },
                    )?;
                    let child = key(shared, digit);
                    let new_point = self.write_node(
                        store,
                        scope,
                        revision,
                        &child,
                        None,
                        &Node::Leaf(BTreeMap::from([(id.into(), fact)])),
                    )?;
                    self.splits += 1;
                    Node::Branch {
                        prefix: shared.into(),
                        children: BTreeMap::from([(old_digit, old_point), (digit, new_point)]),
                    }
                }
            }
        };
        self.write_node(store, scope, revision, path, old, &updated)
    }
}

fn has_rows(store: &Store<'_>, family: &str) -> Result<bool> {
    Ok(store
        .sql
        .exec(
            "SELECT 1 FROM marmot_granular WHERE generation=? AND family=? LIMIT 1",
            vec![(GENERATION as i64).into(), family.into()],
        )
        .map_err(|error| error.to_string())?
        .raw()
        .next()
        .transpose()
        .map_err(|error| error.to_string())?
        .is_some())
}

fn count(store: &Store<'_>, family: &str) -> Result<usize> {
    let count = store
        .sql
        .exec(
            "SELECT count(*) FROM marmot_granular WHERE generation=? AND family=?",
            vec![(GENERATION as i64).into(), family.into()],
        )
        .map_err(|error| error.to_string())?
        .raw()
        .next()
        .transpose()
        .map_err(|error| error.to_string())?
        .ok_or_else(corrupt)?;
    usize::try_from(sql_i64(&count[0])?).map_err(|_| corrupt())
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LegacyProgress {
    bucket: u16,
    after: Option<String>,
    pub(super) facts: usize,
    pub(super) peak: usize,
}

impl LegacyProgress {
    pub(super) fn done(&self) -> bool {
        self.bucket == 256
    }

    pub(super) fn advance(
        &mut self,
        sql: &AccountSql,
        row: &Row,
        project: &str,
        key: &[u8; 32],
        history: &HistoryManifest,
        consume: impl FnMut(&OperationTombstone) -> Result<()>,
    ) -> Result<()> {
        let (facts, peak) = scan_legacy(
            sql,
            row,
            project,
            key,
            history,
            &mut self.bucket,
            &mut self.after,
            consume,
        )?;
        self.facts += facts;
        self.peak = self.peak.max(peak);
        Ok(())
    }
}

fn scan_legacy(
    sql: &AccountSql,
    row: &Row,
    project: &str,
    key: &[u8; 32],
    history: &HistoryManifest,
    bucket: &mut u16,
    after: &mut Option<String>,
    mut consume: impl FnMut(&OperationTombstone) -> Result<()>,
) -> Result<(usize, usize)> {
    let last = (*bucket + BATCH_BUCKETS).min(256);
    let mut processed = 0;
    let mut peak = 0;
    while *bucket < last && processed < BATCH_FACTS {
        let bucket_number = *bucket as u8;
        let entries = history_bucket(sql, history, bucket_number)?;
        peak = peak.max(entries.len());
        let previous = after.clone();
        let allowance = BATCH_FACTS - processed;
        let mut read = 0;
        for (id, hash) in entries
            .iter()
            .filter(|(id, _)| previous.as_ref().is_none_or(|last| *id > last))
            .take(allowance)
        {
            let encoded = read_operation(sql, id)?.ok_or_else(corrupt)?;
            let fact: OperationTombstone = serde_json::from_str(&encoded).map_err(|_| corrupt())?;
            if fact.alert_id != *id
                || bucket_for(id) != bucket_number
                || history_digest(&encoded) != *hash
            {
                return Err(corrupt());
            }
            verify_tombstone(&fact, key, project, &row.account_hex, history)
                .map_err(|_| corrupt())?;
            consume(&fact)?;
            *after = Some(id.clone());
            read += 1;
        }
        processed += read;
        if read < allowance {
            *after = None;
            *bucket += 1;
        }
    }
    Ok((processed, peak))
}

fn stage_batch(
    store: &mut Store<'_>,
    row: &Row,
    project: &str,
    key: &[u8; 32],
    history: &HistoryManifest,
    stage: &mut Stage,
) -> Result<()> {
    scan_legacy(
        store.sql,
        row,
        project,
        key,
        history,
        &mut stage.bucket,
        &mut stage.after,
        |fact| {
            if stage.validation {
                if stage.tree.lookup(store, &fact.alert_id)?.as_ref() != Some(fact) {
                    return Err(corrupt());
                }
            } else {
                stage.tree.insert(store, row.revision as u64, fact)?;
            }
            Ok(())
        },
    )?;
    if stage.bucket == 256 && !stage.validation {
        if stage.tree.facts != stage.source_facts
            || count_operations(store.sql)? != stage.source_facts as i64
        {
            return Err(corrupt());
        }
        stage.validation = true;
        stage.bucket = 0;
    }
    Ok(())
}

fn staged_source(
    store: &mut Store<'_>,
    row: &Row,
    head: &Head,
) -> Result<(HistoryManifest, String, Option<Stage>)> {
    let history = store.history(head)?;
    let source = digest(&serde_json::to_vec(&history.buckets).map_err(|_| corrupt())?);
    let staged = store.raw(STAGE, ACCOUNT, 2048 + 30)?;
    let stage: Option<Stage> = staged
        .map(|(revision, bytes)| {
            store
                .cipher
                .open(Store::scope(STAGE, ACCOUNT, revision), &bytes, 2048)
                .map_err(|_| corrupt())
        })
        .transpose()?;
    if let Some(stage) = &stage {
        if stage.source != source
            || stage.source_facts != head.retired
            || stage.source_revision > row.revision as u64
        {
            return Err("history_source_revision_conflict".into());
        }
        if stage.bucket > 256 || stage.tree.facts > head.retired {
            return Err(corrupt());
        }
    } else if has_rows(store, NODE)? || has_rows(store, FACT)? {
        return Err("history stage is missing or has orphaned records".into());
    }
    Ok((history, source, stage))
}

pub(super) fn staged_progress(
    store: &mut Store<'_>,
    row: &Row,
    head: &Head,
) -> Result<(usize, u64)> {
    let (_, _, stage) = staged_source(store, row, head)?;
    Ok(stage.map_or((0, 0), |stage| {
        (
            stage.tree.facts,
            (stage.tree.fact_bytes + stage.tree.page_bytes) as u64,
        )
    }))
}

pub(in crate::durable) fn convert(
    sql: &AccountSql,
    master: [u8; 32],
    project: &str,
    action: &str,
    fault: Option<&str>,
    qualification: Option<&Value>,
    migration_budget: Option<u64>,
) -> Result<Value> {
    let row = load(sql)?.ok_or_else(corrupt)?;
    if action == "qualify_legacy" {
        if !matches!(project, "phase2b-history-legacy" | "workerdtest") || format(&row)? {
            return Err("isolated legacy history qualification project required".into());
        }
        let bucket = qualification
            .and_then(|config| config["bucket"].as_u64())
            .ok_or("missing fixture bucket")?;
        let amount = qualification
            .and_then(|config| config["records"].as_u64())
            .ok_or("missing fixture count")?;
        if bucket > 255 || !(1..=256).contains(&amount) {
            return Err("synthetic legacy history batch is out of bounds".into());
        }
        return qualify_legacy(sql, master, project, &row, bucket as u8, amount as usize);
    }
    let mut store = Store::new(sql, &master, project, &row)?;
    let selected_fixture = project == "phase4-capacity-density"
        && matches!(action, "qualify_insert" | "qualify_lookup")
        && qualification.and_then(|config| config["index"].as_u64()).is_some();
    let mut head = if (action == "qualify_runtime_archive" || selected_fixture) && retained_runtime(&row, true) {
        store.retained_rehearsal_head(&row)?
    } else {
        store.head(&row)?
    };
    if let Some(tree) = head.adaptive.clone() {
        if action.starts_with("qualify_") {
            if project != "phase2b-history-scale" && !selected_fixture {
                return Err("isolated history qualification project required".into());
            }
            return qualify(
                &mut store,
                &row,
                project,
                &master,
                head,
                tree,
                action,
                fault,
                qualification,
            );
        }
        return Ok(json!({"active": true, "history": tree.stats(), "revision": row.revision}));
    }
    if action == "abort" {
        return sql.transaction(|| {
            for family in [FACT, NODE] {
                sql.exec(
                    "DELETE FROM marmot_granular WHERE generation=? AND family=? AND name IN (
                     SELECT name FROM marmot_granular WHERE generation=? AND family=? ORDER BY name LIMIT 128)",
                    vec![(GENERATION as i64).into(), family.into(), (GENERATION as i64).into(), family.into()],
                ).map_err(|error| error.to_string())?;
            }
            let more = has_rows(&store, NODE)? || has_rows(&store, FACT)?;
            if !more {
                sql.exec("DELETE FROM marmot_granular WHERE generation=? AND family=? AND name=?",
                    vec![(GENERATION as i64).into(), STAGE.into(), ACCOUNT.into()])
                    .map_err(|error| error.to_string())?;
            } else {
                // Invalidate the cursor before any subsequent resume.
                store.write(STAGE, ACCOUNT, row.revision as u64, &"abort_in_progress", 2048)?;
            }
            Ok(json!({"active": false, "abortPending": more}))
        });
    }
    let (history, source, current) = staged_source(&mut store, &row, &head)?;
    let mut stage: Stage = if let Some(stage) = current {
        stage
    } else {
        if action != "stage" {
            return Err("history stage is incomplete".into());
        }
        Stage {
            source: source.clone(),
            source_revision: row.revision as u64,
            source_facts: head.retired,
            validation: false,
            bucket: 0,
            after: None,
            tree: History::default(),
        }
    };
    if action == "promote" {
        if !stage.validation || stage.bucket != 256 {
            return Err("history stage is incomplete".into());
        }
        if qualification.is_some_and(|config| config["indexedOutcomes"] == true) {
            store.validate_outcomes_source(&row, &head, &master, project)?;
        }
        return sql.transaction(|| {
            if count(&store, FACT)? != stage.tree.facts
                || count(&store, NODE)? != stage.tree.pages
                || count_operations(sql)? != stage.source_facts as i64
            {
                return Err(corrupt());
            }
            if let Some(point) = &stage.tree.root {
                read_node(&mut store, "", point)?;
            }
            let stats = stage.tree.stats();
            head.adaptive = Some(stage.tree);
            head.segmented =
                qualification.is_some_and(|config| config["segmentedAttempts"] == true);
            head.indexed_attempts =
                qualification.is_some_and(|config| config["indexedAttempts"] == true);
            head.indexed_outcomes = qualification.is_some_and(|config| config["indexedOutcomes"] == true);
            head.outcome_evidence = head.indexed_outcomes.then_some(OUTCOME_EVIDENCE_SCHEMA);
            if head.indexed_outcomes && !head.indexed_attempts {
                return Err("indexed outcomes require indexed attempts".into());
            }
            if head.indexed_attempts && !head.segmented {
                return Err("indexed attempts require segmented evidence".into());
            }
            head.admission_budget =
                qualification.and_then(|config| config["admissionBudgetBytes"].as_u64());
            if head
                .admission_budget
                .is_some_and(|budget| budget > 2_000_000_000 || budget == 0)
            {
                return Err("invalid synthetic admission budget".into());
            }
            head.writer = writer_id()?;
            head.committed_at_ms = marmot_worker_runtime::clock::unix_ms();
            let next = next_revision(&row)?;
            store.set_head(&row, next, &row.floors, &head)?;
            if fault == Some("after_promotion") {
                return Err("crash_injected:after_history_promotion".into());
            }
            sql.exec(
                "DELETE FROM marmot_granular WHERE generation=? AND family=? AND name=?",
                vec![(GENERATION as i64).into(), STAGE.into(), ACCOUNT.into()],
            )
            .map_err(|error| error.to_string())?;
            migration_room(sql, migration_budget, head.unresolved, 0)?;
            Ok(json!({"active": true, "history": stats, "revision": next}))
        });
    }
    if action != "stage" {
        return Err("invalid history conversion command".into());
    }
    sql.transaction(|| {
        stage_batch(&mut store, &row, project, &master, &history, &mut stage)?;
        if fault == Some("before_checkpoint") {
            return Err("crash_injected:before_history_checkpoint".into());
        }
        store.write(STAGE, ACCOUNT, row.revision as u64, &stage, 2048)?;
        let remaining = (head.retired - stage.tree.facts) as u64 * ESTIMATED_HISTORY_BYTES_PER_FACT;
        migration_room(
            sql,
            migration_budget,
            head.unresolved,
            remaining + PROMOTION_ALLOWANCE,
        )?;
        Ok(json!({
            "active": false, "ready": stage.validation && stage.bucket == 256,
            "validation": stage.validation, "nextBucket": stage.bucket,
            "history": stage.tree.stats(), "sourceRevision": stage.source_revision,
            "trace": store.trace,
        }))
    })
}

fn fixture_id(index: usize) -> String {
    format!("history-qualification-{index:08}")
}

fn fixture_fact(index: usize) -> Result<OperationTombstone> {
    serde_json::from_value(json!({
        "alert_id": fixture_id(index), "operation_kind": "chat",
        "payload_sha256": Sha256::digest(index.to_be_bytes()).to_vec(),
        "group_id": vec![0x11u8; 32], "message_phase": "relay_accepted",
        "message_event_id": "44".repeat(32), "push_phase": "expired",
        "started_at_ms": 10, "updated_at_ms": 15, "message_attempts": 1,
        "message_publication_attempts": 1, "message_reconcile_attempts": 0,
        "unknown_attempts": 0, "token_wait_attempts": 0, "push_publication_attempts": 0,
        "unobservable_attempts": 0, "push_attempts": 0,
    }))
    .map_err(|error| error.to_string())
}

fn qualify(
    store: &mut Store<'_>,
    row: &Row,
    project: &str,
    master: &[u8; 32],
    mut head: Head,
    mut tree: History,
    action: &str,
    fault: Option<&str>,
    parameters: Option<&Value>,
) -> Result<Value> {
    let index = parameters
        .and_then(|config| config["index"].as_u64())
        .unwrap_or(0) as usize;
    if index > 1_000_000 {
        return Err("synthetic history index is out of bounds".into());
    }
    if action == "qualify_lookup" {
        let fact = retired_fact(store, row, &head, project, master, &fixture_id(index))?;
        return Ok(json!({"present": fact.is_some(), "trace": store.trace}));
    }
    if action == "qualify_runtime_archive" {
        let id = parameters.and_then(|config| config["operation"].as_str()).ok_or("missing operation")?;
        let fact = retired_fact(store, row, &head, project, master, id)?;
        let archive = match tree.archive_page(store, id, index as u64)? {
            Some((count, records)) => json!({"count":count,"records":records}),
            None => Value::Null,
        };
        let terminal = parameters.and_then(|config| config["terminalEvent"].as_str())
            .map(|event| tree.archived_push_outcome(store, id, event))
            .transpose()?.flatten();
        return Ok(json!({"fact":fact,"archive":archive,"terminalOutcome":terminal}));
    }
    if action == "qualify_terminal_archive" {
        let parameters = parameters.ok_or("terminal archive fixture is required")?;
        let id = parameters["operation"].as_str().ok_or("operation is required")?;
        let present = parameters["present"].as_str().ok_or("present event is required")?;
        let absent = parameters["absent"].as_str().ok_or("absent event is required")?;
        let retired = tree.retirement_record(store, id)?.ok_or_else(corrupt)?;
        let owner = store.cipher.operation_key(id).map_err(|_| corrupt())?;
        let descriptor = retired.attempt_archive.ok_or_else(corrupt)?;
        let archive: attempts::Attempts =
            store.read("retired_receipt", &owner, &descriptor, attempts::ARCHIVE_LIMIT)?;
        let outcomes = retired.terminal_outcomes.ok_or_else(corrupt)?;
        return outcomes.qualify_index(store, &owner, archive.len(), present, absent);
    }
    if action == "qualify_archive_integrity" {
        if !head.indexed_attempts {
            return Err("indexed history qualification is required".into());
        }
        let id = fixture_id(index);
        let owner = store.cipher.operation_key(&id).map_err(|_| corrupt())?;
        let Some((length, first)) = tree.archive_page(store, &id, 0)? else {
            return Err(corrupt());
        };
        let (_, second) = tree.archive_page(store, &id, 1)?.ok_or_else(corrupt)?;
        if length != 17
            || first[0]["attempt_id"] != "archive-0"
            || first[0]["phase"] != "rejected"
            || second[0]["attempt_id"] != "archive-16"
            || second[0]["phase"] != "relay_accepted"
        {
            return Err(corrupt());
        }
        let mut results = Map::new();
        for (case, query, target) in [
            (
                "missingArchive",
                "DELETE FROM marmot_granular WHERE generation=1 AND family='retired_receipt' AND name=?",
                owner.clone(),
            ),
            (
                "staleArchive",
                "UPDATE marmot_granular SET revision=revision-1 WHERE generation=1 AND family='retired_receipt' AND name=?",
                owner.clone(),
            ),
            (
                "substitutedArchive",
                "UPDATE marmot_granular SET sealed=x'01' WHERE generation=1 AND family='retired_receipt' AND name=?",
                owner.clone(),
            ),
            (
                "missingArchivePage",
                "DELETE FROM marmot_granular WHERE generation=1 AND family='attempt_page' AND name=?",
                format!("{owner}:0:1"),
            ),
        ] {
            let mut rejected = false;
            let rollback: Result<()> = store.sql.transaction(|| {
                store
                    .sql
                    .exec(query, vec![target.as_str().into()])
                    .map_err(|error| error.to_string())?;
                rejected = tree.archive_page(store, &id, 1).err().as_deref() == Some(INTEGRITY);
                Err("rollback archive integrity qualification".into())
            });
            if rollback.err().as_deref() != Some("rollback archive integrity qualification") {
                return Err(corrupt());
            }
            results.insert(case.into(), json!(rejected));
        }
        results.insert(
            "archiveRestored".into(),
            json!(tree.archive_page(store, &id, 1)?.is_some()),
        );
        return Ok(results.into());
    }
    if action == "qualify_integrity" {
        let id = fixture_id(index);
        let absent = fixture_id(1_000_001);
        let absent_ok = tree.lookup(store, &absent)?.is_none();
        let present_ok = tree.lookup(store, &id)?.is_some();
        let mut results = Map::new();
        for (case, query, target) in [
            (
                "missingFact",
                "DELETE FROM marmot_granular WHERE generation=1 AND family='history_fact' AND name=?",
                &id,
            ),
            (
                "staleFact",
                "UPDATE marmot_granular SET revision=revision-1 WHERE generation=1 AND family='history_fact' AND name=?",
                &id,
            ),
            (
                "orphanFact",
                "INSERT INTO marmot_granular VALUES (1,'history_fact',?,1,x'01')",
                &absent,
            ),
            (
                "corruptRoot",
                "UPDATE marmot_granular SET sealed=x'01' WHERE generation=1 AND family='history_node' AND name=?",
                &String::new(),
            ),
        ] {
            let mut rejected = false;
            let rollback: Result<()> = store.sql.transaction(|| {
                store
                    .sql
                    .exec(query, vec![target.as_str().into()])
                    .map_err(|error| error.to_string())?;
                let search = if case == "orphanFact" { &absent } else { &id };
                rejected = tree.lookup(store, search).err().as_deref() == Some(INTEGRITY);
                Err("rollback history integrity qualification".into())
            });
            if rollback.err().as_deref() != Some("rollback history integrity qualification") {
                return Err("history integrity injection failed".into());
            }
            results.insert(case.into(), json!(rejected));
        }
        let collision_tag = "a".repeat(64);
        let first = route_with_tag(&collision_tag, "x");
        let second = route_with_tag(&collision_tag, "x-");
        let prefix = common(&first, &second);
        results.insert(
            "collisionDisambiguated".into(),
            json!(prefix.len() == 66 && first.as_bytes()[66] != second.as_bytes()[66]),
        );
        results.insert(
            "absenceRestored".into(),
            json!(absent_ok && tree.lookup(store, &absent)?.is_none()),
        );
        results.insert(
            "presenceRestored".into(),
            json!(present_ok && tree.lookup(store, &id)?.is_some()),
        );
        return Ok(results.into());
    }
    if action != "qualify_insert" {
        return Err("invalid synthetic history command".into());
    }
    let records = parameters
        .and_then(|config| config["records"].as_u64())
        .unwrap_or(1) as usize;
    if !(1..=256).contains(&records) || index + records > 1_000_000 {
        return Err("synthetic history batch is out of bounds".into());
    }
    store.sql.transaction(|| {
        let next = next_revision(row)?;
        let writer = writer_id()?;
        for next_index in index..index + records {
            let create_archive = parameters.is_some_and(|body| body["archive"] == true) && head.indexed_attempts;
            let mut fact = fixture_fact(next_index)?;
            if create_archive {
                fact.message_attempts = 17;
                fact.message_publication_attempts = 17;
            }
            let fact = stamp_tombstone(fact, master, project, &row.account_hex, next, &writer)
                .map_err(|error| error.to_string())?;
            if create_archive {
                let owner = store.cipher.operation_key(&fact.alert_id).map_err(|_| corrupt())?;
                let records = (0..17).map(|pos| {
                    serde_json::to_value(marmot_worker_runtime::PublicationRecord {
                        attempt_id: format!("archive-{pos}"),
                        event_id: fact.message_event_id.clone(),
                        role: "message".into(),
                        destination: "ws://127.0.0.1:8556".into(),
                        phase: if pos == 16 { "relay_accepted" } else { "rejected" }.into(),
                        server: String::new(),
                        reason: String::new(),
                        started_at_ms: 10,
                        finished_at_ms: 15,
                    }).map_err(|_| corrupt())
                }).collect::<Result<Vec<_>>>()?;
                let archive = attempts::Attempts::write(store, &owner, next, None, &[], &records, true)?.ok_or_else(corrupt)?;
                history::check_absent(store, "retired_receipt", &owner)?;
                let point = store.write("retired_receipt", &owner, next, &archive, attempts::ARCHIVE_LIMIT)?;
                tree.insert_with_archive(store, next, &fact, Some(point))?;
            } else {
                tree.insert(store, next, &fact)?;
            }
        }
        if fault == Some("after_pages") {
            return Err("crash_injected:after_history_pages".into());
        }
        let stats = tree.stats();
        head.retired = tree.facts;
        head.adaptive = Some(tree);
        head.writer = writer;
        head.committed_at_ms = marmot_worker_runtime::clock::unix_ms();
        store.set_head(row, next, &row.floors, &head)?;
        Ok(json!({"history": stats, "trace": store.trace, "databaseBytes": store.sql.database_bytes()?}))
    })
}

fn qualify_legacy(
    sql: &AccountSql,
    master: [u8; 32],
    project: &str,
    row: &Row,
    bucket: u8,
    amount: usize,
) -> Result<Value> {
    let session = open_committed(sql, master, project, row)?;
    let mut manifest = session
        .storage()
        .history_manifest()
        .map_err(|error| error.to_string())?
        .ok_or_else(corrupt)?;
    if manifest.buckets.contains_key(&bucket) {
        return Err("synthetic legacy bucket already initialized".into());
    }
    let next = next_revision(row)?;
    let writer = writer_id()?;
    let mut facts = Vec::with_capacity(amount);
    for counter in 0..250_000u32 {
        if facts.len() == amount {
            break;
        }
        let identity = format!("legacy-qualification-{bucket:03}-{counter:06}");
        if bucket_for(&identity) != bucket {
            continue;
        }
        let mut fact = fixture_fact(counter as usize)?;
        fact.alert_id = identity;
        facts.push(
            stamp_tombstone(fact, &master, project, &row.account_hex, next, &writer)
                .map_err(|error| error.to_string())?,
        );
    }
    if facts.len() != amount {
        return Err("synthetic legacy bucket input exhausted".into());
    }
    let sample = facts.last().ok_or_else(corrupt)?.alert_id.clone();
    sql.transaction(|| {
        write_pending_operations(sql, &facts, &mut manifest)?;
        manifest.revision = next;
        manifest.writer = writer.clone();
        session.storage().set_history_manifest(manifest).map_err(|error| error.to_string())?;
        let bytes = session.seal(&master, project).map_err(|error| error.to_string())?;
        let floors = floor_map(&session)?;
        super::super::store(sql, Some(row.revision as u64), next, &writer, &row.account_hex, &floors, &bytes)?;
        Ok(json!({"facts": count_operations(sql)?, "identity": sample, "sampleEventId": "44".repeat(32)}))
    })
}
