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

Run these in addition to the pinned fixed-batch CI regression.

```sh
export WATCHDOG_PHASE3_MDK_SOURCE=/path/to/pinned/mdk
export WATCHDOG_PHASE3_OPENMLS_SOURCE=/path/to/pinned/openmls
WATCHDOG_PHASE3_BUFFERED=1 \
WATCHDOG_PHASE3_UPSTREAM_TEST=phase3_canonical_buffered_replay_pages_resume_after_native_reopen \
  sh probes/marmot-phase3/run.sh native-upstream-patched
sh probes/marmot-phase3/run.sh workerd-buffered
```

The runner archives MDK at the existing pin and applies `buffered-replay.patch` after the cold-hydration and semantic-query patches. It extracts the replay reducer and adds a bounded driver with a separate host-owned checkpoint. Default unpaged callers retain their existing reducer, ordering, scheduling and errors. The workerd mode additionally archives the pinned OpenMLS memory crate and applies `openmls-epoch-tuples.patch`. Its local crate uses the exact pinned traits. Both source replacements are checked against the released dependency identities. The disposable installer links the provider and loopback routes into the existing Worker and reuses the existing test peer and relay. Original workspace manifests, locks, Wrangler configuration and production authority are unchanged.

`canonical_mdk_buffered_replay_restarts_through_authenticated_pages` causes a real native peer's inputs to become MDK records while a local commit is pending. The transaction that confirms the commit also records a wake and the scoped arrival ceiling. The engine consumes pages authenticated by encrypted commitments in the same store as the fixture authority. The proof covers rollback, omitted and substituted matching rows, unbound selection refusal, and output recovery after restart. Test-specific legacy refusals let the bounded native repair reducer make an earlier raw row eligible again, both during an active pass and after a pass becomes idle. The release scenario starts with an exhausted native reopen allowance and uses a local relay and Watchdog's cursor filtering, exact signed event fetch and canonical event ingest. The fixture injects the old refusal and the exhausted allowance. The separate replacement-Welcome fixture exercises actual installation and bounded reopen continuation. Release of the suffix after the allowance runs out still needs to be integrated into that path. The patched native case `phase3_paged_removal_preserves_the_applied_row_and_retained_suffix` also verifies the commit-capable parked disposition after real removal.

The named `replacement_welcome_commits_a_bounded_refused_repair_wake` fixture first realizes a real native membership removal, then imports the authenticated removed copy into the same scratch SQLite authority. It emulates legacy `Failed` dispositions over five authentic raw messages. A real replacement Welcome commits both wakes with installation and keeps the original refused epoch floor. The repair checkpoint binds the installed copy epoch, admission generation and exact Welcome identity. Injected aborts preserve both the source copy and the repair position. The process restarts between pages and consumes five of the original 64 reopen slots in newest-first order. Canonical buffered replay then emits the five messages in original arrival order. The native fallback runs its original inline repair when the provider declines the wake. Supersession still uses the pinned complete scan, and the fixture does not exercise release of a suffix after an actual replacement exhausts the allowance.

`typed_protocol_image_import_reopens_with_legacy_keys_and_native_peer` uses the real v0.5.4 protocol seal and authenticated reopen with a separate publication journal. It restores exact legacy bytes and distinct tuple values in the same project SQLite fixture. Group ownership comes from the pinned key grammar, including the first self-delimiting legacy group ID. The decimal suffix is retained as opaque bytes. The fixture exercises nested rollback, state-only, full and checkpoint restore, and a real peer after reopening. Retained images still use their compatibility image payloads.

The workerd driver loads the compatibility message snapshot for other engine methods and checks each selected row against that snapshot. The reported I/O includes that read and rewrite. The current two-row/256 KiB selector window and the 512 KiB per-record envelope are test parameters. Production limits still require measured ordinary access, admitted oversized-record progress, a complete authenticated provider, and review.
