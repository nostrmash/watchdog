# Inactive scheduler-owned replay and output settlement

Material revision `ab3b43d6473bdc77f7f73d6d0641bec94152bb7e`, based on main
`5c32d7353d3858c232e59a9f1b7a1eea22fcad60`. Previous reviewed checkpoint
`dca9b12ec6486a1f6bce9d6fb9d6a1d76e6f7d94`.

## Ownership and restart

The monitoring Worker uses the existing per-project D1 sync lease. It discovers
recoverable work on a normal scheduled synchronization without a D1 hint. The
DO selects whole group-local actions by oldest committed work revision and
gives pending output precedence within its group. The DO revision fence covers
each canonical batch, replay progress, and pending output. A later D1 lease
reopens the current authoritative root after a lost response. An expired D1
lease cannot write synchronization completion. No D1 tables, per-batch D1
history, new Durable Object, or new upstream patches are required.

Watchdog consumes membership and push-token observations inside the DO. Output
settlement refreshes those observations from the current exact ordered prefix,
applies the effects, and removes that prefix in one `ScopedAccount` commit.
Projection failure leaves the prefix pending. A reply is evidence of a commit
already made. The scheduler does not use a successful HTTP fetch as the
settlement condition. Application chat observations have no separate durable D1
consumer, and outbound delivery and publication receipts retain their normal
pipeline.

## Reproduction

Use the existing test dependencies and a local checkout of MDK at
`ca52a04718628f08ed76b777df9c444594074182`. OpenMLS remains at
`6100df3fb1d8c3eeab53e349fcbd621f98c44fe2`.

```sh
cargo test --locked -p watchdog-worker
cargo test --locked --manifest-path crates/watchdog-marmot-worker/Cargo.toml \
  -p mdk-do-storage -p marmot-worker-runtime -p marmot-worker-interop
WATCHDOG_PHASE3_SCHEDULER_CASES='65:0 32:0 64:0 32:15000 256:0 1024:0 10:55000' \
  WATCHDOG_PHASE3_WORKERD_TEST='scoped_retained_images_and_prepared_chat_share_authority_commit canonical_receipt_drains_large_buffered_backlog' \
  sh probes/marmot-phase3/run.sh workerd-selected
```

The runner archives the exact source, builds the monitor with the ordinary lock,
and builds optimized Marmot WASM with the existing selected-runtime MDK patches.
`WATCHDOG_PHASE3_BUNDLE_OUT` saves both bundle manifests. The qualification uses
local Workerd, test-only MWIL, synthetic D1 and a loopback relay. CI explicitly
selects the `65:0` and `32:15000` cases in the selected-runtime step.

The previous exact bundles left the armed 65-input pass and its revision
unchanged through an ordinary tick. The same fixture can reproduce that control
with `MARMOT_INTEROP_REPLAY_EXPECT_MANUAL=1` and those two bundles. The scheduled
fixture creates two genuine conversations and a second independent Watchdog
project. It loses the receipt response, the first committed replay response and
one committed output-settlement response. It reopens both stores, checks that
the still-held lease does not advance authority, and lets the ordinary scheduled
entry point finish the work. The fixture verifies the original relay window and
exact eventual transport ownership for signed delayed prior- and current-epoch
inputs. Its direct commands seed, inspect or exercise rejection of stale
acknowledgements. Successful recovery and output settlement run through D1.

The default test makes isolated D1 leases due between cron invocations so that
it can measure execution independently of the minute schedule. Set
`MARMOT_INTEROP_REPLAY_REAL_CADENCE=1` to preserve the normal 60-second lease
in the same fixture. Durations are local wall-clock observations. D1 relay
latency is measured from the unrelated alert's outbox timestamps. Trace output
reports record and application-byte counts observed in returned DO actions.
Lost responses and refusal work are missing from those counters. Pending proof
steps report selector I/O only. SQLite allocation includes the rest of the
synthetic account and its source archive.

## Local results

Each row includes four additional signed inputs in the second conversation and
one earlier `GroupJoined` event. The canonical batch and output-page counts
include the single committed action of each kind whose response was discarded.
Cycle counts exclude setup and the extra invocation rejected by the held lease.

| Primary inputs | Signed payload bytes | Batches | Cycles | Settled outputs | Recovery ms | Other-project relay ms | Allocated SQLite bytes |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 32 | 30,336 | 7 | 3 | 37 | 4,723 | 645 | 516,096 |
| 64 | 60,672 | 11 | 3 | 69 | 4,023 | 658 | 659,456 |
| 65 | 61,620 | 12 | 3 | 70 | 5,406 | 1,130 | 667,648 |
| 32 large | 670,336 | 14 | 3 | 37 | 5,107 | 648 | 1,961,984 |
| 256 | 243,312 | 35 | 4 | 261 | 6,251 | 659 | 1,585,152 |
| 1,024 | 974,448 | 131 | 8 | 1,029 | 12,957 | 635 | 4,968,448 |
| 10 individually large | 742,880 | 13 | 3 | 15 | 3,972 | 620 | 2,043,904 |

In the 1,024-input run, the most expensive reported cycle used 48 DO actions.
The recorded maxima across cycles were 1,274 ms for the replay and settlement
loop, 6,399 reads, 3,094 writes, 10,163,475 sealed bytes read and 3,920,916 bytes
written. The largest output-family read total in any recorded cycle was
1,996,039 bytes across ten settlement actions in the individually large case.
Each action reads the selected group body within its existing 512 KiB plaintext
envelope. Acknowledging the last event deletes the drained queue body; partial
acknowledgement rewrites the remaining bounded body. The replay fence kept
these workloads from stacking multiple unsettled batches in one group. D1 SQL
operation counts, peak memory and hosted resource use were not measured.

The scheduled fixture ran once per local workload. The independent repetition
is retained separately in the [per-cycle measurements](autonomous-recovery.jsonl).
The ordinary monitoring unit suite passed 55 tests. The Marmot native suites
passed 47 runtime, 19 storage, and eight native-peer tests. The pinned upstream
runner executed 12 named reference tests. `scoped_retained_images_and_prepared_chat_share_authority_commit`
and `canonical_receipt_drains_large_buffered_backlog` also passed on optimized
local Workerd. These retain the qualified receipt-only I/O, exact signed retry,
canonical confirmation, and retained-image transaction checks.

## Independent review

The independent reviewer inspected the exact material source, verified both
optimized bundle manifests, and reran the named `32:15000` regression on fresh
isolated D1 and DO state. It settled 36 chats and one preexisting Welcome output
across two conversations in three accelerated cycles. The separate project's
alert reached relay acceptance in 662 ms by its D1 timestamps. The reviewed
Marmot WASM SHA-256 was
`be62cefa4f2de44b91456ad81b58f8a3f28b46b7469e3180bc7c40bd46915c47`.
The monitoring WASM SHA-256 was
`84fff7043f6ffba2401d238c103b7d22ac99e3af1e1da04b26588ffa18b9af4f`.

The review found that an ingress-triggered wake must leave the unprocessed
suffix in the relay window, and that aged roster/migration test publications must
consult the authenticated retained binding for their existing ownership rule.
Both corrections are included. Approval covers this inactive replay and output
settlement checkpoint. Overall Phase 3 architecture and implementation approval
remain open.

## Open programme gates

| Gate | Remaining requirement |
| --- | --- |
| Exact ingress recovery | Persist or recover inputs that the relay stops serving before the DO acquires them. The scoped path preserves the cursor for unowned input and verifies rediscovery while the relay retains it. Account-wide Welcome ingress is still open. |
| General progress and settlement | Qualify repeated temporary output failures, interrupted selector work across unrelated revisions, recovery under sustained selected-group context changes, and later lifecycle wakes. Output projection remains one selected-group body with a 512 KiB plaintext envelope and a 32-event projection. Replay will not stack a later batch behind unsettled output from an earlier batch. Arbitrarily large imported and lifecycle output is unqualified. |
| Remaining canonical lifecycle | Complete successive Replacement Welcome and consent, terminal group removal, and full-image capture and restore. |
| Production readiness | Qualify the intended ordinary runtime build, hosted performance and capacity, resumable import, and distinct compatible-build rollback against current state. Production activation and Phase 4 retention remain separately gated. |
