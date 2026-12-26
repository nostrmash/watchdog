//! Lossless authenticated attempt pages. A leaf retains insertion order so
//! canonical runtime outcome precedence is the same after a reopen.
use super::{history::IndexScope, *};
use marmot_worker_runtime::{AttemptProjection, PublicationRecord};

const FAMILY: &str = "attempt_page";
const INDEX: &str = "attempt_index";
pub(super) const WIDTH: usize = 16;
pub(super) const ARCHIVE_LIMIT: usize = 2048;
const LEAF_LIMIT: usize = 256 * 1024;
const BRANCH_LIMIT: usize = 4096;
const MAX_HEIGHT: u8 = 7;
const EDIT_REVISION: &str = "edit_revision";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Attempts {
    len: u32,
    height: u8,
    root: AttemptLink,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    index: Option<history::History>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    push_expired_at_revision: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct AttemptLink {
    #[serde(flatten)]
    point: Pointer,
    #[serde(rename = "s", default, skip_serializing_if = "Option::is_none")]
    projection: Option<AttemptProjection>,
    #[serde(rename = "b", default, skip_serializing_if = "Option::is_none")]
    record_bytes: Option<usize>,
}

impl AttemptLink {
    fn effective_projection(&self, expires: Option<u64>) -> Result<AttemptProjection> {
        let mut projection = self.projection.clone().ok_or_else(corrupt)?;
        if expires.is_some_and(|revision| self.point.revision <= revision) {
            projection.expire_push();
        }
        Ok(projection)
    }
}

type Branch = [Option<AttemptLink>; WIDTH];

fn projection_for_records(records: &[Value], expires: Option<u64>) -> Result<AttemptProjection> {
    let mut projection = AttemptProjection::default();
    for record in records {
        projection.record(&effective_record(record, expires)?);
    }
    Ok(projection)
}

fn effective_record(record: &Value, expires: Option<u64>) -> Result<PublicationRecord> {
    let mut effective: PublicationRecord = serde_json::from_value(record.clone()).map_err(|_| corrupt())?;
    if expires.is_some_and(|revision| record[EDIT_REVISION].as_u64().unwrap_or(0) <= revision) {
        effective.expire_push();
    }
    Ok(effective)
}

fn attempt_bytes(value: &Value) -> Result<usize> {
    let mut record = value.as_object().cloned().ok_or_else(corrupt)?;
    record.remove(EDIT_REVISION);
    Ok(serde_json::to_vec(&record).map_err(|_| corrupt())?.len())
}

fn stamp(value: &mut Value, revision: u64) -> Result<()> {
    value.as_object_mut().ok_or_else(corrupt)?.insert(EDIT_REVISION.into(), json!(revision));
    Ok(())
}

fn write_branch(
    store: &mut Store<'_>, name: &str, revision: u64, branch: &Branch, expires: Option<u64>,
) -> Result<AttemptLink> {
    let (projection, record_bytes) = if store.indexed_outcomes {
        let mut projection = AttemptProjection::default();
        let mut record_bytes = 0usize;
        for link in branch.iter().flatten() {
            projection.append(&link.effective_projection(expires)?);
            record_bytes = record_bytes.checked_add(link.record_bytes.ok_or_else(corrupt)?).ok_or_else(corrupt)?;
        }
        (Some(projection), Some(record_bytes))
    } else {
        (None, None)
    };
    let point = store.write(FAMILY, name, revision, branch, BRANCH_LIMIT)?;
    Ok(AttemptLink { point, projection, record_bytes })
}

pub(super) fn validate_inline_migration(records: &[Value]) -> Result<()> {
    let mut ids = std::collections::BTreeSet::new();
    for record in records {
        let id = record.get("attempt_id").and_then(Value::as_str).ok_or_else(corrupt)?;
        if !valid_name(id) || !ids.insert(id) {
            return Err("attempt history exceeds the supported indexed envelope".into());
        }
    }
    for page in records.chunks(WIDTH) {
        let mut stamped = page.to_vec();
        for record in &mut stamped {
            stamp(record, (1 << 53) - 1)?;
        }
        if serde_json::to_vec(&stamped).map_err(|_| corrupt())?.len() > LEAF_LIMIT {
            return Err("attempt history exceeds the supported indexed envelope".into());
        }
    }
    Ok(())
}

fn slots(height: u8) -> u64 {
    (WIDTH as u64).pow(height as u32)
}

fn path(key: &str, height: u8, position: u64) -> String {
    format!("{key}:{height}:{position}")
}

fn attempt_name(store: &Store<'_>, owner: &str, attempt: &str) -> Result<String> {
    let tag = store
        .cipher
        .operation_key(&format!("receipt-attempt\0{attempt}"))
        .map_err(|_| corrupt())?;
    Ok(format!("{owner}:{tag}"))
}

impl Attempts {
    pub(super) fn check_inline_scope(store: &mut Store<'_>, owner: &str, id: &str) -> Result<()> {
        history::check_absent(store, FAMILY, &path(owner, 0, 0))?;
        let name = attempt_name(store, owner, id)?;
        history::check_absent(store, INDEX, &name)
    }

    pub(super) fn restore(&self, store: &mut Store<'_>, key: &str) -> Result<Vec<Value>> {
        let pages = u64::from(self.len).div_ceil(WIDTH as u64);
        if self.height > MAX_HEIGHT
            || pages == 0
            || pages > slots(self.height)
            || (self.height > 0 && pages <= slots(self.height - 1))
        {
            return Err(corrupt());
        }
        let mut output = Vec::new();
        Self::walk(
            store,
            key,
            self.height,
            0,
            &self.root,
            self.len,
            &mut output,
        )?;
        if self.push_expired_at_revision.is_some() {
            output.iter_mut().try_for_each(|value| {
                *value = serde_json::to_value(self.effective_record(value)?).map_err(|_| corrupt())?;
                Ok::<_, String>(())
            })?;
        } else {
            for value in &mut output {
                value.as_object_mut().ok_or_else(corrupt)?.remove(EDIT_REVISION);
            }
        }
        Ok(output)
    }

    fn walk(
        store: &mut Store<'_>,
        key: &str,
        height: u8,
        position: u64,
        point: &AttemptLink,
        length: u32,
        output: &mut Vec<Value>,
    ) -> Result<()> {
        let name = path(key, height, position);
        if height == 0 {
            let expected =
                (u64::from(length).saturating_sub(position * WIDTH as u64)).min(WIDTH as u64);
            let records: Vec<Value> = store.read(FAMILY, &name, &point.point, LEAF_LIMIT)?;
            if records.len() as u64 != expected || records.is_empty() {
                return Err(corrupt());
            }
            output.extend(records);
            return Ok(());
        }
        let children: Branch = store.read(FAMILY, &name, &point.point, BRANCH_LIMIT)?;
        let pages = u64::from(length).div_ceil(WIDTH as u64);
        for (index, child) in children.iter().enumerate() {
            let child_position = position * WIDTH as u64 + index as u64;
            if child_position * slots(height - 1) < pages {
                let child = child.as_ref().ok_or_else(corrupt)?;
                Self::walk(
                    store,
                    key,
                    height - 1,
                    child_position,
                    child,
                    length,
                    output,
                )?;
            } else if child.is_some() {
                return Err(corrupt());
            }
        }
        Ok(())
    }

    pub(super) fn write(
        store: &mut Store<'_>,
        key: &str,
        revision: u64,
        old: Option<&Self>,
        previous: &[Value],
        current: &[Value],
        authenticated_index: bool,
    ) -> Result<Option<Self>> {
        let len = u32::try_from(current.len()).map_err(|_| corrupt())?;
        if let Some(tree) = old {
            if tree.len as usize != previous.len() || len < tree.len {
                return Err("would remove authoritative attempt evidence".into());
            }
        }
        if current.len() < previous.len() || previous.iter().zip(current)
            .any(|(before, after)| before["attempt_id"] != after["attempt_id"])
        {
            return Err("would change authoritative attempt identity or ordering".into());
        }
        if current.is_empty() && old.is_none() {
            return Ok(None);
        }
        if old.is_some_and(|tree| tree.index.is_some() != authenticated_index) {
            return Err(corrupt());
        }
        let mut result = old.cloned();
        let mut index = old
            .and_then(|tree| tree.index.clone())
            .or_else(|| authenticated_index.then(history::History::default));
        let indexed = old.map_or(0, |tree| tree.len as usize);
        for (position, record) in current.iter().enumerate().skip(indexed) {
            let id = record["attempt_id"].as_str().ok_or_else(corrupt)?;
            let name = attempt_name(store, key, id)?;
            history::check_absent(store, INDEX, &name)?;
            let point = store.write(INDEX, &name, revision, &(position as u32), 32)?;
            if let Some(index) = &mut index {
                index.insert_pointer(store, IndexScope::Attempts(key), revision, id, point)?;
            }
        }
        for (index, records) in current.chunks(WIDTH).enumerate() {
            if old.is_some() && previous.chunks(WIDTH).nth(index) == Some(records) {
                continue;
            }
            let page = index as u64;
            let expires = old.and_then(|tree| tree.push_expired_at_revision);
            let mut records = records.to_vec();
            if store.indexed_outcomes {
                let prior = previous.chunks(WIDTH).nth(index).unwrap_or_default();
                let raw = match old.filter(|_| !prior.is_empty()) {
                    Some(tree) => tree.raw_page(store, key, page)?,
                    None => Vec::new(),
                };
                for (offset, record) in records.iter_mut().enumerate() {
                    if prior.get(offset) == Some(record) && offset < raw.len() {
                        *record = raw[offset].clone();
                    } else {
                        stamp(record, revision)?;
                    }
                }
            }
            let (mut height, mut root) = result
                .take()
                .map_or((0, None), |tree| (tree.height, Some(tree.root)));
            while page >= slots(height) {
                height += 1;
                if height > MAX_HEIGHT {
                    return Err(corrupt());
                }
                let mut branch: Branch = Default::default();
                branch[0] = root;
                root = Some(write_branch(store, &path(key, height, 0), revision, &branch, expires)?);
            }
            let root =
                Self::write_path(store, key, revision, height, page, root.as_ref(), &records, expires)?;
            result = Some(Self {
                len,
                height,
                root,
                index: None,
                push_expired_at_revision: expires,
            });
        }
        if let Some(tree) = &mut result {
            tree.len = len;
            tree.index = index;
        }
        Ok(result)
    }

    pub(super) fn indexed_page(
        &self,
        store: &mut Store<'_>,
        key: &str,
        id: &str,
    ) -> Result<Option<(u32, Vec<Value>)>> {
        let name = attempt_name(store, key, id)?;
        let index: u32 = if let Some(index) = &self.index {
            if index.facts != self.len as usize {
                return Err(corrupt());
            }
            let Some(point) = index.lookup_pointer(store, IndexScope::Attempts(key), id)? else {
                history::check_absent(store, INDEX, &name)?;
                return Ok(None);
            };
            store.read(INDEX, &name, &point, 32)?
        } else {
            let Some((revision, bytes)) = store.raw(INDEX, &name, 62)? else {
                // MWG3 only has a hint. It cannot authorize absence.
                return Ok(None);
            };
            store
                .cipher
                .open(Store::scope(INDEX, &name, revision), &bytes, 32)
                .map_err(|_| corrupt())?
        };
        if index >= self.len || self.height > MAX_HEIGHT {
            return Err(corrupt());
        }
        let page = u64::from(index) / WIDTH as u64;
        let records = self.raw_page(store, key, page)?;
        if records
            .get(index as usize % WIDTH)
            .and_then(|record| record["attempt_id"].as_str())
            != Some(id)
        {
            return Err(corrupt());
        }
        Ok(Some((index, records)))
    }

    pub(super) fn projection(&self) -> Result<AttemptProjection> {
        self.root.effective_projection(self.push_expired_at_revision)
    }

    pub(super) fn predates_expiry(&self, record: &Value) -> bool {
        self.push_expired_at_revision.is_some_and(|revision| record[EDIT_REVISION].as_u64().unwrap_or(0) <= revision)
    }

    pub(super) fn expiry_revision(&self) -> Option<u64> {
        self.push_expired_at_revision
    }

    pub(super) fn expire_push(&mut self, revision: u64) {
        self.push_expired_at_revision = Some(revision);
    }

    pub(super) fn effective_record(&self, record: &Value) -> Result<PublicationRecord> {
        effective_record(record, self.push_expired_at_revision)
    }

    pub(super) fn logical_array_bytes(&self) -> Result<usize> {
        self.root.record_bytes.ok_or_else(corrupt)?.checked_add(self.len.saturating_sub(1) as usize).ok_or_else(corrupt)
    }

    pub(super) fn len(&self) -> u32 {
        self.len
    }

    pub(super) fn is_indexed(&self) -> bool {
        self.index.is_some()
    }

    pub(super) fn qualify_index(
        &self,
        store: &mut Store<'_>,
        owner: &str,
        id: &str,
        absent: &str,
    ) -> Result<Value> {
        let name = attempt_name(store, owner, id)?;
        let orphan = attempt_name(store, owner, absent)?;
        let (position, _) = self.indexed_page(store, owner, id)?.ok_or_else(corrupt)?;
        let (revision, _) = store.raw(INDEX, &name, 62)?.ok_or_else(corrupt)?;
        if self.indexed_page(store, owner, absent)?.is_some() {
            return Err(corrupt());
        }
        let mut outcomes = Map::new();
        for case in ["missing", "stale", "substitution", "orphan"] {
            let mut denied = false;
            let rollback: Result<()> = store.sql.transaction(|| {
                match case {
                    "missing" => {
                        store.sql.exec("DELETE FROM marmot_granular WHERE generation=? AND family=? AND name=?",
                            vec![(GENERATION as i64).into(), INDEX.into(), name.as_str().into()])
                            .map_err(|error| error.to_string())?;
                    }
                    "stale" => { store.write(INDEX, &name, revision - 1, &position, 32)?; }
                    "substitution" => { store.write(INDEX, &name, revision, &position.saturating_add(1), 32)?; }
                    "orphan" => { store.write(INDEX, &orphan, revision, &position, 32)?; }
                    _ => return Err(corrupt()),
                }
                let selected = if case == "orphan" { absent } else { id };
                denied = self.indexed_page(store, owner, selected).err().as_deref() == Some(INTEGRITY);
                Err("rollback attempt index qualification".into())
            });
            if rollback.err().as_deref() != Some("rollback attempt index qualification") {
                return Err(corrupt());
            }
            outcomes.insert(case.into(), json!(denied));
        }
        outcomes.insert(
            "presenceRestored".into(),
            json!(self.indexed_page(store, owner, id)?.is_some()),
        );
        outcomes.insert(
            "absenceRestored".into(),
            json!(self.indexed_page(store, owner, absent)?.is_none()),
        );
        Ok(outcomes.into())
    }

    pub(super) fn page(&self, store: &mut Store<'_>, key: &str, page: u64) -> Result<Vec<Value>> {
        self.raw_page(store, key, page)?.iter().map(|record| {
            serde_json::to_value(self.effective_record(record)?).map_err(|_| corrupt())
        }).collect()
    }

    fn raw_page(&self, store: &mut Store<'_>, key: &str, page: u64) -> Result<Vec<Value>> {
        let count = u64::from(self.len).div_ceil(WIDTH as u64);
        if self.height > MAX_HEIGHT || page >= count || count > slots(self.height) {
            return Err(corrupt());
        }
        let mut point = self.root.clone();
        for height in (1..=self.height).rev() {
            let node: Branch = store.read(
                FAMILY,
                &path(key, height, page / slots(height)),
                &point.point,
                BRANCH_LIMIT,
            )?;
            let digit = (page / slots(height - 1) % WIDTH as u64) as usize;
            point = node[digit].clone().ok_or_else(corrupt)?;
        }
        let records: Vec<Value> = store.read(FAMILY, &path(key, 0, page), &point.point, LEAF_LIMIT)?;
        if records.len() != ((self.len as usize - page as usize * WIDTH).min(WIDTH)) {
            return Err(corrupt());
        }
        Ok(records)
    }

    /// Append to just the rightmost page. The caller must be in the same
    /// transaction as the authenticated receipt and authority update.
    pub(super) fn append(
        &mut self,
        store: &mut Store<'_>,
        owner: &str,
        revision: u64,
        mut record: Value,
    ) -> Result<()> {
        let id = record["attempt_id"]
            .as_str()
            .ok_or_else(corrupt)?
            .to_owned();
        if self.index.is_none() || self.indexed_page(store, owner, &id)?.is_some() {
            return Err(corrupt());
        }
        let position = self.len;
        let length = position.checked_add(1).ok_or_else(corrupt)?;
        let page = u64::from(position) / WIDTH as u64;
        let mut records = if position as usize % WIDTH == 0 {
            Vec::new()
        } else {
            self.raw_page(store, owner, page)?
        };
        if store.indexed_outcomes {
            stamp(&mut record, revision)?;
        }
        records.push(record);
        let mut height = self.height;
        let mut root = self.root.clone();
        if page >= slots(height) {
            height += 1;
            if height > MAX_HEIGHT {
                return Err(corrupt());
            }
            let mut branch: Branch = Default::default();
            branch[0] = Some(root);
            let name = path(owner, height, 0);
            history::check_absent(store, FAMILY, &name)?;
            root = write_branch(store, &name, revision, &branch, self.push_expired_at_revision)?;
        }
        let name = attempt_name(store, owner, &id)?;
        let point = store.write(INDEX, &name, revision, &position, 32)?;
        self.index.as_mut().ok_or_else(corrupt)?.insert_pointer(
            store,
            IndexScope::Attempts(owner),
            revision,
            &id,
            point,
        )?;
        self.root = Self::write_path(store, owner, revision, height, page, Some(&root), &records, self.push_expired_at_revision)?;
        self.height = height;
        self.len = length;
        Ok(())
    }

    pub(super) fn replace_indexed(
        &mut self,
        store: &mut Store<'_>,
        key: &str,
        revision: u64,
        index: u32,
        mut records: Vec<Value>,
        mut updated: Value,
    ) -> Result<()> {
        let position = index as usize % WIDTH;
        if records[position]["attempt_id"] != updated["attempt_id"] {
            return Err(corrupt());
        }
        if store.indexed_outcomes {
            stamp(&mut updated, revision)?;
        }
        records[position] = updated;
        self.root = Self::write_path(
            store,
            key,
            revision,
            self.height,
            u64::from(index) / WIDTH as u64,
            Some(&self.root),
            &records,
            self.push_expired_at_revision,
        )?;
        Ok(())
    }

    fn write_path(
        store: &mut Store<'_>,
        key: &str,
        revision: u64,
        height: u8,
        page: u64,
        point: Option<&AttemptLink>,
        records: &[Value],
        expires: Option<u64>,
    ) -> Result<AttemptLink> {
        let name = path(key, height, page / slots(height));
        if point.is_none() {
            history::check_absent(store, FAMILY, &name)?;
        }
        if height == 0 {
            let projection = store.indexed_outcomes.then(|| projection_for_records(records, expires)).transpose()?;
            let record_bytes = store.indexed_outcomes.then(|| records.iter().try_fold(0usize, |total, record| {
                total.checked_add(attempt_bytes(record)?).ok_or_else(corrupt)
            })).transpose()?;
            let point = store.write(FAMILY, &name, revision, &records, LEAF_LIMIT)?;
            return Ok(AttemptLink { point, projection, record_bytes });
        }
        let mut branch: Branch = point
            .map(|point| store.read(FAMILY, &name, &point.point, BRANCH_LIMIT))
            .transpose()?
            .unwrap_or_default();
        let digit = ((page / slots(height - 1)) % WIDTH as u64) as usize;
        branch[digit] = Some(Self::write_path(
            store,
            key,
            revision,
            height - 1,
            page,
            branch[digit].as_ref(),
            records,
            expires,
        )?);
        write_branch(store, &name, revision, &branch, expires)
    }
}
