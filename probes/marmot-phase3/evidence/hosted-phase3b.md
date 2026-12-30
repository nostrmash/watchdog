# Isolated Phase 3B hosted qualification

The release bundle came from PR head `bca68470a561ff994b8a50ece024760e5c7a40d1`,
CI merge `198f09312626881526f98a4b7857bf2d19e79dfa`. The two trees matched.
The release archive SHA-256 was
`933ee72b243643587aea4e1a402725bdc433f89809e2c2b298ee4ca9188b5a33`.
The hosted wrapper used its unmodified Marmot WASM and ordinary Watchdog health
handler. The harness created unique temporary Workers, SQLite Durable Object
namespaces, and a D1 database on the explicitly authorized account. Each run
used synthetic keys, no cron triggers, and a 1,500 ms foreground Worker CPU
setting. [CI run](https://github.com/nostrmash/watchdog/actions/runs/52780758170)
· [CI artifact](https://github.com/nostrmash/watchdog/actions/runs/52780758170/artifacts/18258957406)

| Hosted version                         | Reader                        | WASM SHA-256                                                       |
| -------------------------------------- | ----------------------------- | ------------------------------------------------------------------ |
| `e6263801-db43-45bb-854c-f201aee9d7e5` | CI writer                     | `0b6e37128464febf5f9bbf8ffdc7daf2bd0c080f90ac5b39eaec38cfb6a78b47` |
| `71b4c706-fe4b-4341-91df-82ceed80a937` | MWG5-only `e6bd178`           | `c5a7882451db43f0b3b5b24c550097af2a698eb00e50461a417ee57caa68454c` |
| `b25a9662-873c-4627-960f-0321e5aa08c0` | Separate compatible `e097d3f` | `bcb358bc1e093812b1136f50b796caa354e29715c973eb40d9d7b82122606d5a` |

## Cold retry and code replacement

The smoke case onboarded a synthetic account, prepared a signed KeyPackage,
aborted its Durable Object, and received the identical signed event and
account identity after cold reopening. The hosted readiness report showed
40,960 SQLite database bytes. Successful client wall-time samples were 227 ms
for onboarding, 269 ms for the first preparation, and 279 ms for cold retry.

The representative migration case installed a genuine Welcome and processed
65 signed chats from the pinned native SQLite peer. MWG5 was authoritative
during all 16 MWIL staging steps. A premature promotion returned
`incomplete_stage`. Staging progress survived a forced Durable Object restart.
Promotion advanced authority once, to revision 73, with the original pending
signed chat intact.

The harness replaced code on the same Worker and verified the version marker
inside the Durable Object before exercising each reader. The older build
returned non-success. A follow-up 12-message case captured `snapshot_integrity_failed`
from the active older reader. The distinct compatible build reopened revision
73, sent the exact committed event to a private WSS relay, and the native peer
decrypted it. It then accepted a new signed native input and recovered the
single expected chat, advancing the same live state to revision 78.

The representative run verified removal of both Workers, both Durable Object
namespaces, and the D1 database. The smoke case verified Worker and D1 removal.

| Hosted 65-input case                                                                     |                   Observation |
| ---------------------------------------------------------------------------------------- | ----------------------------: |
| Sealed MWG5 source                                                                       |                      60,193 B |
| Sealed live messages / typed OpenMLS / images                                            |     66,134 / 30,343 / 5,492 B |
| Reported SQLite database bytes before staging / largest staging sample / after promotion | 159,744 / 311,296 / 360,448 B |
| Largest sampled staging write, stages 2–16                                               |               62,073 sealed B |
| Promotion application records read / written                                             |                       10 / 23 |
| Promotion sealed bytes read / written                                                    |           166,540 / 105,581 B |
| Ingress client wall time, median / max (66 calls)                                        |                  252 / 619 ms |
| MWG5-to-MWIL staging client wall time, median / max (16 calls)                           |                  224 / 534 ms |

SQLite database bytes are the runtime-reported database size. The harness did
not query the SQLite freelist and cannot separate occupied and reusable pages.
Client wall time includes network transit and excludes retried requests.
Wrangler Tail supplied 209 outcomes without operation-level timing fields.

A separate read-only Workers Logs query scoped to the temporary script and
the exact writer version returned these invocation aggregates. The sample
interval for the returned groups was 1.

| Writer execution model | Observed invocations | CPU median / p95 / max | Wall median / p95 / max |
| ---------------------- | -------------------: | ---------------------: | ----------------------: |
| Durable Object         |                  161 |       12 / 25 / 125 ms |     34 / 330 / 3,996 ms |
| Stateless wrapper      |                   37 |           1 / 2 / 3 ms |        49 / 77 / 120 ms |

These aggregates include migration setup and other fixture calls in the
selected window. They cannot establish CPU cost per lifecycle operation, peak
memory, or an account-wide resource envelope. The 8,569,722 B reserve reported
during preflight is the configured reserve calculation for that state. It does
not establish a recommended settlement reserve.
[Workers Logs timing fields](https://developers.cloudflare.com/workers/observability/logs/workers-logs/#invocation-logs)

Independent review approved the focused hosted migration and current-state
rollback evidence. Consolidated Phase 3B remains unapproved. The direct calls
exercised the hosted Durable Object and private relay. D1 was bound and
migrated. Hosted scheduled delivery, larger concurrent lifecycle workloads,
native algorithmic yields, maximum-profile migration overlap, and an
evidence-backed settlement reserve require separate qualification.

## Admission pressure and exact settlement

A separate hosted run used the same WASM, version
`1451e236-fd89-4084-b6c5-062388f379c5`, with 12 ordinary native inputs and a
27,500,000 B **fixture budget**. A genuine native peer signed an MLS
registration for a synthetic push server. With four unresolved operations
(one existing and three newly admitted), a new attempt was refused with a
capacity error. Actual publication was also refused, with unchanged committed
revision and unchanged relay chat events.

After aborting the Durable Object, the runner recovered the three newly
admitted operations through ordinary reconciliation. The native peer decrypted
their exact original chats. The previously refused alert then admitted and
settled through ordinary delivery. The synthetic push server verified and
unwrapped the signed trigger for each of the four exact publication IDs.
One unresolved operation remained after settlement. Removal of both Workers,
both Durable Object namespaces, and D1 was verified.

| Fixture pressure point       | Unresolved operations | Reported SQLite B | Configured reserve B | Elective budget remaining B |
| ---------------------------- | --------------------: | ----------------: | -------------------: | --------------------------: |
| At refusal                   |                     4 |           278,528 |           22,854,312 |                   4,367,160 |
| After first settlement       |                     3 |           315,392 |           18,092,782 |                   9,091,826 |
| After second settlement      |                     2 |           352,256 |           13,331,252 |                  13,816,492 |
| After third settlement       |                     1 |           397,312 |            8,569,722 |                  18,532,966 |
| After retry of refused alert |                     1 |           450,560 |            8,569,722 |                  18,479,718 |

An earlier chat-only attempt stayed capacity-blocked because publication to
the relay did not finish its push obligations. A later fixture revision
incorrectly attempted to unwrap the original Welcome as a push. The passing
case validates each returned trigger ID and excludes pre-existing relay
events. The drop is in outstanding obligations and calculated reserve.
The reported database size grew. This small, single-group case does not
establish a production reserve or qualify physical SQLite exhaustion.

## Reproduction

Provide the explicitly authorized Cloudflare account ID and scoped token in the
runner's protected environment as `CLOUDFLARE_ACCOUNT_ID` and
`CLOUDFLARE_API_TOKEN`. Install Node 26.13.1 and Wrangler 4.177.0 before providing credentials, setting
`WATCHDOG_PHASE3_WRANGLER` if it is outside `PATH`. Use a private evidence
directory. The harness validates the artifact hashes before creating resources,
generates temporary names and bindings, and verifies removal against those
identities. Raw deployment logs should remain private.

Build the official peer and obtain the exact CI bundle and the two independent
reader builds from the table. The local release and rollback build commands are
recorded in [canonical lifecycle evidence](canonical-lifecycle.md#near-ceiling-source-and-release-reader-rollback).

```sh
cargo build --locked --release --manifest-path crates/watchdog-marmot-worker/Cargo.toml \
  -p marmot-worker-interop --example hosted_qualification_peer
python3 probes/marmot-phase3/hosted_qualification.py \
  /path/to/production-bundles.tar /private/path/to/qualification-evidence
python3 probes/marmot-phase3/hosted-migration.py \
  /path/to/production-bundles.tar /path/to/e097d3f/build /path/to/e6bd178/build \
  crates/watchdog-marmot-worker/target/release/examples/hosted_qualification_peer \
  /private/path/to/qualification-evidence
```

For the focused pressure case, use the same migration command with
`--messages 12 --pressure`. This mode keeps the intended writer in place
and tests admission and settlement independently of reader switching.
The hosted pressure peer binary in this run had SHA-256
`91061705b312b8f728a416d3d75e17483abce04ddbd7dd07ba3dd713642c1654`.

For duration aggregates, query the Workers Observability REST API within the
recorded deployment window. Filter `$metadata.service` to the exact disposable
Worker name and `$workers.scriptVersion.id` to the writer deployment. Group by
`$workers.executionModel` and calculate count, median, p95, and max of
`$workers.cpuTimeMs` and `$workers.wallTimeMs`. The timing query requires a
documented observability or Worker metadata read permission. Keep the query
scoped even when the qualification account has other Workers.
[Query API](https://developers.cloudflare.com/api/observability/telemetry/methods/query/)
