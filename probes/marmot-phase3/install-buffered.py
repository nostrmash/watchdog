"""Add the experimental provider and true buffered-replay route to scratch."""
from pathlib import Path
import shutil

fixtures = Path(__file__).resolve().parent
workspace = Path("crates/watchdog-marmot-worker")
assert not Path(".git").exists()


def replace(file, old, new):
    source = file.read_text()
    if source.count(old) != 1:
        raise ValueError(f"Unexpected pinned baseline in {file}")
    file.write_text(source.replace(old, new))


directory = workspace / "worker/src/durable/vertical"
shutil.copyfile(fixtures / "dynamic-replay.rs", directory / "dynamic.rs")
shutil.copyfile(fixtures / "typed-images.rs", directory / "typed_images.rs")
shutil.copyfile(fixtures.parents[1] / workspace / "worker/src/durable/granular/scoped/live_messages/ledger.rs", directory / "message_ledger.rs")
vertical = directory.with_suffix(".rs")
replace(vertical, "mod replay;", "mod replay;\nmod dynamic;\nmod message_ledger;\nmod typed_images;")
replace(vertical, "fn display(error:", """fn mls_row_name(db: &Store<'_>, key: &str, ordinal: u64) -> Fallible<String> {
    let owner = marmot_worker_runtime::probe_openmls_owner(key)?;
    let scope = db.cipher()?.operation_key(&owner).map_err(display)?;
    Ok(format!("mls-item/{scope}/{ordinal}"))
}

fn display(error:""")
replace(vertical, 'let path = format!("mls-item/{}/{}", root.group, slot.ordinal);',
        'let path = mls_row_name(self, key, slot.ordinal)?;')
replace(vertical, '&format!("mls-item/{}/{}", root.group, slot.ordinal),',
        '&mls_row_name(self, &pair.key_hex, slot.ordinal)?,')
replace(vertical, '&format!("mls-item/{}/{}", root.group, ordinal),',
        '&mls_row_name(self, &pair.key_hex, ordinal)?,')
replace(vertical, '''for slot in prior.values() {
            let name = format!("mls-item/{}/{}", root.group, slot.ordinal);''',
        '''for (key, slot) in &prior {
            let name = mls_row_name(self, key, slot.ordinal)?;''')
replace(vertical, '    if action == "seed" {', """    if matches!(action, "seed_removed" | "seed_rejoin") {
        return dynamic::seed_replacement_source(sql, master, project, seed, action == "seed_removed");
    }
    if action == "seed" {""")
replace(vertical, '    if action == "ack" || action == "receipt" {',
        '''    if let Some(typed_action) = action.strip_prefix("typed_") {
        return typed_images::run(&mut db, &mut root, revision, typed_action);
    }
    if let Some(dynamic_action) = action.strip_prefix("dynamic_") {
        if matches!(dynamic_action, "confirm" | "confirm_abort") {
            return update(&mut db, &mut root, revision, action).await;
        }
        return dynamic::run(&mut db, &mut root, revision, dynamic_action, seed).await;
    }
    if action == "ack" || action == "receipt" {''')
replace(vertical, '    let stage = action == "update_stage";', '''    let stage = action == "update_stage";
    let dynamic_confirm = matches!(action, "dynamic_confirm" | "dynamic_confirm_abort");
    if dynamic_confirm {
        session.storage().enable_probe_replay_wakes().map_err(display)?;
    }''')
replace(vertical, '''        if action == "update_abort" {
            return Err("injected update abort".into());
        }''', '''        if dynamic_confirm {
            dynamic::stage_wake(db, root, rev + 1, &group, session.storage().probe_replay_wake().map_err(display)?)?;
        }
        if matches!(action, "update_abort" | "dynamic_confirm_abort") {
            return Err("injected update abort".into());
        }''')
replace(vertical, '    if action == "update_abort"\n        && mutation',
        '    if matches!(action, "update_abort" | "dynamic_confirm_abort")\n        && mutation')

storage = workspace / "storage/src"
key_classifier = fixtures.parents[1] / workspace / "storage/src/openmls_keys.rs"
key_tests = fixtures / "openmls-keys-tests.rs"
(storage / "openmls_keys.rs").write_text(key_classifier.read_text() + "\n" + key_tests.read_text())
replace(storage / "lib.rs", "mod provider_trace;", "mod provider_trace;\nmod openmls_keys;\npub use openmls_keys::{identify as identify_probe_openmls_key, KeyOwner as ProbeOpenMlsOwner};")
state = storage / "state.rs"
content = state.read_text()
start = content.index("pub(crate) fn group_mls_rows(")
end = content.index("pub(crate) fn is_key_package_storage_key(", start)
content = content[:start] + """pub(crate) fn group_mls_rows(
    storage: &MemoryStorage,
    group_id: &GroupId,
) -> StorageResult<Vec<(Vec<u8>, Vec<u8>)>> {
    let guard = storage.values.read()
        .map_err(|_| StorageError::Backend("openmls storage lock failed".into()))?;
    let mut scoped = Vec::new();
    for (key, value) in guard.iter() {
        if super::openmls_keys::group_owns(key, group_id)? {
            scoped.push((key.clone(), value.clone()));
        }
    }
    Ok(scoped)
}

pub(crate) fn replace_group_mls(
    storage: &MemoryStorage,
    group_id: &GroupId,
    rows: &[(Vec<u8>, Vec<u8>)],
) -> StorageResult<()> {
    for (key, _) in rows {
        if !super::openmls_keys::group_owns(key, group_id)? {
            return Err(StorageError::Serialization("OpenMLS image row outside typed ownership".into()));
        }
    }
    let mut guard = storage.values.write()
        .map_err(|_| StorageError::Backend("openmls storage lock failed".into()))?;
    let mut removed = Vec::new();
    for key in guard.keys() {
        if super::openmls_keys::group_owns(key, group_id)? {
            removed.push(key.clone());
        }
    }
    for key in removed {
        guard.remove(&key);
    }
    for (key, value) in rows {
        guard.insert(key.clone(), value.clone());
    }
    Ok(())
}

fn remove_group_mls(storage: &MemoryStorage, group_id: &GroupId) -> StorageResult<()> {
    replace_group_mls(storage, group_id, &[])
}

""" + content[end:]
state.write_text(content)
replace(state, "    guard.clear();\n    guard.extend(rows);", """    for (key, _) in &rows {
        super::openmls_keys::identify(key)?;
    }
    guard.clear();
    guard.extend(rows);""")
shutil.copyfile(fixtures / "buffered-provider.rs", storage / "buffered_provider.rs")
replace(storage / "lib.rs", "mod provider_trace;", "mod provider_trace;\nmod buffered_provider;")
replace(storage / "lib.rs", "    probe_trace: provider_trace::ProviderTrace,",
        "    probe_trace: provider_trace::ProviderTrace,\n    probe_buffered_page: Mutex<Option<buffered_provider::BoundPage>>,")
replace(storage / "lib.rs", "                probe_trace: provider_trace::ProviderTrace::default(),",
        "                probe_trace: provider_trace::ProviderTrace::default(),\n                probe_buffered_page: Mutex::new(None),")
replace(storage / "lib.rs", "impl MessageStorage for MemoryMdkStorage {", """
impl MessageStorage for MemoryMdkStorage {
    fn buffered_replay_page(
        &self, group: &GroupId, window: cgka_traits::storage::BufferedReplayWindow,
    ) -> StorageResult<cgka_traits::storage::BufferedReplayPage> {
        self.take_probe_replay_page(group, buffered_provider::BoundedSelector::Replay(window))
    }

    fn refused_raw_repair_page(
        &self, group: &GroupId, window: cgka_traits::storage::RefusedRepairWindow,
    ) -> StorageResult<cgka_traits::storage::BufferedReplayPage> {
        self.take_probe_replay_page(group, buffered_provider::BoundedSelector::Refused(window))
    }

    fn stage_buffered_replay_wake(&self, group: &GroupId) -> StorageResult<bool> {
        self.queue_probe_replay_wake(group)
    }

    fn stage_refused_repair_wake(&self, group: &GroupId, floor: EpochId) -> StorageResult<bool> {
        self.queue_probe_refused_repair(group, floor)
    }
""")
replace(storage / "state.rs", "pub(crate) struct State {", """
pub(crate) struct State {
    pub(crate) probe_replay_enabled: bool,
    pub(crate) probe_replay_wake: Option<GroupId>,
    pub(crate) probe_refused_repair: Option<(GroupId, EpochId)>,
""")
replace(storage / "state.rs", "    pub(crate) fn new() -> Self {\n        Self {", """
    pub(crate) fn new() -> Self {
        Self {
            probe_replay_enabled: false,
            probe_replay_wake: None,
            probe_refused_repair: None,
""")
replace(storage / "provider_trace.rs", "    pub(super) fn require_covered", """
    pub(super) fn refuse(&self) -> StorageResult<()> {
        let mut calls = self.calls.lock().map_err(|_| StorageError::Backend("probe trace poisoned".into()))?;
        *calls.entry("unloaded").or_default() += 1;
        Ok(())
    }

    pub(super) fn require_covered""")
runtime = workspace / "runtime/src/lib.rs"
with runtime.open("a") as source:
    source.write('''

pub fn probe_openmls_owner(key_hex: &str) -> Result<String, String> {
    let key = hex::decode(key_hex).map_err(|error| error.to_string())?;
    let identity = mdk_do_storage::identify_probe_openmls_key(&key).map_err(|error| error.to_string())?;
    Ok(match identity.owner {
        mdk_do_storage::ProbeOpenMlsOwner::Account => "mdk-openmls-account".into(),
        mdk_do_storage::ProbeOpenMlsOwner::Group(group) => format!("mdk-openmls-group\\0{}", hex::encode(group)),
    })
}

impl Session {
    pub async fn probe_evolve_membership(
        &self, intent: SendIntent,
    ) -> Result<(TransportMessage, Vec<TransportMessage>), SessionError> {
        let mut engine = self.engine()?;
        let SendResult::GroupEvolution { msg, welcomes, pending, .. } = engine.send(intent).await.map_err(map_engine)? else {
            return Err(SessionError::Engine("qualification expected a prepared evolution".into()));
        };
        engine.confirm_published(pending).await.map_err(map_engine)?;
        Ok((msg, welcomes))
    }

    pub async fn probe_realize_removal(
        &self, group: &GroupId, message: TransportMessage,
    ) -> Result<(), SessionError> {
        let mut engine = self.engine()?;
        let disposition = engine.ingest(message).await.map_err(map_engine)?;
        let result = engine.converge_stored_openmls_messages_at(group, 1_000_000).map_err(map_engine)?;
        if result.convergence_status != cgka_engine::canonicalization::ConvergenceStatus::Settled
            || !engine.group_record(group).map_err(map_engine)?.removed
        {
            return Err(SessionError::Engine(format!(
                "qualification removal did not settle: {:?}, {:?}", disposition, result.convergence_status
            )));
        }
        self.record_group_events(engine.drain_events())?;
        self.note_epochs()
    }

    pub fn probe_advance_refused_repair(
        &self,
        group: &GroupId,
        window: cgka_traits::storage::RefusedRepairWindow,
    ) -> Result<cgka_traits::storage::RefusedRepairProgress, SessionError> {
        self.engine()?.advance_refused_repair_page(group, window).map_err(map_engine)
    }

    pub async fn probe_advance_buffered_replay(
        &self,
        group: &GroupId,
        window: cgka_traits::storage::BufferedReplayWindow,
    ) -> Result<(cgka_traits::storage::BufferedReplayProgress, Vec<String>), SessionError> {
        let mut engine = self.engine().map_err(|error| map_engine(format!("open buffered replay: {error}")))?;
        let prior = engine.drain_events();
        let progress = engine.advance_buffered_replay_page(group, window).await
            .map_err(|error| map_engine(format!("apply buffered replay: {error}")))?;
        let events = engine.drain_events();
        drop(engine);
        let mut chats = self.probe_record_scoped_events(group, prior)?;
        chats.extend(self.probe_record_scoped_events(group, events)?);
        self.note_epochs()?;
        self.storage.bump_revision().map_err(map_storage)?;
        Ok((progress, chats))
    }

    pub(crate) fn probe_record_scoped_events(
        &self,
        group: &GroupId,
        events: Vec<GroupEvent>,
    ) -> Result<Vec<String>, SessionError> {
        let scoped = events.into_iter().filter(|event| match event {
            GroupEvent::GroupMemberLeavesRemoved { group_id, .. }
            | GroupEvent::MessageReceived { group_id, .. }
            | GroupEvent::GroupJoined { group_id, .. } => group_id == group,
            _ => false,
        }).collect();
        self.record_group_events(scoped)
    }

    pub async fn probe_rejoin_offer(&self, group: &GroupId, message: TransportMessage) -> Result<Vec<u8>, SessionError> {
        use cgka_traits::ingest::{IngestOutcome, LocalIngestState};
        let id = message.id.clone();
        let mut engine = self.engine()?;
        let result = engine.ingest(message).await.map_err(map_engine)?;
        if !matches!(result, IngestOutcome::LocalState { state: LocalIngestState::RejoinConfirmationRequired }) {
            return Err(SessionError::Engine(format!("expected exact consent offer: {result:?}")));
        }
        engine.pending_group_rejoins_for(Some(group)).map_err(map_engine)?.into_iter()
            .find(|candidate| candidate.message_id == id).and_then(|candidate| candidate.rejoin)
            .map(|offer| offer.local_state_token)
            .ok_or_else(|| SessionError::Engine("native rejoin offer is missing".into()))
    }

    pub async fn probe_confirm_rejoin(&self, group: &GroupId, welcome: &cgka_traits::MessageId,
        state_token: &[u8]) -> Result<(), SessionError> {
        let confirmed = self.engine()?.confirm_group_rejoin(welcome, state_token).await.map_err(map_engine)?;
        if &confirmed != group { return Err(SessionError::Engine("consent joined another group".into())); }
        // The isolated native comparator exercises explicit local-fork discard.
        // The production host epoch monotonicity policy is not changed here.
        Ok(())
    }

    pub async fn probe_converge_rejoin(&self, group: &GroupId, message: TransportMessage) -> Result<EpochId, SessionError> {
        let mut engine = self.engine()?;
        engine.ingest(message).await.map_err(map_engine)?;
        engine.converge_stored_openmls_messages_at(group, 1_000_000).map_err(map_engine)?;
        engine.epoch(group).map_err(map_engine)
    }

    pub async fn probe_stage_native_application(&self, message: TransportMessage) -> Result<(), SessionError> {
        let disposition = self.engine()?.ingest(message).await.map_err(map_engine)?;
        if disposition != cgka_traits::ingest::IngestOutcome::Processed {
            return Err(SessionError::Engine(format!("expected a native pending application: {disposition:?}")));
        }
        self.note_epochs()?;
        Ok(())
    }

    pub fn probe_project_native_application(&self, group: &GroupId) -> Result<Vec<String>, SessionError> {
        let events = self.engine()?.drain_events();
        self.probe_record_scoped_events(group, events)
    }
}
''')
with (workspace / "interop/tests/workerd_conversation.rs").open("a") as source:
    source.write((fixtures / "buffered-workerd-test.rs").read_text())
