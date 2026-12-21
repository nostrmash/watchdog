//! Lossless authenticated attempt pages. A leaf retains insertion order so
//! canonical runtime outcome precedence is the same after a reopen.
use super::*;

const FAMILY: &str = "attempt_page";
const INDEX: &str = "attempt_index";
pub(super) const WIDTH: usize = 16;
const LEAF_LIMIT: usize = 256 * 1024;
const BRANCH_LIMIT: usize = 4096;
const MAX_HEIGHT: u8 = 7;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Attempts {
    len: u32,
    height: u8,
    root: Pointer,
}

type Branch = [Option<Pointer>; WIDTH];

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
        Ok(output)
    }

    fn walk(
        store: &mut Store<'_>,
        key: &str,
        height: u8,
        position: u64,
        point: &Pointer,
        length: u32,
        output: &mut Vec<Value>,
    ) -> Result<()> {
        let name = path(key, height, position);
        if height == 0 {
            let expected =
                (u64::from(length).saturating_sub(position * WIDTH as u64)).min(WIDTH as u64);
            let records: Vec<Value> = store.read(FAMILY, &name, point, LEAF_LIMIT)?;
            if records.len() as u64 != expected || records.is_empty() {
                return Err(corrupt());
            }
            output.extend(records);
            return Ok(());
        }
        let children: Branch = store.read(FAMILY, &name, point, BRANCH_LIMIT)?;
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
    ) -> Result<Option<Self>> {
        if current.is_empty() && old.is_none() {
            return Ok(None);
        }
        let len = u32::try_from(current.len()).map_err(|_| corrupt())?;
        if let Some(tree) = old {
            if tree.len as usize != previous.len() || len < tree.len {
                return Err("would remove authoritative attempt evidence".into());
            }
        }
        let mut result = old.cloned();
        let indexed = old.map_or(0, |tree| tree.len as usize);
        for (index, record) in current.iter().enumerate().skip(indexed) {
            let id = record["attempt_id"].as_str().ok_or_else(corrupt)?;
            let name = attempt_name(store, key, id)?;
            if store.raw(INDEX, &name, 62)?.is_some() {
                return Err("attempt identity is already indexed".into());
            }
            store.write(INDEX, &name, revision, &(index as u32), 32)?;
        }
        for (index, records) in current.chunks(WIDTH).enumerate() {
            if old.is_some() && previous.chunks(WIDTH).nth(index) == Some(records) {
                continue;
            }
            let page = index as u64;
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
                root = Some(store.write(
                    FAMILY,
                    &path(key, height, 0),
                    revision,
                    &branch,
                    BRANCH_LIMIT,
                )?);
            }
            let root =
                Self::write_path(store, key, revision, height, page, root.as_ref(), records)?;
            result = Some(Self { len, height, root });
        }
        if let Some(tree) = &mut result {
            tree.len = len;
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
        let Some((revision, bytes)) = store.raw(INDEX, &name, 62)? else {
            // The SQL hint cannot authenticate absence. Older rows and
            // unknown outcomes use the canonical full-evidence path.
            return Ok(None);
        };
        let index: u32 = store
            .cipher
            .open(Store::scope(INDEX, &name, revision), &bytes, 32)
            .map_err(|_| corrupt())?;
        if index >= self.len || self.height > MAX_HEIGHT {
            return Err(corrupt());
        }
        let page = u64::from(index) / WIDTH as u64;
        let mut point = self.root.clone();
        for height in (1..=self.height).rev() {
            let node: Branch = store.read(
                FAMILY,
                &path(key, height, page / slots(height)),
                &point,
                BRANCH_LIMIT,
            )?;
            let digit = (page / slots(height - 1) % WIDTH as u64) as usize;
            point = node[digit].clone().ok_or_else(corrupt)?;
        }
        let records: Vec<Value> = store.read(FAMILY, &path(key, 0, page), &point, LEAF_LIMIT)?;
        if records
            .get(index as usize % WIDTH)
            .and_then(|record| record["attempt_id"].as_str())
            != Some(id)
            || records.len() != ((self.len as usize - page as usize * WIDTH).min(WIDTH))
        {
            return Err(corrupt());
        }
        Ok(Some((index, records)))
    }

    pub(super) fn replace_indexed(
        &mut self,
        store: &mut Store<'_>,
        key: &str,
        revision: u64,
        index: u32,
        mut records: Vec<Value>,
        updated: Value,
    ) -> Result<()> {
        let position = index as usize % WIDTH;
        if records[position]["attempt_id"] != updated["attempt_id"] {
            return Err(corrupt());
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
        )?;
        Ok(())
    }

    fn write_path(
        store: &mut Store<'_>,
        key: &str,
        revision: u64,
        height: u8,
        page: u64,
        point: Option<&Pointer>,
        records: &[Value],
    ) -> Result<Pointer> {
        let name = path(key, height, page / slots(height));
        if height == 0 {
            return store.write(FAMILY, &name, revision, &records, LEAF_LIMIT);
        }
        let mut branch: Branch = point
            .map(|point| store.read(FAMILY, &name, point, BRANCH_LIMIT))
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
        )?);
        store.write(FAMILY, &name, revision, &branch, BRANCH_LIMIT)
    }
}
