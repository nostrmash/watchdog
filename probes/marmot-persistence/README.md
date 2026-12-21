# Marmot persistence qualification

Run from the repository root. The programs in this directory are development-only and use generated accounts, deterministic payloads or local SQLite rows. The runner archives Watchdog baseline `4fd398aacddc124ace21fbe46b2efd8f1baabfd0`. It builds and runs from a fresh temporary directory. The ceiling fixture applies its alternate limit only inside that archive and binds Wrangler and its relay to loopback.

| Invocation                                         | Evidence                                                                                                                                                                                                                                                          |
| -------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `python3 probes/marmot-persistence/model.py`       | Native SQLite layout and checkpoint model at 512 and 8,192 messages, 2 and 16 groups, 1 and 4 identities. Also tests 100,000 authenticated operation identities, bounded expiration batches, and interrupted migration                                            |
| `sh probes/marmot-persistence/qualify.sh protocol` | Locked Watchdog/MDK, native SQLCipher differential and wire interop. Tests a single-Welcome lossless transformation, the effect of removing a required native Welcome record, and sustained mixed traffic with reordering, delayed peers, self-updates and reload |
| `sh probes/marmot-persistence/qualify.sh ceiling`  | Original and 2 MB local Worker builds on the same sealed synthetic backlog. Tests sync, relay/push evidence, exact retry, rollback at the cap, and read-only purge eligibility                                                                                    |
| `sh probes/marmot-persistence/qualify.sh codec`    | Locked protocol versions with additional harness-only codec/SQL dependencies. Measures real current snapshot sealing, serialization, write payloads and local SQLite record-write variants                                                                        |
| `sh probes/marmot-persistence/qualify.sh space`    | Locked Miniflare/workerd SQLite `databaseSize` and administration support after deletion and refill                                                                                                                                                               |

Adjust the large fixture with `--large-messages`, `--large-groups`, and `--large-identities`. Use `--layouts records granular --large-messages 65536 --large-groups 128 --history 1000000` to exercise the larger indexed layout without loading a correspondingly oversized monolith into the Python process.

The Python model uses Python 3.9+ and standard-library SQLite. It represents the size of an AEAD envelope without performing encryption. The codec and ceiling fixtures exercise production-format encryption with throwaway keys. Review CPU and RSS in context. Python peak RSS includes interpreter memory and a reopened SQLite connection is not a cold physical page cache. The model's 32-row group query demonstrates a candidate read shape, and a real MDK read set must be established separately.

The Rust modes use the repository toolchain. The local Worker modes also require Node/npm, Python, the pinned Wrangler lockfile and, for `ceiling`, `worker-build` 0.9.0. Cargo and npm may fetch source packages. These tools have no production credentials, Worker bindings or deployment path. Tests and measurements emit aggregate results only. The temporary source archive and generated state are removed when the runner exits.

[Lifecycle inventory](../../docs/marmot-persistence-lifecycle.md) · [Programme and benchmarks](../../docs/marmot-persistence-programme.md) · [2 MB results](../../docs/marmot-capacity-qualification.md)

Pass an output directory as the second argument to preserve aggregate logs outside the source archive, for example `sh probes/marmot-persistence/qualify.sh protocol /tmp/marmot-qualification-report`. A shallow clone fetches the exact baseline from the canonical Watchdog repository if needed. The `client-and-tools` CI job runs a small SQLite model and the real local workerd space probe. The sustained protocol, 100,000-fact default model, cap and codec runs remain independent qualification commands.

## Small qualification checks

```sh
python3 probes/marmot-persistence/maintenance.py
python3 probes/marmot-persistence/history_exceptions.py
python3 probes/marmot-persistence/model.py --history 1024 --large-messages 1024 --layouts records granular
sh probes/marmot-persistence/qualify.sh space /tmp/marmot-report
```

The expensive model defaults to 8,192 messages and 100,000 operation identities. The Rust `protocol` and `ceiling` modes run separately. Graduate storage changes by matching exact protocol outcomes against native MDK, retaining aggregate logs, completing a real local workerd restart and fault run, and then qualifying hosted CPU, memory, latency and quota separately. Validate both the current-data rollback path and the expected retained evidence before enabling a new format or retention class.
