# Phase 3 scoped protocol proof

Run with the repository's Rust toolchain, `worker-build` 0.9.0, Node 24 and Python 3.

```sh
cargo check --offline --locked --target wasm32-unknown-unknown \
  --manifest-path probes/mdk-storage/Cargo.toml
sh probes/marmot-phase3/run.sh workerd
sh probes/marmot-phase3/run.sh native
WATCHDOG_PHASE3_MDK_SOURCE=/path/to/pinned/mdk \
  sh probes/marmot-phase3/run.sh native-query-experiment
```

The first command reproduces the pinned native SQLCipher dependency failure on `wasm32-unknown-unknown`. The second archives the exact v0.5.4 merge, installs the synthetic source only in that archive, builds the full optimized WASM Worker, and runs exactly `granular_records_in_workerd_survive_restart_and_reject_corruption` against loopback with an isolated SQLite directory. Use a disposable scratch directory and permit the local listener. The runner strips production environment variables for Wrangler and needs no deployment or production bindings. The activated test routes exist only in the archive and require the loopback guard. `WATCHDOG_PHASE3_NODE_MODULES` can reuse a local install matching the pinned lock. Use the default pinned install for independently reproduced results.

The starting scaffold comes from the earlier isolated [record probe at `56d87cc`](https://github.com/nostrmash/watchdog/pull/179). This version uses the released record codec and a native pinned `SqliteAccountStorage` peer. The selected-scope fixture has one real group and one unrelated encrypted sentinel. The native peer joins the real Welcome and decrypts after the Worker restarts. The real MDK path stages and confirms an MLS self-update. SQLite rollback leaves protocol, receipt and authority unchanged, and commit observers run only after successful authority advancement. A stale writer, missing and substituted rows, incorrect scopes, and invalid bounded record data fail the fixture's validation. It uses no application `unsafe` implementations.

On an ordinary proof send, OpenMLS updates the keys actually changed. The fixture still rewrites account/group scaffolding, selected message data and its small OpenMLS pointer list. Point acknowledgement bypasses every protocol record. `probe_unloaded_send` withholds the selected message ledger and makes any use of unloaded ledger methods fail. The upstream engine requests the ledger and the request commits nothing. `probe_unloaded_hydrate` also tests the sticky guard when the pinned engine quarantines the group and reports nominal success. These tests make the pinned semantic dependency reproducible. It does not purport to model a complete granular provider.

[Local run counters](qualification.json) are individual synthetic observations. They cover SQLite application rows in the probe, including records in aborted transactions. They exclude SQL metadata reads, SQLite physical allocation and runtime memory. The provider trace counts selected `MessageStorage` methods, including calls through trait defaults, and does not instrument all OpenMLS methods. This workerd proof does not qualify hosted execution, unrelated-group scaling with real groups, historical end-to-end scaling, production migration or release safety. [Architecture contract](../../docs/marmot-phase3-contract.md) · [Operation access matrix](../../docs/marmot-phase3-operation-access.md)

The native mode grows a real SQLCipher MDK account with two established groups by adding a mix of retained `Sent`, `Processed` and `Failed` test records. `Sent` and `Processed` shapes come from real application rows repeated as storage fixtures. The measured chat exchanges are distinct, genuine native-to-Watchdog deliveries. It measures point access and cold chat preparation and confirms decryption by the matching Watchdog peer. The query experiment applies `cold-hydration.patch` only to an archive of the exact MDK tree, using existing typed provider queries and a single read snapshot to preserve a consistent view. The runner checks that other dependency identities remain equal. Results compare eight synthetic native samples per size and do not infer hosted CPU or final adapter performance. The source change leaves the open-message audit query intact. It does not bound arbitrarily large live backlogs or implement the authenticated granular provider.

| Selected / unrelated fixture records | Pinned cold send p50 / p95 | Typed-query experiment p50 / p95 |
| --- | ---: | ---: |
| 0 / 0 | 0.480 / 0.624 ms | 0.788 / 1.058 ms |
| 1,024 / 0 | 2.703 / 3.054 ms | 0.764 / 1.272 ms |
| 4,096 / 0 | 9.679 / 10.129 ms | 1.156 / 1.349 ms |
| 16,384 / 0 | 38.840 / 39.968 ms | 1.308 / 1.426 ms |
| 16,384 / 16,384 | 76.158 / 77.221 ms | 1.337 / 1.416 ms |

The experiment retains the reference SQLCipher backend. Its compatibility and timing results are local and specific to the fixture. The pinned cold send time includes a full multi-group engine open. The typed-query change by itself does not establish a bound for pending convergence, rare recovery or account-wide readiness.

## Native semantics and restart regressions

```sh
export WATCHDOG_PHASE3_MDK_SOURCE=/path/to/pinned/mdk
sh probes/marmot-phase3/run.sh native-upstream
sh probes/marmot-phase3/run.sh native-upstream-patched
sh probes/marmot-phase3/run.sh workerd
```

The native modes copy selected MDK tests into the archived Watchdog harness and require each named test to execute once. They use the Watchdog lock and SQLCipher shim, plus the test-only `tempfile` dependency and its `fastrand` dependency. The runner compares package identities with the release lock before the patch, then checks that the scratch source overrides preserve all resolved package versions. The upstream legacy test fixture requires debug assertions for the test crates. `WATCHDOG_PHASE3_UPSTREAM_TEST` can select an individual named regression. `semantic-queries.patch` covers exact candidate queries for confirmation and replacement Welcome, deferred metadata accounting, and an additive pending output head page. It does not change `EngineBuilder` or publish an upstream branch.

The workerd proof stages a fixed, authenticated test input batch containing five fresh messages from a native SQLCipher peer. Each transaction consumes one page of at most two inputs, through the existing canonical Watchdog ingress. Missing, stale, incorrectly linked, shortened, or incomplete pages are rejected. Requesting the page in an incorrect scope fails because no row exists at that locator. An injected rollback preserves the previously committed revision. After restart the worker rereads committed output without reopening protocol. Acknowledgment affects only the exact pending output token. Finishing the batch verifies its authenticated end without reading the MLS state. The proof still opens the old protocol snapshot for each ingress operation. It does not drive MDK's internal buffered-replay selector, replacement-Welcome repair, or production output projection.

## Shared buffered provider and typed protocol import

Run these in addition to the pinned fixed-batch CI regression. The buffered workerd runner applies `replacement-supersession.patch` after `cold-hydration.patch`, `semantic-queries.patch` and `buffered-replay.patch` on pinned MDK `ca52a04718628f08ed76b777df9c444594074182`. The patch records the existing consent-sensitive provider hook and shared eager classifier as upstream source changes. The installer remains responsible for Watchdog adapter wiring. Production dependency declarations and lockfiles are unchanged.

```sh
export WATCHDOG_PHASE3_MDK_SOURCE=/path/to/pinned/mdk
export WATCHDOG_PHASE3_OPENMLS_SOURCE=/path/to/pinned/openmls
WATCHDOG_PHASE3_BUFFERED=1 \
WATCHDOG_PHASE3_UPSTREAM_TEST=phase3_canonical_buffered_replay_pages_resume_after_native_reopen \
  sh probes/marmot-phase3/run.sh native-upstream-patched
sh probes/marmot-phase3/run.sh workerd-buffered
```

The runner archives MDK at the existing pin and applies `buffered-replay.patch` after the cold-hydration and semantic-query patches. It extracts the replay reducer and adds a bounded driver with a separate host-owned checkpoint. Default unpaged callers retain their existing reducer, ordering, scheduling and errors. The workerd mode additionally archives the pinned OpenMLS memory crate and applies `openmls-epoch-tuples.patch`. Its local crate uses the exact pinned traits. Both source replacements are checked against the released dependency identities. The disposable installer links the provider and loopback routes into the existing Worker and reuses the existing test peer and relay. Original workspace manifests, locks, Wrangler configuration and production authority are unchanged.

The `workerd-buffered` mode installs the isolated authoritative MDK message ledger. The existing `workerd` mode retains the original scope and remains in CI. The authoritative fixtures use the same test Worker and fixtures. Cargo metadata locates the pinned upstream archives for the additional CI step.

`canonical_mdk_buffered_replay_restarts_through_authenticated_pages` uses real peer messages buffered behind an MLS publication. It checks account-native point presence and absence, rejects a missing identity root and altered matching leaves, and verifies nested rollback, read-only message writes and the outer refusal latch. The first replay page must commit more canonical changes than its two input wrappers and perform zero compatibility message I/O. Restart restores the exact pending output. The fixture checks late eligibility, idle reactivation, an exact released relay event and advancing a revision across suspended provider scopes. Cold sends before and after the fixture's retained-history load exercise the authenticated existence selector. The CI load is 96 terminal rows. Set `WATCHDOG_PHASE3_HISTORY_ROWS=1024` for the larger selection test.

`replacement_welcome_commits_a_bounded_refused_repair_wake` realizes native membership removal, then imports the sealed removed copy. It models legacy dispositions on 66 authentic raw messages and an actual obsolete commit. The real join commits supersession, its two wakes and the new group state. Injected aborts preserve both the source revision and the subsequent repair position. The fixture preserves the original 64-row allowance across multiple pages and restart, delivers 64 reopened messages via canonical replay, and releases two into authenticated exact-ID recovery. The relay initially lacks the first ticket. The second can progress while the first is unavailable. The test fetches both behind an advanced cursor and commits their canonical output. It does not install a production scheduler or mutate D1 delivery receipts. The production sync owner still needs an exact recovery path derived from these validated obligations.

`typed_protocol_image_import_reopens_with_legacy_keys_and_native_peer` uses the real v0.5.4 protocol seal and authenticated reopen with a separate publication journal. It restores exact legacy bytes and distinct tuple values in the same project SQLite fixture. Group ownership comes from the pinned key grammar, including the first self-delimiting legacy group ID. The decimal suffix is retained as opaque bytes. The fixture exercises nested rollback, state-only, full and checkpoint restore, and a real peer after reopening. Retained images still use their compatibility image payloads.

The authoritative fixture still uses compatibility documents for non-message account and group state and retains the prototype OpenMLS inventory. Complete mandatory selectors can refuse outside the isolated resource envelope. The largest replacement supersession, multi-group message operations and lifecycle interleavings, safe transfer of deferred zero-chat inputs to convergence, retained images, and bounded startup defer and output recovery remain qualification gates. The 256 KiB routine budget and 512 KiB maximum sealed payload are experiment parameters. The exact largest admitted-row behavior needs measured qualification.

`authoritative_replay_completes_previously_admitted_large_record` uses a real signed native-peer message whose sealed record exceeds 256 KiB. It verifies single-record progress, ordinary following input and completion. This is measured under the current numeric JSON payload codec and its isolated 512 KiB plaintext encoding cap.

Run the pinned explicit-consent reference with the existing native test harness.

```sh
WATCHDOG_PHASE3_UPSTREAM_TEST=superseded_invite_retains_recovery_material_after_reporting \
  sh probes/marmot-phase3/run.sh native-upstream
```

## Consolidated regressions

`workerd-buffered` runs ten named cases at the default scale, including ordinary and exact ingress through the Watchdog sync planner, pager and ingest gate. Set `WATCHDOG_PHASE3_SUPERSESSION_SCALE_ROWS=3970` for the separate synthetic dense-source replay and typed-selector proof. That case stops after the first materialization page. The default trusted-removal cases cover full repair and release, and the successive case verifies the source revision of a later refusal. The D1 cycle, production-shaped authority, hosted limits and migration are separate gates. Exact source revisions, case names and counters are in [qualification.json](qualification.json).
