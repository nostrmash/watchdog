//! Bounded copying of a retained group's authenticated arrival tree.
use super::*;
use marmot_worker_runtime::OrderedMessage;

#[derive(Clone, Serialize, Deserialize)]
#[serde(transparent)]
pub(in super::super) struct ImageMessages(Ledger);

pub(in super::super) struct ImagePage {
    pub(in super::super) rows: Vec<OrderedMessage>,
    pub(in super::super) through: u64,
    pub(in super::super) complete: bool,
}

pub(in super::super) const RESTORE_CONFLICT: &str = "retained image no longer owns an exclusive message identity";

impl MessageRoot {
    pub(in super::super) fn image_source(&self, group: &GroupId) -> Result<String> {
        let source = self.groups.get(&hex::encode(group.as_slice()));
        Ok(digest(&serde_json::to_vec(&source).map_err(display)?))
    }

    pub(in super::super) fn image_page(&self, store: &mut super::super::super::Store<'_>, revision: u64,
        group: &GroupId, after: u64) -> Result<ImagePage> {
        let Some(ledger) = self.groups.get(&hex::encode(group.as_slice())) else {
            return Ok(ImagePage { rows: Vec::new(), through: 0, complete: true });
        };
        let owner = ledger.owner(&store.cipher, group)?;
        let mut adapter = Store { inner: store.scoped_records(), revision, remaining: Some(READ_BYTES),
            cache: None, selected_group: Some(&owner) };
        let page = ledger.image_page(&mut adapter, group, after)?;
        self.verify(&mut adapter, &page.selection.records)?;
        store.trace.merge_records(adapter.inner.trace);
        Ok(ImagePage { rows: page.selection.records, through: page.through, complete: !page.selection.more })
    }
}

impl ImageMessages {
    pub(in super::super) fn new(namespace: u64) -> Self {
        Self(Ledger::namespaced(namespace))
    }

    pub(in super::super) fn namespace(&self) -> u64 {
        self.0.namespace()
    }

    pub(in super::super) fn len(&self) -> usize {
        self.0.len()
    }

    pub(in super::super) fn append(&mut self, store: &mut super::super::super::Store<'_>, revision: u64,
        group: &GroupId, page: ImagePage) -> Result<()> {
        let owner = self.0.owner(&store.cipher, group)?;
        let mut adapter = Store { inner: store.scoped_records(), revision, remaining: None,
            cache: None, selected_group: Some(&owner) };
        let next = i64::try_from(revision).map_err(|_| corrupt())?;
        for (ordinal, row) in page.rows {
            if ordinal <= self.0.last() || ordinal > page.through || &row.group_id != group {
                return Err(corrupt());
            }
            self.0.edit(&mut adapter, next, group, ordinal, None, Some(&row))?;
            self.0.advance_to(ordinal)?;
        }
        store.trace.merge_records(adapter.inner.trace);
        Ok(())
    }

    pub(in super::super) fn drain(&mut self, store: &mut super::super::super::Store<'_>, revision: u64, group: &GroupId) -> Result<bool> {
        let owner = self.0.owner(&store.cipher, group)?;
        let mut adapter = Store { inner: store.scoped_records(), revision, remaining: Some(READ_BYTES),
            cache: None, selected_group: Some(&owner) };
        let next = i64::try_from(revision).map_err(|_| corrupt())?;
        for (ordinal, row) in self.0.terminal_page(&mut adapter, group)? {
            self.0.edit(&mut adapter, next, group, ordinal, Some(&row.id), None)?;
        }
        store.trace.merge_records(adapter.inner.trace);
        Ok(self.0.len() == 0)
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in super::super) struct RestoreMessages {
    messages: ImageMessages,
    identities: IdIndex,
    deferred: Option<DeferredPointer>,
}

impl ImageMessages {
    pub(in super::super) fn read_page(&self, store: &mut super::super::super::Store<'_>, revision: u64,
        group: &GroupId, after: u64) -> Result<ImagePage> {
        let owner = self.0.owner(&store.cipher, group)?;
        let mut adapter = Store { inner: store.scoped_records(), revision, remaining: Some(READ_BYTES),
            cache: None, selected_group: Some(&owner) };
        let page = self.0.image_page(&mut adapter, group, after)?;
        store.trace.merge_records(adapter.inner.trace);
        Ok(ImagePage { rows: page.selection.records, through: page.through, complete: !page.selection.more })
    }
}

impl RestoreMessages {
    pub(in super::super) fn new(namespace: u64) -> Self {
        Self { messages: ImageMessages::new(namespace), identities: IdIndex::default(), deferred: None }
    }

    pub(in super::super) fn namespace(&self) -> u64 {
        self.messages.namespace()
    }

    pub(in super::super) fn len(&self) -> usize {
        self.messages.len()
    }

    pub(in super::super) fn preview(&self, reader: &Reader, group: &GroupId) -> Result<()> {
        let tag = hex::encode(group.as_slice());
        let mut reader = reader.0.borrow_mut();
        reader.selected_group = self.messages.0.owner(&reader.cipher, group)?;
        reader.root.groups.insert(tag.clone(), self.messages.0.clone());
        reader.root.restored_ids.insert(tag.clone(), self.identities.clone());
        match &self.deferred {
            Some(deferred) => { reader.root.deferred.insert(tag, deferred.clone()); }
            None => { reader.root.deferred.remove(&tag); }
        }
        reader.cache = ReadCache::default();
        Ok(())
    }

    pub(in super::super) fn owns(&self, store: &mut super::super::super::Store<'_>, revision: u64, id: &MessageId) -> Result<bool> {
        let mut adapter = Store { inner: store.scoped_records(), revision, remaining: Some(READ_BYTES),
            cache: None, selected_group: None };
        let found = self.identities.find_in(&mut adapter, IndexKind::Restored(self.namespace()), id)?.is_some();
        store.trace.merge_records(adapter.inner.trace);
        Ok(found)
    }

    pub(in super::super) fn append(&mut self, live: &MessageRoot, store: &mut super::super::super::Store<'_>,
        revision: u64, group: &GroupId, page: ImagePage) -> Result<()> {
        let tag = hex::encode(group.as_slice());
        let namespace = self.namespace();
        let active = live.groups.get(&tag);
        let owner = active.map(|ledger| ledger.owner(&store.cipher, group)).transpose()?;
        let mut adapter = Store { inner: store.scoped_records(), revision, remaining: Some(READ_BYTES),
            cache: None, selected_group: owner.as_deref() };
        let next = i64::try_from(revision).map_err(|_| corrupt())?;
        let mut deferred = None;
        for (ordinal, row) in &page.rows {
            if row.group_id != *group || *ordinal > live.last
                || live.identity(&mut adapter, &row.id)?.is_some_and(|at| at.group != *group || at.ordinal != *ordinal)
                || active.and_then(|ledger| (ledger.last() >= *ordinal).then_some(ledger))
                    .map(|ledger| ledger.point(&mut adapter, group, *ordinal)).transpose()?.flatten()
                    .is_some_and(|old| old.id != row.id)
            {
                return Err(RESTORE_CONFLICT.into());
            }
            self.identities.edit_in(&mut adapter, IndexKind::Restored(namespace), next, &row.id, None,
                Some(location(*ordinal, row)))?;
            if row.state == MessageState::PeelDeferred {
                let rows = match &mut deferred {
                    Some(rows) => rows,
                    empty => empty.insert(match &self.deferred {
                        Some(pointer) => MessageRoot::deferred_rows(&mut adapter, &tag, namespace, pointer)?,
                        None => BTreeMap::new(),
                    }),
                };
                if rows.insert(*ordinal, DeferredRow::from(row)).is_some() {
                    return Err(corrupt());
                }
            }
        }
        if let Some(rows) = deferred {
            let key = MessageRoot::deferred_key(&adapter.inner.cipher, &tag, namespace)?;
            let body = adapter.inner.write(DEFERRED, &key, revision, &rows, LIMIT)?;
            self.deferred = Some(DeferredPointer::Counted { body, rows: rows.len(), payload_bytes: deferred_payload_bytes(&rows)? });
        }
        store.trace.merge_records(adapter.inner.trace);
        self.messages.append(store, revision, group, page)
    }

    pub(in super::super) fn discard(&mut self, store: &mut super::super::super::Store<'_>, revision: u64,
        group: &GroupId) -> Result<bool> {
        let owner = self.messages.0.owner(&store.cipher, group)?;
        let mut adapter = Store { inner: store.scoped_records(), revision, remaining: Some(READ_BYTES),
            cache: None, selected_group: Some(&owner) };
        let next = i64::try_from(revision).map_err(|_| corrupt())?;
        let namespace = self.namespace();
        for (ordinal, row) in self.messages.0.terminal_page(&mut adapter, group)? {
            self.identities.edit_in(&mut adapter, IndexKind::Restored(namespace), next,
                &row.id, Some(&location(ordinal, &row)), None)?;
            self.messages.0.edit(&mut adapter, next, group, ordinal, Some(&row.id), None)?;
        }
        let done = self.messages.len() == 0;
        if done && self.deferred.take().is_some() {
            let tag = hex::encode(group.as_slice());
            let key = MessageRoot::deferred_key(&adapter.inner.cipher, &tag, namespace)?;
            adapter.remove_ledger_row(&format!("{DEFERRED}/{key}"))?;
        }
        store.trace.merge_records(adapter.inner.trace);
        Ok(done)
    }
}

impl MessageRoot {
    pub(in super::super) fn restore_cleanup_pending(&self, group: &GroupId) -> bool {
        self.retired.contains_key(&hex::encode(group.as_slice()))
    }

    pub(in super::super) fn install_image(&mut self, store: &mut super::super::super::Store<'_>, revision: u64,
        group: &GroupId, prepared: RestoreMessages) -> Result<()> {
        let tag = hex::encode(group.as_slice());
        if self.is_detached(group) || self.restore_cleanup_pending(group) {
            return Err("another restore still owns detached message records".into());
        }
        let RestoreMessages { messages: ImageMessages(mut restored), identities, deferred } = prepared;
        if let Some(mut old) = self.groups.remove(&tag) {
            if restored.namespace() == old.namespace() {
                return Err(corrupt());
            }
            restored.inherit_audit(&mut old);
            let identities = self.restored_ids.remove(&tag);
            if self.deferred.remove(&tag).is_some() {
                let key = Self::deferred_key(&store.cipher, &tag, old.namespace())?;
                store.sql.exec("DELETE FROM marmot_granular WHERE generation = ? AND family = ? AND name = ?",
                    vec![(GENERATION as i64).into(), DEFERRED.into(), key.into()]).map_err(display)?;
            }
            if old.len() != 0 {
                self.retired.insert(tag.clone(), DetachedGroup { revision, ledger: old, transport_after: None, identities });
            }
        }
        if let Some(deferred) = deferred {
            self.deferred.insert(tag.clone(), deferred);
        }
        self.restored_ids.insert(tag.clone(), identities);
        self.groups.insert(tag, restored);
        Ok(())
    }
}
