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
migrated. The separate cases below exercise pressure, the scheduled handler,
and migration overlap. The hosted mixed lifecycle, native yield, sustained independent-project
progress, and evidence-backed reserve remain open.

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

## Hosted scheduled handler and cold recovery

On the exact WASM, temporary version `cc479c5b-af3f-4c46-9dbd-5a68765d138c`,
the authenticated test runner manually called the production scheduled handler.
The isolated D1 acquired a Marmot scheduler lease and recorded one alert as
`relay_accepted`. The native peer decrypted the alert and a synthetic push
server verified the signature and unwrapped its kind-446 notification.

The fixture accepted one signed native input into durable custody before
restarting the object at revision 24. The scheduler log recorded one custody
transfer and one settled chat in three calls. Recovery took 155 ms within the
1,400 ms client-observed tick, with 64 application reads, 26 writes, 190,973
sealed bytes read, and 37,890 written. The same tick delivered the foreground
alert. The final authoritative revision was 39. The checked-in manual mode
reproduced the case with a 2,049 ms client-observed tick.

Cloudflare itself subsequently invoked the production scheduled handler on
temporary version `d850e748-9ae3-44f7-bf08-7799ab5fc931` with a one-minute
Cron trigger. The runner observed the accepted alert and signed push about
390 seconds after starting deployment. That interval includes trigger
propagation and polling. Cloudflare recorded 188 ms CPU and 2,238 ms wall for
the scheduled invocation. Its recovery work used the existing D1 lease,
transferred the held input, and settled one chat in three calls, with 64
application reads, 28 writes, 191,409 sealed bytes read, and 38,369 written.
Recovery took 191 ms and authority progressed from 24 to 39. This sample
establishes live Cron delivery and recovery for one project. It does not
measure sustained independent-project fairness or native yields. The Cron
script, relay, both Durable Object namespaces, D1, and Cron schedule were
verified removed.

The intended compatible build ignores the fixture's forced-probe input and
omits the qualification yield fields from its recovery response. Native
slicing uses the ordinary 32-probe limit. A completed recovery cycle alone
does not count as a native algorithmic yield.
[Cloudflare Cron triggers](https://developers.cloudflare.com/workers/configuration/cron-triggers/)

## Hosted migration near the tested MWG5 source-size ceiling

Temporary version `2982f132-b8c8-4f11-9844-b650d1d161db` used the same WASM
with the local near-ceiling fixture's signed application payload. It admitted
408 signed chats in one group and prepared a pending signed alert. MWG5 stayed
authoritative during staging, incomplete promotion was refused, and a cold
restart preserved staged progress. The exact pending event identity survived
promotion in 78 steps. The test stopped at that boundary. The 65-input case
above independently covers current-state settlement and code replacement.

| Hosted large source case                                                        |                         Observation |
| ------------------------------------------------------------------------------- | ----------------------------------: |
| Sealed MWG5 source, including pending state                                     |                         1,728,318 B |
| Sealed live messages / typed OpenMLS / images                                   |        1,882,662 / 30,655 / 5,512 B |
| Reported SQLite bytes before staging / largest staging sample / after promotion | 1,830,912 / 4,222,976 / 4,276,224 B |
| Largest sampled staging write, stages 2–78                                      |                    154,868 sealed B |
| Promotion application records read / written                                    |                             10 / 23 |
| Promotion sealed bytes read / written                                           |             3,502,675 / 1,774,076 B |
| MWG5-to-MWIL staging client wall time, median / max (78 calls)                  |                        300 / 378 ms |

Workers Logs reported 714 Durable Object invocations for the exact writer
version in this setup and migration window. CPU median, p95, and max were
102, 336, and 682 ms. Wall times were 129, 382, and 1,089 ms respectively.
The largest sampled staging allocation grew by approximately 2.39 MB over the
source allocation. These are one-group overlap and timing measurements.
The near-ceiling CI run separately covers multiple conversations, deferred
and projected output work, and distinct reader recovery. The hosted
single-group run verified removal of both Workers, both Durable Object
namespaces, and D1.

The hosted two-conversation run used temporary version
`fbab9491-b0e2-48c4-9ea0-f25280f0489f`. It admitted 408 ordinary signed
chats and a genuine future-epoch input in the second conversation. The
1,745,295 B sealed MWG5 source retained the exact pending publication and
the deferred input. Staging resumed after restart and promotion completed
in 78 steps. The same writer reopened revision 419, published the exact
pending event, then accepted the native enabling Commit into durable custody.
After another restart, it reached idle in seven recovery calls, settled one
chat from that deferred input, and kept both conversations at revision 428.

| Hosted two-conversation case                                                    |                         Observation |
| ------------------------------------------------------------------------------- | ----------------------------------: |
| Reported SQLite bytes before staging / largest staging sample / after promotion | 1,851,392 / 4,272,128 / 4,374,528 B |
| Sealed live messages / typed OpenMLS / images                                   |       1,893,664 / 57,942 / 10,305 B |
| Largest sampled staging write, stages 2–78                                      |                    158,223 sealed B |
| Promotion application records read / written                                    |                             13 / 42 |
| Promotion sealed bytes read / written                                           |             3,539,068 / 1,829,008 B |
| MWG5-to-MWIL staging client wall time, median / max (78 calls)                  |                        337 / 449 ms |
| Cold recovery client wall time, median / max (7 calls)                          |                        209 / 320 ms |

The 2,523,136 B increase in reported database size includes the retained
MWG5 source and staged/live granular records. The test did not inspect the
freelist. It had zero sealed pending output bytes at preflight. Combining a
large source, already-projected outputs, concurrent lifecycle work, and
capacity pressure in the intended hosted execution environment remains
unqualified. The host runner verified removal of both Workers, both Durable
Object namespaces, and D1.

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

The same migration command with `--messages 12 --scheduled` runs the
single-project hosted D1 case. Use `--messages 12 --cron` to wait for an
actual Cloudflare Cron invocation with the same handler. Filter the exact
disposable script's Workers Logs for the structured `marmot_recovery_cycle`
event before interpreting post-tick revision changes as recovery evidence.
Use `--messages 12 --near-profile` for the one-group near-ceiling migration
or `--messages 12 --combined` for the two-conversation case with deferred
recovery. These modes keep the intended writer in place.

For duration aggregates, query the Workers Observability REST API within the
recorded deployment window. Filter `$metadata.service` to the exact disposable
Worker name and `$workers.scriptVersion.id` to the writer deployment. Group by
`$workers.executionModel` and calculate count, median, p95, and max of
`$workers.cpuTimeMs` and `$workers.wallTimeMs`. The timing query requires a
documented observability or Worker metadata read permission. Keep the query
scoped even when the qualification account has other Workers.
[Query API](https://developers.cloudflare.com/api/observability/telemetry/methods/query/)

## Final hosted qualification build

The runtime-only commit `287402b6ff322460927885ba0a36ebc21e391d10` exposes
the cumulative native probe count on a committed algorithmic yield and adds
a yield count and maximum accumulated probes to the existing scheduler log.
The selected build still disables the fixture-only probe limit. The ordinary
32-probe budget, reducer, authorization, SQLite authority and recovery state
format are unchanged. Independent source review approved the diagnostic
addition.

Two clean checkouts built the same intended release payload using
`sh scripts/build-production-workers.sh` and
`sh scripts/pack-production-bundles.sh "$PWD" path/to/production-bundles.tar`
with Node 26.13.1 and Rust 1.100.0. All packaged file names and contents
matched. Tar header metadata differed.

| Identity | SHA-256 |
| --- | --- |
| Hosted archive | `52042ef90706bed651921a1622a8ebd9ec1a132c069d946b54af2a17f4059292` |
| Second clean archive | `bb6b01a553911217b815cf658b18cd27dae06b827a8c3e9bdc7ff9ac9d054850` |
| Marmot writer WASM | `dcab8a0fd57e872427fd8c04d387b303e2f0ed7838a2ac63eab352b25a82195e` |
| Scheduler WASM | `7be93c0ebc169a00575757c5f8807fb98c10d9ca4150d2c46c25601d795174d0` |

The runner checks the archived file manifest, both WASM digests, and the
reader-build source record before provisioning either disposable Worker.
Use the reproduction command above with the diagnostic release archive and
one of `--messages 12 --fairness`, `--messages 12 --dense`, or
`--messages 12 --combined-pressure`. The real Cron modes use the ordinary
one-minute trigger. Propagation and polling time are separate from tick
latency. Keep the existing scoped credential in the runner environment. To
retrieve the sanitized Workers Logs timings and recovery counters after a run:

```sh
python3 probes/marmot-phase3/hosted-observations.py "$PRIVATE_EVIDENCE_DIR/$WORKER_NAME"
```

For the intended GitHub release artifact, pass `--ci-source` with the
exact tested merge revision and `--ci-archive-sha256` from that verified
workflow artifact. The runner checks both before provisioning and records
the deployed writer and scheduler WASM digests. The locally reproduced
archive and the CI-built archive retain separate executable identities.

The Linux release workflow passed all 11 jobs for `0bdf988bfaf40b23b171bd61ba915e3ec20e5901`.
Its tested merge `97856297d03069a4bcd68e557712e85dfddff990` had the same
source tree. The CI bundle SHA-256 was
`a170f3d713219e9ce24f3be2e24f5e16449ef27defab172b0952760c5c500414`.
The Marmot and scheduler WASM SHA-256 digests were respectively
`d3ab8cf95ab9604c48dce5047ef90c593f0ec70c3e44cffe109422938ceedb4a` and
`e345869e6423f0ed676232c8e4d330aeb980a823eada51e4dbd684c6976b68a5`.
The Linux bundle was used directly for the final isolated hosted cases.
[Release CI](https://github.com/nostrmash/watchdog/actions/runs/52824171242) ·
[Immutable CI artifact](https://github.com/nostrmash/watchdog/actions/runs/52824171242/artifacts/18276821274)

The consolidated hosted record holds the final exact Linux run identities,
the dense native yield and cold recovery observations, resource cleanup and
the independent verdict. It also records the exact final CI revision and
the executable identity comparison after qualification-only changes.
[Consolidated hosted record](https://github.com/nostrmash/watchdog/pull/192#issuecomment-8234776689)

For `--fairness` or `--dense`, build the existing `workerd-selected` profile
with `WATCHDOG_PHASE3_BUNDLE_OUT` and pass that directory as
`--inspection-worker`. Supply the pinned MDK checkout and set
`WATCHDOG_PHASE3_WORKERD_TEST=scoped_retained_images_and_prepared_chat_share_authority_commit`.
The runner records the observer's source and all three component digests.
This separate profile is deployed only after real Cron has completed. It
exposes only the authenticated read-only ledger queries, with no Cron
trigger or activation route. The runner checks the account revision using
the observer's scoped `inspect` query and the intended release's operational
status before and after the observations. It restores the intended release
for subsequent native ingress and recovery. The compatible release keeps
its fixture routes disabled. Independent review accepted this evidence
boundary.

A hosted dry rehearsal of the evidence handoff delivered all three distinct
foreground alerts with seven actual one-minute Cloudflare Cron invocations.
The D1 queue-to-settlement samples were 59,231, 57,043 and 53,394 ms. The
background project settled one native chat in each of the first three
recovery stages. After the enabling Commit and cold reopen, a later Cron
cycle completed and settled the original deferred chat. The selected
observer read that exact message ID as `Processed`. Its generic status
reader refused the granular representation, so the rehearsal stopped
before comparing revisions. The scoped ledger query supplies the revision
directly. The intended release continues to use its normal status route.

The first dense fixture filled the 16-entry raw custody queue. Driving the
ordinary bounded custody handoff admitted 50 distinct signed candidates
before the first real native yield, with no probe-budget override. The
committed yield reported 32 probes, 97 application reads, 4 writes, 192,029
sealed bytes read and 11,033 written. Some admitted inputs were still in raw
custody. The fixture stopped before abort because it expected 65 already
admitted candidates. This measurement establishes natural yield only.

A later hosted run admitted all 65 genuine commits and completed both
cohorts through real Cron. The initial decisive yield reported 32 probes,
97 reads, 4 writes, 192,342 sealed B read and 11,063 sealed B written. The
cold reopen preserved revision 155 and the exact unrelated publication,
which reached the native peer during recovery. In 27 scheduled invocations,
17 eligible recovery cycles recorded 16 true yields and transferred 31
raw custody entries. The first and second cohorts each reached scheduler
completion. Peak scheduled CPU and wall time were 170 and 10,462 ms. The
fixture then tried an outbound notification to the inbound-only second
conversation and received `admission_rejected`. The decisive fixture reads
the exact candidate dispositions at the committed boundary and uses winning
native peer ingress on that conversation. Outbound retry stays on the
authorized group that already owns it.

The first Linux attempt confirmed the genuine 32-probe yield and coherent
cold recovery under the exact CI binary. Seven eligible real Cron cycles
transferred fourteen raw custody entries. Its fixture deadline included
ten minutes of trigger propagation and stopped before the first cohort
completed. The driver now waits separately for a real scheduled lease,
then applies the existing bounded recovery allowance. Native execution and
resource limits remain the same.

The optimized local `native_execution_yield_recovers_frozen_pass_after_cold_reopen`
regression also compared the operational probe count with the instrumented
native fixture count. It observed 16 yields, 64 maximum accumulated probes,
one Processed and 64 ConvergenceDeferred commits, unchanged deferred usage
across cold reopen, and subsequent native chat. The run took 58.26 seconds.
The same build passed `scheduled_replay_resumes_and_settles_without_page_commands`.

#### Late Commit after a frozen pass

The exact Linux release run reached an apparently idle boundary with one
`Processed`, 63 `ConvergenceDeferred` and one `Created` OpenMLS-wire record.
All 65 identities were owned. The run stopped before the winning branch sent
another chat. The pinned native reference keeps an input admitted at the
cutoff `Created` when its frozen generation settles. Its next scheduling
call opens another generation for that exact input. The pinned cold rebuild
regression also processes an eligible late same-epoch Commit from the
retained anchor after reopening. Both named native tests executed and passed. Optimized Workerd also ran the
50-then-15 fixture against the prior runtime. It reached 1 `Processed` and 64
`ConvergenceDeferred` in 39 simulated scheduler cycles, cold reopened and
received a native chat. This local timing did not reproduce the Linux
scheduling discrepancy. Workerd candidate `bb1dce5` reached the same final
counts in 42 simulated scheduler cycles, including 16 genuine yields, cold
recovery and a subsequent winning-peer chat. Its yield observations peaked
at 133 application reads, 4 writes, 227,357 sealed B read and 12,889 sealed B
written. The scheduler portion took 42.24 s on the local runner. The same
candidate passed autonomous replay with an exact 72-output sequence and
independent foreground delivery. The affected Linux case on the exact CI
artifact remains the decisive hosted check.

```sh
WATCHDOG_PHASE3_UPSTREAM_TEST=input_at_effective_cutoff_is_retained_for_the_next_generation \
  sh probes/marmot-phase3/run.sh native-upstream
WATCHDOG_PHASE3_UPSTREAM_TEST=rebuilt_engine_replays_late_same_epoch_commit_from_retained_anchor \
  sh probes/marmot-phase3/run.sh native-upstream
WATCHDOG_PHASE3_SCHEDULER_CASES=65:0 \
WATCHDOG_PHASE3_WORKERD_TEST=scheduled_replay::native_execution_yield_recovers_frozen_pass_after_cold_reopen \
  sh probes/marmot-phase3/run.sh workerd-selected
```

The selected provider now records a convergence wake in the same scoped
transaction as a real native pass settlement. Its next scheduled transaction
checks the native cutoff against current authoritative state. The idle and
parked paths return before arming another wake. The correction uses the
existing replay entry, preserves pending output priority, adds no record
family and leaves the pinned reducer and upstream patch set unchanged.

The interrupted environment's Cron schedule was disabled before collecting
its diagnostics. Cleanup was verified for the disposable qualification and
relay Workers, their two temporary Durable Object namespaces, the D1 database
and the schedule. The interrupted run supplies diagnostics only.

For the affected hosted replay, use `--messages 12 --dense --dense-split-cold`
with the archived CI bundle and its source and archive digest, plus the
read-only inspection build documented above. With the split the driver waits
for the first genuine yield under ordinary admission, reopens cold and
services that cohort through Cron before admitting the remaining candidates.
The driver checks all 65 canonical IDs, reports any unexpected disposition
with its fixture index and arrival ordinal, and submits a genuine chat from
the winning native branch through ordinary custody. The exact final CI and
hosted measurements and the independent phase verdict belong to the
[consolidated hosted record](https://github.com/nostrmash/watchdog/pull/192#issuecomment-8234776689).

The first combined-pressure migration wrote exactly the 1,305 sealed
pending-output bytes reported in source preflight, alongside three pending
exact publications. A new send to the secondary group was refused by its
unsettled epoch fence. A settled but unauthorized control conversation also
refused admission in a follow-up fixture. Neither refusal measured capacity.
The corrected pressure fixture accounts for both cases by keeping all pending
work in the same near-limit account, measuring durable output settlement
with debt still outstanding, and testing capacity on the authorized active
conversation after its native output fence clears.

### Sustained independent-project scheduling

The exact Linux release ran under eight real one-minute Cloudflare Cron
invocations, spanning 420 seconds from first observed invocation to last.
The `orders` project used the migrated MWIL provider and held a future-epoch
chat. The independent foreground project used the compatible reader's MWDO
path. It queued one authenticated synthetic test alert at a time through the
ordinary D1 outbox with scheduled dispatch. Each row, its journaled chat,
and its signed push trigger matched the relay records. The native peer
decrypted all three alerts and the synthetic push receiver verified all
three triggers. Both project lease rows advanced during each gate.
The second foreground alert settled in the same logged invocation as one
background chat. The first and third settled while background obligations
were still owned across scheduler cycles. Independent review accepted the
sustained scheduling observation and this timing correlation.

| Hosted scheduler observation | Measured result |
| --- | ---: |
| Foreground D1 queue to settlement, three separate alerts | 56,701 / 60,827 / 51,961 ms |
| Foreground attempts per alert | 1 |
| Scheduled invocation CPU / wall maximum | 129 / 10,627 ms |
| Eligible background recovery cycles / settled native chats | 5 / 4 |
| Maximum background recovery steps / batches per eligible cycle | 5 / 2 |

The background provider recovered three ordinary owned inputs while the
future input waited for its native Commit. The enabling Commit entered
custody during the third gate. After a cold abort a later real Cron cycle
settled the last native chat. The read-only observer verified the original
ordinal 22 as `Processed` and the same authority revision 66. D1 timestamps
include time waiting for the scheduled dispatcher. Hosted CPU and wall time
are invocation measurements, and push verification uses the synthetic
receiver. Both Workers and namespaces, D1, and the Cron schedule were verified
removed. The scheduled Worker version was
`2066608c-5eeb-41aa-8e69-029619176447`.

### Combined migration and settlement pressure

The exact Linux CI writer migrated two conversations with 408 genuine signed
native chats, 422 live message records, three exact pending chats, a
future-epoch input, and a 1,337 B sealed native output. The native peer
sent the output's input while a genuine exact SelfUpdate was pending. The
output was projected when that update confirmed. The provider preserved the
stored body through staging, promotion, and cold reopen. All three journal
debts remained during the import output's single settlement. The unrelated
future-epoch input remained parked until its enabling Commit arrived.
The disposable Cloudflare writer version was `1dbb718d-c4e8-487f-87b6-de4dddef0168`.

| Hosted checkpoint | Observed value |
| --- | ---: |
| MWG5 source and archived source, sealed | 1,771,640 B |
| Live message bodies, typed OpenMLS, retained images, sealed | 1,908,351 / 64,548 / 25,949 B |
| SQLite size before staging, sampled staged peak, at promotion | 1,900,544 / 4,333,568 / 4,464,640 B |
| Bounded stages after incomplete promotion refusal and cold recovery | 80 |
| Largest sampled stage write, sealed | 156,169 B |
| Promotion record reads / writes | 13 / 45 |
| Promotion sealed bytes read / written | 3,593,914 / 1,882,087 B |
| Recovery record reads / writes, nine calls | 382 / 69 |
| Recovery sealed bytes read / written | 1,007,812 / 137,367 B |
| Staging client wall time, median / max | 374 / 626 ms |
| Critical recovery client wall time, median / max, nine calls | 238 / 534 ms |
| Durable Object CPU, median / p95 / max, 784 logged invocations | 160 / 550 / 1,194 ms |
| Durable Object wall time, median / p95 / max | 193 / 672 / 6,445 ms |

After the output fence cleared, a fourth genuine chat acquired a publication
slot. A fifth send with publication enabled received `storage_capacity_exhausted`
with the same authority revision and no new relay events. At refusal, SQLite
reported 4,485,120 B, the calculated reserve was 22,854,312 B, and elective
headroom was 160,568 B. The enabling Commit entered custody under this pressure.
It and the existing deferred input survived another cold reopen. The deferred
input projected one 1,300 B sealed output and reached idle after five recovery
calls. SQLite peaked at 4,509,696 B while all four publications were unresolved,
24,576 B above the refusal sample, with at least 131,896 B of observed elective
headroom across both reproduced runs, and 135,992 B on the Linux CI build.
The fixture settled all four exact chats and signed pushes. SQLite
reached 4,669,440 B after settlement, and the previously refused chat and push
then succeeded. SQLite ended at 4,722,688 B with zero unresolved publications
and no reserve deficit. Both Workers, both namespaces, and D1 were verified
removed. This is hosted synthetic push verification.

For initial use in this observed profile, retain the tested admission budget
of 27,500,000 B and the existing `3,808,192 B + 4,761,530 B × unresolved` reserve.
The shared term covers two bounded protocol/head checkpoints. The per-obligation
term covers a bounded record, directory page, authority head, and the
authenticated retirement index mutation allowance. The observed four-debt
reserve remained available while deferred work settled. Four may be admitted
only when reported SQLite size and measured transaction capacity leave room.
Use at most three pre-existing publication debts for initial migration
eligibility. Apply the existing source-revision preflight and transaction checks
for remaining staged data, the measured promotion body, and its 131,072 B
allowance. This profile used 2,564,096 B of additional reported SQLite size at
promotion. The earlier hosted candidate measured 2,568,192 B. Use 2.6 MB as
an initial screening allowance for this profile or
a smaller characterized state. Require the actual stage and promotion checks
on each candidate. The archived source already contributes to the
post-promotion sample. At four debts, the SQLite ceiling is 4,645,688 B. An
elective admission uses the post-transaction debt count. A fifth debt would
reserve 27,615,842 B before SQLite use, which exceeds the total budget.

These are application reservations and sampled SQLite-reported sizes.
Cloudflare Logs do not expose peak isolate memory, physical SQLite high-water
or freelist occupancy for this deployed fixture. The sample does not establish
physical-exhaustion behavior or storage billing. No live budget was changed.
Independent review accepted the combined pressure case and this initial
operating envelope for the tested profile, subject to per-account preflight.
