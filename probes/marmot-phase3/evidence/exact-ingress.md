# Inactive MWIL ingress custody and ordinary operation

The previous reviewed checkpoint is `7b806b7d8178888478fc1e42e052f6cc55f808be`.
The tested main baseline is `5c32d7353d3858c232e59a9f1b7a1eea22fcad60`.
All account state, relay inputs and notification targets in this qualification
are synthetic. Production MWG5 uses the existing runtime and authority.

## Ownership and access

| Boundary | Required evidence or behavior |
| --- | --- |
| Relay observation | Verify the signed Nostr event and route. An observation interrupted before the SQLite commit may still depend on the relay. Group window advancement remains conservative when the scoped canonical path is blocked. The account inbox may advance for a complete window once every applicable input is durably owned. Incomplete pages and saturated timestamps retain the existing cursor rules. |
| Custody accepted | An authenticated live-root pointer selects an encrypted FIFO for that account inbox or group. Store the complete signed event object, including its exact signed fields and identity, as received by the existing JSON relay reader. Wire formatting can vary independently of the signed object. The existing elective capacity check preserves the settlement reserve. |
| Backpressure | At most 16 outstanding inputs and 512 KiB encoded plaintext per owner. The existing inactive account envelope permits eight groups plus the inbox. The one-record allowance also applies to a single input. Existing ingress request and relay size limits still apply. Admission preserves the accepted prefix and refuses the unowned suffix when full. |
| Retry and transfer | Ordinary append and direct submission use the same queue and exact lookup. Direct submit never moves the relay cursor. Re-serve of a canonically owned event uses the authenticated point index. A successful scoped canonical application, buffer or conclusive disposition and removal of its exact head commit together under the same SQLite revision fence. A refusal preserves the envelope. |
| Scheduler | The existing D1 sync lease discovers the live root and runs bounded group-local work. Replay and exact output settlement retain precedence in the same scope. Temporary capacity and output failures exclude the affected scope for the lease. A DO commit survives response loss and requires no separate D1 work history or replay cursor. |
| Selector proof | Recovery carries the existing authenticated proof inside the lease, bound to group, target, head input and authority revision. Lost proofs can be rebuilt from the retained input. Progress for a proof that repeatedly outlasts the lease or suffers relevant revision changes remains unqualified. |
| Foreground | Ordinary readiness, scoped prepare, exact operation reuse, chat and push publication, and receipt settlement use the existing Watchdog/D1 path. Bound conversation reuse uses the authenticated binding. Brand-new outbound conversation establishment on MWIL is unqualified. |
| Welcome | The account inbox can accept a signed Welcome without knowing its target. The pinned canonical join discovers its target inside its own transaction. An unavailable target rolls back the probe and its KeyPackage consumption. The retry opens the selected authenticated group or proves its absence. The canonical join, registration, anchor, ownership, output and custody removal commit together. The initial capture used normal readiness, which still opened the bound primary group's scoped records. There was zero compatibility protocol hydration in the measured case. |

One record family holds unresolved signed objects. Transfer removes those
temporary objects together with canonical acceptance. No retention rule,
deletion of historical evidence, D1 table, queue service, or new transaction
coordinator was added. The inactive root reader rejects unknown fields, so an
older inactive reader may refuse a root while the custody extension is present.
Distinct compatible-build rollback remains a separate gate.

## Reproduction and limits

The baseline regression used the reviewed runtime at `7b806b7` with the
updated fixture. A blocked group preserved the relay cursor but retained no
copy of two observed signed events. The relay stopped serving both before
restart, and the recovered account still lacked both exact transport IDs.

Use an MDK checkout at `ca52a04718628f08ed76b777df9c444594074182` and the
repository-pinned OpenMLS `6100df3fb1d8c3eeab53e349fcbd621f98c44fe2`.

```sh
cargo test --locked --manifest-path crates/watchdog-marmot-worker/Cargo.toml \
  -p mdk-do-storage -p marmot-worker-runtime -p marmot-worker-interop
WATCHDOG_PHASE3_SCHEDULER_CASES='65:0 32:20000 1024:0' \
  WATCHDOG_PHASE3_ORDINARY_MWIL=1 MARMOT_INTEROP_REPLAY_RELAY_LOSS=required \
  WATCHDOG_PHASE3_WORKERD_TEST='scoped_retained_images_and_prepared_chat_share_authority_commit canonical_receipt_drains_large_buffered_backlog' \
  sh probes/marmot-phase3/run.sh workerd-selected
```

Set `MARMOT_INTEROP_REPLAY_REAL_CADENCE=1` for the actual 60-second lease.
The [previous normal-cadence run](autonomous-recovery.jsonl) is also retained.
The Workerd fixture asserts the complete ordered canonical chat ID sequence
for both replay groups, including output whose acknowledgement reply was
discarded. Watchdog's chat observations have no separate durable host consumer.
The push test verifies the signed trigger and its payload at a synthetic
receiver. It measures relay acceptance and settlement, with no device endpoint
in the fixture.

The ordinary monitoring build uses the repository lock. The selected Marmot
build applies the existing qualification patches and the small new
`account-welcome-scope.patch` at the pinned MDK revision. Its default storage
hook is a no-op. The inactive ordinary paths are gated on the selected build
and loopback configuration. The intended release-build integration remains
open. Bundle manifests, measured application I/O and local allocated SQLite
bytes are captured separately. Returned I/O counters omit deliberately lost
responses and some refused work. They do not measure hosted CPU, peak memory,
physical device delivery, quota or billing.

| Remaining gate | Focused next qualification |
| --- | --- |
| Ordinary activity and Welcome | Exercise new signed existing-group Welcome and installation-bound consent. Verify ordinary follow-up synchronization for additional group routes without changing the project's outbound binding. Qualify new outbound establishment and longer repeated admission refusals during selected-group recovery. |
| Recovery across long source activity | Force an incomplete selector at a lease boundary and test relevant prefix changes, unrelated revisions and later installation/lifecycle wakes while accepted inputs remain owned. |
| Canonical lifecycle | Qualify large atomic proposal and staged-Welcome transitions, successive replacements, exact refused-row repair, full-image capture/restore, terminal membership/wipe and exact deferred startup accounting. |
| Release and operations | Qualify the intended release build, matched hosted resource bounds, resumable import and distinct compatible-build rollback. Physical pending output remains one bounded record per group. No new queue representation was required in the observed workload. |
| Approval | Overall Phase 3A and Phase 3B approval and Phase 3C activation remain separately gated. |

The [machine-readable results](exact-ingress.jsonl) identify the source
revision and whether each run was local or independently reproduced.

## Independent implementation review

The independent reviewer inspected and approved
`9ca517400193913286e8259bfdbd72b5a1a6282d` as an inactive implementation
checkpoint. The reviewer verified both optimized manifests, then ran
`ordinary_mwil_alert_publishes_chat_and_push_through_d1`,
`account_inbox_welcome_survives_relay_loss_and_restart`, and
`repeated_output_commit_failures_preserve_order_and_independent_progress`
on fresh isolated state. Changes made following earlier review findings
skip canonically owned relay events before filling custody, keep a legitimate
individual event within the existing record envelope, and carry the selector
proof bound to the exact head.

The independent repeated-failure test transferred 16 inputs, including a
signed input above 64 KiB, and refused six additional submissions without
changing authority. Two injected output-commit failures preserved the
pending values and allowed the second conversation to finish. The scheduler
settled 69 replay chats and 70 total replay outputs in four cycles.
Custody applications had separate exact transport-ownership assertions.
The separate project's relay latency was 654 ms, and the synthetic DO
allocated 802,816 bytes. The independent ordinary test qualified exact retry
after an ambiguous preparation response. Its two alerts reached relay
acceptance in 3,820 ms and 1,365 ms. The latter ran during blocked independent
recovery. The Welcome survived relay removal and restart, joined at epoch 1,
retained one image and accepted no duplicate.

| Verified 9ca5174 artifact | SHA-256 |
| --- | --- |
| Marmot optimized WASM | `3847121e32806c5c94da1dca4743959b7c2b629e32bbc5e9278ce19337f84f3d` |
| Ordinary monitoring WASM | `e128d82caa58a48e89517916556b187bf899c973de0928a14081e8643cbf8a65` |
| Native fixture test binary | `b171d73a9d919d39ab094f2a11f1e55f3759d489bb9947a3410ddd3c488d91a0` |

The previous retained-image regression expected MWIL readiness to refuse.
Test-only revision `f7b07bb` asserts the newly supported authenticated
readiness response and verifies the unchanged committed revision. The
independent regression passed with 65 genuine selected-group messages. Its
Phase 2B receipt-only mutation read six records and wrote six, with zero
protocol hydration, serialization, writes or unrelated attempt reads.

## Local operation and storage observations

| Signed primary replay inputs | Signed bytes | Cycles | Exact replay outputs settled | Elapsed | Synthetic SQLite allocation |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 65 | 61,620 | 3 | 70 | 5.2 s | 671,744 B |
| 32 with large payloads | 883,840 | 3 | 37 | 6.4 s | 2,441,216 B |
| 1,024 | 974,448 | 8 | 1,029 | 21.0 s | 4,997,120 B |

These accelerated samples used `602e5d0`. The two observed relay inputs
were removed before restart in each case and recovered from custody in
addition to the counted replay outputs. The 1,024-input sample ran alongside
other local builds. The largest returned cycle used 48 actions, read
10,128,576 sealed bytes, and wrote 3,915,978 sealed bytes. The two-input
custody body used about 1,977 sealed bytes. In a separate normal-cadence
snapshot, that row was present while the DO used 837 SQLite pages of 4,096
bytes each, including three free pages. The whole account occupied
3,416,064 bytes at that intermediate checkpoint. This is separate from the
logical size of the custody record.

The pinned native comparison executed 13 named upstream cases. The native
Watchdog suite passed 55 tests, and the peer, runtime and storage suites passed
8, 47 and 19 tests. The selected Workerd suite passed the retained-image
rollback and cold open regression, canonical receipt replay, and the original
two-group scheduler and byte-heavy cases. The new scheduler fixtures also
check exact retry and native continuation at the current epoch. The scheduled entry point owns canonical progression and output settlement.

The independent reviewer also approved the test-only updates through
`1efa612f05f2fc9442b4100c3fdcf2864d404066`. The updated foreground test
reproduced ambiguous preparation recovery, continued operation while an
independent group was blocked, and deferred delivery while the selected group
was blocked. Native peer receipt and verified push relay settlement followed
each alert. Its independent relay timings in that order were 2,557 ms,
1,303 ms and 4,300 ms. The same-conversation case first asserted that both
the peer and the durable authority had completed the pinned convergence
step and reached the same epoch.

Final independent approval covers inactive material checkpoint
`18c415014a825d9c7ef362ef19ccfc2a9adc8d9a`. In the additional fresh Workerd
run, the first custody response was discarded after commit. Replay of the
same signed submission preserved the committed revision. All 16 retained
inputs transferred after restart. Six further submissions preserved the
revision on refusal. The test also qualified exact replay output order and
independent progress after two injected settlement failures.

| Verified final material artifact | SHA-256 |
| --- | --- |
| Marmot optimized WASM | `2c7edbbccdc9878e0fddcdd6946f78e4786ef941002034ad3dab4a6efceee8b2` |
| Ordinary monitoring WASM | `e128d82caa58a48e89517916556b187bf899c973de0928a14081e8643cbf8a65` |
| Native fixture test binary | `02b2ec14756fa8d010cc99126dc19122984cce23a552e0749aaa0fce0f1985cf` |

The separate normal-cadence run on the approved `9ca5174` implementation
settled all 1,029 expected outputs in exact order. It also recovered both
relay-removed inputs and verified current native peer communication. It
used eight cycles and took 448,357 ms (7m28s) from the fixture's queued
recovery checkpoint. The independently scheduled alert reached its relay
27,618 ms after queueing, including the wait for the next eligible cycle.
The most expensive returned cycle used 48 actions, read 10,153,570 sealed
bytes, and wrote 3,925,327 sealed bytes. The local DO allocated 5,013,504
SQLite bytes at completion. These are individual local observations under
the existing lease policy.
