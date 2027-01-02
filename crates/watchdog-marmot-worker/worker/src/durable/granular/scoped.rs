//! Revision-fenced protocol and receipt changes. A scoped transaction opens
//! the protocol and selected receipt independently. Directory pointers outside
//! the change set are carried forward by the authority head.

use super::*;

mod live_messages;
mod retained;
#[cfg(mdk_selected_queries)]
pub(in crate::durable) use retained::{ingest_direct, ingest_sync, recover, rejoin, retained_sync_metadata};
#[cfg(all(mdk_selected_queries, marmot_compatible_reader))]
pub(in crate::durable) use retained::retained_migration;
pub(in crate::durable) use retained::retained_rehearsal;
pub(super) use retained::{retire_source_archive, source_archive};
use marmot_worker_runtime::{
    apply_message_receipt, apply_network_attempt, apply_trigger_receipt, set_push_outcome,
    stage_message_receipt, stage_network_attempt, stage_trigger_receipt, welcome_event_ids,
    AttemptIdentity, AttemptStart, PublicationRecord, KEY_PACKAGE_OPERATION, KEY_PACKAGE_RECOVERY,
};

pub(in crate::durable) struct ScopedAccount<'a> {
    store: Store<'a>,
    row: &'a Row,
    key: [u8; 32],
    project: &'a str,
    head: Head,
    read_only_publication: Option<String>,
}

enum PublicationChange {
    Receipt(ReceiptEdit),
    Admit(PreparedPublication),
}

struct ReceiptEdit {
    slot: usize,
    page: Page,
    entry: Entry,
    material: Map<String, Value>,
    current: PreparedPublication,
    evidence: ReceiptEvidence,
    was_retirable: bool,
    was_unresolved: bool,
    allow_trigger_change: bool,
}

pub(in crate::durable) struct ScopedPush<'a> {
    account: ScopedAccount<'a>,
    edit: ReceiptEdit,
    reader: Option<live_messages::Reader>,
}

impl ScopedPush<'_> {
    pub(in crate::durable) async fn select_tokens(&self, session: &Session) -> Result<Vec<marmot_worker_runtime::StoredWake>> {
        let select = || session.select_push_tokens(&self.edit.current.group_id).map_err(|error| error.to_string());
        if let Some(reader) = &self.reader {
            reader.run(session, async { select() }).await
        } else {
            select()
        }
    }

    pub(in crate::durable) fn settled(&self) -> bool {
        self.edit.settled()
    }

    pub(in crate::durable) fn network_attempts(&mut self, event_id: &str) -> Result<Option<usize>> {
        let ReceiptEvidence::IndexedPush { previous, .. } = &self.edit.evidence else { return Ok(None); };
        let tree = previous.attempts.as_ref().ok_or_else(corrupt)?;
        let outcomes = previous.outcomes.as_ref().ok_or_else(corrupt)?;
        let proof = outcomes.event(&mut self.account.store, &self.edit.entry.key, event_id, tree.len())?;
        Ok(Some(proof.map_or(0, |proof| proof.event.network_attempts as usize)))
    }

    pub(in crate::durable) fn stage_targets(&mut self, changes: &[PushTargetEdit]) -> bool {
        if let ReceiptEvidence::IndexedPush { edits, .. } = &mut self.edit.evidence {
            edits.extend_from_slice(changes);
            return true;
        }
        false
    }

    pub(in crate::durable) fn expire(mut self, now: u64) -> Result<()> {
        self.edit.expire(now);
        self.account.commit(None, Some(PublicationChange::Receipt(self.edit)), None)?;
        Ok(())
    }

    pub(in crate::durable) fn commit(mut self, session: &Session) -> Result<Trace> {
        let mut rows = session
            .storage()
            .publications()
            .map_err(|error| error.to_string())?;
        let row = rows.pop().ok_or_else(corrupt)?;
        if !rows.is_empty() || row.alert_id != self.edit.current.alert_id {
            return Err(corrupt());
        }
        self.edit.current = row;
        self.account.commit(None, Some(PublicationChange::Receipt(self.edit)), None)
    }
}

enum ReceiptEvidence {
    Point {
        acceptance: AttemptAcceptance,
        prior: AttemptVersion,
        change: Option<PublicationRecord>,
        push_outcomes: Option<PointOutcomes>,
        previous_logical_bytes: usize,
    },
    IndexedPush {
        previous: Receipt,
        edits: Vec<PushTargetEdit>,
        expire: bool,
    },
    CompleteSelected(Receipt),
}

struct PointOutcomes {
    index: Option<outcomes::Outcomes>,
    inline: BTreeMap<String, outcomes::EventOutcome>,
    summary: outcomes::OutcomeSummary,
    proof: Option<outcomes::EventProof>,
    change: Option<outcomes::EventOutcome>,
}

impl PointOutcomes {
    fn open(
        saved: Option<outcomes::Outcomes>,
        attempts: &AttemptVersion,
        has_push: bool,
    ) -> Result<Self> {
        let (index, inline, summary) = match attempts {
            AttemptVersion::Indexed { .. } => {
                let index = saved.ok_or_else(corrupt)?;
                index.validate()?;
                let summary = index.summary.clone();
                (Some(index), BTreeMap::new(), summary)
            }
            AttemptVersion::Inline { records, .. } => {
                let inline = outcomes::Outcomes::from_records(records)?;
                let summary = outcomes::OutcomeSummary::from_events(&inline)?;
                if let Some(saved) = saved {
                    saved.validate()?;
                    if !inline.is_empty() || saved.summary != summary {
                        return Err(corrupt());
                    }
                }
                (None, inline, summary)
            }
        };
        if (summary.tally.targets > 0) != has_push
            || summary.tally.targets > attempts.len()
            || summary
                .first_accepted
                .as_ref()
                .is_some_and(|(index, _)| *index as usize >= attempts.len())
        {
            return Err(corrupt());
        }
        Ok(Self {
            index,
            inline,
            summary,
            proof: None,
            change: None,
        })
    }

    fn lookup(
        &self,
        store: &mut Store<'_>,
        owner: &str,
        event: &str,
        len: u32,
    ) -> Result<(Option<outcomes::EventProof>, Option<outcomes::EventOutcome>)> {
        if let Some(index) = &self.index {
            let proof = index.event(store, owner, event, len)?;
            let previous = proof.as_ref().map(|proof| proof.event.clone());
            Ok((proof, previous))
        } else {
            Ok((None, self.inline.get(event).cloned()))
        }
    }

    fn observe(
        &mut self,
        proof: Option<outcomes::EventProof>,
        previous: Option<outcomes::EventOutcome>,
        position: u32,
        attempt: &PublicationRecord,
        appended: bool,
    ) -> Result<()> {
        let next =
            outcomes::EventOutcome::observe(previous.clone(), position, attempt.clone(), appended)?;
        self.summary.change(previous.as_ref(), &next)?;
        self.proof = proof;
        self.change = Some(next);
        Ok(())
    }

    fn persist(
        mut self,
        store: &mut Store<'_>,
        owner: &str,
        rev: u64,
        inline: Option<&[Value]>,
    ) -> Result<outcomes::Outcomes> {
        let index = if let Some(mut index) = self.index.take() {
            if let Some(next) = self.change {
                index.put(store, owner, rev, self.proof, next)?;
            }
            index
        } else {
            outcomes::Outcomes::write_complete(
                store,
                owner,
                rev,
                None,
                &[],
                inline.ok_or_else(corrupt)?,
            )?
        };
        if index.summary != self.summary {
            return Err(corrupt());
        }
        Ok(index)
    }
}

enum AttemptVersion {
    Inline {
        records: Vec<Value>,
        position: Option<usize>,
    },
    Indexed {
        tree: attempts::Attempts,
        located: Option<(u32, Vec<Value>)>,
    },
}

impl AttemptVersion {
    fn selected(&self) -> Option<&Value> {
        match self {
            Self::Inline { records, position } => position.map(|pos| &records[pos]),
            Self::Indexed { located, .. } => located
                .as_ref()
                .map(|(pos, records)| &records[*pos as usize % attempts::WIDTH]),
        }
    }

    fn previous_record(&self) -> Result<Option<PublicationRecord>> {
        self.selected().map(|value| match self {
            Self::Inline { .. } => serde_json::from_value(value.clone()).map_err(|_| corrupt()),
            Self::Indexed { tree, .. } => tree.effective_record(value),
        }).transpose()
    }

    fn cutoff_closes_receipt(&self, outcome: &str) -> bool {
        let Self::Indexed { tree, .. } = self else { return false; };
        match self.selected() {
            Some(record) => outcome != "relay_accepted" && tree.predates_expiry(record),
            None => tree.expiry_revision().is_some(),
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Inline { records, .. } => records.len(),
            Self::Indexed { tree, .. } => tree.len() as usize,
        }
    }

    fn position(&self) -> Result<u32> {
        match self {
            Self::Inline { position, records } => {
                u32::try_from(position.unwrap_or(records.len())).map_err(|_| corrupt())
            }
            Self::Indexed { tree, located } => {
                Ok(located.as_ref().map_or_else(|| tree.len(), |(pos, _)| *pos))
            }
        }
    }

    fn persist(
        self,
        store: &mut Store<'_>,
        owner: &str,
        revision: u64,
        change: Option<Value>,
        push_outcomes: Option<PointOutcomes>,
    ) -> Result<(Option<attempts::Attempts>, Option<outcomes::Outcomes>)> {
        match self {
            Self::Inline {
                mut records,
                position,
            } => {
                if let Some(change) = change {
                    if let Some(position) = position {
                        records[position] = change;
                    } else {
                        records.push(change);
                    }
                }
                let index = push_outcomes
                    .map(|outcomes| outcomes.persist(store, owner, revision, Some(&records)))
                    .transpose()?;
                let attempts =
                    attempts::Attempts::write(store, owner, revision, None, &[], &records, true)?;
                Ok((attempts, index))
            }
            Self::Indexed { mut tree, located } => {
                if let Some(change) = change {
                    if let Some((pos, records)) = located {
                        tree.replace_indexed(store, owner, revision, pos, records, change)?;
                    } else {
                        tree.append(store, owner, revision, change)?;
                    }
                }
                let index = push_outcomes
                    .map(|outcomes| outcomes.persist(store, owner, revision, None))
                    .transpose()?;
                Ok((Some(tree), index))
            }
        }
    }
}

struct ScopedMigration<'account, 'storage> {
    scope: &'account mut ScopedAccount<'storage>,
    test_pending: Option<bool>,
}

impl commands::MigrationEvidence for ScopedMigration<'_, '_> {
    fn test_pending(&mut self, _session: &Session, _operation: &str) -> Result<bool> {
        Ok(self.test_pending == Some(true))
    }

    fn test_accepted(&mut self, session: &Session, operation: &str, target: &GroupId) -> Result<bool> {
        if let Some(pending) = self.test_pending {
            let row = session.storage().publication(operation).map_err(|error| error.to_string())?.ok_or_else(corrupt)?;
            Ok(&row.group_id == target && row.message_phase == "relay_accepted"
                && row.push_phase == "relay_accepted" && !pending)
        } else {
            commands::accepted_retired_migration_test(session, operation, target)
        }
    }

    fn target_ready(&mut self, session: &Session, saved: &ConversationMigration, target: &GroupId) -> Result<bool> {
        let evidence = self.scope.publication_readiness(session, None)?;
        let welcome = evidence.welcomes.get(&saved.target_group).map(commands::WelcomeEvidence::admission);
        let view = session.onboarding_with_welcome(&saved.target_group, welcome).map_err(|error| error.to_string())?;
        migration_target_ready_with_onboarding(session, saved, target, &view)
    }

    fn source_pending(&mut self, _session: &Session, source: &str) -> Result<bool> {
        self.scope.has_unsettled_group_publication(source)
    }
}

impl<'a> ScopedAccount<'a> {
    pub(super) fn has_unsettled_group_publication(&mut self, group: &str) -> Result<bool> {
        // The authenticated directory limits the scan to 128 metadata
        // entries. Open preparations one at a time only for unresolved rows.
        for index in 0..PAGES {
            let page = self.store.page(&self.head, index)?;
            for entry in page.into_iter().flatten().filter(|entry| entry.unresolved_since.is_some()) {
                let material = self.store.preparation_metadata(&entry)?;
                preparation_schema(&material)?;
                let owner: GroupId = serde_json::from_value(material["group_id"].clone()).map_err(|_| corrupt())?;
                if hex::encode(owner.as_slice()) == group {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub(in crate::durable) fn open_operational(
        sql: &'a AccountSql, key: [u8; 32], project: &'a str, row: &'a Row, allow_loopback: bool,
    ) -> Result<Option<Self>> {
        if !retained_runtime(row, allow_loopback) {
            return Self::open(sql, key, project, row);
        }
        let mut store = Store::new(sql, &key, project, row)?;
        let head = store.retained_rehearsal_head(row)?;
        Ok(Some(Self {store, row, key, project, head, read_only_publication:None}))
    }

    pub(in crate::durable) fn open(
        sql: &'a AccountSql,
        key: [u8; 32],
        project: &'a str,
        row: &'a Row,
    ) -> Result<Option<Self>> {
        if !row.sealed.starts_with(INDEXED_MAGIC) && !row.sealed.starts_with(OUTCOMES_MAGIC) {
            return Ok(None);
        }
        let mut store = Store::new(sql, &key, project, row)?;
        let head = store.head(row)?;
        Ok(Some(Self {
            store,
            row,
            key,
            project,
            head,
            read_only_publication: None,
        }))
    }

    pub(in crate::durable) fn supports_scoped_publications(&self) -> bool {
        self.head.indexed_outcomes
    }

    /// Chat, self-update and KeyPackage commands check existing identities
    /// against their preparation and receipt. Creating a publication uses
    /// protocol state and authenticated absence. Neither decision uses the
    /// selected or unrelated historical attempt arrays.
    pub(in crate::durable) async fn prepare_publication(
        mut self, command: &Command, allow_loopback: bool,
    ) -> std::result::Result<Gate, GateFailure> {
        let key_package = matches!(command.op.as_str(), "key_package" | "maintain");
        let ids = if key_package {
            vec![KEY_PACKAGE_OPERATION, KEY_PACKAGE_RECOVERY]
        } else {
            vec![command.operation_id.as_deref().or(command.operation_id_camel.as_deref())
                .ok_or("operationId is required")?]
        };
        let mut existing = Vec::new();
        let mut history = Vec::new();
        for operation in &ids {
            let (active, retired) = find_operation(
                &mut self.store, self.row, &self.head, self.project, &self.key, operation,
            ).map_err(GateFailure::at(Stage::VerifyHistory))?;
            if let Some((slot, page)) = active {
                let entry = page[slot % WIDTH].as_ref().ok_or_else(corrupt)?;
                let publication = self.preparation_and_receipt(entry, operation)
                    .map_err(GateFailure::at(Stage::OpenAccount))?;
                existing.push(publication);
            }
            history.push((*operation, retired));
        }
        let empty = existing.is_empty();
        if self.head.retained_images.is_some() {
            let group = if key_package {
                GroupId::new(Vec::new())
            } else if command.op == "deliver" {
                match existing.first().map(|row| row.group_id.clone())
                    .or_else(|| history.first().and_then(|(_, fact)| fact.as_ref()).map(|fact| fact.group_id.clone()))
                {
                    Some(group) => group,
                    None => {
                        let binding = self.store.retained_sync_state(self.row, &self.head)?.binding;
                        decode_group(binding.group_id_hex)?
                    }
                }
            } else {
                decode_group(command.group_id_hex.clone().or(command.group_id_hex_camel.clone()))?
            };
            let fresh = !key_package && empty && history.iter().all(|(_, fact)| fact.is_none());
            let (session, directories) = retained::open_publication_view(&mut self, &group, existing, fresh)
                .map_err(GateFailure::at(Stage::Admit))?;
            let reader = directories.reader()?;
            return reader.enter(&session, self.finish_preparation(&session, command, allow_loopback, ids, history, empty,
                Some(retained::ProtocolWrite::Update(directories)))).await?;
        }
        let session = self.store.open_protocol(self.row, &self.head, &self.key, self.project, existing)
            .map_err(GateFailure::at(Stage::OpenAccount))?;
        self.finish_preparation(&session, command, allow_loopback, ids, history, empty, None).await
    }

    async fn finish_preparation(
        self, session: &Session, command: &Command, allow_loopback: bool, ids: Vec<&str>,
        history: Vec<(&str, Option<OperationTombstone>)>, empty: bool, retained: Option<retained::ProtocolWrite>,
    ) -> std::result::Result<Gate, GateFailure> {
        verify_configured_identity(session, command).map_err(GateFailure::at(Stage::AuthorizeConversation))?;
        for (operation, retired) in history {
            session.storage().consult_history(operation, retired).map_err(|error| error.to_string())?;
        }
        let response = match dispatch(session, self.project, allow_loopback, command).await {
            Err(refusal) if refusal.mwg5_refusal_progress && retained.is_none() => {
                if command.fault.as_deref() == Some("before_store") {
                    return Err("crash_injected:before_store".into());
                }
                // Persist only canonical protocol changes. The scheduler retries
                // the same operation through normal admission on a later turn.
                self.commit_protocol_with_fault(session, command.fault.as_deref())
                    .map_err(GateFailure::at(Stage::PersistAdmission))?;
                return Err(refusal);
            }
            result => result?,
        };
        if command.fault.as_deref() == Some("before_store") {
            return Err("crash_injected:before_store".into());
        }
        let mut trace = None;
        if empty && response["retired"] != true {
            let mut journal = session.storage().publications().map_err(|error| error.to_string())?;
            let kind = match command.op.as_str() {
                "key_package" | "maintain" => "key_package",
                "self_update" => "self_update",
                _ => "chat",
            };
            let publication = journal.pop().filter(|row| ids.contains(&row.alert_id.as_str())
                && response["operationId"] == row.alert_id
                && row.operation_kind == kind && row.publications.is_empty()).ok_or_else(corrupt)?;
            if !journal.is_empty() {
                return Err(corrupt().into());
            }
            trace = Some(self.commit_protocol_change(Some(session), Some(PublicationChange::Admit(publication)), command.fault.as_deref(), retained)
                .map_err(GateFailure::at(Stage::PersistAdmission))?);
        }
        if command.fault.as_deref() == Some("after_store") {
            return Ok(Gate { response: json!({"ok":false}), publish: None, pull: None, hide: true, follow_push: false });
        }
        let mut gate = publication_gate(session, command, response, allow_loopback)?;
        if allow_loopback {
            if let Some(trace) = trace {
                gate.response["trace"] = json!(trace);
            }
        }
        Ok(gate)
    }

    /// Roster transitions require either the retained Welcome or the target
    /// test preparation. Canonical intent changes use authenticated directory
    /// presence, independently of this read-only selected publication view.
    #[cfg(mdk_selected_queries)]
    pub(in crate::durable) async fn retained_roster_targets(
        &mut self, operation: &str, roster: &[String],
    ) -> Result<(Vec<String>, Vec<String>)> {
        let binding = self.store.retained_sync_state(self.row, &self.head)?.binding;
        let group = decode_group(binding.group_id_hex)?;
        let (session, directories) = retained::open_view(self, &group)?;
        let recipients = directories.reader()?.run(&session, async {
            session.roster_package_recipients(operation, roster).map_err(|error| error.to_string())
        }).await?;
        Ok((recipients, binding.relays))
    }

    pub(in crate::durable) async fn roster(
        mut self, command: &Command, allow_loopback: bool,
    ) -> std::result::Result<Gate, GateFailure> {
        let operation = command.operation_id.clone().or(command.operation_id_camel.clone())
            .ok_or("operationId is required")?;
        let (selected, kind, may_admit) = match command.op.as_str() {
            "roster_prepare" => (Some(marmot_worker_runtime::roster_welcome_id(&operation)), "welcome", true),
            "roster_test" => (Some(marmot_worker_runtime::roster_test_id(&operation)), "chat", true),
            "roster_commit" => (Some(marmot_worker_runtime::roster_test_id(&operation)), "chat", false),
            "roster_cancel" => (None, "", false),
            _ => return Err(corrupt().into()),
        };
        #[cfg(mdk_selected_queries)]
        let (group, creation) = if self.head.retained_images.is_some() {
            let state = retained::sync_metadata(&mut self, command)?;
            let source = state.binding.group_id_hex.ok_or("no active roster conversation")?;
            let source_id = decode_group(Some(source.clone()))?;
            if command.op == "roster_prepare" && !state.binding.roster_transitions.contains_key(&operation) {
                let (view, directories) = retained::open_view(&mut self, &source_id)?;
                let profile = directories.reader()?.run(&view, async {
                    view.conversation_profile(&source_id).map_err(|error| error.to_string())?
                        .ok_or("conversation projection is unavailable".into())
                }).await?;
                let mut id = [0; 32];
                getrandom::getrandom(&mut id).map_err(|_| "randomness failed")?;
                (Some(GroupId::new(id)), Some((source, profile.mode == marmot_worker_runtime::MarmotConversationMode::Direct)))
            } else if matches!(command.op.as_str(), "roster_test" | "roster_commit") {
                let transition = state.binding.roster_transitions.get(&operation).ok_or("roster transition is absent")?;
                (Some(decode_group(Some(transition.target_group.clone()))?), None)
            } else {
                (Some(source_id), None)
            }
        } else { (None, None) };
        #[cfg(not(mdk_selected_queries))]
        let (group, creation): (Option<GroupId>, Option<(String, bool)>) = (None, None);
        let (session, _, directories) = self.open_control(command, &operation, selected.as_deref(), kind,
            group.as_ref().map(|group| (group, creation.is_some())))?;
        let reader = directories.as_ref().map(retained::ImageDirectories::reader).transpose()?;
        let directory = self.store.directory(&self.head)?;
        let cipher = self.store.cipher.clone();
        let present = |operation: &str| {
            let identity = cipher.operation_key(operation)
                .map_err(|_| marmot_worker_runtime::SessionError::Storage(corrupt()))?;
            Ok(directory.slots.contains_key(&identity))
        };
        let apply = async {
            let scoped = creation.as_ref().zip(group.as_ref()).map(|((source, direct), target)| (target, source.as_str(), *direct));
            let response = match command.op.as_str() {
                "roster_prepare" => commands::op_roster_prepare(&session, allow_loopback, command, Some(operation), Some(&present), scoped).await?,
                "roster_cancel" => commands::op_roster_cancel(&session, Some(operation), Some(&present))?,
                _ => dispatch(&session, self.project, allow_loopback, command).await?,
            };
            self.commit_control(&session, command, allow_loopback, selected.as_deref().filter(|_| may_admit), kind, response, directories)
        };
        match reader {
            Some(reader) => reader.enter(&session, apply).await?,
            None => apply.await,
        }
    }

    pub(in crate::durable) async fn migration_control(
        mut self, command: &Command, allow_loopback: bool,
    ) -> std::result::Result<Gate, GateFailure> {
        let operation = migration_id(command)?;
        let selected = migration_test_id(operation);
        let group = if self.head.retained_images.is_some() {
            let binding = self.store.retained_sync_state(self.row, &self.head)?.binding;
            let saved = binding.migrations.get(operation).ok_or("migration has not been prepared")?;
            Some(decode_group(Some(saved.target_group.clone()))?)
        } else { None };
        let (session, test_pending, directories) = self.open_control(command, operation, Some(&selected), "chat", group.as_ref().map(|group| (group, false)))?;
        let reader = directories.as_ref().map(retained::ImageDirectories::reader).transpose()?;
        let project = self.project;
        let apply = async {
            let mut evidence = ScopedMigration { scope: &mut self, test_pending };
            let response = match command.op.as_str() {
                "migrate_test" => commands::op_send(
                    &session, project, command, Some(operation.to_owned()), &mut evidence,
                ).await?,
                "migrate_commit" => commands::op_migrate_commit(&session, command, &mut evidence)?,
                "migrate_cancel" => commands::op_migrate_cancel(&session, command, &mut evidence)?,
                _ => return Err(corrupt().into()),
            };
            let admission = (command.op == "migrate_test").then_some(selected.as_str());
            self.commit_control(&session, command, allow_loopback, admission, "chat", response, directories)
        };
        match reader {
            Some(reader) => reader.enter(&session, apply).await?,
            None => apply.await,
        }
    }

    fn open_control(
        &mut self, command: &Command, operation: &str, selected: Option<&str>, kind: &str, group: Option<(&GroupId, bool)>,
    ) -> std::result::Result<(Session, Option<bool>, Option<retained::ImageDirectories>), GateFailure> {
        let (_, raw_fact) = find_operation(
            &mut self.store, self.row, &self.head, self.project, &self.key, operation,
        ).map_err(GateFailure::at(Stage::VerifyHistory))?;
        let mut existing = Vec::new();
        let mut history = None;
        let mut test_pending = None;
        if let Some(selected) = selected {
            let (active, retired) = find_operation(
                &mut self.store, self.row, &self.head, self.project, &self.key, selected,
            ).map_err(GateFailure::at(Stage::VerifyHistory))?;
            if let Some((slot, page)) = active {
                let entry = page[slot % WIDTH].as_ref().ok_or_else(corrupt)?;
                let publication = self.preparation_and_receipt(entry, selected)?;
                if publication.operation_kind != kind {
                    return Err("operation is already bound to another publication".into());
                }
                test_pending = Some(entry.unresolved_since.is_some());
                existing.push(publication);
                self.read_only_publication = Some(selected.to_owned());
            }
            history = Some((selected, retired));
        }
        let (session, directories) = match group {
            #[cfg(mdk_selected_queries)]
            Some((group, true)) => {
                if !existing.is_empty() { return Err("existing roster publication has no target".into()); }
                let (session, directories) = retained::open_new_conversation(self, group)
                    .map_err(GateFailure::at(Stage::OpenAccount))?;
                (session, Some(directories))
            }
            Some((group, _)) => {
                let fresh = matches!(command.op.as_str(), "migrate_test" | "roster_test") && existing.is_empty();
                let (session, directories) = retained::open_publication_view(self, group, existing, fresh)
                    .map_err(GateFailure::at(Stage::OpenAccount))?;
                (session, Some(directories))
            }
            None => {
                let session = self.store.open_protocol(self.row, &self.head, &self.key, self.project, existing)
                    .map_err(GateFailure::at(Stage::OpenAccount))?;
                (session, None)
            }
        };
        verify_configured_identity(&session, command).map_err(GateFailure::at(Stage::AuthorizeConversation))?;
        session.storage().consult_history(operation, raw_fact).map_err(|error| error.to_string())?;
        if let Some((identity, retired)) = history {
            session.storage().consult_history(identity, retired).map_err(|error| error.to_string())?;
        }
        session.storage().track_publication_changes().map_err(|error| error.to_string())?;
        Ok((session, test_pending, directories))
    }

    fn commit_control(
        self, session: &Session, command: &Command, allow_loopback: bool,
        admissible: Option<&str>, kind: &str, response: Value, directories: Option<retained::ImageDirectories>,
    ) -> std::result::Result<Gate, GateFailure> {
        let updates = session.storage().publication_changes().map_err(|error| error.to_string())?
            .ok_or_else(corrupt)?;
        let change = if updates.edited.is_empty() {
            None
        } else if let Some(selected) = admissible.filter(|_| self.read_only_publication.is_none() && updates.edited.len() == 1) {
            let publication = updates.edited.into_values().next()
                .filter(|row| row.alert_id == selected && row.operation_kind == kind && row.publications.is_empty())
                .ok_or_else(corrupt)?;
            Some(PublicationChange::Admit(publication))
        } else {
            return Err(corrupt().into());
        };

        if command.fault.as_deref() == Some("before_store") {
            return Err("crash_injected:before_store".into());
        }
        let trace_request = allow_loopback && self.project == "phase2b-attempts" && command.fault.as_deref() == Some("trace");
        let trace = self.commit_protocol_change(Some(session), change, command.fault.as_deref(),
            directories.map(retained::ProtocolWrite::Update))
            .map_err(GateFailure::at(Stage::PersistAdmission))?;
        if command.fault.as_deref() == Some("after_store") {
            return Ok(Gate { response: json!({"ok":false}), publish: None, pull: None, hide: true, follow_push: false });
        }
        let mut gate = publication_gate(session, command, response, allow_loopback)?;
        if trace_request {
            gate.response["trace"] = json!(trace);
        }
        Ok(gate)
    }

    pub(in crate::durable) async fn create_group(
        mut self, command: &Command, allow_loopback: bool,
    ) -> std::result::Result<Gate, GateFailure> {
        let operation = command.operation_id.as_deref().or(command.operation_id_camel.as_deref())
            .ok_or("operationId is required")?;
        let (session, _, _) = self.open_control(command, operation, Some(operation), "welcome", None)?;
        let response = dispatch(&session, self.project, allow_loopback, command).await?;
        self.commit_control(&session, command, allow_loopback, Some(operation), "welcome", response, None)
    }

    pub(in crate::durable) fn stored_publication(&mut self, command: &Command) -> Result<Value> {
        let operation = command.operation_id.as_deref().or(command.operation_id_camel.as_deref())
            .ok_or("operationId is required")?;
        let (selected, _) = find_operation(
            &mut self.store, self.row, &self.head, self.project, &self.key, operation,
        )?;
        let (slot, page) = selected.ok_or("publication missing")?;
        #[cfg(mdk_selected_queries)]
        if self.head.retained_images.is_some() {
            retained::sync_metadata(self, command)?;
        } else {
            let session = self.protocol()?;
            verify_configured_identity(&session, command)?;
        }
        #[cfg(not(mdk_selected_queries))]
        verify_configured_identity(&self.protocol()?, command)?;
        let entry = page[slot % WIDTH].as_ref().ok_or_else(corrupt)?;
        let publication = self.preparation_and_receipt(entry, operation)?;
        Ok(commands::stored_publication(&publication))
    }

    pub(in crate::durable) fn supports_conversation_admission(&self) -> bool {
        self.head.indexed_outcomes
    }

    /// Check the exact Welcome identity before invoking the group engine.
    /// A retry uses the original group and the existing preparation.
    pub(in crate::durable) fn consult_welcome_admission(
        &mut self,
        session: &Session,
        operation: &str,
    ) -> Result<Option<cgka_traits::GroupId>> {
        let (active, retired) = find_operation(
            &mut self.store, self.row, &self.head, self.project, &self.key, operation,
        )?;
        if retired.is_some() {
            return Err("operation is retired and cannot be encrypted again".into());
        }
        session.storage().consult_history(operation, None).map_err(|error| error.to_string())?;
        let Some((slot, page)) = active else { return Ok(None); };
        let entry = page[slot % WIDTH].as_ref().ok_or_else(corrupt)?;
        let publication = self.preparation_and_receipt(entry, operation)?;
        if publication.operation_kind != "welcome" {
            return Err(format!("operation {operation} is already bound to another publication"));
        }
        Ok(Some(publication.group_id))
    }

    pub(in crate::durable) fn commit_welcome(
        self,
        session: &Session,
        operation: &str,
    ) -> Result<()> {
        let mut journal = session.storage().publications().map_err(|error| error.to_string())?;
        let welcome = journal.pop().filter(|row| row.alert_id == operation
            && row.operation_kind == "welcome" && !row.welcomes.is_empty()
            && row.publications.is_empty()).ok_or_else(corrupt)?;
        if !journal.is_empty() {
            return Err(corrupt());
        }
        self.commit(Some(session), Some(PublicationChange::Admit(welcome)), None)?;
        Ok(())
    }

    fn preparation_and_receipt(&mut self, entry: &Entry, operation: &str) -> Result<PreparedPublication> {
        let prepared = self.store.prepared_fields(entry)?;
        let mut receipt: Receipt = self.store.read_receipt(&entry)?;
        if let Some(tree) = &receipt.attempts {
            if !tree.is_indexed() || receipt.fields.insert("publications".into(), json!([])).is_some() {
                return Err(corrupt());
            }
        }
        let publication = join(&prepared, &receipt)?;
        if publication.alert_id != operation {
            return Err(corrupt());
        }
        Ok(publication)
    }

    pub(in crate::durable) fn protocol(&mut self) -> Result<Session> {
        self.store
            .open_protocol(self.row, &self.head, &self.key, self.project, Vec::new())
    }

    pub(in crate::durable) fn commit_protocol(self, session: &Session) -> Result<Trace> {
        self.commit_protocol_with_fault(session, None)
    }

    pub(in crate::durable) fn commit_protocol_with_fault(
        self,
        session: &Session,
        fault: Option<&str>,
    ) -> Result<Trace> {
        self.commit(Some(session), None, fault)
    }

    pub(in crate::durable) fn reusable_conversation(
        &mut self,
        session: &Session,
        config: &ConversationConfig,
        excluding: Option<&str>,
    ) -> Result<Option<cgka_traits::GroupId>> {
        let evidence = self.publication_readiness(session, None)?;
        session.reusable_conversation_with_welcome(config, excluding, |group| {
            Ok(evidence.welcomes.get(group).map(|welcome| welcome.started_at_ms))
        }).map_err(|error| error.to_string())
    }

    pub(in crate::durable) fn onboarding(&mut self, session: &Session) -> Result<Value> {
        let binding = session.binding().map_err(|error| error.to_string())?;
        let group = binding.group_id_hex.as_deref().unwrap_or_default();
        let evidence = self.publication_readiness(session, None)?;
        session
            .onboarding_with_welcome(
                group,
                evidence
                    .welcomes
                    .get(group)
                    .map(commands::WelcomeEvidence::admission),
            )
            .map_err(|error| error.to_string())
    }

    pub(in crate::durable) fn recover_welcome(
        &mut self,
        session: &Session,
        requested_operation: &str,
        group: &str,
        relays: &[String],
    ) -> Result<Value> {
        let evidence = self.publication_readiness(session, None)?;
        let welcome = evidence.welcomes.get(group);
        let view = session.onboarding_with_welcome(group, welcome.map(commands::WelcomeEvidence::admission))
            .map_err(|error| error.to_string())?;
        let Some(welcome) = welcome else {
            return Ok(recovery_response_view(requested_operation, group, relays, view, None));
        };
        let id = welcome.operation.as_str();
        let (selected, _) = find_operation(
            &mut self.store, self.row, &self.head, self.project, &self.key, id,
        )?;
        let (slot, page) = selected.ok_or_else(corrupt)?;
        let entry = page[slot % WIDTH].as_ref().ok_or_else(corrupt)?;
        let receipt: Receipt = self.store.read_receipt(&entry)?;
        let phase = receipt.fields["message_phase"].as_str().ok_or_else(corrupt)?;
        let messages: Vec<TransportMessage> = if matches!(phase, "relay_accepted" | "rejected") {
            Vec::new()
        } else {
            let material: Map<String, Value> = self.store.prepared_fields(entry)?;
            preparation_schema(&material)?;
            let welcomes: Vec<TransportMessage> = serde_json::from_value(material["welcomes"].clone()).map_err(|_| corrupt())?;
            if welcomes.is_empty() {
                vec![serde_json::from_value(material["message"].clone()).map_err(|_| corrupt())?]
            } else {
                welcomes
            }
        };
        Ok(recovery_response_view(requested_operation, group, relays, view, Some((id, phase, &messages))))
    }

    #[cfg(mdk_selected_queries)]
    pub(in crate::durable) fn establishment_binding(&mut self, command: &Command) -> Result<marmot_worker_runtime::AccountBinding> {
        let binding = self.store.retained_sync_state(self.row, &self.head)?.binding;
        if command.sender_pubkey.as_ref().is_some_and(|sender| sender != &self.row.account_hex) {
            return Err("sender identity mismatch".into());
        }
        if command.recipient.as_ref().is_some_and(|recipient| recipient != &binding.recipient_hex) {
            return Err("recipient identity mismatch".into());
        }
        command.conversation.validate()?;
        Ok(binding)
    }

    #[cfg(mdk_selected_queries)]
    pub(in crate::durable) async fn reusable_retained_conversation(
        &mut self, config: &ConversationConfig, excluded: Option<&str>,
    ) -> Result<Option<GroupId>> {
        let state = self.store.retained_sync_state(self.row, &self.head)?;
        if state.groups.is_empty() {
            return Ok(None);
        }
        let (account, _) = retained::open_view(self, &GroupId::new(Vec::new()))?;
        let evidence = self.publication_readiness(&account, None)?;
        let mut candidates = Vec::new();
        for group in state.groups {
            let tag = hex::encode(group.as_slice());
            if excluded == Some(tag.as_str()) { continue; }
            let (session, directories) = retained::open_view(self, &group)?;
            let matches = directories.reader()?.run(&session, async {
                Ok(session.conversation_profile(&group).map_err(|error| error.to_string())?.as_ref() == Some(config)
                    && session.conversation_membership(&group).map_err(|error| error.to_string())?.is_some())
            }).await?;
            if matches {
                let welcome = evidence.welcomes.get(&tag).ok_or("existing conversation admission is unknown")?;
                candidates.push((welcome.started_at_ms, tag, group));
            }
        }
        candidates.sort_unstable_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
        Ok(candidates.pop().map(|(_, _, group)| group))
    }

    #[cfg(mdk_selected_queries)]
    pub(in crate::durable) async fn bind_retained_conversation(
        mut self, operation: &str, group: &GroupId, migration_source: Option<&str>,
    ) -> Result<Value> {
        let tag = hex::encode(group.as_slice());
        let (session, directories) = retained::open_view(&mut self, group)?;
        let reader = directories.reader()?;
        reader.run(&session, async {
            let mut binding = session.binding().map_err(|error| error.to_string())?;
            let (route, welcome_relays) = session.conversation_route(group).map_err(|error| error.to_string())?;
            if let Some(source) = migration_source {
                if binding.group_id_hex.as_deref() != Some(source) || binding.migrations.values().any(ConversationMigration::pending) {
                    return Err("conversation migration changed while discovering packages".into());
                }
                binding.migrations.insert(operation.to_owned(), ConversationMigration {
                    source_group: source.to_owned(), target_group: tag.clone(), target_route: route,
                    welcome_relays: welcome_relays.clone(), prepared_at_ms: marmot_worker_runtime::clock::unix_ms(),
                    committed: false, cancelled: false,
                });
            } else {
                if binding.group_id_hex.is_some() { return Err("conversation binding changed".into()); }
                binding.group_id_hex = Some(tag.clone());
                binding.nostr_group_hex = Some(route);
                binding.welcome_relays.clone_from(&welcome_relays);
                if binding.membership_generation == 0 { binding.membership_generation = 1; }
            }
            let relays = if welcome_relays.is_empty() { binding.relays.clone() } else { welcome_relays };
            session.storage().set_binding(binding, false).map_err(|error| error.to_string())?;
            let response = self.recover_welcome(&session, operation, &tag, &relays)?;
            self.commit_protocol_change(Some(&session), None, None, Some(retained::ProtocolWrite::Update(directories)))?;
            Ok(response)
        }).await
    }

    #[cfg(mdk_selected_queries)]
    pub(in crate::durable) async fn validate_retained_migration_source(
        &mut self, source: &str, conversation: &ConversationConfig,
    ) -> Result<()> {
        let group = decode_group(Some(source.to_owned()))?;
        let (session, directories) = retained::open_view(self, &group)?;
        directories.reader()?.run(&session, async {
            if session.conversation_profile(&group).map_err(|error| error.to_string())?.as_ref() == Some(conversation) {
                return Err("active conversation already matches configuration".into());
            }
            Ok(())
        }).await
    }

    #[cfg(mdk_selected_queries)]
    pub(in crate::durable) async fn resume_retained_migration(
        &mut self, operation: &str, saved: &ConversationMigration, default_relays: &[String],
        conversation: &ConversationConfig,
    ) -> Result<Value> {
        if !saved.pending() { return Ok(migration_view(operation, saved)); }
        let group = decode_group(Some(saved.target_group.clone()))?;
        let (session, directories) = retained::open_view(self, &group)?;
        directories.reader()?.run(&session, async {
            validate_target_profile(&session, saved, conversation)?;
            let relays = if saved.welcome_relays.is_empty() { default_relays } else { &saved.welcome_relays };
            self.recover_welcome(&session, operation, &saved.target_group, relays)
        }).await
    }

    #[cfg(mdk_selected_queries)]
    pub(in crate::durable) async fn establish_retained(
        mut self, operation: &str, conversation: &ConversationConfig, events: &[Value], relays: Vec<String>,
        migration_source: Option<&str>,
    ) -> Result<Value> {
        let binding = self.store.retained_sync_state(self.row, &self.head)?.binding;
        if let Some(source) = migration_source {
            if let Some(saved) = binding.migrations.get(operation) {
                return self.resume_retained_migration(operation, saved, &binding.relays, conversation).await;
            }
            if binding.group_id_hex.as_deref() != Some(source) || binding.migrations.values().any(ConversationMigration::pending) {
                return Err("conversation migration changed while discovering packages".into());
            }
            self.validate_retained_migration_source(source, conversation).await?;
        } else if let Some(tag) = &binding.group_id_hex {
            let group = decode_group(Some(tag.clone()))?;
            let (session, directories) = retained::open_view(&mut self, &group)?;
            let relays = if binding.welcome_relays.is_empty() { &binding.relays } else { &binding.welcome_relays };
            return directories.reader()?.run(&session, async {
                self.recover_welcome(&session, operation, tag, relays)
            }).await;
        }
        if let Some(group) = self.reusable_retained_conversation(conversation, migration_source).await? {
            return self.bind_retained_conversation(operation, &group, migration_source).await;
        }
        let packages = establishment_packages(&binding, events)?;
        let welcome_operation = migration_source.map_or_else(|| operation.to_owned(), |_| format!("migration-welcome:{operation}"));
        let mut bytes = [0; 32];
        getrandom::getrandom(&mut bytes).map_err(|_| "randomness failed")?;
        let group = GroupId::new(bytes);
        let (session, directories) = retained::open_new_conversation(&mut self, &group)?;
        let reader = directories.reader()?;
        reader.run(&session, async {
            if self.consult_welcome_admission(&session, &welcome_operation)?.is_some() {
                return Err("existing Welcome is not bound to the conversation".into());
            }
            let (created, _) = session.create_scoped_conversation(&group, &welcome_operation, &conversation.name, packages, relays.clone(),
                migration_source.map(|source| (operation, source)))
                .await.map_err(|error| error.to_string())?;
            if created != group || session.conversation_membership(&group).map_err(|error| error.to_string())?.is_none() {
                return Err("conversation member accounts do not match the authorized accounts".into());
            }
            let response = recovery_response(&session, operation, &hex::encode(group.as_slice()), &relays)?;
            let publication = session.storage().publication(&welcome_operation).map_err(|error| error.to_string())?.ok_or_else(corrupt)?;
            if reader.pending_selectors()?.is_some() {
                return Err("scoped conversation creation requires an unresolved selector".into());
            }
            self.commit_protocol_change(Some(&session), Some(PublicationChange::Admit(publication)), None,
                Some(retained::ProtocolWrite::Update(directories)))?;
            Ok(response)
        }).await
    }

    pub(in crate::durable) async fn recover_bound_welcome(mut self, command: &Command) -> Result<Value> {
        let binding = self.store.retained_sync_state(self.row, &self.head)?.binding;
        let tag = binding.group_id_hex.ok_or("scoped conversation establishment is unavailable")?;
        let group = decode_group(Some(tag.clone()))?;
        let relays = if binding.welcome_relays.is_empty() { binding.relays } else { binding.welcome_relays };
        let operation = command.operation_id.as_deref().or(command.operation_id_camel.as_deref()).unwrap_or("establish");
        let (session, directories) = retained::open_view(&mut self, &group)?;
        directories.reader()?.run(&session, async {
            verify_configured_identity(&session, command)?;
            command.conversation.validate()?;
            self.recover_welcome(&session, operation, &tag, &relays)
        }).await
    }

    #[cfg(all(mdk_selected_queries, marmot_compatible_reader))]
    pub(in crate::durable) async fn onboard_retained(
        mut self, command: &Command, allow_loopback: bool,
    ) -> std::result::Result<Gate, GateFailure> {
        let project = self.project;
        let (session, directories) = retained::open_view(&mut self, &GroupId::new(Vec::new()))
            .map_err(GateFailure::at(Stage::OpenAccount))?;
        directories.reader()?.enter(&session, async {
            if let Some(secret) = command.sender_secret_hex.as_deref() {
                let imported = Session::import(parse_secret(secret)?).map_err(|error| error.to_string())?;
                if imported.public_key_hex() != session.public_key_hex() {
                    return Err("sender_identity_mismatch".into());
                }
            }
            if let Some(operation) = command.operation_id.as_deref().or(command.operation_id_camel.as_deref()) {
                consult_operation(self.store.sql, &session, project, &self.key, operation)
                    .map_err(GateFailure::at(Stage::VerifyHistory))?;
            }
            verify_configured_identity(&session, command).map_err(GateFailure::at(Stage::AuthorizeConversation))?;
            let result = dispatch(&session, project, allow_loopback, command).await?;
            self.commit_protocol_change(
                Some(&session), None, None, Some(retained::ProtocolWrite::Update(directories)),
            ).map_err(GateFailure::at(Stage::PersistAdmission))?;
            Ok(response_gate(result))
        }).await?
    }

    pub(in crate::durable) async fn update_retained_inboxes(
        mut self, servers: &[String], events: Vec<Value>, allow_loopback: bool,
    ) -> Result<()> {
        let (session, directories) = retained::open_view(&mut self, &GroupId::new(Vec::new()))?;
        directories.reader()?.run(&session, async {
            apply_inboxes(&session, servers, events, allow_loopback)?;
            self.commit_protocol_change(Some(&session), None, None, Some(retained::ProtocolWrite::Update(directories)))?;
            Ok(())
        }).await
    }

    pub(in crate::durable) fn prepare_push(
        mut self,
        operation: &str,
    ) -> Result<Option<(Session, ScopedPush<'a>)>> {
        let (selected, _) = find_operation(
            &mut self.store,
            self.row,
            &self.head,
            self.project,
            &self.key,
            operation,
        )?;
        let (slot, page) = selected.ok_or("publication missing")?;
        let entry = page[slot % WIDTH].clone().ok_or_else(corrupt)?;
        let was_unresolved = entry.unresolved_since.is_some();
        let was_retirable = !was_unresolved && entry.welcome_records == 0;
        if !self.head.indexed_outcomes && self.head.active > TARGET && self.head.retirable > usize::from(was_retirable) {
            return Ok(None);
        }
        self.store.attempt_owner = Some(entry.key.clone());
        let indexed = if self.head.indexed_outcomes {
            self.indexed_push_evidence(&entry)?
        } else {
            None
        };
        let (material, evidence, current) = if let Some(indexed) = indexed {
            indexed
        } else {
            let (material, prior, current) = self.store.journal_row(&entry)?;
            (material, ReceiptEvidence::CompleteSelected(prior), current)
        };
        let settled = receipt_settled(&current, &evidence);
        if current.alert_id != operation || settled == was_unresolved {
            return Err(corrupt());
        }
        let (session, reader) = if self.head.retained_images.is_some() {
            let (session, directories) = retained::open_publication_view(&mut self, &current.group_id,
                vec![current.clone()], false)?;
            (session, Some(directories.reader()?))
        } else {
            (self.store.open_protocol(self.row, &self.head, &self.key, self.project, vec![current.clone()])?, None)
        };
        let edit = ReceiptEdit {
            slot,
            page,
            entry,
            material,
            current,
            evidence,
            was_retirable,
            was_unresolved,
            allow_trigger_change: true,
        };
        Ok(Some((
            session,
            ScopedPush {
                account: self,
                edit,
                reader,
            },
        )))
    }

    /// Indexed preparation opens metadata and the outcome root. The ordered
    /// attempts stay closed until a selected target or gap needs a change.
    fn indexed_push_evidence(
        &mut self,
        entry: &Entry,
    ) -> Result<Option<(Map<String, Value>, ReceiptEvidence, PreparedPublication)>> {
        let mut previous: Receipt = self.store.read_receipt(&entry)?;
        let Some(tree) = previous.attempts.as_ref() else { return Ok(None); };
        let acceptance = previous.acceptance.as_ref().ok_or_else(corrupt)?;
        let outcomes = previous.outcomes.as_ref().ok_or_else(corrupt)?;
        outcomes.validate()?;
        if !tree.is_indexed() || acceptance.has_push != (outcomes.summary.tally.targets > 0) {
            return Err(corrupt());
        }

        let material = self.store.prepared_fields(entry)?;
        if previous.fields.insert("publications".into(), json!([])).is_some() {
            return Err(corrupt());
        }
        let current = join(&material, &previous)?;
        previous.fields.remove("publications").ok_or_else(corrupt)?;
        let evidence = ReceiptEvidence::IndexedPush { previous, edits: Vec::new(), expire: false };
        Ok(Some((material, evidence, current)))
    }

    fn entry_phase(&mut self, entry: &Entry) -> Result<bool> {
        let receipt: Receipt =
            self.store.read_receipt(&entry)?;
        let phase = receipt
            .fields
            .get("message_phase")
            .and_then(Value::as_str)
            .ok_or_else(corrupt)?;
        Ok(phase == "relay_accepted")
    }

    fn publication_readiness(
        &mut self,
        session: &Session,
        change: Option<&ReceiptEdit>,
    ) -> Result<commands::ReadinessPublications> {
        let directory = self.store.directory(&self.head)?;
        let mut pages = Vec::with_capacity(PAGES);
        for index in 0..PAGES {
            pages.push(self.store.page(&self.head, index)?);
        }
        if pages
            .iter()
            .flatten()
            .filter(|entry| entry.is_some())
            .count()
            != self.head.active
        {
            return Err(corrupt());
        }
        let package_identities = [KEY_PACKAGE_OPERATION, KEY_PACKAGE_RECOVERY].map(|id|
            self.store.cipher.operation_key(id).map_err(|_| corrupt())
        );
        let [canonical, recovery] = package_identities;
        let package_keys = [canonical?, recovery?];
        let mut saw_key_package = false;
        let mut summary = commands::ReadinessPublications::default();
        let mut seen = std::collections::BTreeSet::new();
        for key in directory.order {
            if !seen.insert(key.clone()) {
                return Err(corrupt());
            }
            let slot = usize::from(*directory.slots.get(&key).ok_or_else(corrupt)?);
            let entry = pages
                .get(slot / WIDTH)
                .and_then(|page| page[slot % WIDTH].as_ref())
                .filter(|entry| entry.key == key)
                .ok_or_else(corrupt)?;
            let is_key_package = package_keys.contains(&key);
            if is_key_package && std::mem::replace(&mut saw_key_package, true) { return Err(corrupt()); }
            if !is_key_package && entry.welcome_records == 0 {
                continue;
            }
            let accepted = match change.filter(|change| change.entry.key == key) {
                Some(change) => change.current.message_phase == "relay_accepted",
                None => self.entry_phase(entry)?,
            };
            if is_key_package && accepted {
                let (ready, expiry) = if key == package_keys[1] {
                    let preparation: Map<String, Value> = self.store.read("prepared", &key, &entry.prepared, RECORD_LIMIT)?;
                    preparation_schema(&preparation)?;
                    if preparation["alert_id"] != KEY_PACKAGE_RECOVERY || preparation["operation_kind"] != "key_package" {
                        return Err(corrupt());
                    }
                    let message: TransportMessage = serde_json::from_value(preparation["message"].clone()).map_err(|_| corrupt())?;
                    session.key_package_evidence_readiness(KEY_PACKAGE_RECOVERY, "relay_accepted", &message.payload)
                        .map_err(|error| error.to_string())?
                } else {
                    (true, None)
                };
                summary.key_package_ready = ready;
                summary.recovery_package_expires_at = expiry;
            }
            if entry.welcome_records > 0 {
                let preparation: Map<String, Value> =
                    self.store.preparation_metadata(entry)?;
                preparation_schema(&preparation)?;
                let operation = preparation["alert_id"].as_str().ok_or_else(corrupt)?;
                if preparation["operation_kind"] != "welcome"
                    || self
                        .store
                        .cipher
                        .operation_key(operation)
                        .map_err(|_| corrupt())?
                        != key
                {
                    return Err(corrupt());
                }
                let group: cgka_traits::GroupId =
                    serde_json::from_value(preparation["group_id"].clone())
                        .map_err(|_| corrupt())?;
                summary
                    .welcomes
                    .entry(hex::encode(group.as_slice()))
                    .or_insert(commands::WelcomeEvidence {
                        operation: operation.to_owned(),
                        accepted,
                        started_at_ms: preparation["started_at_ms"].as_u64().ok_or_else(corrupt)?,
                    });
            }
        }
        Ok(summary)
    }

    fn commit(
        self,
        protocol: Option<&Session>,
        change: Option<PublicationChange>,
        fault: Option<&str>,
    ) -> Result<Trace> {
        self.commit_protocol_change(protocol, change, fault, None)
    }

    fn commit_protocol_change(
        mut self,
        protocol: Option<&Session>,
        change: Option<PublicationChange>,
        fault: Option<&str>,
        retained: Option<retained::ProtocolWrite>,
    ) -> Result<Trace> {
        #[cfg(mdk_selected_queries)]
        let needs_admission_reserve = retained.as_ref().is_some_and(retained::ProtocolWrite::uses_admission_reserve)
            || protocol.map(|session| session.storage().live_message_releases())
                .transpose().map_err(|error| error.to_string())?.is_some_and(|releases| !releases.is_empty());
        #[cfg(mdk_selected_queries)]
        let (live_write, retained) = match retained {
            Some(retained::ProtocolWrite::Live(write)) if protocol.is_none() => (Some(write), None),
            retained => (None, retained),
        };
        #[cfg(not(mdk_selected_queries))]
        let needs_admission_reserve = false;
        let admission = matches!(change, Some(PublicationChange::Admit(_)));
        let importing = matches!(&retained, Some(retained::ProtocolWrite::Import { .. }));
        #[cfg(all(mdk_selected_queries, marmot_compatible_reader))]
        let import_budget = retained.as_ref().and_then(retained::ProtocolWrite::approved_import_budget);
        #[cfg(not(all(mdk_selected_queries, marmot_compatible_reader)))]
        let import_budget: Option<u64> = None;
        let (next, update) = if let Some(session) = protocol {
            // Constructing the engine for readiness can recover upstream
            // checkpoints and pending work. Project it before capturing the
            // write set and checking the final epoch and journal.
            let edit = match change.as_ref() {
                Some(PublicationChange::Receipt(edit)) => Some(edit),
                _ => None,
            };
            let mut sides = self.publication_readiness(session, edit)?;
            if let Some(PublicationChange::Admit(publication)) = change.as_ref() {
                if publication.operation_kind == "welcome" {
                    sides.welcomes.entry(hex::encode(publication.group_id.as_slice()))
                        .or_insert_with(|| commands::WelcomeEvidence {
                            operation: publication.alert_id.clone(),
                            accepted: publication.message_phase == "relay_accepted",
                            started_at_ms: publication.started_at_ms,
                        });
                }
            }
            let readiness =
                self.store
                    .compute_readiness(session, self.project, Some(&sides))?;
            remember_consistent(session)?;
            let next = advance(session, Some(self.row.revision as u64))?;
            if session
                .storage()
                .journal_len()
                .map_err(|error| error.to_string())?
                != usize::from(admission) + usize::from(self.read_only_publication.is_some())
                || !session
                    .storage()
                    .take_pending_tombstones()
                    .map_err(|error| error.to_string())?
                    .is_empty()
            {
                return Err("protocol-only change contains journal mutations".into());
            }
            if let Some(selected) = &self.read_only_publication {
                let edits = session.storage().publication_changes().map_err(|error| error.to_string())?
                    .ok_or_else(corrupt)?;
                if admission || edits.order.as_slice() != [selected.clone()] || !edits.edited.is_empty() {
                    return Err("protocol-only change modified selected publication evidence".into());
                }
            }
            let floors = serde_json::to_string(&floor_map(session)?)
                .map_err(|error| error.to_string())?;
            let (bytes, image_changes) = match retained {
                Some(write) => {
                    let (base, images) = write.prepare(
                        session, &self.store.cipher,
                        SealBinding { project_id: self.project, account_hex: &self.row.account_hex },
                        next, change.as_ref(),
                    )?;
                    (base, Some(images))
                }
                None => (session.seal_protocol_state(&self.key, self.project)
                    .map_err(|error| error.to_string())?, None),
            };
            if bytes.len() > PROTOCOL_LIMIT {
                return Err("granular protocol capacity exhausted".into());
            }
            self.store.trace.protocol_serializations += 1;
            (next, Some((bytes, readiness, floors, image_changes)))
        } else {
            (next_revision(self.row)?, None)
        };
        if !(1..(1u64 << 53)).contains(&next) {
            return Err("account revision exhausted".into());
        }
        self.head.writer = writer_id()?;
        self.head.committed_at_ms = marmot_worker_runtime::clock::unix_ms();
        let sql = self.store.sql;
        sql.transaction(|| {
            // Prepare or transition before this point. Only SQLite mutations
            // and the revision/writer fence run within this callback.
            if fault == Some("before_index_insert") {
                return Err("crash_injected:before_index_insert".into());
            }
            let mut new_elective = false;
            match change {
                Some(PublicationChange::Receipt(edit)) => {
                    let protected = edit.entry.key.clone();
                    edit.persist(&mut self.store, &mut self.head, next, fault)?;
                    if self.head.indexed_outcomes {
                        settlement::retire_under_pressure(
                            &mut self.store, &mut self.head, self.row, self.project, &self.key,
                            next, Some(&protected), 0, fault,
                        )?;
                    }
                }
                Some(PublicationChange::Admit(publication)) => {
                    let identity = self.store.cipher.operation_key(&publication.alert_id).map_err(|_| corrupt())?;
                    settlement::retire_under_pressure(
                        &mut self.store, &mut self.head, self.row, self.project, &self.key,
                        next, Some(&identity), 1, fault,
                    )?;
                    let directory = self.store.directory(&self.head)?;
                    if directory.slots.contains_key(&identity) {
                        return Err(corrupt());
                    }
                    if directory.order.len() >= ACTIVE {
                        return Err("storage capacity exhausted".into());
                    }
                    let mut assigned: Vec<_> = directory.order.iter().map(|key| (key.clone(), None)).collect();
                    let adds_debt = !publication.settled();
                    self.head.unresolved += usize::from(adds_debt);
                    self.head.retirable += usize::from(retirable(&publication));
                    assigned.push((identity, Some(publication)));
                    new_elective = self.store.write_journal_by_key(&mut self.head, next, assigned, Some(directory))?;
                    if adds_debt && new_elective
                        && self.head.unresolved > EXPANDED_ELECTIVE_DEBT_LIMIT
                        && self.head.admission_budget == Some(EXPANDED_CAPACITY_BYTES)
                        && retained_envelope(&self.row.sealed).is_some()
                    {
                        return Err(ELECTIVE_CAPACITY.into());
                    }
                    if fault == Some("after_index_insert") {
                        return Err("crash_injected:after_index_insert".into());
                    }
                }
                None => {}
            }
            #[cfg(mdk_selected_queries)]
            if let Some(write) = live_write {
                self.head.live_protocol = Some(write.persist(&mut self.store, &mut self.head, next)?);
            }
            let floors = if let Some((sealed, readiness, floors, image_changes)) = update {
                let family = if let Some(images) = image_changes {
                    let (images, live) = images.persist(&mut self.store, next, self.head.live_protocol.take())?;
                    self.head.retained_images = Some(images);
                    self.head.live_protocol = Some(live);
                    retained::METADATA
                } else {
                    "protocol"
                };
                self.head.protocol = self.store.write_raw(family, ACCOUNT, next, sealed)?;
                self.head.readiness =
                    self.store
                        .write("readiness", ACCOUNT, next, &readiness, RECORD_LIMIT)?;
                self.head.floors_digest = digest(floors.as_bytes());
                floors
            } else {
                self.row.floors.clone()
            };
            if fault == Some("before_head") {
                return Err("crash_injected:before_head".into());
            }
            if fault == Some("sqlite_full") {
                return Err("SQLITE_FULL: injected quota failure".into());
            }
            if fault == Some("lose_history_cas") {
                return Err("revision_conflict".into());
            }
            self.store.set_head(self.row, next, &floors, &self.head)?;
            let budget = match (self.head.admission_budget, import_budget) {
                (Some(stored), Some(approved)) => Some(stored.min(approved)),
                (stored, approved) => stored.or(approved),
            };
            if let Some(budget) = budget.filter(|_| new_elective || importing || needs_admission_reserve) {
                let (used, reserve) = resources(sql, &self.head)?;
                if used.saturating_add(reserve) > budget {
                    return Err(ELECTIVE_CAPACITY.into());
                }
            }
            Ok(())
        })?;
        if let Some(session) = protocol {
            for hook in session.take_commit_hooks() {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(hook));
            }
        }
        Ok(self.store.trace)
    }
}

/// A preparation can touch a few current destinations and trigger IDs. Each
/// edit uses the already authenticated receipt root and one exact attempt path.
struct PushRecords<'a, 'store> {
    store: &'a mut Store<'store>,
    tree: &'a mut attempts::Attempts,
    outcomes: &'a mut outcomes::Outcomes,
    owner: &'a str,
    revision: u64,
}

impl PushRecords<'_, '_> {
    fn apply(&mut self, row: &mut PreparedPublication, edit: PushTargetEdit) -> Result<()> {
        use marmot_worker_runtime::{
            destination_gap_id, push_target_attempt_id, push_target_reason,
            set_destination_gap_outcome, stage_destination_gap,
        };
        let (event, attempt) = match &edit {
            PushTargetEdit::Gap { server, .. } => {
                let id = destination_gap_id(server);
                (id.clone(), id)
            }
            PushTargetEdit::Target { event, phase, .. } => (event.clone(), push_target_attempt_id(event, phase)),
        };
        let proof = self.outcomes.event(self.store, self.owner, &event, self.tree.len())?;
        if proof.as_ref().is_some_and(|point| point.event.accepted()) {
            return Ok(());
        }
        if let PushTargetEdit::Target { phase, .. } = &edit {
            if proof.as_ref().is_some_and(|point| phase == "prepared" || point.event.phase() == *phase) {
                return Ok(());
            }
        }
        let located = self.tree.indexed_page(self.store, self.owner, &attempt)?;
        let prior = located.as_ref().map(|(position, page)| {
            let item = &page[*position as usize % attempts::WIDTH];
            let record = self.tree.effective_record(item)?;
            if record.role != "push" || record.event_id != event || proof.is_none() {
                return Err(corrupt());
            }
            Ok(record)
        }).transpose()?;

        match edit {
            PushTargetEdit::Gap { server, resolved } => {
                // Gap events are generated locally with a single deterministic
                // attempt identity, distinct from relay and trigger target IDs.
                if proof.is_some() != prior.is_some() {
                    return Err(corrupt());
                }
                let now = marmot_worker_runtime::clock::unix_ms();
                if let Some(record) = stage_destination_gap(&server, resolved, prior.as_ref(), now) {
                    self.write(located, proof, record)?;
                }
                set_destination_gap_outcome(row, self.outcomes.summary.tally.phase(), now);
            }
            PushTargetEdit::Target { server, phase, .. } => {
                if prior.as_ref().is_some_and(|record| record.phase == phase) {
                    return Ok(());
                }
                let identity = AttemptIdentity { id: &attempt, event: &event, destination: "" };
                if let Some(record) = stage_trigger_receipt(row, identity, &phase, push_target_reason(&phase), &server, prior.as_ref()) {
                    self.write(located, proof, record)?;
                }
                let summary = &self.outcomes.summary;
                set_push_outcome(row, summary.tally.phase(), summary.first_accepted.as_ref().map(|(_, id)| id.clone()));
            }
        }
        Ok(())
    }

    fn write(
        &mut self,
        located: Option<(u32, Vec<Value>)>,
        proof: Option<outcomes::EventProof>,
        record: PublicationRecord,
    ) -> Result<()> {
        let value = serde_json::to_value(&record).map_err(|_| corrupt())?;
        let appended = located.is_none();
        let position = match located {
            Some((position, page)) => {
                self.tree.replace_indexed(self.store, self.owner, self.revision, position, page, value)?;
                position
            }
            None => {
                let position = self.tree.len();
                self.tree.append(self.store, self.owner, self.revision, value)?;
                position
            }
        };
        let prior = proof.as_ref().map(|point| point.event.clone());
        let next = outcomes::EventOutcome::observe(prior, position, record, appended)?;
        self.outcomes.put(self.store, self.owner, self.revision, proof, next)
    }
}

pub(super) fn expire_selected_push(
    store: &mut Store<'_>, head: &mut Head, page: Page, work: settlement::RetirementCandidate,
    next: u64, now: u64, fault: Option<&str>,
) -> Result<Page> {
    let evidence = if work.receipt.attempts.is_some() {
        ReceiptEvidence::IndexedPush { previous: work.receipt, edits: Vec::new(), expire: false }
    } else {
        ReceiptEvidence::CompleteSelected(work.receipt)
    };
    let mut edit = ReceiptEdit {
        slot: work.slot, page, entry: work.entry, material: work.material, current: work.publication,
        evidence, was_retirable: false, was_unresolved: true, allow_trigger_change: true,
    };
    if edit.settled() || store.sql.publication_in_flight(&edit.current.alert_id) {
        return Err(corrupt());
    }
    edit.expire(now);
    edit.persist(store, head, next, fault)
}

fn receipt_settled(current: &PreparedPublication, evidence: &ReceiptEvidence) -> bool {
    match evidence {
        ReceiptEvidence::IndexedPush { previous, .. } => previous.outcomes.as_ref()
            .is_some_and(|outcomes| outcomes.summary.tally.settled(current)),
        _ => current.settled(),
    }
}

impl ReceiptEdit {
    fn settled(&self) -> bool {
        receipt_settled(&self.current, &self.evidence)
    }

    fn expire(&mut self, now: u64) {
        if let ReceiptEvidence::IndexedPush { expire, .. } = &mut self.evidence {
            *expire = true;
            self.current.mark_push_expired(now);
        } else {
            self.current.expire_push(now);
        }
    }

    fn persist(
        mut self,
        store: &mut Store<'_>,
        head: &mut Head,
        next: u64,
        fault: Option<&str>,
    ) -> Result<Page> {
        if let ReceiptEvidence::IndexedPush { previous, edits, expire } = &mut self.evidence {
            let tree = previous.attempts.as_mut().ok_or_else(corrupt)?;
            let outcomes = previous.outcomes.as_mut().ok_or_else(corrupt)?;
            if *expire {
                if !edits.is_empty() {
                    return Err(corrupt());
                }
                tree.expire_push(next);
                outcomes.expire_push(next);
            }
            for edit in edits.drain(..) {
                let mut records = PushRecords {
                    store, tree, outcomes, owner: &self.entry.key, revision: next,
                };
                records.apply(&mut self.current, edit)?;
            }
        }
        let (candidate, mut receipt) = split(&self.current)?;
        if !unchanged_preparation(&self.material, &candidate, &mut receipt) {
            if !self.allow_trigger_change
                || PREPARATION_FIELDS.iter().any(|field| {
                    *field != "push_trigger" && self.material.get(*field) != candidate.get(*field)
                })
            {
                return Err("immutable publication preparation changed".into());
            }
            self.entry.prepared = store
                .write("prepared", &self.entry.key, next, &candidate, RECORD_LIMIT)
                .map_err(publication_envelope_error)?;
        }
        let limit = if fault == Some("capacity_candidate") {
            1
        } else {
            RECORD_LIMIT
        };
        let mut settled = self.current.settled();
        self.entry.receipt = match self.evidence {
            ReceiptEvidence::Point {
                acceptance,
                prior,
                change,
                push_outcomes,
                previous_logical_bytes,
            } => {
                let record = change
                    .map(serde_json::to_value)
                    .transpose()
                    .map_err(|_| corrupt())?;
                if !store.indexed_outcomes {
                    let record_bytes = record
                        .as_ref()
                        .map(|record| serde_json::to_vec(record).map(|v| v.len()))
                        .transpose()
                        .map_err(|_| corrupt())?
                        .unwrap_or(0);
                    let previous_bytes = if record.is_some() {
                        prior
                            .selected()
                            .map(|record| serde_json::to_vec(record).map(|v| v.len()))
                            .transpose()
                            .map_err(|_| corrupt())?
                            .unwrap_or(0)
                    } else {
                        0
                    };
                    let separator =
                        usize::from(record.is_some() && prior.selected().is_none() && prior.len() != 0);
                    let new_logical = serde_json::to_vec(&self.current)
                        .map_err(|_| corrupt())?
                        .len();
                    self.entry.logical_bytes = self
                        .entry
                        .logical_bytes
                        .checked_sub(previous_logical_bytes)
                        .and_then(|size| size.checked_sub(previous_bytes))
                        .ok_or_else(corrupt)?
                        + new_logical
                        + record_bytes
                        + separator;
                }
                (receipt.attempts, receipt.outcomes) =
                    prior.persist(store, &self.entry.key, next, record, push_outcomes)?;
                if store.indexed_outcomes {
                    let bytes = receipt.attempts.as_ref().map(attempts::Attempts::logical_array_bytes).transpose()?;
                    self.entry.logical_bytes = publication_bytes(&self.current, bytes)?;
                }
                if receipt.attempts.is_some() {
                    receipt.fields.remove("publications").ok_or_else(corrupt)?;
                }
                if let Some(outcomes) = &receipt.outcomes {
                    settled = outcomes.summary.tally.settled(&self.current);
                }
                receipt.acceptance = Some(acceptance);
                store.write("receipt", &self.entry.key, next, &receipt, limit)?
            }
            ReceiptEvidence::IndexedPush { mut previous, .. } => {
                let outcomes = previous.outcomes.take().ok_or_else(corrupt)?;
                let mut acceptance = previous.acceptance.take().ok_or_else(corrupt)?;
                let bytes = previous.attempts.as_ref().ok_or_else(corrupt)?.logical_array_bytes()?;
                self.entry.logical_bytes = publication_bytes(&self.current, Some(bytes))?;
                acceptance.has_push = outcomes.summary.tally.targets != 0;
                settled = outcomes.summary.tally.settled(&self.current);
                receipt.fields.remove("publications").ok_or_else(corrupt)?;
                receipt.attempts = previous.attempts.take();
                receipt.acceptance = Some(acceptance);
                receipt.outcomes = Some(outcomes);
                store.write("receipt", &self.entry.key, next, &receipt, limit)?
            }
            ReceiptEvidence::CompleteSelected(previous) => {
                let (pointer, bytes) = store.write_receipt(
                    &self.entry.key,
                    next,
                    receipt,
                    Some(&previous),
                    true,
                    true,
                    limit,
                )?;
                self.entry.set_summary_with_attempt_bytes(&self.current, bytes)?;
                pointer
            }
        };
        if fault == Some("after_index_insert") {
            return Err("crash_injected:after_index_insert".into());
        }
        if fault == Some("after_receipt") {
            return Err("crash_injected:after_receipt".into());
        }
        let unresolved = !settled;
        self.entry.unresolved_since = unresolved.then_some(self.current.started_at_ms);
        head.unresolved = head
            .unresolved
            .checked_sub(usize::from(self.was_unresolved))
            .ok_or_else(corrupt)?
            + usize::from(unresolved);
        head.retirable = head
            .retirable
            .checked_sub(usize::from(self.was_retirable))
            .ok_or_else(corrupt)?
            + usize::from(settled && self.current.operation_kind != "welcome");
        self.page[self.slot % WIDTH] = Some(self.entry);
        store.write_page(head, self.slot / WIDTH, next, &self.page)?;
        Ok(self.page)
    }
}

pub(in crate::durable) async fn mutate_attempt(
    sql: &AccountSql,
    key: [u8; 32],
    project: &str,
    row: &Row,
    operation: &str,
    attempt: AttemptIdentity<'_>,
    action: AttemptMutation<'_>,
    push: bool,
    fault: Option<&str>,
    allow_loopback: bool,
) -> Result<Option<(AttemptMutationResult, Trace)>> {
    let mut selector = None;
    for _ in 0..8 {
        let Some(account) = ScopedAccount::open_operational(sql, key, project, row, allow_loopback)? else {
            return Ok(None);
        };
        let result = mutate_open_attempt(account, operation, attempt, action, push, fault, None, selector.as_deref(), true).await?;
        let Some((AttemptMutationResult::PendingSelector(progress), _)) = &result else { return Ok(result); };
        selector = Some(progress["selectorContinuation"].as_str().ok_or_else(corrupt)?.to_owned());
    }
    Err("publication receipt awaits selector continuation".into())
}

async fn mutate_open_attempt(
    mut account: ScopedAccount<'_>,
    operation: &str,
    attempt: AttemptIdentity<'_>,
    action: AttemptMutation<'_>,
    push: bool,
    fault: Option<&str>,
    expected_group: Option<&GroupId>,
    selector_continuation: Option<&str>,
    _managed_receipt: bool,
) -> Result<Option<(AttemptMutationResult, Trace)>> {
    let row = account.row;
    let project = account.project;
    let key = account.key;
    let (selected, retired) = find_operation(
        &mut account.store,
        row,
        &account.head,
        project,
        &key,
        operation,
    )?;
    let Some((slot, page)) = selected else {
        return Err(if retired.is_some() {
            "publication is retired"
        } else {
            "publication is missing"
        }
        .into());
    };
    let entry = page[slot % WIDTH].clone().ok_or_else(corrupt)?;
    account.store.attempt_owner = Some(entry.key.clone());
    let material: Map<String, Value> =
        account.store.prepared_fields(&entry)?;
    let mut receipt: Receipt =
        account
            .store.read_receipt(&entry)?;
    let has_push = if let Some(tree) = &receipt.attempts {
        if !tree.is_indexed() || receipt.fields.contains_key("publications") {
            return Err(corrupt());
        }
        receipt.acceptance.as_ref().ok_or_else(corrupt)?.has_push
    } else {
        let records = receipt
            .fields
            .get("publications")
            .and_then(Value::as_array)
            .ok_or_else(corrupt)?;
        let acceptance = AttemptAcceptance::from_records(records)?;
        if receipt
            .acceptance
            .as_ref()
            .is_some_and(|summary| *summary != acceptance)
        {
            return Err(corrupt());
        }
        acceptance.has_push
    };
    if !account.head.indexed_outcomes && (push || has_push) {
        return account
            .mutate_complete_selected(
                operation,
                slot,
                page,
                entry,
                (material, receipt),
                attempt,
                action,
                push,
                fault,
            )
            .await;
    }
    let inline = receipt.fields.insert("publications".into(), json!([]));
    let (mut acceptance, prior) = match receipt.attempts.take() {
        Some(tree) => {
            if !tree.is_indexed() || inline.is_some() {
                return Err(corrupt());
            }
            let acceptance = receipt.acceptance.take().ok_or_else(corrupt)?;
            let located = tree.indexed_page(&mut account.store, &entry.key, attempt.id)?;
            (acceptance, AttemptVersion::Indexed { tree, located })
        }
        None => {
            let Some(Value::Array(records)) = inline else {
                return Err(corrupt());
            };
            attempts::Attempts::check_inline_scope(&mut account.store, &entry.key, attempt.id)?;
            let acceptance = AttemptAcceptance::from_records(&records)?;
            if receipt
                .acceptance
                .as_ref()
                .is_some_and(|summary| *summary != acceptance)
            {
                return Err(corrupt());
            }
            let mut matching = records
                .iter()
                .enumerate()
                .filter(|(_, row)| row["attempt_id"] == attempt.id);
            let position = matching.next().map(|(position, _)| position);
            if matching.next().is_some() {
                return Err(corrupt());
            }
            (acceptance, AttemptVersion::Inline { records, position })
        }
    };
    let mut current = join(&material, &receipt)?;
    if expected_group.is_some_and(|group| &current.group_id != group) {
        return Err("acknowledgement group does not match the prepared publication".into());
    }
    if account.head.indexed_outcomes && !push && matches!(action, AttemptMutation::Start)
        && settlement::window_elapsed(&current, marmot_worker_runtime::clock::unix_ms())
        && !settlement::TransitionEvidence::new(row, project, &key)
            .owns(&mut account.store, &account.head, &current.alert_id)?
    {
        return Err("publication delivery window elapsed".into());
    }
    let len = u32::try_from(prior.len()).map_err(|_| corrupt())?;
    let mut push_outcomes = if account.head.indexed_outcomes {
        Some(PointOutcomes::open(
            receipt.outcomes.take(),
            &prior,
            has_push,
        )?)
    } else {
        None
    };
    let settled = push_outcomes.as_ref().map_or_else(
        || current.settled(),
        |index| index.summary.tally.settled(&current),
    );
    if current.alert_id != operation || settled == entry.unresolved_since.is_some() {
        return Err(corrupt());
    }
    let previous_logical_bytes = serde_json::to_vec(&current).map_err(|_| corrupt())?.len();
    let was_retirable = settled && current.operation_kind != "welcome";
    let was_unresolved = !settled;
    let previous = prior.previous_record()?;

    let mut accepted = acceptance.messages.clone();
    let (proof, push_event) = if let Some(index) = &push_outcomes {
        let selected = if push || has_push {
            index.lookup(&mut account.store, &entry.key, attempt.event, len)?
        } else {
            (None, None)
        };
        if selected
            .1
            .as_ref()
            .is_some_and(outcomes::EventOutcome::accepted)
        {
            accepted.insert(attempt.event.into());
        }
        if !push && has_push && current.operation_kind == "welcome" {
            for event in welcome_event_ids(&current) {
                if event != attempt.event
                    && !accepted.contains(&event)
                    && index
                        .lookup(&mut account.store, &entry.key, &event, len)?
                        .1
                        .as_ref()
                        .is_some_and(outcomes::EventOutcome::accepted)
                {
                    accepted.insert(event);
                }
            }
        }
        selected
    } else {
        (None, None)
    };
    let push_accepted = push_event
        .as_ref()
        .is_some_and(outcomes::EventOutcome::accepted);
    let mut push_receipt = false;
    let (mut result, change, confirm) = match action {
        AttemptMutation::Start => {
            let role = if push {
                if !push_accepted {
                    if account.head.retained_images.is_some() {
                        let (session, directories) = retained::open_view(&mut account, &current.group_id)?;
                        directories.reader()?.run(&session, async {
                            validate_push_attempt_with_evidence(&session, operation, &current, attempt.event, false)
                        }).await?;
                    } else {
                        let protocol = account.protocol()?;
                        validate_push_attempt_with_evidence(&protocol, operation, &current, attempt.event, false)?;
                    }
                }
                "push"
            } else {
                if !marmot_worker_runtime::event_matches_publication(&current, attempt.event) {
                    return Err("attempt does not match the prepared event".into());
                }
                "message"
            };
            let (result, change) = stage_network_attempt(
                &mut current,
                role,
                attempt,
                previous.as_ref(),
                accepted.contains(attempt.event),
            );
            match result {
                AttemptStart::Accepted => {
                    return Ok(Some((
                        AttemptMutationResult::Start(false),
                        account.store.trace,
                    )));
                }
                AttemptStart::AlreadyRecorded => {
                    return Ok(Some((
                        AttemptMutationResult::Start(true),
                        account.store.trace,
                    )));
                }
                AttemptStart::Conflict => {
                    return Err("attempt identity conflicts with the prepared event".into());
                }
                AttemptStart::Recorded => (AttemptMutationResult::Start(true), change, false),
            }
        }
        AttemptMutation::Receipt { outcome, reason } if push => {
            if previous
                .as_ref()
                .is_some_and(|record| record.role != "push" || record.event_id != attempt.event)
            {
                return Err("push acknowledgement conflicts with the stored attempt".into());
            }
            if previous.is_some() && push_event.is_none() {
                return Err(corrupt());
            }
            let server = trigger_ack_server_with_evidence(
                &current,
                attempt.event,
                outcome,
                true,
                push_event.is_some(),
            )?;
            if push_accepted {
                let phase = push_outcomes
                    .as_ref()
                    .ok_or_else(corrupt)?
                    .summary
                    .tally
                    .phase();
                return Ok(Some((
                    AttemptMutationResult::Receipt(phase.into()),
                    account.store.trace,
                )));
            }
            if prior.cutoff_closes_receipt(outcome)
                || marmot_worker_runtime::ignore_expired_push_receipt(&current, outcome, previous.as_ref())
            {
                return Ok(Some((
                    AttemptMutationResult::Receipt(current.push_phase),
                    account.store.trace,
                )));
            }
            let change = stage_trigger_receipt(
                &mut current,
                attempt,
                outcome,
                reason,
                &server,
                previous.as_ref(),
            );
            push_receipt = true;
            (AttemptMutationResult::Receipt(String::new()), change, false)
        }
        AttemptMutation::Receipt { outcome, reason } => {
            let Some(change) = stage_message_receipt(
                &mut current,
                outcome,
                attempt,
                reason,
                previous.as_ref(),
                &accepted,
            )
            .map_err(|error| error.to_string())?
            else {
                return Ok(Some((
                    AttemptMutationResult::Receipt(current.message_phase),
                    account.store.trace,
                )));
            };
            if outcome == "relay_accepted" {
                acceptance.messages.insert(attempt.event.to_owned());
            }
            (
                AttemptMutationResult::Receipt(current.message_phase.clone()),
                Some(change.record),
                change.confirm,
            )
        }
    };
    if push {
        let index = push_outcomes.as_mut().ok_or_else(corrupt)?;
        if let Some(record) = &change {
            index.observe(
                proof,
                push_event,
                prior.position()?,
                record,
                previous.is_none(),
            )?;
            acceptance.has_push = true;
        }
        if push_receipt {
            let phase = index.summary.tally.phase();
            let first = index
                .summary
                .first_accepted
                .as_ref()
                .map(|(_, event)| event.clone());
            set_push_outcome(&mut current, phase, first);
            result = AttemptMutationResult::Receipt(phase.into());
        }
    }
    let edit = ReceiptEdit {
        slot,
        page,
        entry,
        material,
        current,
        evidence: ReceiptEvidence::Point {
            acceptance,
            prior,
            change,
            push_outcomes,
            previous_logical_bytes,
        },
        was_retirable,
        was_unresolved,
        allow_trigger_change: false,
    };
    #[cfg(mdk_selected_queries)]
    let recoverable_receipt = match action {
        AttemptMutation::Receipt { outcome: "relay_accepted", reason } if _managed_receipt && confirm && !push && fault.is_none() => {
            Some(retained::ReceiptWork {
                operation: operation.to_owned(), event: attempt.event.to_owned(), destination: attempt.destination.to_owned(),
                attempt: attempt.id.to_owned(), reason: reason.to_owned(),
            })
        }
        _ => None,
    };
    account.commit_attempt(edit, result, confirm, fault, selector_continuation,
        #[cfg(mdk_selected_queries)]
        recoverable_receipt,
    ).await
}

impl ScopedAccount<'_> {
    async fn mutate_complete_selected(
        mut self,
        operation: &str,
        slot: usize,
        page: Page,
        entry: Entry,
        records: (Map<String, Value>, Receipt),
        attempt: AttemptIdentity<'_>,
        action: AttemptMutation<'_>,
        push: bool,
        fault: Option<&str>,
    ) -> Result<Option<(AttemptMutationResult, Trace)>> {
        // Compatibility with MWG4 receipts, which have no push outcome index.
        let (material, prior, mut current) = self
            .store
            .complete_publication(&entry, records.0, records.1)?;
        if current.alert_id != operation || current.settled() == entry.unresolved_since.is_some() {
            return Err(corrupt());
        }
        let was_retirable = retirable(&current);
        let was_unresolved = !current.settled();
        let (result, confirm) = match action {
            AttemptMutation::Start => {
                let role = if push {
                    let protocol = self.protocol()?;
                    validate_push_attempt(&protocol, operation, &current, attempt.event)?;
                    "push"
                } else {
                    if !marmot_worker_runtime::event_matches_publication(&current, attempt.event) {
                        return Err("attempt does not match the prepared event".into());
                    }
                    "message"
                };
                match apply_network_attempt(
                    &mut current,
                    role,
                    attempt.id,
                    attempt.event,
                    attempt.destination,
                ) {
                    AttemptStart::Accepted => {
                        return Ok(Some((
                            AttemptMutationResult::Start(false),
                            self.store.trace,
                        )));
                    }
                    AttemptStart::AlreadyRecorded => {
                        return Ok(Some((AttemptMutationResult::Start(true), self.store.trace)));
                    }
                    AttemptStart::Conflict => {
                        return Err("attempt identity conflicts with the prepared event".into());
                    }
                    AttemptStart::Recorded => (AttemptMutationResult::Start(true), false),
                }
            }
            AttemptMutation::Receipt { outcome, reason } if push => {
                let server =
                    trigger_ack_server(&current, attempt.event, attempt.id, outcome, true)?;
                let (phase, changed) = apply_trigger_receipt(
                    &mut current,
                    outcome,
                    attempt.event,
                    attempt.destination,
                    attempt.id,
                    reason,
                    &server,
                );
                let result = AttemptMutationResult::Receipt(phase);
                if !changed {
                    return Ok(Some((result, self.store.trace)));
                }
                (result, false)
            }
            AttemptMutation::Receipt { outcome, reason } => {
                let change = apply_message_receipt(
                    &mut current,
                    outcome,
                    attempt.event,
                    attempt.destination,
                    attempt.id,
                    reason,
                )
                .map_err(|error| error.to_string())?;
                let result = AttemptMutationResult::Receipt(current.message_phase.clone());
                let Some(confirm) = change else {
                    return Ok(Some((result, self.store.trace)));
                };
                (result, confirm)
            }
        };
        let edit = ReceiptEdit {
            slot,
            page,
            entry,
            material,
            current,
            evidence: ReceiptEvidence::CompleteSelected(prior),
            was_retirable,
            was_unresolved,
            allow_trigger_change: false,
        };
        self.commit_attempt(edit, result, confirm, fault, None,
            #[cfg(mdk_selected_queries)]
            None,
        ).await
    }

    async fn commit_attempt(
        mut self,
        mut edit: ReceiptEdit,
        result: AttemptMutationResult,
        confirm: bool,
        fault: Option<&str>,
        selector_continuation: Option<&str>,
        #[cfg(mdk_selected_queries)]
        recoverable_receipt: Option<retained::ReceiptWork>,
    ) -> Result<Option<(AttemptMutationResult, Trace)>> {
        if !self.head.indexed_outcomes && self.head.active > TARGET && self.head.retirable > usize::from(edit.was_retirable) {
            return Ok(None);
        }
        let needs_readiness = matches!(
            edit.current.operation_kind.as_str(),
            "key_package" | "welcome"
        );
        if (confirm || needs_readiness) && self.head.retained_images.is_some() {
            #[allow(unused_mut)]
            let (session, mut directories) = retained::open_view(&mut self, &edit.current.group_id)?;
            let reader = directories.reader()?;
            reader.resume_selectors(selector_continuation)?;
            #[cfg(mdk_selected_queries)]
            let receipt_scope = if let Some(receipt) = &recoverable_receipt {
                use retained::StagedReceipt;
                let group = edit.current.group_id.clone();
                let continuing = match retained::resume_staged_receipt(&mut directories, &mut self.store, &group, receipt)? {
                    StagedReceipt::New => false,
                    StagedReceipt::Resume => true,
                    StagedReceipt::OtherAttempt => {
                        // The scheduler already owns a verified acceptance.
                        // A later attempt can retry after that exact receipt settles.
                        reader.collect(&mut self.store.trace);
                        return Ok(Some((AttemptMutationResult::Receipt("completion_unknown".into()), self.store.trace)));
                    }
                };
                Some((self.store.sql, self.key, self.project, self.row, group, continuing))
            } else {
                None
            };
            let committed = reader.run(&session, async {
                if confirm {
                    session.confirm_prepared(&mut edit.current).await.map_err(|error| error.to_string())?;
                }
                let trace = self.commit_protocol_change(
                    Some(&session), Some(PublicationChange::Receipt(edit)), fault,
                    Some(retained::ProtocolWrite::Update(directories)),
                )?;
                Ok(Some((result, trace)))
            }).await;
            if let Some(progress) = reader.pending_selectors()? {
                #[cfg(mdk_selected_queries)]
                if let Some((sql, key, project, row, group, continuing)) = receipt_scope {
                    if continuing || progress["stagedWelcome"] == true {
                        let scope = ScopedAccount::open_operational(sql, key, project, row, true)?.ok_or_else(corrupt)?;
                        let trace = retained::persist_staged_receipt(
                            scope, &group, recoverable_receipt.ok_or_else(corrupt)?, &progress, &reader,
                        )?;
                        return Ok(Some((AttemptMutationResult::Receipt("completion_unknown".into()), trace)));
                    }
                }
                return Ok(Some((AttemptMutationResult::PendingSelector(progress), Trace::default())));
            }
            return committed;
        }
        let protocol = if confirm || needs_readiness { Some(self.protocol()?) } else { None };
        if confirm {
            protocol
                .as_ref()
                .ok_or_else(corrupt)?
                .confirm_prepared(&mut edit.current)
                .await
                .map_err(|error| error.to_string())?;
        }
        let trace = self.commit_protocol_change(
            protocol.as_ref(), Some(PublicationChange::Receipt(edit)), fault, None,
        )?;
        Ok(Some((result, trace)))
    }
}
