"""Install the authoritative message path in the existing isolated Worker."""
from pathlib import Path
import shutil

fixtures = Path(__file__).resolve().parent
workspace = Path("crates/watchdog-marmot-worker")
assert not Path(".git").exists()


def replace(file, old, new):
    source = file.read_text()
    if source.count(old) != 1:
        raise ValueError(f"Unexpected pinned baseline in {file}: {old[:80]}")
    file.write_text(source.replace(old, new))


mdk = Path("../.phase3-mdk/crates")
trait = mdk / "traits/src/storage.rs"
replace(trait, "pub trait MessageStorage {", """pub trait MessageStorage {
    /// A transactional provider may make eager supersession immediately visible
    /// through a durable cutover and own bounded physical and forensic work.
    fn stage_replacement_supersession(
        &self, _group: &GroupId, _welcome: &MessageId, _before_epoch: u64, _discard_fork: bool,
    ) -> StorageResult<bool> { Ok(false) }
""")
join = mdk / "cgka-engine/src/group_lifecycle.rs"
replace(join, """                superseded =
                    crate::openmls_projection::retire_commits_superseded_by_replacement_welcome(
                        storage,
                        &group_id,
                        if consent.is_some() {
                            u64::MAX
                        } else {
                            mls_group.epoch().as_u64()
                        },
                    )?;""", """                let discard_fork = consent.is_some();
                let before_epoch = if discard_fork { u64::MAX } else { mls_group.epoch().as_u64() };
                if !storage.stage_replacement_supersession(&group_id, &welcome_id, before_epoch, discard_fork)? {
                    superseded = crate::openmls_projection::retire_commits_superseded_by_replacement_welcome(
                        storage, &group_id, before_epoch,
                    )?;
                }""")
projection = mdk / "cgka-engine/src/openmls_projection.rs"
start = projection.read_text()
left = start.index("        if record.state != MessageState::Sent && !unresolved_commit_state(record.state) {", start.index("fn retire_commits_superseded_by_replacement_welcome"))
right = start.index("        storage.update_message_state", left)
projection.write_text(start[:left] + """        let Some(source_epoch) = replacement_superseded_source_epoch(&record, replacement_epoch) else {
            continue;
        };
""" + start[right:])
replace(projection, "/// Re-open the raw transport rows the eviction era refused, so the join's own", """/// Classify a retained record using the same evidence as eager replacement.
pub fn replacement_superseded_source_epoch(record: &cgka_traits::message::MessageRecord, before_epoch: u64) -> Option<u64> {
    if record.state != MessageState::Sent && !unresolved_commit_state(record.state) {
        return None;
    }
    let payload = StoredMessagePayload::decode(&record.payload).ok()?;
    let message = payload.as_openmls_wire()?;
    let projection = project_mls_message(&message.payload).ok()?;
    let source_epoch = projection.source_epoch?;
    (projection.kind == OpenMlsContentKind::Commit && source_epoch < before_epoch).then_some(source_epoch)
}

/// Re-open the raw transport rows the eviction era refused, so the join's own""")

storage = workspace / "storage/src"
provider = storage / "lib.rs"
state = storage / "state.rs"
shutil.copyfile(fixtures / "message-overlay.rs", storage / "message_overlay.rs")
replace(provider, "mod buffered_provider;", """mod buffered_provider;
mod message_overlay;
pub use message_overlay::{message_content, with_message_reader, MessageContent, MessageMutation,
    MessageQuery, MessageRead, OrderedMessage, SupersessionDraft};""")
replace(state, "    pub(crate) probe_replay_enabled: bool,", """    pub(crate) probe_replay_enabled: bool,
    pub(crate) probe_read_depth: usize,
    pub(crate) message_overlay: Option<super::message_overlay::MessageOverlay>,""")
replace(state, "            probe_replay_enabled: false,", """            probe_replay_enabled: false,
            probe_read_depth: 0,
            message_overlay: None,""")
with (workspace / "runtime/src/lib.rs").open("a") as runtime:
    runtime.write("""
pub use cgka_engine::openmls_projection::replacement_superseded_source_epoch;
pub use mdk_do_storage::{message_content, with_message_reader, MessageContent, MessageMutation,
    MessageQuery, MessageRead, OrderedMessage, SupersessionDraft};
""")

for method, code in {
    "put_message": "return self.scoped_message_write(&record.id, Some(record));",
    "get_message": "return self.scoped_message_point(id)?.map(|(_, row)| row).ok_or(StorageError::NotFound);",
    "delete_message": "return self.scoped_message_delete(id);",
    "update_message_state": """let Some((_, mut row)) = self.scoped_message_point(id)? else {
                self.shared.probe_trace.call("update_absent_message")?;
                return Err(StorageError::NotFound);
            };
            row.state = new_state;
            if new_state != MessageState::PeelDeferred { row.deferred_peel = None; }
            return self.scoped_message_write(id, Some(&row));""",
    "list_messages": """return self.scoped_message_select(MessageQuery {
                group: group_id.clone(), states: Vec::new(), after_epoch: at_or_after_epoch,
                through_epoch: None, content: None,
            });""",
}.items():
    anchor = f'        self.shared.probe_trace.call("{method}")?;'
    replace(provider, anchor, anchor + f"""
        if self.probe_message_ledger_bound()? {{
            {code}
        }}""")

replace(provider, "impl MessageStorage for MemoryMdkStorage {", """impl MessageStorage for MemoryMdkStorage {
    fn release_message_for_replay(&self, record: &MessageRecord) -> StorageResult<()> {
        if self.probe_message_ledger_bound()? {
            return self.scoped_message_release(record);
        }
        self.delete_message(&record.id)
    }
""")
replace(provider, """        _filter: OpenMlsContentFilter,
    ) -> StorageResult<Vec<MessageRecord>> {
        self.list_messages_in_states(group_id, states, at_or_after_epoch)
    }""", """        filter: OpenMlsContentFilter,
    ) -> StorageResult<Vec<MessageRecord>> {
        if self.probe_message_ledger_bound()? {
            if states.is_empty() { return Ok(Vec::new()); }
            return self.scoped_message_select(MessageQuery { group: group_id.clone(),
                states: states.to_vec(), after_epoch: at_or_after_epoch, through_epoch: None,
                content: Some(filter) });
        }
        self.list_messages_in_states(group_id, states, at_or_after_epoch)
    }

    fn list_messages_in_states(&self, group_id: &GroupId, states: &[MessageState],
        epoch: EpochId) -> StorageResult<Vec<MessageRecord>> {
        if states.is_empty() { return Ok(Vec::new()); }
        if self.probe_message_ledger_bound()? {
            return self.scoped_message_select(MessageQuery { group: group_id.clone(),
                states: states.to_vec(), after_epoch: epoch, through_epoch: None, content: None });
        }
        Ok(self.list_messages(group_id, epoch)?.into_iter().filter(|row| states.contains(&row.state)).collect())
    }

    fn has_messages_in_states(&self, group_id: &GroupId, states: &[MessageState],
        epoch: EpochId) -> StorageResult<bool> {
        if states.is_empty() { return Ok(false); }
        if self.probe_message_ledger_bound()? {
            return self.scoped_message_exists(MessageQuery { group: group_id.clone(),
                states: states.to_vec(), after_epoch: epoch, through_epoch: None, content: None });
        }
        Ok(self.list_messages_in_states(group_id, states, epoch)?.len() != 0)
    }

    fn list_messages_in_states_at_epoch(&self, group_id: &GroupId, states: &[MessageState],
        epoch: EpochId) -> StorageResult<Vec<MessageRecord>> {
        if states.is_empty() { return Ok(Vec::new()); }
        if self.probe_message_ledger_bound()? {
            return self.scoped_message_select(MessageQuery { group: group_id.clone(),
                states: states.to_vec(), after_epoch: epoch, through_epoch: Some(epoch), content: None });
        }
        Ok(self.list_messages_in_states(group_id, states, epoch)?.into_iter().filter(|row| row.epoch == epoch).collect())
    }""")
replace(provider, """    fn put_pending_application_event(&self, event: &GroupEvent) -> StorageResult<()> {
        self.mutate(|state| state.put_pending_event(event))
    }""", """    fn put_pending_application_event(&self, event: &GroupEvent) -> StorageResult<()> {
        if self.probe_message_ledger_bound()? {
            let (group, id) = state::event_ids(event)?;
            let known = self.scoped_message_point(&id)?.is_some_and(|(_, row)| row.group_id == group);
            let result = self.mutate(|state| state.put_pending_event(event, Some(known)));
            if result.is_err() { self.shared.probe_trace.refuse()?; }
            return result;
        }
        self.mutate(|state| state.put_pending_event(event, None))
    }""")
replace(state, "fn event_ids(event: &GroupEvent)", "pub(super) fn event_ids(event: &GroupEvent)")
replace(state,
        "pub(crate) fn put_pending_event(&mut self, event: &GroupEvent) -> StorageResult<()> {",
        "pub(crate) fn put_pending_event(&mut self, event: &GroupEvent, ledger_known: Option<bool>) -> StorageResult<()> {")
replace(state, """        let known = self
            .messages
            .iter()
            .any(|record| record.id == message_id && record.group_id == group_id);""", """        let known = ledger_known.unwrap_or_else(|| self.messages.iter().any(|record|
            record.id == message_id && record.group_id == group_id));
""")

replace(provider, "impl MessageStorage for MemoryMdkStorage {", """impl MessageStorage for MemoryMdkStorage {
    fn stage_replacement_supersession(
        &self, group: &GroupId, welcome: &MessageId, before_epoch: u64, discard_fork: bool,
    ) -> StorageResult<bool> {
        self.probe_stage_supersession(group, welcome, before_epoch, discard_fork)
    }
""")

replace(provider, "    fn has_atomic_group_savepoints(&self) -> bool {", """    fn with_read_snapshot<T,E,F>(&self, f: F) -> Result<T,E>
    where E: From<StorageError>, F: FnOnce(&Self) -> Result<T,E> {
        if self.probe_message_ledger_bound().map_err(E::from)? {
            self.with_probe_read_snapshot(f)
        } else {
            self.with_transaction(f)
        }
    }

    fn rollback_group_state_keeping_live_records(
        &self, group: &GroupId, name: &str,
    ) -> StorageResult<()> {
        self.rollback_group_state_to_snapshot(group, name)
    }

    fn has_atomic_group_savepoints(&self) -> bool {""")

# These paths directly manipulate the old live vector instead of MessageStorage.
# Reject them in the new authority until there is a bounded granular equivalent.
for signature in [
    "fn delete_group(&self, id: &GroupId) -> StorageResult<()> {",
    "fn forget_group_local(&self, id: &GroupId, at: cgka_traits::Timestamp) -> StorageResult<bool> {",
]:
    replace(provider, signature, signature + """
        if self.probe_message_ledger_bound()? {
            return self.refuse_message_operation("granular group deletion must reconcile its message index");
        }""")
replace(provider, """        _checkpoint: bool,
    ) -> StorageResult<()> {
        let image =""", """        _checkpoint: bool,
    ) -> StorageResult<()> {
        if full_messages && self.probe_message_ledger_bound()? {
            return self.refuse_message_operation("granular full image capture is unavailable");
        }
        let image =""")
replace(provider, """        .ok_or_else(|| StorageError::SnapshotMissing(name.to_owned()))?;
        bag.state
            .restore_image""", """        .ok_or_else(|| StorageError::SnapshotMissing(name.to_owned()))?;
        if messages && image.messages.is_some() && bag.state.message_overlay.is_some() {
            return self.refuse_message_operation("granular full image restore is unavailable");
        }
        bag.state
            .restore_image""")

runtime_path = workspace / "runtime/src/lib.rs"
replace(runtime_path, """        let parsed: transport_nostr_peeler::NostrTransportEvent = serde_json::from_value(event)
            .map_err(|error| SessionError::Engine(error.to_string()))?;
        let message = parsed
            .to_transport_message()
            .map_err(|error| SessionError::Engine(error.to_string()))?;
        self.ingest(message).await
    }

    pub async fn ingest(&self, message: TransportMessage) -> Result<Vec<String>, SessionError> {
        let mut engine = self.engine()?;
        let prior = engine.drain_events();
        engine.ingest(message).await.map_err(map_engine)?;""", """        self.ingest_observed(Self::probe_parse_transport_event(event)?, None).await.map(|(_, chats)| chats)
    }

    pub fn probe_parse_transport_event(event: serde_json::Value) -> Result<TransportMessage, SessionError> {
        let parsed: transport_nostr_peeler::NostrTransportEvent = serde_json::from_value(event)
            .map_err(|error| SessionError::Engine(error.to_string()))?;
        parsed.to_transport_message().map_err(|error| SessionError::Engine(error.to_string()))
    }

    pub async fn ingest(&self, message: TransportMessage) -> Result<Vec<String>, SessionError> {
        self.ingest_observed(message, None).await.map(|(_, chats)| chats)
    }

    pub async fn probe_ingest_released(&self, event: serde_json::Value, group: &GroupId)
        -> Result<(cgka_traits::ingest::IngestOutcome, Vec<String>), SessionError> {
        self.ingest_observed(Self::probe_parse_transport_event(event)?, Some(group)).await
    }

    async fn ingest_observed(&self, message: TransportMessage, group: Option<&GroupId>)
        -> Result<(cgka_traits::ingest::IngestOutcome, Vec<String>), SessionError> {
        let mut engine = self.engine()?;
        let prior = engine.drain_events();
        let outcome = engine.ingest(message).await.map_err(map_engine)?;""")
replace(runtime_path, """        self.record_group_events(prior)?;
        let chats = self.record_group_events(events)?;
        self.note_epochs()?;""", """        let chats = match group {
            Some(group) => {
                let mut chats = self.probe_record_scoped_events(group, prior)?;
                chats.extend(self.probe_record_scoped_events(group, events)?);
                chats
            }
            None => {
                self.record_group_events(prior)?;
                self.record_group_events(events)?
            }
        };
        self.note_epochs()?;""")
replace(runtime_path, """        let _ = self.storage.bump_revision().map_err(map_storage)?;
        Ok(chats)
    }

    fn record_group_events""", """        let _ = self.storage.bump_revision().map_err(map_storage)?;
        Ok((outcome, chats))
    }

    fn record_group_events""")

directory = workspace / "worker/src/durable/vertical"
shutil.copyfile(fixtures / "message-identities.rs", directory / "message_identities.rs")
vertical = directory.with_suffix(".rs")

shutil.copyfile(fixtures / "sync-probe.rs", directory / "sync_probe.rs")
replace(vertical, "mod dynamic;", "mod dynamic;\npub(super) mod sync_probe;")
durable = workspace / "worker/src/durable.rs"
start = durable.read_text()
left = start.index("fn sync_plan(")
right = start.index("struct CursorView", left)
part = start[left:right]
part = part.replace("    let row = load(sql)?.ok_or(\"account is not initialized\")?;", """    if allow_loopback {
        if let Some(gate) = vertical::sync_probe::plan(sql, &storage_key, project, command)? { return Ok(gate); }
    }
    let row = load(sql)?.ok_or("account is not initialized")?;""", 1)
part = part.replace("    verify_configured_identity(&session, command)?;", """    plan_session_sync(&session, allow_loopback, command)
}

fn plan_session_sync(session: &Session, allow_loopback: bool, command: &Command) -> std::result::Result<Gate, String> {
    verify_configured_identity(session, command)?;""", 1)
part = part.replace("    let row = load(sql)?.ok_or(\"account is not initialized\")?;\n    let mut scoped", """    if stream.starts_with("phase3-sync/") || stream.starts_with("phase3-recovery/") {
        return vertical::sync_probe::ingest(sql, &storage_key, project, events, stream).await;
    }
    let row = load(sql)?.ok_or("account is not initialized")?;
    let mut scoped""", 1)
assert "vertical::sync_probe::plan" in part and "vertical::sync_probe::ingest" in part
durable.write_text(start[:left] + part + start[right:])

replace(vertical, "    io: BTreeMap<String, Counts>,\n}", "    io: BTreeMap<String, Counts>,\n    read_budget: Option<usize>,\n}")
vertical.write_text(vertical.read_text().replace("io: BTreeMap::new(),", "io: BTreeMap::new(),\n        read_budget: None,"))
replace(vertical, """        let found = self
            .sql
            .exec(
                "SELECT revision, CASE WHEN length(sealed) <= ? THEN sealed END FROM probe_record WHERE name = ?",
                vec![i64::try_from(max_sealed).map_err(display)?.into(), name.into()],""", """        let upper = self.read_budget.map_or(max_sealed, |remaining| remaining.min(max_sealed));
        let found = self
            .sql
            .exec(
                "SELECT revision, CASE WHEN length(sealed) <= ? THEN sealed END FROM probe_record WHERE name = ?",
                vec![i64::try_from(upper).map_err(display)?.into(), name.into()],""")
replace(vertical, """                let blob = sql_blob(&row[1])?;
                let count = self.io.entry""", """                if upper < max_sealed && !matches!(&row[1], SqlStorageValue::Blob(_)) {
                    return Err("message operation exceeded its sealed proof allowance".into());
                }
                let blob = sql_blob(&row[1])?;
                if let Some(remaining) = self.read_budget.as_mut() { *remaining -= blob.len(); }
                let count = self.io.entry""")
replace(vertical, "mod message_ledger;", "mod message_ledger;\nmod message_identities;")
replace(vertical, "struct Authority {\n    group: String,", """struct Authority {
    group: String,
    #[serde(default)]
    message_ledger: bool,""")
replace(vertical, "    if action == \"seed\" {", '    if matches!(action, "seed" | "seed_ledger") {')
replace(vertical, "            expected: BTreeMap::new(),", """            expected: BTreeMap::new(),
            message_ledger: action == "seed_ledger",""")
replace(vertical, """            let journal = db.save_protocol(&mut root, 1, &sender, MlsIndex::default(), &[])?;""", """            if root.message_ledger {
                dynamic::import_messages(&mut db, &mut root, 1, &group, &sender)?;
            }
            let journal = db.save_protocol(&mut root, 1, &sender, MlsIndex::default(), &[])?;""")
replace(vertical, '        for name in ["welcome", "alert", "update"] {',
        '        for name in ["welcome", "alert", "alert-scale", "update"] {')
replace(vertical, """        let history: Vec<Value> = if omit_history {""", """        if root.message_ledger && root.expected.contains_key("protocol-messages/selected") {
            return Err("message authority contains a compatibility snapshot".into());
        }
        let history: Vec<Value> = if omit_history || root.message_ledger {""")
replace(vertical, """        self.put(root, "protocol-messages/selected", rev, &messages)?;""", """        if root.message_ledger {
            if messages.as_array().is_none_or(|rows| !rows.is_empty()) {
                return Err("granular message write tried to serialize a live compatibility vector".into());
            }
        } else {
            self.put(root, "protocol-messages/selected", rev, &messages)?;
        }""")
replace(vertical, """    if let Some(replay_action) = action.strip_prefix("replay_") {""", """    if root.message_ledger && !action.starts_with("dynamic_")
        && !matches!(action, "update_stage" | "update_receipt" | "ack" | "receipt") {
        return Err("loopback operation has no authorized granular message scope".into());
    }
    if let Some(replay_action) = action.strip_prefix("replay_") {""")
replace(vertical, "    let dynamic_confirm = matches!(action,", """    let mut message_control = if root.message_ledger {
        Some(dynamic::read(db, root)?)
    } else {
        None
    };
    let message_scope = message_control.as_ref().map(|control| {
        dynamic::MessageScope::bind(db, root, rev, control, &session)
    }).transpose()?;
    let dynamic_confirm = matches!(action,""")
replace(vertical, """    if stage {
        session
            .self_update("update", &group)
            .await
            .map_err(display)?;
    } else {
        session.confirm("update").await.map_err(display)?;
    }
    let next_epoch""", """    let execute = async {
        if stage {
            session.self_update("update", &group).await.map_err(display)?;
        } else {
            session.confirm("update").await.map_err(display)?;
        }
        Ok::<(), String>(())
    };
    if let Some(scope) = &message_scope {
        scope.run(&session, execute).await?;
        scope.collect(db)?;
    } else {
        execute.await?;
    }
    let next_epoch""")
replace(vertical, """        if dynamic_confirm {
            dynamic::stage_wake(db, root, rev + 1, &group, session.storage().probe_replay_wake().map_err(display)?)?;
        }""", """        if let Some(control) = message_control.as_mut() {
            dynamic::commit_messages(db, rev + 1, &group, control, &session)?;
            if dynamic_confirm {
                dynamic::stage_wake(control, rev + 1, &group, session.storage().probe_replay_wake().map_err(display)?)?;
            }
            dynamic::write_control(db, root, rev + 1, control)?;
        }""")
replace(vertical, '                "UPDATE probe_head SET revision=? WHERE id=1 AND revision=?",\n                vec![next.into(), expected.into()],', '''                "UPDATE probe_head SET revision=? WHERE id=1 AND revision=? AND generation=? AND account=?",
                vec![next.into(), expected.into(), i64::try_from(self.generation).map_err(display)?.into(), self.account.as_str().into()],''')

# A compatible account document still carries group and OpenMLS metadata.
# The authoritative message roots and continuation/output slots are scoped
# separately, and the engine uses the pinned lazy startup API in this mode.
replace(runtime_path, "        engine.hydrate_all_stored_groups().map_err(map_engine)?;", """        if self.storage.probe_message_ledger_bound().map_err(map_storage)? {
            engine.hydrate_stable_groups_from_storage().map_err(map_engine)?;
        } else {
            engine.hydrate_all_stored_groups().map_err(map_engine)?;
        }""")
replace(vertical, "    message_ledger: bool,", "    message_ledger: bool,\n    #[serde(default)]\n    secondary: Option<String>,")
replace(vertical, 'if matches!(action, "seed" | "seed_ledger") {',
        'if matches!(action, "seed" | "seed_ledger" | "seed_two_ledgers") {')
replace(vertical, """        let (recipient, package): (String, KeyPackage) =
            serde_json::from_str(seed.ok_or("missing synthetic native peer")?).map_err(display)?;""", """        let args = seed.ok_or("missing synthetic native peer")?;
        let (recipient, package, additional) = if action == "seed_two_ledgers" {
            let (identity, [primary, secondary]): (String, [KeyPackage; 2]) =
                serde_json::from_str(args).map_err(display)?;
            (identity, primary, Some(secondary))
        } else {
            let (identity, package): (String, KeyPackage) = serde_json::from_str(args).map_err(display)?;
            (identity, package, None)
        };""")
replace(vertical, """            .create_group("welcome", "qualification", vec![package], relays)""",
        """            .create_group("welcome", "qualification", vec![package], relays.clone())""")
replace(vertical, """        let welcome = welcomes.pop().ok_or("missing welcome")?;
        let mut root""", """        let welcome = welcomes.pop().ok_or("missing welcome")?;
        let secondary = if let Some(package) = additional {
            let source = hex::encode(group.as_slice());
            let (group, mut welcomes) = sender.create_conversation("welcome-secondary", "second qualification group",
                vec![package], relays, Some(("second-fixture-conversation", &source))).await.map_err(display)?;
            Some((hex::encode(group.as_slice()), welcomes.pop().ok_or("missing secondary welcome")?))
        } else {
            None
        };
        let mut root""")
replace(vertical, '            message_ledger: action == "seed_ledger",',
        '            message_ledger: action != "seed",\n            secondary: secondary.as_ref().map(|(group, _)| group.clone()),')
replace(vertical, """            db.put(&mut root, "prepared/welcome", 1, &journal[0])?;""", """            for name in if root.secondary.is_some() { &["welcome", "welcome-secondary"][..] } else { &["welcome"][..] } {
                let row = journal.as_array().and_then(|rows| rows.iter().find(|row| row["alert_id"] == *name))
                    .ok_or("missing ready group preparation")?;
                db.put(&mut root, &format!("prepared/{name}"), 1, row)?;
            }""")
replace(vertical, '''        return Ok(json!({"revision": 1, "welcome": welcome, "trace": db.io}));''',
        '''        return Ok(json!({"revision":1,"welcome":welcome,"secondaryWelcome":secondary.map(|(_, welcome)| welcome),"trace":db.io}));''')
replace(vertical, '''for name in ["welcome", "alert", "alert-scale", "update"]''',
        '''for name in ["welcome", "welcome-secondary", "alert", "alert-scale", "update", "update-secondary"]''')
replace(vertical, '''                if name == "update" {
                    let control: Value = self.read(root, "receipt/update")?;''',
        '''                if matches!(name, "update" | "update-secondary") {
                    let control: Value = self.read(root, &format!("receipt/{name}"))?;''')
replace(vertical, '''if matches!(dynamic_action, "confirm" | "confirm_abort")''',
        '''if matches!(dynamic_action, "confirm" | "confirm_abort" | "secondary_confirm" | "secondary_confirm_abort" | "secondary_update_stage")''')
replace(vertical, '''    let group = GroupId::new(hex::decode(&root.group).map_err(display)?);
    let epoch = session.epoch(&group).map_err(display)?;
    let stage = action == "update_stage";''',
        '''    let secondary = action.starts_with("dynamic_secondary_");
    let group_hex = if secondary { root.secondary.as_ref().ok_or("missing secondary group")? } else { &root.group };
    let group = GroupId::new(hex::decode(group_hex).map_err(display)?);
    let operation = if secondary { "update-secondary" } else { "update" };
    let epoch = session.epoch(&group).map_err(display)?;
    let stage = matches!(action, "update_stage" | "dynamic_secondary_update_stage");''')
replace(vertical, "Some(dynamic::read(db, root)?)", "Some(dynamic::read(db, root, &group)?)")
replace(vertical, '''matches!(action, "dynamic_confirm" | "dynamic_confirm_abort")''',
        '''matches!(action, "dynamic_confirm" | "dynamic_confirm_abort" | "dynamic_secondary_confirm" | "dynamic_secondary_confirm_abort")''')
replace(vertical, 'session.self_update("update", &group).await.map_err(display)?;',
        'session.self_update(operation, &group).await.map_err(display)?;')
replace(vertical, 'session.confirm("update").await.map_err(display)?;',
        'session.confirm(operation).await.map_err(display)?;')
replace(vertical, 'rows.iter().find(|row| row["alert_id"] == "update")',
        'rows.iter().find(|row| row["alert_id"] == operation)')
replace(vertical, 'db.put(root, "prepared/update", rev + 1, row)?;',
        'db.put(root, &format!("prepared/{operation}"), rev + 1, row)?;')
replace(vertical, '''            "receipt/update",
            rev + 1,''','''            &format!("receipt/{operation}"),
            rev + 1,''')
vertical.write_text(vertical.read_text().replace('matches!(action, "update_abort" | "dynamic_confirm_abort")',
    'matches!(action, "update_abort" | "dynamic_confirm_abort" | "dynamic_secondary_confirm_abort")'))
replace(runtime_path, """        let mut engine = self.engine()?;
        // A restarted engine restores a staged evolution under a new pending""", """        let mut engine = self.engine()?;
        if self.storage.probe_message_ledger_bound().map_err(map_storage)? {
            engine.ensure_hydrated(&existing.group_id).map_err(map_engine)?;
        }
        // A restarted engine restores a staged evolution under a new pending""")
replace(runtime_path, """        let mut engine = self.engine()?;
        let allowed = member_ids_for(&self.public_key_hex(), &admission.roster);""", """        let mut engine = self.engine()?;
        if self.storage.probe_message_ledger_bound().map_err(map_storage)? {
            engine.ensure_hydrated(group_id).map_err(map_engine)?;
        }
        let allowed = member_ids_for(&self.public_key_hex(), &admission.roster);""")
