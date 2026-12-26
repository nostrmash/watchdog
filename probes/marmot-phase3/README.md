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
