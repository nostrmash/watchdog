# Marmot Phase 3A canonical closure register

## Supported-operation boundary

The independent boundary review started from `c5e8a113`. The required
surface comprises existing Watchdog commands, native lifecycle transitions
they can reach, and legitimate obligations already admitted by the provider.
Fixture entry points independently test native behavior. Their existence does
not expand Watchdog's public command surface.

| Area | Required acceptance | Scope boundary |
| --- | --- | --- |
| Welcome and publication | Founding and authorized roster changes must preserve exact staged events and recover publication, receipt and cancel transitions. Previously admitted native artifacts must complete or be explicitly cancelled through the pinned reducer. | Ordinary roster authorization caps accounts at eight. Founding can use several packages per account, so this is not an eight-Welcome storage bound. Large existing-group Invite authoring is currently a loopback qualification path. Establish the reachable package envelope before excluding a synthetic cohort. |
| Proposals and native commits | Required inbound removals, legitimate consumed proposals and any pending effects the supported host admits must keep native pre-merge classification and exact ownership. | Stock Watchdog leaves do not advertise SelfRemove. Native group creation requiring it refuses the actual Watchdog KeyPackage. A genuine proposal can enter custody in an optional-feature group. A SelfRemove-only peer auto-commit cannot consume it while the stock leaf stays in the group. A mixed administrator Commit removing the stock leaf and consuming a SelfRemove by reference passed separately. The 65-proposal administrator Commit now completes with native-equivalent dispositions in the selected fixture. |
| Convergence | Converge genuine matching forks with the supplied 65-commit workload, with current native dispositions, exact identities, source changes and later peer traffic. Qualify restart at an actual native execution yield. | The provider needs the applicable graph and scheduling evidence. Unrelated terminal histories and unevaluated optional native activity do not justify broad hydration. |
| Terminal, deferred, and images | Custody, quota and publication obligations survive exact source transitions, restart and cleanup. Younger same-group work completes through serialized native transitions. Rewind and permitted restores preserve exact count, bytes and ordinals. | Simultaneous conflicting installations and arbitrary unsettled restore are outside the surface. Existing fences must permit later eligible work and drain abandoned namespaces. |
| Relay synchronization | Accepted inputs retain exact ownership. A recovered timestamp boundary makes forward progress, and unproven history remains visible as synchronization debt. | NIP-01 supplies inclusive time filters. A capped relay that declines to reveal an older witness cannot attest completion of a saturated second. |
| Conversation migration | Public prepare, target validation, test, commit and cancel use the same pending migration and journal in the selected provider. | This command changes the authorized conversation. Intended-build storage migration, rollback and production activation remain subsequent gates. |

The reviewer accepted a finite surface bounded by the current host and admitted
native obligations. Founding admits up to eight accounts and up to five fresh
devices per account. The selected provider now qualifies all 40 Welcomes through
ordinary establishment and cold retry. The 129-artifact native matching Invite
is a different workload from founding. The 65-artifact integrated promotion and
the 129-artifact integrated retirement retain their separate scopes. The selected provider now exercises both final acceptance cases below. The
checkpoint and fixture revision are recorded with their qualification results.

Starting draft #192 at `d066b17ed1dd7b9b6e1fd9e37a4152a7d53bd0b1`, main
`5c32d7353d3858c232e59a9f1b7a1eea22fcad60`, MDK
`ca52a04718628f08ed76b777df9c444594074182`, and OpenMLS
`6100df3fb1d8c3eeab53e349fcbd621f98c44fe2`. Prior component and integrated
evidence remains in the [operation-access matrix](marmot-phase3-operation-access.md),
[canonical batching](../probes/marmot-phase3/evidence/canonical-batching.md),
and [exact ingress](../probes/marmot-phase3/evidence/exact-ingress.md).

| Consumer | Canonical scope and visible boundary | Bounded work and completion criterion | Integrated evidence |
| --- | --- | --- | --- |
| `join_welcome_common`, `confirm_rejoin_welcome` | Exact signed Welcome, current group installation and explicit native consent token. KeyPackage, MLS state, invitation admission, effective supersession, anchor and output must agree in one authoritative commit. | Reuse the native classifier and authenticated arrival prefix. An explicit rollback in epoch must remain fenced to the discarded installation. Prove the 5 → 3 → 4 reference, stale token rejection, restart and subsequent delivery. | Pinned native and optimized Workerd/D1 qualify 5 → 3 → 4, explicit consent and post-restart delivery. |
| Replacement supersession and refused repair | The discarded installation's authenticated prefix and accepted Welcome identity. Preserve valid application history. Carry the original descending repair cursor and allowance across restart. | Project exact effective dispositions before physical materialization. Qualify interrupted traversal, a second installation and exhausted repair allowance without losing prior ownership. | The live fixture held a second signed Welcome during the earlier repair and installed it after that work settled. |
| Released-input recovery | Canonical raw message, exact signed transport identity, selected route and prior custody. Release must establish the next owner in the same commit, or leave canonical ownership intact. | Reuse bounded custody and current recovery scheduling. Exercise a held canonical row released behind the ordinary cursor, relay removal, duplicate ordinary ingress and response loss. | The live scheduler recovered 66 originally signed inputs with no relay copy. Exact old-route ingress transferred after rotation, and the original ordinal at the release handoff was compared directly. |
| Account inbox and sync after a join | Filter by the committed transport route, installed group and current cursor. Preserve outbound binding and configured migrations. | Enumerate only current authenticated routes within the group envelope. Prove real scheduler-followed ingress and rejection of a stale fetched route. Test head-of-line behavior before changing FIFO ownership. | Ordinary synchronization followed initial and rotated installations. Direct late ingress and a genuine relay page in flight at forget are both refused. |
| Outbound establishment | Configured recipient, KeyPackages, group state, exact prepared Welcomes, binding and publication. | Commit preparation with the new group under the same revision. Exercise lost publication response and exact retry through normal establishment. | The inactive path qualifies first outbound creation, exact Welcome retry and rebinding the existing locally admitted group. |
| Proposal consumption, staged Welcome and evolution | Pinned same-epoch classifiers, exact proposal references and original arrival ordering. Confirmed epoch and effective collateral transitions must agree with the receipt. | Narrow to exact dependencies where semantics allow. Qualify a complete genuine result exceeding row and byte envelopes and a separate collateral-mutation limit. | Receipt-triggered application replay only covers its own batchable tail. |
| Convergence, SelfRemove, and terminal group lifecycle | Selected installation, source and canonical membership transition. Terminal state must be authoritative even when physical cleanup takes longer. | Keep the pinned classifier and ordering. Exercise large collateral sets with pending custody, replay, publications or output, interruption and another group's progress. | Logical forget plus interrupted scheduler cleanup passed with 256 signed messages. Other terminal lifecycle paths remain open. |
| Retained-image capture and restore | Selected image, exact typed and opaque OpenMLS identities, original message IDs and arrival ordinals. Publish only complete capture and atomically select a restored state. | Stage validated chunks behind a fixed source boundary. Exercise interruption, source changes, full restore and native peer traffic after a cold reopen. | State-only and checkpoints retain prior coverage. Workerd and D1 passed the prior byte and mutation limits on settled same-installation histories. Rewind, cross-installation semantics and restore of unsettled work remain open. |
| Deferred quota initialization | Exact encoded payload lengths, membership state and canonical dispositions. | Use authenticated counts and byte totals with active overlay deltas. Preserve exact per-row accounting for applicable canonical changes. | Active initialization and the 65-input rollback and recovery case passed. Rewind, replacement and restore accounting remain open. |
| Selector continuation | Exact group, predicate, inspected source prefix, current installation and applicable revisions. | Resume progress without treating changed-prefix data as complete. Qualify lease loss, restart, unrelated revisions and relevant earlier eligibility. | A durable proof resumed after a lost reply, scheduler and DO restart, unrelated revision and a selected append. |
| Intended build and final review | One selected provider under the existing Durable Object and ScopedAccount boundary. D1 owns execution leases. | Prove reproducible pin and operator selection for the intended build. Independently exercise integrated difficult lifecycle cases and record the Phase 3A decision. | Selected local build and prior inactive checkpoint approved. Consolidated Phase 3A approval remains open. |

## Integrated increment status

See [the lifecycle evidence with reviewed and measured revisions](../probes/marmot-phase3/evidence/canonical-lifecycle.md).
The following applies only to the inactive selected runtime.

| Gate | State | Evidence or exact remaining requirement |
| --- | --- | --- |
| Explicit replacement consent and follow-up | PASS | Native reference and optimized Workerd/D1 both exercised 5 → 3 → 4, stale consent refusal, pre-head rollback and genuine post-restart peer input. |
| Unsettled preparation fence | PASS for tested transitions | The exact pending self-update fenced replacement, including an alternate spelling of the group ID. Original signed preparation settled, stale consent was refused, and refreshed consent installed the offered state. A genuine ordinary chat fenced terminal forget without advancing authority. A cold restart returned the original signed event and receipt settlement used zero protocol I/O. |
| Ordinary initial Welcome and joined-route ingress | PASS for tested routes | Genuine follow-up arrived through ordinary D1 synchronization on initial and rotated routes. Direct late ingress to a forgotten owner leaves the authority unchanged. A genuine page paused before EOSE and returned after forget ingested zero inputs. Two public Welcomes sharing a KeyPackage installed in custody order after blocked terminal cleanup and restart. Private sibling KeyPackage use is outside this case. |
| Serialized replacement and logical supersession | PASS for one integrated succession | The second signed Welcome entered custody with 60 reopens left in the prior installation. The scheduler finished the earlier work after restart and exposed the next native consent offer without another relay copy. Native approval installed epoch 9 and genuine traffic arrived on the new route. |
| Native removed-copy ring | PASS for the tested rejoin and legacy upgrade | The old Worker refused input 66. The same database reopened and accepted it with an eight-node proof. The indexed run at `30a00dd` accepted 259 inputs, settled all 259 application outputs in original order and preserved exact ordinal transfer across restart. The busiest insertion opened six message bodies. A second genuine removal was durably retained with 60 rows left in an earlier modeled repair and completed after restart, followed by a fresh native installation. A separate genuine ring fixture qualified the second removal with 104 inputs still outstanding. Sustained refusal beyond the admitted recovery envelope remains outside these results. |
| Refused repair and exact released input | PASS within the accepted recovery envelope | The scheduler recovered 66 genuine signed inputs with synthetic legacy dispositions. The raw handoff preserves exact group, ID and original ordinal. After the second installation and cold restart, a new-route commit advanced epoch 9 → 10 and a later chat was projected canonically. The separate old-route input stayed `PeelDeferred` at ordinal 154 until genuine removal at epoch 11. It then became `Failed` with the original signed bytes and ordinal and released its deferred quota. An independent run reproduced this terminal disposition. |
| Outbound establishment | PASS for locally admitted conversations | Exact original Welcome survived cold restart. Rebinding reused the same authorized group without a second Welcome publication. Ordinary alert and push-event processing remained available. |
| Large proposal, staged Welcome and evolution | PASS within the accepted operation surface | The staged-Welcome scan now skips unrelated `Sent` application history and own-echo markers. A native self-update after 65 settled chats passed with two selected message reads. `transition_staged_invite_welcomes` still receives legacy raw, sibling and mismatched-origin artifacts. `mark_consumed_proposal_records_processed` authenticates wire proposals against the pre-merge group. The pinned native fixture promoted or retired 129 genuine staged Welcomes and consumed 129 genuine SelfRemove proposals. The inactive provider qualified bounded retirement of 129 signed staged artifacts from other origins and exact-attempt receipt recovery after restart and loss of the relay copy. The inactive Workerd fixture now promotes 65 matching-origin native Welcomes across the former row and byte envelopes, after correcting the typed live record encoding that previously refused preparation. Genuine incoming administrator Commits consumed 65 and 129 proposals with native-equivalent results. Large existing-group Invite remains a loopback fixture and its 129-artifact matching workload is native-reference evidence. The ordinary host does not expose local SelfRemove auto-authoring. See [the focused checkpoint evidence](../probes/marmot-phase3/evidence/staged-receipt-recovery.md). |
| Terminal forget and cleanup | PASS for qualified local forget | Forget detaches the live ledger and invalidates processed-transport ownership atomically. Cleanup drains up to eight messages or eight transport leaves per step and respects the same-group namespace fence. The 256-input fixture crossed a lost cleanup response and reopen. A full account transport-index scan may be needed over multiple bounded steps. A genuine same-ID Welcome stayed in account custody during cleanup, then installed and received ordinary signed traffic. A second forget rejected an older Welcome and accepted a newer one using the same KeyPackage. Genuine native membership removal also retired 129 deferred inputs, released 154,800 encoded quota bytes, and cleared deferred lifecycle metadata. Exact payloads and ordinals survived the logical transition and the physical sweep. A lost sweep response left its durable cutover runnable after cold reopen. A younger signed Welcome remained in account custody during the cutover and installed after cold reopen and four recovery cycles. |
| Full image | PASS for settled same-installation capture and restore | The selected build captured 44 large signed chats totaling 1,061,318 sealed message-record bytes and additional history. It switched between both immutable images and an inline image across 129 later signed inputs. It preserved the exact arrival sequence through restart, final-commit rollback and source drift, then accepted a genuine native chat. Both inline and partitioned full-image operations refuse while an exact native output is unsettled. Workerd/D1 recovered that output after restart and then restored the image. Both older full images fenced 65 owned deferred inputs. A native wake released the quota, the older image refused below the committed floor, and a newly captured settled image restored before native traffic resumed. Explicit consent retires both previous-installation image formats. See the typed scope and synthetic budget comparison below. |
| Deferred quota | PASS for scoped initialization and tested recovery | The active engine uses authenticated counts and encoded bytes plus overlay deltas. The eight-row native convergence allowance recovered all 65 signed inputs after rollback, cold restart and duplicate submission. The quota read opens no current-format deferred metadata body. Sweeps and terminal mutations still use per-ID metadata. Genuine terminal removal retired 78,000 encoded bytes across 65 signed inputs with exact original dispositions and ordinals. A state-only restore preserved the exact 65-row, 69,380-byte tally and original ordinals through rollback and reopen. Native recovery subsequently released the tally. The later charged-rewind and 129-row state and full-image fence results are recorded below. |
| Selector and convergence interruption | PASS for the selected native yield and cold recovery | Sparse proof progress survives losing the D1 reply and lease, unrelated revision and a later append. A changed examined row invalidates the proof after restart. An unchanged exhausted window parks and allows new-route delivery. Exact processed redelivery for a parked group no longer reopens the tested convergence loop. A transport marker alone does not establish canonical MLS settlement. A genuine competing fork with 65 processed application witnesses also completed after restart. Recovery opens selected own-commit checkpoints in the retained epoch window, and candidate peel reads commit and proposal dependencies. Canonical scoring continues to receive application witnesses. A separate 32-commit dense graph also completed after transient image deletions stopped consuming the physical mutation allowance. The narrowed cold reads also passed the genuine 65-commit graph after reopen. The selected-provider yield and cold-recovery case now exercises the native replay path below. |
| Overall Phase 3A | INDEPENDENTLY APPROVED | Consolidated approval covers the finite inactive operation surface at material revision `8481d52` and the corrected qualification runner at `b3c7814`. Exact-head CI is the remaining handoff check. Its tested merge and results are recorded on PR #192. |

Once canonical closure is approved, Phase 3B still needs reproducible release
artifacts, hosted envelope and reserve qualification, resumable MWG5 migration,
older-reader refusal, distinct-build rollback against current committed state,
and independent implementation approval.

## Closure-sprint qualification

| Requirement | Evidence and remaining boundary |
| --- | --- |
| Ordinary Welcome preparation and retry | The older provider refused the 40-device founding workload before publishing. The selected journal now commits immutable, individually sealed bodies and their ordered preparation manifest with founding state in one SQLite transaction. Standard establishment returned and retried all 40 exact Welcomes after cold reopen and every device joined. The first segmented write selects the new authenticated inactive envelope. Maximum reply JSON is about 7.42 MB in this fixture. Full pressure and hosted reserve qualification remain separate. |
| Large native staged artifacts | The operation surface distinguishes actual founding, loopback Invite, and obligations already retained. Exact bounded recovery of 129 previously retained wrong-origin artifacts and matching promotion of 65 genuine Invite artifacts are separately qualified. The 129 matching native reference remains outside the demonstrated selected promotion envelope. |
| Genuine competing commits | Optimized Workerd settled the 65-commit graph after reopen with one `Processed`, 64 `ConvergenceDeferred`, and recovery `idle`. The cold reader keeps correlated wake discovery in one native read snapshot. The cold-yield regression below interrupts a native slice and then drains the same 65-commit workload to idle. |
| Saturated relay synchronization | One wider discovery attempt at an applicable inclusive boundary shares the existing 5-second, 256 KiB and 64-frame budget. It must include the same exact verified events. A page that gives no earlier witness, a hard-capped relay, or an exhausted transport budget leaves the cursor held and the stream under `timestamp_saturated` debt. Other streams can progress independently. |
| Same-group terminal overlap | A genuine second native removal entered custody while 104 of 259 genuine ring inputs awaited settlement. All 259 settled in order and a subsequent Welcome and peer chat succeeded. A separate 129-deferred-input case held a younger signed Welcome during the terminal cutover, cold-reopened, and installed it after four scheduler cycles. |
| Deferred usage and images | State-only restore preserved 129 exact deferred rows and 137,732 encoded bytes through rollback and reopen. Full restore waited for ownership to settle, refused an image below the retained floor and restored the eligible image. A genuine rival application held 1,080 encoded bytes at ordinal 70 across restart, then processed after its native commit replaced the incumbent and released all charges. Replacement consent retired prior-installation images of both formats. The large typed same-installation case restored at a separately labeled synthetic 32 MB budget and safely refused at the standard synthetic 27.5 MB. |
| Conversation migration | The selected host qualified a new target's interrupted Welcome and exact cold retry, target test chat and push, cutover, and reuse of the earlier conversation. It fenced cancellation while the exact test was pending, cancelled after settlement, and refused a changed target profile. |
| 65 native proposal dependencies | The selected provider pages the native seed projection behind the existing authenticated prefix and exact custody owner. A successful scoped commit advances epoch 6 to 7 and gives all 65 proposals the pinned disposition with their original payloads and ordinals. The fixture drops a preparation response, cold-reopens the provider, injects a final transaction rollback and submits the identical transport again after completion. |
| Native execution yield | The actual selected native reducer yields with live state restored. Warm slices reuse the native search only after source validation. The durable frozen pass and exact inputs support the same cold recovery as native SQLite. The existing D1 lease continues runnable slices and rotates the group through its existing revision ordering. |

The [canonical lifecycle evidence](../probes/marmot-phase3/evidence/canonical-lifecycle.md),
[ring overlap evidence](../probes/marmot-phase3/evidence/genuine-ring-repeat-removal.md),
and [typed image evidence](../probes/marmot-phase3/evidence/large-typed-image-diagnostic.md)
record the fixture revisions and measured scopes.

## Previous independent decision

The independent reviewer withheld Phase 3A approval for material `04b3401`
and withheld the Phase 3B handoff. Independent optimized Workerd reproduction at
`d9d6813` covers dense 65-commit recovery. Independent reproduction at `33683df`
covers the v6 journal fence, exact maximum founding fanout, stock SelfRemove
input retention, and charged native rewind after reopen. The reviewer also
inspected the selected migration and input hydration changes and reviewed the
recorded migration results. The tested charged rewind started after reopen.
An interruption inside a transient selected rewind remains part of the unqualified
native yield boundary.

At that revision the reviewer withheld approval on the complete native proposal
seed and apply path, and on selected-provider native yield and cold recovery. A subsequent local `f5905fc` fixture
qualified the previously open mixed administrator removal and SelfRemove case.
It adds qualification code only. The SQLite Durable Object remains the
canonical owner throughout these paths.

## Final selected-provider qualification

The existing selector proof pages the native convergence seed without persisting
another copy of the message bodies. The engine classifies each verified page with
its own projector. The provider merges the current transaction's overlay and
uses the native arrival order. Prepared projections share the exact work owner's
existing sealed recovery checkpoint. The separate generic selector token keeps
its original 12 KiB limit. Rows superseded in the transaction do not consume
a second selector's sealed read allowance. The native frozen pass revalidates the
original inputs before canonical apply. Custody transfer, canonical effects, and
publication and output authority continue to use `ScopedAccount`.

The admitted 129-proposal diagnostic reached final apply and exposed a separate
physical mutation limit. The selected provider now applies the exact
dispositions returned by the native reducer through the existing ledger
cutover when the physical transaction would exceed its budget. The cutover
is committed with the group and the original proposal ordinals. Effective
reads observe those dispositions at commit, and bounded scheduler steps update
the original bodies after restart. A simultaneous native terminal retirement
can share that cutover and release the applicable deferred quota at the same
authority boundary.

The selected provider opts into native background slices only for scheduler
recovery. The native engine's speculative continuation stays in the current
Durable Object isolate. The native source check binds reuse to the exact frozen
inputs, live group state, typed MLS values and replayable retained images. A
cold isolate starts the unfinished native search from the already durable frozen
pass and exact inputs. The existing lease can keep serving yielded work on the
same isolate, with a yielded group rotating behind older runnable work. This
follows the pinned native restart contract. There is no serialized replay
frontier or additional durable work owner.

[Reproduction commands and measurements](../probes/marmot-phase3/evidence/canonical-lifecycle.md#final-65-proposal-and-native-yield-qualification)

## Consolidated independent decision

**Phase 3A APPROVED** for the inactive provider at material revision
`8481d529d5ed32f1d086a71511164bb96b82ce83`.
The reviewer inspected the exact source and independently reproduced
the 65- and 129-proposal administrator Commits, actual native yield and cold
recovery on the 65-commit graph, and ordinary scheduler settlement. Two
earlier reviews identified the undersized generic seed token and the
129-proposal final-apply refusal. The final review verified both corrections
and confirmed the scoped transaction, exact recovery ownership, native
agreement and bounded scheduler progress. It also checked the test runner
isolation at `b3c7814a993f7f0da2128f48e6941025cbe3125f`.

The review accepted the existing Durable Object, publication journal and
D1 lease as the complete authority and scheduling model. Proposal apply
reuses the ledger cutover. Native yield retains only disposable warm search
state in the isolate. The compound oversized-proposal and deferred-retirement
path was inspected in source, with terminal retirement qualified separately.
The 129-proposal fixture exercises a member-preserving Commit.

## Phase 3B qualification handoff

1. Build the intended release artifact reproducibly with the selected provider.
   Record its pinned dependencies, patch set and older-reader refusal.
2. Measure the hosted CPU, storage and request envelope under concurrent
   lifecycle and settlement pressure. Establish evidence-backed settlement
   reserves.
3. Qualify interrupted and resumed MWG5 migration, including source overlap
   and capacity accounting. Exercise a distinct compatible build rolling back
   from the latest committed state with pending publication and recovery work.
4. Obtain independent implementation and operational approval for the tested
   release artifact.
