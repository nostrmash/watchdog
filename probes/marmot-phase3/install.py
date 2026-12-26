"""Install the experiment into the caller's temporary tracked-source archive."""

from pathlib import Path
import shutil

fixtures = Path(__file__).resolve().parent
workspace = Path("crates/watchdog-marmot-worker")
assert not Path(".git").exists(), "run only in the temporary archive"


def insert(path, marker, replacement):
    content = path.read_text()
    if content.count(marker) != 1:
        raise ValueError(f"Unexpected pinned baseline in {path}")
    path.write_text(content.replace(marker, replacement))


worker = workspace / "worker"
durable = worker / "src/durable.rs"
shutil.copyfile(fixtures / "vertical.rs", worker / "src/durable/vertical.rs")
(worker / "src/durable/vertical").mkdir()
shutil.copyfile(fixtures / "replay-proof.rs", worker / "src/durable/vertical/replay.rs")
insert(durable, "mod respond;", "mod respond;\nmod vertical;")
insert(
    durable,
    "        let operation = command.operation_id.as_deref().or(command.operation_id_camel.as_deref());\n        if operation.is_some_and(|id| !valid_name(id)) {",
    '''        if let Some(action) = command.op.strip_prefix("probe_") {
            if !self.allow_loopback || !is_loopback_host(&url) { return invalid(403); }
            let response = vertical::run(&self.sql, &storage_key, &project, action, command.text.as_deref()).await;
            return Response::from_json(&response.unwrap_or_else(|error| json!({"ok": false, "error": error})));
        }
        let operation = command.operation_id.as_deref().or(command.operation_id_camel.as_deref());
        if operation.is_some_and(|id| !valid_name(id)) {''',
)
with (workspace / "runtime/src/lib.rs").open("a") as runtime:
    runtime.write('''

// Synthetic experiment entry point. The Rust provider contains no host handles.
pub use mdk_do_storage::{Document as ProbeDocument, MemoryMdkStorage as ProbeStorage};

impl Session {
    pub fn probe_engine_hydration(&self) -> Result<(), SessionError> {
        self.engine().map(drop)
    }

    pub fn open_probe(storage: ProbeStorage, account: &str) -> Result<Self, SessionError> {
        let key = storage.account_secret().ok_or(SessionError::IdentityMismatch)?;
        let session = Self::bind(storage, key)?;
        if session.public_key_hex() != account { return Err(SessionError::IdentityMismatch); }
        Ok(session)
    }
}
''')
with (workspace / "interop/tests/workerd_conversation.rs").open("a") as test:
    test.write((fixtures / "workerd-test.rs").read_text())

# Guard just the message ledger in this proof. A failed dependency remains
# visible to the outer transaction even when the pinned engine quarantines it.
storage = workspace / "storage/src/lib.rs"
shutil.copyfile(fixtures / "provider_trace.rs", storage.with_name("provider_trace.rs"))
insert(storage, "mod persist;", "mod persist;\nmod provider_trace;")
insert(storage, "    mls: MemoryStorage,\n}",
       "    mls: MemoryStorage,\n    probe_trace: provider_trace::ProviderTrace,\n}")
insert(storage, "                mls: MemoryStorage::default(),",
       "                mls: MemoryStorage::default(),\n                probe_trace: provider_trace::ProviderTrace::default(),")
insert(storage, "    pub fn to_document(&self) -> Result<Document, PersistError> {", """    pub fn omit_probe_history(&mut self) -> StorageResult<()> {
        Arc::get_mut(&mut self.shared).ok_or(StorageError::Backend("probe provider is already shared".into()))?
            .probe_trace = provider_trace::ProviderTrace::omitting_history();
        Ok(())
    }

    pub fn require_probe_coverage(&self) -> StorageResult<()> {
        self.shared.probe_trace.require_covered()
    }

    pub fn probe_calls(&self) -> StorageResult<std::collections::BTreeMap<&'static str, usize>> {
        self.shared.probe_trace.calls()
    }

    pub fn to_document(&self) -> Result<Document, PersistError> {""")
for signature in (
    "fn put_message(&self, record: &MessageRecord) -> StorageResult<()> {",
    "fn get_message(&self, id: &MessageId) -> StorageResult<MessageRecord> {",
    "fn delete_message(&self, id: &MessageId) -> StorageResult<()> {",
    "fn update_message_state(&self, id: &MessageId, new_state: MessageState) -> StorageResult<()> {",
):
    method = signature.split("(", 1)[0].split()[1]
    insert(storage, signature, f'{signature}\n        self.shared.probe_trace.call("{method}")?;')
insert(storage, "    ) -> StorageResult<Vec<MessageRecord>> {\n        Ok(self\n            .lock()?",
       '    ) -> StorageResult<Vec<MessageRecord>> {\n        self.shared.probe_trace.call("list_messages")?;\n        Ok(self\n            .lock()?')
