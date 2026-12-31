// Archive-only replacements are appended to the shared operational overlay.
use cgka_traits::storage::MessageStorage;

impl MemoryMdkStorage {
    pub fn take_probe_import_messages(&self) -> StorageResult<Vec<MessageRecord>> {
        self.mutate(|state| {
            if state.message_overlay.is_some() {
                return Err(StorageError::Backend(
                    "cannot import from an existing granular ledger".into(),
                ));
            }
            Ok(std::mem::take(&mut state.messages))
        })
    }

    pub fn bind_message_ledger(
        &self, group: GroupId, count: usize, last: u64, has_cutover: bool,
    ) -> StorageResult<()> {
        self.bind_live_message_ledger([(group, count)], last)?;
        self.mutate(|state| {
            state.message_overlay.as_mut().expect("bound ledger").has_cutover = has_cutover;
            Ok(())
        })
    }

    pub fn probe_message_ledger_bound(&self) -> StorageResult<bool> {
        self.message_ledger_bound()
    }

    pub fn probe_stage_supersession(
        &self,
        group: &GroupId,
        welcome: &MessageId,
        before_epoch: u64,
        discard_fork: bool,
    ) -> StorageResult<bool> {
        let staged = self.mutate(|state| {
            let Some(overlay) = state.message_overlay.as_mut() else {
                return Ok(false);
            };
            if !overlay.groups.contains_key(group.as_slice())
                || overlay.has_cutover
                || overlay.cutover.is_some()
                || !overlay.changes.is_empty()
                || state.message_read_depth > 0
                || discard_fork != (before_epoch == u64::MAX)
            {
                return Err(StorageError::Backend(
                    "invalid replacement cutover scope or ordering".into(),
                ));
            }
            // Every previously cached point belongs to the old effective view.
            overlay.points.clear();
            overlay.cutover = Some(SupersessionDraft {
                group: None,
                welcome: welcome.clone(),
                before_epoch,
                discard_fork,
            });
            Ok(true)
        });
        if staged.is_err() {
            self.shared.probe_trace.refuse()?;
        }
        staged
    }

    pub fn probe_supersession_draft(&self) -> StorageResult<Option<SupersessionDraft>> {
        Ok(self
            .lock()?
            .state
            .message_overlay
            .as_ref()
            .and_then(|overlay| overlay.cutover.clone()))
    }

    pub fn message_releases(&self) -> StorageResult<Vec<MessageRecord>> {
        self.require_probe_coverage()?;
        let bag = self.lock()?;
        let overlay = bag
            .state
            .message_overlay
            .as_ref()
            .ok_or_else(|| StorageError::Backend("message ledger was not bound".into()))?;
        Ok(overlay
            .released
            .iter()
            .filter(|row| {
                overlay
                    .changes
                    .get(row.id.as_slice())
                    .is_some_and(|change| change.current.is_none())
            })
            .cloned()
            .collect())
    }

    pub(super) fn scoped_message_release(&self, row: &MessageRecord) -> StorageResult<()> {
        if self
            .scoped_message_point(&row.id)?
            .as_ref()
            .is_none_or(|(_, stored)| stored != row)
        {
            return self
                .refuse_message_operation("release does not match the retained message record");
        }
        self.scoped_message_delete(&row.id)?;
        self.mutate(|state| {
            state
                .message_overlay
                .as_mut()
                .expect("active message overlay")
                .released
                .push(row.clone());
            Ok(())
        })
    }

    pub(super) fn scoped_message_delete(&self, id: &MessageId) -> StorageResult<()> {
        self.with_transaction(|store| {
            match store.scoped_message_write(id, None) {
                Ok(()) | Err(StorageError::NotFound) => (),
                Err(error) => return Err(error),
            }
            store.delete_pending_application_events(std::slice::from_ref(id))
        })
    }

}
