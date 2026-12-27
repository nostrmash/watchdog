"""Run exact MDK native regression sources with the Watchdog lock in scratch."""

import os
import shutil
import sys
from pathlib import Path


archive = Path(sys.argv[1])
mdk = Path(sys.argv[2])
suite = archive / 'interop' / 'tests'
source = mdk / 'crates' / 'cgka-engine' / 'tests'
for name in ('invite_leave', 'publish_lifecycle', 'support'):
    shutil.copytree(source / name, suite / name)
for name in ('invite_leave.rs', 'two_phase_hydration.rs', 'deferred_peel_lifecycle.rs', 'update_group_data.rs', 'publish_lifecycle.rs'):
    shutil.copyfile(source / name, suite / name)
if os.environ.get("WATCHDOG_PHASE3_UPSTREAM_TEST") == "superseded_invite_retains_recovery_material_after_reporting":
    shutil.copytree(source / "distributed_convergence", suite / "distributed_convergence")
    shutil.copyfile(source / "distributed_convergence.rs", suite / "distributed_convergence.rs")

with (suite / 'two_phase_hydration.rs').open('a') as combined:
    for filename in ('epoch-key-test.rs', 'output-page-test.rs'):
        combined.write((Path(__file__).parent / filename).read_text())

manifest = archive / 'interop' / 'Cargo.toml'
content = manifest.read_text().replace('edition.workspace = true', 'edition = "2024"')
content = content.replace('cgka-engine = { workspace = true }',
                          'cgka-engine = { workspace = true, features = ["test-policy-overrides"] }')
manifest.write_text(content + '''
async-trait = "0.1"
futures = "0.3"
chacha20poly1305 = "0.10"
openmls = { workspace = true }
openmls_basic_credential = { git = "https://github.com/openmls/openmls.git", rev = "6100df3fb1d8c3eeab53e349fcbd621f98c44fe2" }
openmls_rust_crypto = { git = "https://github.com/openmls/openmls.git", rev = "6100df3fb1d8c3eeab53e349fcbd621f98c44fe2" }
openmls_traits = { workspace = true }
openmls_memory_storage = { workspace = true }
marmot-forensics = { git = "https://github.com/marmot-protocol/mdk", rev = "ca52a04718628f08ed76b777df9c444594074182" }
rand = "=0.8.8"
serde = { workspace = true }
rusqlite = { version = "=0.40.2", default-features = false }
tempfile = "=3.27.0"
tls_codec = "=0.5.0"

[features]
test-policy-overrides = []
test-conformance-snapshot = []
phase3-query-patch = []
''')

# The pin exposes its legacy-compatibility fixture only with debug assertions.
with (archive / 'Cargo.toml').open('a') as workspace_manifest:
    workspace_manifest.write("""
[profile.release.package.cgka-engine]
debug-assertions = true
[profile.release.package.marmot-worker-interop]
debug-assertions = true
""")


if os.environ.get("WATCHDOG_PHASE3_BUFFERED") == "1":
    publish = suite / "publish_lifecycle.rs"
    content = publish.read_text()
    marker = "impl MessageStorage for FaultStorage {"
    assert content.count(marker) == 1
    content = content.replace(marker, marker + """
    fn buffered_replay_page(
        &self,
        group: &GroupId,
        window: cgka_traits::storage::BufferedReplayWindow,
    ) -> StorageResult<cgka_traits::storage::BufferedReplayPage> {
        self.inner.buffered_replay_page(group, window)
    }
""")
    publish.write_text(content + (Path(__file__).parent / "native-replay-test.rs").read_text())
