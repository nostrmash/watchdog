# Staged Welcome retirement and receipt recovery

The material revision is `a984077e8ede5088b8d7ead1ec6e04945a1dfcdd`, based on inactive draft `978133b24b5d71615258c9c40e0c91ecb4e3003f`. Its selected Workerd WASM SHA-256 was `35d7d547a65d68a00573bee6ee5990b27f5fee9c557899a2199818b3b173e4c6`. MDK is pinned at `ca52a04718628f08ed76b777df9c444594074182` and OpenMLS at `6100df3fb1d8c3eeab53e349fcbd621f98c44fe2`.

| Isolated test | Revision | Result and measured scope |
| --- | --- | --- |
| `scheduled_replay::removed_copy_releases_previously_accepted_inputs_to_autonomous_custody` | `9ebd480` independent run | Passed. The original signed old-route input remained deferred through rotation at epoch 10 and retired as `Failed` under a genuine removal at epoch 11. Its exact payload and ordinal 154 survived. Deferred usage was zero rows and zero bytes. |
| `scheduled_replay::confirmation_skips_sent_chats_when_selecting_staged_welcomes` | `dd8af5c` | Passed. Confirmation after 65 unrelated sent chats opened two selected message bodies. |
| `scheduled_replay::confirmation_retires_more_than_128_native_staged_welcomes` | `9ebd480` independent run | Passed. The 129 genuine artifacts from other origins totaled 2,194,458 encoded bytes. Fourteen validation pages peaked at 198,356 application bytes read per page. The final receipt read 193,311 bytes and wrote 63,677 bytes, with zero unrelated message or attempt reads. Injected final SQL failure preserved the source. Exact payloads and ordinals survived retirement and physical materialization. A native peer advanced and sent on the resulting epoch. |
| `scheduled_replay::confirmation_retires_more_than_128_native_staged_welcomes` | `a984077` | Passed. The same 129-artifact fixture used 14 pages with a 197,606 B observed peak application read per page. The final receipt used 60 record reads and 27 writes, totaling 194,132 B read and 63,624 B written. SQLite allocated 3,035,136 B after the run. |
| `scheduled_replay::scheduler_recovers_large_staged_welcome_receipt_after_lost_reply` | `9ebd480` rerun | The original execution was interrupted. The clean rerun passed in one accelerated scheduler cycle after response loss, a cold restart and removal of the relay copy. This revision still had an exact-attempt race identified in source review. |
| `scheduled_replay::scheduler_recovers_large_staged_welcome_receipt_after_lost_reply` | `a984077` independent run | Passed in 16.87 s overall. The recovery interval including the test restart and peer check was 5,424 ms, with one accelerated scheduler cycle and 3,022,848 B allocated in SQLite. The competing attempt left the authority revision unchanged. Only the original exact attempt was recorded as accepted. Exact signed retry, independent traffic, native peer communication and all 129 artifact payloads and ordinals survived. The test varied the attempt ID on one relay. Source inspection verified destination matching. |
| `large_lifecycle_native::qualification_native_true_large_staged_artifacts` | `9ebd480`, unpatched pinned native dependencies | Passed in 7.05 s. Native SQLite promoted 129 matching-origin Welcomes totaling 28,272,672 encoded B and separately consumed 129 genuine SelfRemove proposals. This fixture has a different matching set and byte envelope from the integrated retirement test. |

Earlier versions of the retirement fixture failed first because the generated KeyPackages lacked signed relay event metadata and later because the native peer epoch was asserted before its convergence cutoff. The final fixture supplies signed relay KeyPackages and verifies post-convergence peer communication.

The existing authenticated selector authenticates each new ordered page against the exact-ID index and rechecks the inspected source prefix. The publication receipt, native epoch and effective Welcome dispositions commit under one `ScopedAccount` transaction. Later scheduler steps materialize the disposition through the existing ledger cutover. The Durable Object retains the original verified relay acceptance in the existing authenticated recovery proof family and advances it under the existing D1 lease. A competing attempt leaves that owner and proof intact. The patch adds no D1 tables, scheduler, record family or secondary canonical ledger.

Independent review approved `a984077e8ede5088b8d7ead1ec6e04945a1dfcdd` as a focused inactive checkpoint after reproducing the corrected autonomous test on fresh local D1 and Durable Object state and checking the selected artifact digest. The earlier independent run reproduced retirement and old-route disposition. Matching-origin large promotion, other oversized transitions, release-build qualification and consolidated Phase 3A approval remain open. Local timings use accelerated eligibility and the SQLite numbers report allocated bytes, including ordinary fixture state and reusable pages.

## Reproduction

Use a clean checkout at the material revision above. The selected runner archives committed `HEAD` and checks the named test result. Point `WATCHDOG_PHASE3_NODE_MODULES` at the Marmot Worker's installed dependencies and `WATCHDOG_PHASE3_MDK_SOURCE` at the exact pinned checkout. Both workers and all relays and databases run locally.

```sh
export WATCHDOG_PHASE3_SCHEDULER_CASES=' '
export WATCHDOG_PHASE3_WORKERD_TEST='scheduled_replay::scheduler_recovers_large_staged_welcome_receipt_after_lost_reply scheduled_replay::confirmation_retires_more_than_128_native_staged_welcomes scheduled_replay::removed_copy_releases_previously_accepted_inputs_to_autonomous_custody'
sh probes/marmot-phase3/run.sh workerd-selected

cargo test --locked --release --manifest-path crates/watchdog-marmot-worker/Cargo.toml \
  -p marmot-worker-interop --lib large_lifecycle_native::qualification_native_true_large_staged_artifacts \
  -- --exact --ignored --nocapture --test-threads=1
```

## Selected-group history CI regression

GitHub's `cloudflare-marmot` job at `4be43eb81f597bb008716b2d6583fa846e02ad56` failed the `completed && examined > 0 && proved_rollback` assertion. An exact-head local replay with 65 selected and 65 unrelated rows reproduced the failure. The first page stopped at ordinal 294913 after visiting 229 selector nodes and returned `proofComplete:false`. On resume the last validation page went directly into the receipt transaction. The old fixture armed `before_head` only after a separate `proofComplete:true` response and missed that transaction. [Failed CI job](https://github.com/nostrmash/watchdog/actions/runs/52573139169/job/162670201308)

The fixture-only correction at `09d30a69e165920ae49344a24e258ab42df5fb01` arms the fault while resuming the proof and requires the actual `crash_injected:before_head` error. The local Workerd test observed the rollback on step 1 after cold restart at authority revision 155. It verified unchanged revision and epoch, exact prepared bytes on retry, canonical confirmation, native peer epoch agreement, a duplicate receipt without another revision, and the ingress FIFO rollback case. Independent source review approved the fixture correction and verified the reproduced and corrected logs. The provider and its resource limits did not change.

To reproduce, use the selected runner above with these options in place of its test selection.

```sh
export MARMOT_INTEROP_LIVE_HISTORY=1
export MARMOT_INTEROP_SELECTOR_COLLISION=1
export MARMOT_INTEROP_INGRESS_FIFO=1
export WATCHDOG_PHASE3_WORKERD_TEST=scoped_retained_images_and_prepared_chat_share_authority_commit
sh probes/marmot-phase3/run.sh workerd-selected
```

### Matching-origin promotion above the byte envelope

`scheduled_replay::confirmation_promotes_matching_origin_native_welcomes_over_byte_limit`
uses the loopback-only inactive-provider fixture to stage a real native Invite.
The host journals the exact signed commit and the pinned engine stores its
existing `DurableGroupEvolution` restart descriptor in the same account commit.
On reopen the native engine recognizes the preparation and its original pending
reference. The existing bounded Welcome validation and logical cutover do the
promotion. The same scheduler materializes the affected records after confirmation.

At `cfb762a3881c04506c144bbb05f0df6d2c87d42a`, an independent optimized
Workerd/D1 run passed in 19.09 seconds with 32 matching Welcomes and 1,770,368
encoded payload bytes. Fifteen validation pages read at most 174,058 sealed
bytes on one page. Final confirmation read 699,799 bytes and wrote 329,830
over 46 and 28 records respectively. The fixture compared original ordinals,
origin, exact signed artifact bytes, KeyPackage identities and deadline across
rollback, cold restart and materialization. A native recipient joined from the
promoted artifact. The follow-up at `b608529` also exercised independent peer
ingress while confirmation was pending and retained the pinned failure cleanup.

Set `WATCHDOG_PHASE3_SCHEDULER_CASES=' '` and set `WATCHDOG_PHASE3_WORKERD_TEST`
to the named test above when running `sh probes/marmot-phase3/run.sh workerd-selected`.
The 65-recipient test previously refused preparation while the largest message
row was about 370 KB. A local capacity diagnostic at `96c0a76` identified a
`retained_live_openmls` body of 605,649 serialized bytes against its existing
524,288-byte envelope. The selected provider now writes oversized typed live
rows as exact bytes inside the same authenticated body and limit. Ordinary
rows keep their compatible JSON format. The writer preserves the exact opaque
key and value and keeps the existing typed owner and point verification. The
new encoding is declared in the authenticated live root. Earlier selected
readers refuse the unknown field when opening that root. The current reader
requires the declaration to decode a compact value and still opens old JSON
rows. Distinct-build rollback qualification remains a Phase 3B gate.

The local optimized variant at `3d6c380` promoted 65 genuine matching artifacts
totaling 7,146,360 encoded bytes in 19.07 seconds. Its 64 validation pages read
at most 211,891 sealed bytes per page. Final confirmation read 857,944 bytes
over 44 records and wrote 587,465 bytes over 28 records. Two D1 cycles finished
materialization. Local allocated SQLite bytes were 9,265,152 at the terminal
inspection. The run preserved the exact artifact fields after fault injection,
restart, independent peer ingress and materialization. A native recipient
joined with the selected artifact.

CI sets `MARMOT_INTEROP_MATCHING_WELCOMES=65`. This covers the former 64-match
and byte limits. The distinct 128-mutation boundary for matching-origin
promotion remains unqualified. With the new typed encoding, the separate
129-recipient diagnostic at `4fb84c7` refused preparation with `granular message
delta exceeds its transaction envelope`. It never reached confirmation. The
fixture covers the loopback Invite and a native join from an exact artifact. An ordinary Invite command and relay fanout
remain outside the result. The pinned 129-artifact native reference has a
separate workload totaling 28,272,672 encoded bytes.

### Autonomous exact receipt recovery with matching artifacts

The fixture at `c7c540163717a6d8c245cb5ab67ae9575050d34f` also staged and
journaled 65 genuine matching artifacts, then used the ordinary
`phase2a_receipt` to persist acceptance for the exact event, attempt and relay.
The wrapper lost the response after `completion_unknown`. The test removed the
relay copy, restarted Workerd and verified that retry returned the original
signed commit. Two D1 recovery cycles settled the original receipt and one
further cycle materialized the promotion. All 65 exact artifact fields and
ordinals were compared, an independent conversation received a native chat,
and one native recipient joined from a promoted artifact.

The local run passed in 19.97 seconds. The independent optimized Workerd/D1 run
passed in 23.62 seconds with a selected WASM SHA-256 of
`d49f28a31b782155550c5ee68e4642499dd7923497c3ff1d3249645d517fb73f`.
The reviewer approved this fixture-only scope. The required suite runs
`scheduled_replay::scheduler_recovers_matching_origin_welcomes_after_lost_receipt`
with `MARMOT_INTEROP_MATCHING_WELCOMES=65`. This covers recovery for the
already-journaled matching Invite. Ordinary Invite generation and recipient
fanout remain outside the proof.
