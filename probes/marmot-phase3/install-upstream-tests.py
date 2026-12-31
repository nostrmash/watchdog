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
consent_reference = "superseded_invite_retains_recovery_material_after_reporting"
consent_boundary = "phase3_explicit_consent_supersedes_newer_copy_without_fencing_new_ingress"
selected = os.environ.get("WATCHDOG_PHASE3_UPSTREAM_TEST")
crash_slices = "resumable_slices_kill_with_live_state_restored_and_restart_from_durable_inputs"
if selected == crash_slices:
    shutil.copytree(source / "crash_recovery_sqlite", suite / "crash_recovery_sqlite")
    shutil.copyfile(source / "crash_recovery_sqlite.rs", suite / "crash_recovery_sqlite.rs")
if selected in (
    consent_reference,
    consent_boundary,
    "engine_replays_late_same_epoch_commit_from_retained_anchor",
    "rebuilt_engine_replays_late_same_epoch_commit_from_retained_anchor",
    "input_at_effective_cutoff_is_retained_for_the_next_generation",
):
    shutil.copytree(source / "distributed_convergence", suite / "distributed_convergence")
    target = suite / "distributed_convergence.rs"
    shutil.copyfile(source / "distributed_convergence.rs", target)
    if selected == consent_boundary:
        # Derive a native-reference extension from the exact pinned end-to-end
        # fixture. No engine or storage source changes in this run.
        content = target.read_text()
        start = content.index('#[tokio::test]\nasync fn ' + consent_reference)
        end = content.index("\n/// A lost invite comes back", start)
        case = content[start:end].replace(consent_reference, consent_boundary, 1)
        old = """    let (_, pending) = evolution(
        carol
            .send(SendIntent::SelfUpdate {
                group_id: group_id.clone(),
            })
            .await
            .unwrap(),
    );
    carol.confirm_published(pending).await.unwrap();
    assert!(matches!(
        carol.confirm_group_rejoin(&replacement.id, &token).await,"""
        new = """    let incoming_epoch = winner.group_record(&group_id).unwrap().epoch.0;
    let mut retained = Vec::new();
    for _ in 0..3 {
        let (wire, pending) = evolution(
            carol
                .send(SendIntent::SelfUpdate {
                    group_id: group_id.clone(),
                })
                .await
                .unwrap(),
        );
        carol.confirm_published(pending).await.unwrap();
        retained.push(wire);
    }
    // Preserve this real branch's commit inputs as Sent to model the native
    // retained states the eager supersession selector must invalidate.
    for wire in retained {
        let epoch = project_mls_message(&wire.payload).unwrap().source_epoch.unwrap();
        carol_storage.put_message(&MessageRecord {
            id: wire.id.clone(), group_id: group_id.clone(),
            epoch: EpochId(epoch), state: MessageState::Sent,
            payload: StoredMessagePayload::openmls_wire(wire).encode().unwrap(),
            deferred_peel: None,
        }).unwrap();
    }
    let prior_epoch = carol_storage.get_group(&group_id).unwrap().epoch.0;
    assert!(prior_epoch > incoming_epoch);
    let qualified = |row: &MessageRecord| {
        let payload = StoredMessagePayload::decode(&row.payload).ok()?;
        let wire = payload.as_openmls_wire()?;
        let projected = project_mls_message(&wire.payload).ok()?;
        if projected.kind != cgka_engine::openmls_projection::OpenMlsContentKind::Commit
            || !matches!(row.state, MessageState::Sent | MessageState::Created
                | MessageState::Retryable | MessageState::ConvergenceDeferred) {
            return None;
        }
        Some((row.id.clone(), projected.source_epoch?))
    };
    let eligible: Vec<_> = carol_storage.list_messages(&group_id, EpochId(0)).unwrap()
        .iter().filter_map(qualified).collect();
    assert!(eligible.iter().any(|(_, epoch)| *epoch < incoming_epoch), "{eligible:?}");
    assert!(eligible.iter().any(|(_, epoch)| *epoch == incoming_epoch), "{eligible:?}");
    assert!(eligible.iter().any(|(_, epoch)| *epoch > incoming_epoch), "{eligible:?}");
    assert!(matches!(
        carol.confirm_group_rejoin(&replacement.id, &token).await,"""
        assert case.count(old) == 1
        case = case.replace(old, new)
        old = """    assert_eq!(
        carol_storage.get_message(&old_message.id).unwrap().payload,"""
        new = """    assert_eq!(carol_storage.get_group(&group_id).unwrap().epoch.0, incoming_epoch);
    for (id, _) in &eligible {
        assert_eq!(carol_storage.get_message(id).unwrap().state, MessageState::EpochInvalidated);
    }
    assert_eq!(
        carol_storage.get_message(&old_message.id).unwrap().payload,"""
        assert case.count(old) == 1
        case = case.replace(old, new)
        case = case.rstrip()
        assert case.endswith("}")
        case = case[:-1] + """
    let (fresh, pending) = evolution(winner.send(SendIntent::SelfUpdate {
        group_id: group_id.clone(),
    }).await.unwrap());
    assert_eq!(project_mls_message(&fresh.payload).unwrap().source_epoch, Some(incoming_epoch));
    winner.confirm_published(pending).await.unwrap();
    let received = carol.ingest(route(fresh, &group_id)).await.unwrap();
    assert!(matches!(received, IngestOutcome::Buffered { .. } | IngestOutcome::Processed));
    carol.converge_stored_openmls_messages_at(&group_id, 1_000_000).unwrap();
    assert_eq!(carol_storage.get_group(&group_id).unwrap().epoch.0, incoming_epoch + 1);
    println!("phase3_pinned_consent prior_epoch={prior_epoch} installed_epoch={incoming_epoch} invalidated={} post_cutover_epoch={}", eligible.len(), incoming_epoch+1);

}
"""
        with target.open("a") as archive_file:
            archive_file.write("\n" + case)

with (suite / 'two_phase_hydration.rs').open('a') as combined:
    for filename in ('epoch-key-test.rs', 'output-page-test.rs'):
        combined.write((Path(__file__).parent / filename).read_text())

manifest = archive / 'interop' / 'Cargo.toml'
content = manifest.read_text().replace('edition.workspace = true', 'edition = "2024"')
engine_features = '["test-policy-overrides", "test-crash-hooks"]' if selected == crash_slices else '["test-policy-overrides"]'
content = content.replace('cgka-engine = { workspace = true }',
                          f'cgka-engine = {{ workspace = true, features = {engine_features} }}')
dependencies, lints, lint_rules = content.partition('\n[lints.rust]\n')
manifest.write_text(dependencies + '''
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
test-crash-hooks = []
phase3-query-patch = []
''' + lints + lint_rules)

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
