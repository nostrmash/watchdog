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
insert(durable, "mod respond;", "mod respond;\nmod vertical;")
insert(
    durable,
    "        let operation = command.operation_id.as_deref().or(command.operation_id_camel.as_deref());",
    '''        if let Some(action) = command.op.strip_prefix("probe_") {
            if !self.allow_loopback || !is_loopback_host(&url) { return invalid(403); }
            let response = vertical::run(&self.sql, &storage_key, &project, action).await;
            return Response::from_json(&response.unwrap_or_else(|error| json!({"ok": false, "error": error})));
        }
        let operation = command.operation_id.as_deref().or(command.operation_id_camel.as_deref());''',
)
with (workspace / "runtime/src/lib.rs").open("a") as runtime:
    runtime.write('''

// Synthetic experiment entry point. The Rust provider contains no host handles.
pub use mdk_do_storage::{Document as ProbeDocument, MemoryMdkStorage as ProbeStorage};

impl Session {
    pub fn open_probe(storage: ProbeStorage, account: &str) -> Result<Self, SessionError> {
        let key = storage.account_secret().ok_or(SessionError::IdentityMismatch)?;
        let session = Self::bind(storage, key)?;
        if session.public_key_hex() != account { return Err(SessionError::IdentityMismatch); }
        Ok(session)
    }
}
''')
for dependency in ("chacha20poly1305", "hkdf", "zeroize"):
    with (worker / "Cargo.toml").open("a") as manifest:
        manifest.write(f"{dependency} = {{ workspace = true }}\n")
lock = workspace / "Cargo.lock"
start = lock.read_text().index('name = "marmot-worker"\n')
content = lock.read_text()
end = content.index("\n[[package]]", start)
section = content[start:end]
for before, name in (("futures-util", "chacha20poly1305 0.11.0"), ("js-sys", "hkdf 0.13.0")):
    section = section.replace(f' "{before}",', f' "{name}",\n "{before}",')
section = section.replace(' "worker",', ' "worker",\n "zeroize",')
lock.write_text(content[:start] + section + content[end:])
with (workspace / "interop/tests/workerd_conversation.rs").open("a") as test:
    test.write((fixtures / "workerd-test.rs").read_text())
