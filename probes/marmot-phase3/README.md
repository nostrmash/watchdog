# Phase 3 scoped protocol proof

Run with the repository's Rust toolchain, `worker-build` 0.9.0, Node 24 and Python 3.

```sh
cargo check --offline --locked --target wasm32-unknown-unknown \
  --manifest-path probes/mdk-storage/Cargo.toml
sh probes/marmot-phase3/run.sh
```

The first command reproduces the pinned native SQLCipher dependency failure on `wasm32-unknown-unknown`. The second archives the exact v0.5.4 merge, installs the synthetic source only in that archive, builds the full optimized WASM Worker, and runs exactly `granular_records_in_workerd_survive_restart_and_reject_corruption` against loopback with an isolated SQLite directory. Use a disposable scratch directory and permit the local listener. The runner strips production environment variables for Wrangler and needs no deployment or production bindings. The activated test routes exist only in the archive and require the loopback guard. `WATCHDOG_PHASE3_NODE_MODULES` can reuse a local install matching the pinned lock. Use the default pinned install for independently reproduced results.

The starting scaffold comes from the earlier isolated [record probe at `56d87cc`](https://github.com/nostrmash/watchdog/pull/179). This version uses the released record codec and a native pinned `SqliteAccountStorage` peer. The selected-scope fixture has one real group and one unrelated encrypted sentinel. The native peer joins the real Welcome and decrypts after the Worker restarts. The real MDK path stages and confirms an MLS self-update. SQLite rollback leaves protocol, receipt and authority unchanged, and commit observers run only after successful authority advancement. A stale writer, missing and substituted rows, incorrect scopes, and invalid bounded record data fail the fixture's validation. It uses no application `unsafe` implementations.

On an ordinary proof send, OpenMLS updates the keys actually changed. The fixture still rewrites account/group scaffolding, selected message data and its small OpenMLS pointer list. Point acknowledgement bypasses every protocol record. `probe_unloaded_send` withholds the selected message ledger and makes any use of unloaded ledger methods fail. The upstream engine requests the ledger and the request commits nothing. This test makes the pinned semantic dependency reproducible. It does not purport to model a complete granular provider.

[Local run counters](qualification.json) are individual synthetic observations. They cover SQLite application rows in the probe, including records in aborted transactions. They exclude SQL metadata reads, SQLite physical allocation and runtime memory. The provider trace counts selected `MessageStorage` methods, including calls through trait defaults, and does not instrument all OpenMLS methods. The proof does not qualify hosted execution, unrelated group scaling on a real multi-group fixture, historical end-to-end scaling, production migration or release safety. [Architecture contract](../../docs/marmot-phase3-contract.md) · [Operation access matrix](../../docs/marmot-phase3-operation-access.md)
