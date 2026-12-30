# Inactive MWIL canonical lifecycle qualification

The starting checkpoint was PR #192 `6f75de6b997b07816affd7a85af306f18c17a231`
against main `5c32d7353d3858c232e59a9f1b7a1eea22fcad60`. The MDK and OpenMLS
pins remain `ca52a04718628f08ed76b777df9c444594074182` and
`6100df3fb1d8c3eeab53e349fcbd621f98c44fe2`. PR #190 remains the component
reference. Qualification uses isolated Workerd SQLite, local D1 and synthetic
signed transport objects. See the [closure register](../../../docs/marmot-phase3-canonical-closure.md).

| Operation | Authority and bound |
| --- | --- |
| Consent and replacement | Pinned MDK validates the exact stored signed Welcome and the installed local state token. The revision-fenced commit binds typed MLS state, MDK group and invitation admission, the epoch floor, supersession, initial recovery and exact output. The epoch floor can move backward only when the native join staged the matching replacement and the installed state agrees. Explicit consent rejects an unsettled group or unresolved group publication. |
| Supersession | The ledger projects native effective dispositions over the discarded source revision and arrival ceiling. Background work materializes up to four applicable rows and visits at most 64 proof nodes per step. The first legitimately admitted record can use the existing single-record envelope. Changes preserve ordinal, identity and forensic evidence. |
| Refused repair | The live root stores a Welcome-bound source boundary, an exclusive reverse arrival cursor and the remaining native re-open allowance. Reopening advances at most four applicable rows. Release can hand off one exact signed object per commit to the existing bounded custody owner. A failed transfer preserves the message and repair position. The scheduler uses the existing D1 lease. |
| Joined route | The current route annotation comes from native route indexing. The scoped relay plan binds the current Welcome identity when it follows the joined route, including an overlap with the configured route. An accepted replacement invalidates the corresponding configured-route cursor. The outbound project binding is preserved. Historical address overlap and mixed blocked inbox fairness require qualification. |
| Canonical convergence | The same live pass can own a pinned input-only convergence wake. A native parked pass gives way to admission of useful input. A native collecting cutoff yields the selected group for the lease. A transport-redelivery yield and large matching sets still need a separate bounded progress qualification. |
| Outbound establishment | The selected build can reserve a new group scope before calling the canonical ordinary create. Publication, binding and the provisional group commit together. The dependency patch retains native KeyPackage checks and ordinary Welcome deadlines. Unbound accounts with existing conversations require scoped reuse. The ordinary unpatched Worker remains the MWG5 implementation. |

## Reproduction

```sh
export WATCHDOG_PHASE3_MDK_SOURCE=/path/to/pinned/mdk
export WATCHDOG_PHASE3_SCHEDULER_CASES='65:0'
export WATCHDOG_PHASE3_ORDINARY_MWIL=1
sh probes/marmot-phase3/run.sh workerd-selected

WATCHDOG_PHASE3_UPSTREAM_TEST=phase3_explicit_consent_supersedes_newer_copy_without_fencing_new_ingress \
  sh probes/marmot-phase3/run.sh native-upstream-patched
```

The native consent reference moved from epoch 5 to 3, invalidated three
obsolete commits, and then reached epoch 4. In the optimized `be9eec3` local
run the exact consent test rejected a stale token, rolled back an injected
pre-head failure, committed epoch 3, restarted, advanced a genuine signed peer
commit to epoch 4 through ordinary D1 scheduling, and processed the peer's
next signed message. The independent reproduction took 20.11 seconds.
The [machine-readable results](canonical-lifecycle.jsonl) distinguish source
revisions and test outcomes. Application I/O and local allocated SQLite bytes
cover the reported synthetic requests. They do not measure hosted CPU, peak
memory, device delivery or billing.

## Independent review

The reviewer independently reproduced the named optimized consent and route
case at `be9eec3`. The review of `5af1f94` withheld Phase 3A approval. It
identified parked native convergence that held back its own wake, missing
selector proof handoff on consent and repair, and fresh admissions that could
overtake refused repair. The next revision separated native parked progress,
relayed authenticated selector proof within the existing lease and fenced fresh
admissions while repair holds ownership. Proof survival across leases, native
transport redelivery, overlapping installations and large canonical lifecycle
remain open. The separate publication test uses a legitimate pending self-update
to exercise the group fence without altering ordinary roster admission.

At `d7103eb` the independent Phase 3A decision remained **NOT APPROVED**.
The reviewer independently reproduced initial inbox and subsequent D1 ingress
at `bb40033` and reproduced a first outbound create blocked by the live-group
existence check. `5e057b0` restricted a creation-specific authorization to the
already authenticated provisional scope. Its optimized outbound regression
reused the exact committed Welcome after restart and qualified native peer
join, three synthetic scheduled alerts, and local push-event settlement.

The 66-input run at `5e057b0` installed the second Welcome and retired the
repair pass, but left reopened input parked. `fe7179f` stages the replay wake
in the same commit that reopens qualifying input. Its optimized run processed
all 66 verified signed envelopes without relay availability. Only the legacy
`Failed` dispositions were modeled in the fixture. The input envelopes and
membership transitions were genuine. The test measured 749,568 bytes of local
SQLite allocation, including the archived source. The run did not exercise an
interruption while the repair cursor was still open.

At `3f58b2f23da4474c44315cc772b9b16c8c1c1af1`, the independently reproduced
repair case lost the first committed repair reply. The authenticated progress
showed 60 reopens remaining after four. Workerd then restarted without relay
copies and processed all 66 signed inputs. SQLite allocation was 745,472 B in
the local run and 749,568 B in the reproduction. The reviewer also reproduced
the ordinary first outbound Welcome retry, native peer join and all three
scheduled chat and push settlement cases. Both focused scopes were approved.
Overall Phase 3A remained **NOT APPROVED**. The build hashes and exact local
observations are in the JSONL evidence. The test did not establish old-route
custody after rotation, preserve original ordinals through canonical
redelivery, or show overlapping successful replacements.

## Autonomous lifecycle continuation

The [closure register](../../../docs/marmot-phase3-canonical-closure.md) lists
the remaining approval blockers. Consolidated Phase 3A is **NOT APPROVED**.

- At `64d5ad21d38c8c7160dc95fa2d5a4da79fd27b50`, a second genuine Welcome came
  in while an earlier installation had 60 refused-input reopenings remaining.
  The scheduler recovered 66 inputs from durable ownership, reopened the
  second Welcome after a cold restart, and exposed its native consent offer.
  Consent installed epoch 9 and ordinary relay synchronization received
  signed traffic on the rotated route. Independent reproduction took 21.56 s.
  This fixture exercised modeled legacy dispositions on genuine signed
  envelopes. The native removed-copy ring at capacity remains unqualified.
- At `7294fe48b33de414357c0c1ae38821fdec090690`, the terminal fixture processed
  256 signed chats. The logical forget read 43 records, wrote five, and opened
  zero selected or unrelated message bodies. The scheduler lost a reply after
  a committed cleanup step and then continued after restart. The two measured
  cycles after that interruption took 1,627 ms, including foreground relay
  synchronization. Local allocated SQLite bytes went from 786,432 to 217,088.
  A separate set of three synthetic deferred rows held 774 exact payload bytes.
  The test verified rollback after a pre-head fault and exact retirement. The
  counted summary lookup opened no deferred metadata body.
- At the same revision, a deliberately sparse selector advanced from
  294,913 at 229 nodes to 397,313 at 92 nodes after a lost response, cold
  restart, unrelated committed ingress and a later selected-group append.
  The proof workload used synthetic selector rows. The resumed canonical
  replay settled one real signed peer output exactly once.
- Independent reproduction at `7294fe4` passed the 256-input terminal and
  selector tests in 19.27 s and 11.24 s. The terminal run measured 2,298 ms
  across two cycles after interruption, with 761,856 to 212,992 allocated
  bytes and continued independent peer delivery. The reviewer approved local
  forget, deferred projection and sparse recovery for the qualified source
  changes. An actual in-flight relay page racing with forget remains
  source-reviewed only. Consolidated review withheld Phase 3A approval.
- The 1,024-primary-input workload plus four independent-group inputs completed
  in eight accelerated scheduler cycles in 17,507 ms at `7294fe4`. It verified
  1,029 exact settled outputs and 1,028 chat outputs. The independent alert was
  observed at 1,628 ms and had a 915 ms relay latency in the local fixture.
  Maximum measured cycle work was 48 actions, 6,415 record reads,
  3,078 writes and 1,601 ms. Those counters omit lost replies.
- Scoped reuse independently passed at `6cad955` in 30.19 s. A cold restart
  preserved the exact signed Welcome. Rebinding preserved the original group
  and produced no additional Welcome publication. Ordinary scheduled chat and
  local push-event settlement continued.

The normal monitoring Worker uses the repository lock. The inactive Marmot
Worker and test host apply the selected MDK patches in [the runner](../run.sh).
Release-build integration and hosted resource qualification remain open.

```sh
export WATCHDOG_PHASE3_MDK_SOURCE=/path/to/pinned/mdk
export WATCHDOG_PHASE3_SCHEDULER_CASES='1024:0'
export MARMOT_INTEROP_TERMINAL_ROWS=256
export MARMOT_INTEROP_REJOIN_AFTER_FORGET=1
export WATCHDOG_PHASE3_WORKERD_TEST='scheduled_replay::terminal_forget_commits_without_history_and_recovers_cleanup_after_restart scheduled_replay::recovery_proof_survives_lost_response_and_unrelated_commit'
sh probes/marmot-phase3/run.sh workerd-selected
```

## Ordinal-preserving full images and stale relay pages

At `3f61d4d4514cf568efbc5991ca25febb7afc65e9`, the optimized integrated
regression restored two full images across a cold reopen, kept the original
ordinals, and rejected an interrupted restore before it could advance
authority. The fixture added 65 genuine messages to the selected conversation
before capturing either image. Restoring the earlier image removed the later
row. Restoring the later image reinserted that same row at its original
ordinal. Native ingress and exact prepared retry still worked. Independent
reproduction passed in 28.34 s and approved the same-epoch, single-record
path. The image body, proof and aggregate mutation limits still apply.

| Independent local operation | Record reads | Record writes | Sealed bytes read | Sealed bytes written |
| --- | ---: | ---: | ---: | ---: |
| First capture | 173 | 6 | 238,467 | 76,822 |
| Second capture | 174 | 6 | 239,775 | 77,661 |
| Earlier restore | 180 | 10 | 314,842 | 20,523 |
| Later restore | 178 | 11 | 313,336 | 21,564 |

All four operations opened zero unrelated message payloads. These are isolated
operation measurements from one run. The same optimized interop regression
covers native receipt, state-only and checkpoint restoration and receipt-only
settlement.

At `e06506042e1e1a8d3d5a230da0846d316b85a1ad`, a test relay held a signed
group page before EOSE. Canonical forget committed before the page returned.
The fetched page reported stale with zero ingestion. A fresh direct attempt
also left authority unchanged. Independent reproduction with 256 signed
history rows passed in 18.93 s, with 1,769 ms of remaining cleanup across
two scheduler cycles.

The matched cold-chat comparison at the same revision used 65 selected and
65 unrelated signed messages. The Workerd run used isolated copies of the
same source. The granular allocation includes its retained MWG5 source.

| Format | Reads | Writes | Sealed bytes read | Sealed bytes written | Allocated SQLite bytes | Local elapsed ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| MWG5 | 12 | 7 | 159,402 | 128,671 | 229,376 | 152 |
| Inactive granular | 41 | 20 | 93,260 | 36,093 | 610,304 | 126 |

## Installation-bound custody and replay progress

At `69051f2`, a signed input accepted under the older route survived rotation
and moved into a matching native raw row. The subsequent scheduler run
repeated 48 recovery actions per lease and left new-route traffic in custody.
It had been recreating the replay from ordinal zero after unchanged native
convergence. `09d0796` preserves the examined boundary and parks an unchanged
exhausted window. The same fixture then recovered ordinary new-route traffic.
The old input was still canonically deferred at the handoff. Its exact bytes
were available from the ledger while its relay copy was absent.

At `09d0796049211d31ce55e1e21db0c089c2dbde70`, the reviewer independently
reproduced that recovery in 24.14 s, including the original arrival ordinal at
the durable release handoff. The reviewer also reran changed-prefix recovery
in 10.32 s. The selector resumed its prior 229-node step in 92 nodes after an
append and restart. A subsequent change inside the examined prefix required a
fresh 234-node step. Replay completed with one signed output. The same
revision independently passed the full-image test in 23.97 s, including
refusal of a full capture using the native apply snapshot prefix.

The exact pending self-update was recoverable under the original operation.
After its relay receipt settled and advanced the copy to epoch 6, the earlier
consent token failed. Fresh consent installed the offered epoch 3. This case
does not exercise the equivalent ordinary-chat fence.

The intended release-build integration can use the runner's pinned patch
order and lock verification as a build input to the existing release Worker
build. The format gate remains disabled. The present evidence uses the
optimized isolated build. Its monitoring Worker uses
the ordinary repository lock and the current scheduler source.


At `bce08c18517c488b7d503c7439118bd14099c711`, the 256-message terminal
regression also retained a newer genuine Welcome for the same group ID while
the old locators were still draining. The Welcome survived restart without a
relay copy. The scheduler installed epoch 3 after cleanup and ordinary
synchronization accepted fresh signed traffic for that group. The optimized
test completed in 18.00 s. The named CI regression enables this case.

## Independent checkpoint review

The reviewer inspected `eb034391882ab5b8328aaf62a8386e7c5d7d7b7a`
and independently ran these optimized tests with fresh local D1 and Durable
Object state. The artifacts were checked against their manifests. The distinct
terminal reviewer also reran both the same-group reinstall and the retained
image, chat and receipt regression that previously stopped at the publication
fence.

| Named regression | Local test time | Independent finding |
| --- | ---: | --- |
| `removed_copy_releases_previously_accepted_inputs_to_autonomous_custody` | 34.99 s | The 66 signed inputs reached autonomous recovery. The original ordinal survived the release handoff. An exact accepted old-route duplicate had a canonical owner and left the revision unchanged. The deferred old input was still raw at transfer. |
| `recovery_proof_survives_lost_response_and_unrelated_commit` | 12.61 s | One exact signed output settled. An unrelated commit and selected append preserved the authenticated prefix. Editing an examined row forced a fresh proof. |
| `terminal_forget_commits_without_history_and_recovers_cleanup_after_restart` | 24.36 s and 18.04 s | A 256-message ledger detached atomically. Cleanup resumed after losing its response. A retained same-ID Welcome installed epoch 3 and ordinary peer ingress continued. |
| `scoped_retained_images_and_prepared_chat_share_authority_commit` | 29.25 s | The previous fixture now settles its publication obligation before forgetting. Full-image ordinal restore, scoped retained state and exact publication checks passed. |

The independent Marmot WASM SHA-256 was
`d392ca1a1b4cd01a9de64864d8fb2e718fb04e1a69cf743f478918640bbfd47c`.
The monitoring WASM was
`fa93b17004ec763d6a19d014bb5f3154e2999a18636bfa971677f4cf30124e45`.

**Phase 3A was not approved.** The reviewer approved the
reproduced custody, proof and single reinstall behavior. Remaining blockers
include the native removed-copy ring, large matching and collateral lifecycle
transactions, staged multi-record images, blocked-inbox fairness and native
redelivery, broader terminal parity and active deferred accounting across
replacement, rewind and restore. The same-epoch replay wake was reviewed at
the settlement seam. Other same-epoch eligibility paths still need direct
qualification.

## Native redelivery after reinstall

An extension of the terminal regression minted a genuine Welcome before a
second forget. The fixture reproduced a parked convergence pass repeatedly
reopened by ordinary relay synchronization. The second forget correctly
refused to discard unsettled recovery. The signed input and relay remained
available throughout the case.

At `b1d3584a9100fb0c3d0d266fc013964ab933d3d5`, bypassing engine startup for
all exact processed transport IDs let the twice-forget fixture complete.
Independent optimized reproduction passed in 23.07 s. That revision failed
the existing installation custody regression locally and independently.
The genuine peer commit stayed at epoch 3 instead of advancing the installed
copy to epoch 4. The transport marker can prove exact wrapper ownership while
the carried MLS content still needs convergence. The reviewer withheld
checkpoint approval at that revision.

`53512904bdad04b673600085b08a34f19d4829b4` limits the shortcut to ordinary
verified synchronization of a group whose authenticated pass already parked.
It requires the exact processed transport owner to match the selected group.
With no parked pass, or when recovering an accepted custody entry, the
native ingress path still owns startup and convergence. There is no new
persistent marker or lease. The optimized local tests passed the existing
3 → 4 peer transition and serialized installation recovery in 40.26 s,
twice-forget in 23.98 s and repeated output failures in 14.53 s.

The 256-input terminal fixture detached with 43 record reads, five writes and
zero selected or unrelated message payload reads. Two local scheduler cycles
completed the first cleanup in 1,772 ms. Allocated SQLite bytes changed from
757,760 to 229,376 at that checkpoint. The scheduler then installed epoch 3
and received a new signed message. The second forget rejected a Welcome
dated between the two forgets. A newer Welcome with the same KeyPackage
installed epoch 7, proving the refusal did not consume the package.

Independent optimized reruns at the same revision passed in 24.35 s for
twice-forget and 27.27 s for custody, including the 3 → 4 peer transition
that failed with the earlier shortcut. The terminal reproduction measured
1,768 ms over two cleanup cycles and 765,952 to 221,184 allocated SQLite
bytes. The reviewer approved these two focused inactive paths. The selected
Marmot WASM SHA-256 was
`938b15ccba18862d6dd998b5b3536167ec1b4969e100d4ed62a2c9e959e0247a`.

The 1,024-primary plus four independent signed inputs also passed on this
revision. Eight accelerated scheduler cycles completed in 11,588 ms with
1,029 exact settled outputs in order. The first independent alert was
observed at 1,125 ms and its relay latency was 613 ms. Maximum reported
cycle work was 48 actions, 24 batches, 6,418 record reads, 3,069 writes and
996 ms. The counters exclude work on lost replies. SQLite allocated
4,968,448 bytes, including the archived source. The repeated-output-failure
case settled 70 exact outputs across four accelerated cycles in 6,569 ms.
These are local observations using accelerated lease eligibility. The
[previous normal-cadence run](exact-ingress.md) remains the cadence evidence.

The consolidated independent decision for
`53512904bdad04b673600085b08a34f19d4829b4` is **Phase 3A not approved**.
The reviewer approved the narrowed redelivery scope and independently reran
custody in 25.61 s and selector recovery in 10.22 s. The selector moved from
229 nodes to 92 after reply loss and appends. A changed examined row
required a new 234-node step. One exact signed output settled. The earlier
3 → 4 failure and later successful result are both reproduced. The later
revision changed both the guard and fixture timing, so the timing results
do not isolate the cause of the earlier failure. The [closure register](../../../docs/marmot-phase3-canonical-closure.md)
lists the outstanding architecture requirements.

## Native removed-copy ring limit

An isolated probe applied [this fixture patch](removed-copy-ring-66.patch)
to `892244ad3809bbd02b3fa5ba0089c9463b1fc873`. A genuine native removal
left the selected group locally removed. A native peer then prepared signed
messages for that group. The scoped rehearsal ingress exercised MDK's normal
removed-copy retention without installing the next Welcome, changing message
dispositions or publishing these test messages to a relay. This reproduces the
canonical storage call through the existing scoped rehearsal entry point.

The provider retained the first 65 signed inputs. On input 66 it returned an
incomplete selector proof with 64 matches, eight selector nodes and 68
message-body reads. Retrying the identical request with the returned proof
produced HTTP 400 and `complete MDK selector exceeds its operation envelope`.
The authoritative revision was unchanged and the input had no new raw owner.
The optimized test reproduced this safe refusal in 20.78 s. Native MDK's
intended ring limit is 256. Traversal continuation cannot close a matching
result envelope that is already full.

The reproducible run uses the selected runner in an isolated worktree. The
fixture must be committed in that worktree because the runner archives HEAD.

```sh
git apply /path/to/removed-copy-ring-66.patch
git add crates/watchdog-marmot-worker/interop/tests/fixtures/scheduled_replay.rs
git commit -m 'Reproduce the native removed-copy ring limit'
export WATCHDOG_PHASE3_MDK_SOURCE=/path/to/pinned/mdk
export WATCHDOG_PHASE3_SCHEDULER_CASES='65:0'
export WATCHDOG_PHASE3_WORKERD_TEST='scheduled_replay::removed_copy_releases_previously_accepted_inputs_to_autonomous_custody'
MARMOT_INTEROP_REPRO_REMOVED_RING=1 sh probes/marmot-phase3/run.sh workerd-selected
```

The AMD64 image check at `892244ad3809bbd02b3fa5ba0089c9463b1fc873` failed
on Public ECR HTTP 429 responses for the pinned Rust and Debian manifests.
The job ran its configured retries. The image pins and CI checks are unchanged.
[AMD64 image job](https://github.com/nostrmash/watchdog/actions/runs/52405229296/job/162103671698)

## Removed-copy ring and active deferred quota

The selected MDK adapter delegates the native ring's capacity and oldest-row
selection to the existing authenticated message ledger. The ring still uses
MDK's raw `Retryable` predicate and 256-slot limit. A full ring turns the
eviction into an exact, atomic custody handoff with its original ordinal.
The installed-copy wake makes that custody runnable after a genuine Welcome.
The ordinary relay path can transfer a verified page to exact custody when
selector proof work cannot commit the page.

The independent review of `b39f1d82ad385ae69b83319886368d17ef3783f7` used freshly created local D1 and
Durable Object state, an independently built host test runner and verified
optimized artifact hashes. Its signed ring test passed in 78.04 seconds. A
local run took 43.58 seconds. The workerd test admitted 259 inputs, observed
three evictions at capacity, preserved original ordinals, survived rollback
and response loss, and needed two post-Welcome scheduler cycles. The busiest
insertion opened six message bodies. The independently checked Marmot Wasm
SHA-256 was `d4dbd58eb1ada3b8965db5ec7141102e7addabb6f2ad488631ebc5c9e46e6082`.

The same reviewer ran six pinned MDK ring tests, including no eviction of
non-raw content, the newest-wins bound, rejoining with an entire ring and
failure atomicity during insertion and eviction. The reviewer approved the
indexed ring at the reviewed revision. The verdict explicitly withheld
consolidated Phase 3A approval. A second removal during exhausted repair and
mixed custody were outside the focused approval.

The active deferred quota case at `6a2b831` retained 12 genuine signed inputs
from a later epoch. It measured 12,776 encoded bytes, preserved the exact
total during rollback, restart and duplicate submission, then returned to
zero after the missing signed commit arrived. The optimized local case took
9.58 seconds. Its isolated aggregate read opened no deferred metadata body.
This only measures the aggregate read. Row mutations and canonical sweeps
still need per-ID data. An earlier 65-input run at `a6e0212` retained all
69,380 encoded bytes and repeatedly blocked when asked to recover them. That
larger recovery is a separate qualification from quota initialization.

The eight-row convergence allowance at
`5740055630d0dd2d0c6db043a5c3c77d1dc08aa3` reused native deferred execution
and allowed the 65-input backlog to retire. The independent optimized run
took 12.21 seconds and reached zero after accounting for all 69,380 encoded
bytes. A deferred metadata body read during a write reached 27,525 sealed
bytes. The startup aggregate read opened no deferred metadata body.

The 256-message terminal run at `5740055` also queued a genuine replacement
for the detached group and a second genuine Welcome from another inviter.
Both used the same published last-resort KeyPackage and neither was available
from the relay. The reusable bundle survives ordinary native delivery. Both installed in
custody order after interrupted cleanup and restart, and ordinary scheduler
synchronization received signed traffic from the second inviter. This case
does not cover private sibling KeyPackage consumption.

The independent terminal case at that same revision took 24.90 seconds.
The visible forget used 43 reads, five writes and zero message-body reads
with 108,488 sealed bytes read and 7,943 written. Cleanup took two scheduler
cycles and 1,756 milliseconds in the fixture. The local SQLite file changed
from 786,432 to 225,280 allocated bytes, including archived source data.

The independent old-format upgrade test at
`a0a3eaa901f07e0ace66262d4f84e6efaf74ea5d` reopened the exact same SQLite
database created by `8eeba1d8`. The old Worker admitted 65 and refused the
66th signed input without moving authority. The new selector reached
ordinal 83 in eight nodes and then admitted that exact input with the
oldest already recorded ordinal intact. The independent run took 27.80
seconds. This case ends before eviction and rejoin.

The stricter output sequence check found that `32f4ede` settled 256 outputs
for 259 inputs even though all transport identities were marked processed.
Recovered custody used immediate output acknowledgement and did not publish
the returned application projection to the scheduler. The correction at
`30a00dd` leaves MDK-queued outputs for the existing scheduler consumer,
commits them with custody transfer and retains the native convergence wake.
Old released ordinals run before younger native replay on an installed copy.
A transient refusal keeps that priority and allows independent groups to run.

At `30a00dd`, the optimized local run settled all 259 application outputs
in their original order with no relay copy. Its busiest directly observed
ring insertion opened six message bodies, read 160,570 sealed bytes and wrote
24,651. The sample took 52.51 seconds, including fixture setup. Recovery
took two scheduler cycles. The fixture's 10,863 ms recovery interval includes
the final checks of individual rows and follow-up ingress. Allocated SQLite
bytes at the post-rejoin checkpoint were 1,691,648, including the archive.

The independent review approved this corrected runtime at
`30a00dd1eb7a51eb1b7e4294825c7f26ace5eae5`. It verified both optimized
Worker manifests and reproduced the complete 259-output ordering in 54.63
seconds. It also reran the adjacent 66-input repair and successive-Welcome
fixture in 34.93 seconds and verified ordinary new-route ingress. That
fixture's separate old-route input had exact native raw ownership at the
handoff and was still unprocessed. The independent consolidated verdict
remains **Phase 3A not approved** due to the remaining large atomic
proposal and staged-Welcome paths, terminal reducers, multi-record image
lifecycle and unresolved recovery pressure across successive removal.

The final custody regression at `1471c0e` replayed 1,024 primary signed
inputs with relay loss, delivering 1,030 application outputs and one
membership output in exact order. The total includes four independent
conversation chats and two relay-captured custody chats. It took eight
scheduler cycles and 15,645 milliseconds with accelerated local lease
eligibility. The isolated SQLite allocation was 4,984,832 bytes. The
independent 65-input and repeated-failure cases passed at the same head.
They settled 72 and 86 total outputs, respectively. The repeated test
preserved all 16 accepted custody inputs and refused six without acquiring
ownership.

The extended image fixture at `ce89372c8457071efbab1ad2ccfcef69f3492225`
captured a qualified single-body image, accepted 129 later genuine signed
messages, then reproduced the restore's transaction mutation refusal.
The authoritative revision, original retained image, later arrival
ordinal and exact prepared publication remained intact. The optional
`MARMOT_INTEROP_REPRO_LARGE_IMAGE=1` case in
`scoped_retained_images_and_prepared_chat_share_authority_commit`
reproduces this distinct limit. Bounded restoration must stage both the
desired group ledger and exact identity ownership before the authoritative
MLS state switches. Splitting only the capture body's SQL representation
does not address the restore mutation limit.

## Staged-Welcome candidate selection

The `1471c0e` runtime refused an ordinary native self-update confirmation
after 65 genuine, settled outbound chats at the same epoch. The isolated
`2f36774` fixture used the exact optimized runtime artifacts and reproduced
`complete MDK selector exceeds its operation envelope` at receipt commit.
The relevant native lookup at the source epoch included every `Sent` row.

The narrowed query keeps staged sibling Welcomes, staged invites, legacy
raw Welcomes and undecodable rows in the original order. The pinned
promotion, foreign-origin retirement and rollback logic still consumes
those candidates. Merely adding the leaf predicate allowed confirmation
but opened 69 message bodies, including 65 raw own-echo markers. One
conservative exclusion in the existing authenticated summary avoids those
payload reads for new nodes. Older summaries remain readable and require
the wider proof. The physical selector node limit remains 16 KiB.

At `f6561a0`, the optimized positive case crossed the old boundary,
preserved authority on an injected rollback, advanced the Watchdog and
native peer to epoch 2, and opened two selected message bodies. It read
163,737 sealed bytes and took 19.48 seconds, including fixture setup. This
qualifies confirmation behind ordinary history. Oversized sets of genuinely
matching proposal and staged-Welcome records still need an atomic,
source-consistent transition.

The independent review reproduced `f6561a0005970a99e239f7d53ad66e018b546a68`
on isolated Workerd and D1 in 16.53 seconds. It observed the same two
selected body reads and 164,383 sealed bytes read. The reviewer approved
candidate filtering, legacy-summary compatibility and original canonical
ordering within this scope. The 16 KiB encoding-bound correction at
`40d6cab` keeps the same physical limit.

Run the named case in the selected Workerd suite with
`WATCHDOG_PHASE3_WORKERD_TEST=scheduled_replay::confirmation_skips_sent_chats_when_selecting_staged_welcomes`
and `WATCHDOG_PHASE3_SCHEDULER_CASES=65:0`. To reproduce the refusal, apply
only that fixture to `1471c0e` and set `MARMOT_INTEROP_REPRO_STAGED_SEARCH=1`.

```sh
export WATCHDOG_PHASE3_MDK_SOURCE=/path/to/pinned/mdk
export WATCHDOG_PHASE3_SCHEDULER_CASES='65:0'
WATCHDOG_PHASE3_WORKERD_TEST='scheduled_replay::native_removed_ring_evicts_oldest_and_resumes_released_inputs_after_rejoin' \
  sh probes/marmot-phase3/run.sh workerd-selected
# To exercise the old summary on the same isolated database, supply an
# optimized selected build of exact 8eeba1d8 as MARMOT_INTEROP_PRE_SUMMARY_BUILD.
WATCHDOG_PHASE3_WORKERD_TEST='scheduled_replay::active_deferred_quota_tracks_signed_input_across_rollback_and_restart' \
  sh probes/marmot-phase3/run.sh workerd-selected
WATCHDOG_PHASE3_UPSTREAM_TEST=terminal_group_releases_its_account_byte_budget_across_restart \
  sh probes/marmot-phase3/run.sh native-upstream
```

## Stored branch peel and retained-image byte limits

The second serialized installation fixture uses 66 genuine signed inputs with
modeled prior refusal dispositions. Extending it at
`74ee312250b07a7c1693cb473af4b24cb9ac5733` produced a genuine peer commit on
the rotated route. Native advanced from epoch 9 to 10. Watchdog fetched the
matching relay event and recorded its exact transport owner, then remained at
epoch 9 across eight eligible scheduler cycles and a restart. Independent
reproduction verified the actual routed relay filter and exact transport
ownership. The native peel planner requested all `Processed` records from epoch
5 before checking for competing commit edges. Its proof matched 64 rows in
eight nodes, then the scheduler repeatedly hit the complete-result envelope.

At `424b28988f0f9d03a2f37e612c72dc3a819f781c`, both native peel entry points
start with the existing typed commit filter and the original graph seed's
retained floors and commit rules. Unclassifiable records still reach the
native classifier. A contested result reloads and rechecks the full seed.
Canonical adjudication and exact admitted-ID loads use their existing paths.
The optimized Workerd and D1 regression advanced to epoch 10 and canonically
processed a later signed chat after cold restart. The old row stayed
`PeelDeferred` at its original ordinal 154 with its exact signed envelope.
This resolves new-route progression in this case. It establishes no final
verdict for the older input or for genuinely oversized contested graphs.

Independent reproduction approved the focused `424b289` change. The
manifest-verified optimized Workerd and D1 test passed in 29.13 seconds. The
reviewer compared the retained-floor, unclassified-row, exact admitted-ID
and contested graph paths. Overall Phase 3A remains **NOT APPROVED**.

```sh
export WATCHDOG_PHASE3_MDK_SOURCE=/path/to/pinned/mdk
export WATCHDOG_PHASE3_SCHEDULER_CASES='65:0'
WATCHDOG_PHASE3_WORKERD_TEST='scheduled_replay::removed_copy_releases_previously_accepted_inputs_to_autonomous_custody' \
  sh probes/marmot-phase3/run.sh workerd-selected
```

A separate exact `74ee312` runtime fixture added 44 selected signed chats and
976,936 sealed message-record bytes after the two ordinary image captures.
The full-image capture refused with `full image requires bounded staging`.
The authority revision, snapshot directory, existing ordinal and exact
prepared publication were unchanged. This tests the capture materialization
bound independently of the 129-row restore mutation refusal. Run the existing
retained-image fixture with `MARMOT_INTEROP_REPRO_LARGE_IMAGE_CAPTURE=1` to
reproduce capture, or with `MARMOT_INTEROP_REPRO_LARGE_IMAGE=1` for the separate
restore reproduction.

## Genuine large native lifecycle reference

The pinned native MDK engine, SQLite provider and Nostr peeler produced
129 distinct staged Welcomes. Publish failure retired each at the original
epoch. A second genuine invite promoted every origin-bound artifact in one
confirmation, advanced the author and observer, and accounted for 28,272,672
encoded payload bytes. The 129 joined recipients then produced distinct,
authenticated same-epoch SelfRemove proposals. A native auto-commit consumed
all 129 exact stored proposal identities and advanced the epoch once. The
first repository reproduction of the fixture passed in 7.02 seconds.

```sh
cargo test --locked --release --manifest-path crates/watchdog-marmot-worker/Cargo.toml \
  -p marmot-worker-interop --lib \
  large_lifecycle_native::qualification_native_true_large_staged_artifacts \
  -- --exact --ignored --nocapture --test-threads=1

WATCHDOG_PHASE3_UPSTREAM_TEST=removal_retires_deferred_peel_rows_without_refusal \
  sh probes/marmot-phase3/run.sh native-upstream
```

The native removal reference retired the genuine future-epoch row as `Failed`,
released its quota and produced no resource refusal. The selected Watchdog
provider still needs integrated evidence at each canonical transition bound.
The large native reference specifies the required outputs. Watchdog's current
128-mutation cap and complete selector bounds still apply to genuinely large
proposal and Welcome confirmation transactions. There is also no qualified
Watchdog delivery path for the native SelfRemove auto-generated publication.
The tested uncontested graph selection still falls back to the full native
seed on a genuinely contested graph. Source-consistent native preparation
and exact receipt ownership remain required for these cases.

## Partitioned image and native terminal workload

At `32d20eb822c2d41a88a6c1c31ea644d8799a00e3`, the optimized selected
Workerd and normal monitoring Worker reproduced both former image limits as
positive operations. The 44 signed large inputs occupied 1,061,318 sealed
message-record bytes. The two retained images covered the earlier and later
histories with 129 intervening signed inputs. Four switches restored those
images and a small inline image by their original arrival ordinals. The test
checked staging across a lost response and restart, rollback at the final
commit, old-ledger cleanup, a selected-source change during capture, genuine
independent conversation ingress, and native chat after restoration. Workerd
reported 4,071,424 occupied SQLite bytes with the two committed images and
after all four restores. The Workerd size excludes reusable free pages and
includes the archived source. The complete fixture took 31.20 seconds.

The native membership-removal Workerd test accepted 65 genuine future-epoch
commits and charged 78,000 encoded deferred bytes. The delayed native removal
atomically retired all exact rows to `Failed` with unchanged ordinals and zero
quota after a pre-head rollback and restart. Another conversation accepted a
native chat. This fixture completed in 13.48 seconds and applies to the tested
65-row collateral set. It leaves large atomic terminal sets open.

The same optimized Worker settled the exact ordered 1,031-output sequence
after 1,024 primary signed inputs plus four inputs in the independent group.
Recovery took 13.053 seconds in eight accelerated scheduler cycles on local
Workerd. The measured fresh-alert relay latency was 666 ms and reported
Workerd SQLite occupancy was 4,968,448 bytes. These measurements do not include
hosted resource use. Large canonical proposal, staged-Welcome and contested
graph processing continue to block Phase 3A.

```sh
export WATCHDOG_PHASE3_MDK_SOURCE=/path/to/pinned/mdk
export WATCHDOG_PHASE3_SCHEDULER_CASES='65:0 1024:0'
export WATCHDOG_PHASE3_WORKERD_TEST='scheduled_replay::full_images_capture_and_restore_distinct_large_histories scheduled_replay::incoming_native_removal_retires_deferred_rows_atomically'
MARMOT_INTEROP_DEFERRED_ROWS=65 MARMOT_INTEROP_SQLITE_PROFILE=1 \
  sh probes/marmot-phase3/run.sh workerd-selected
```

### Independent reproduction and storage accounting

The independent reviewer archived exact
`d575930066557f40cdac792d52878f77e310e543` and verified the selected
Wasm (`52cb08d218271a08e97b41c99c609c118d3bcbd27f5ce0786cfab8c52b6f742f`)
and ordinary monitoring manifests. On fresh local Workerd and D1, the image
case passed in 30.57 seconds, the 65-input native removal in 12.99 seconds,
and the standard autonomous replay fixture in 12.49 seconds.

| Isolated image fixture point | SQLite page allocation | Reusable free pages | Sealed `mdk-message` records |
| --- | ---: | ---: | ---: |
| Before second capture | 2,777,088 B | 4,096 B | 221 rows / 2,252,954 B |
| Two committed split images | 4,079,616 B | 0 B | 395 rows / 3,430,761 B |
| First restore prepared | 5,206,016 B | 0 B | 440 rows / 4,498,273 B |
| Final restore and old-ledger cleanup complete | 5,210,112 B | 1,130,496 B | 395 rows / 3,430,761 B |

The second immutable copy added 174 sealed message rows. The first restore's
shadow added 45 rows and 1,067,512 sealed message bytes until activation and
cleanup. The archived MWG5 source was unchanged at one record with 29,653
sealed bytes. Independent tracing attributed 142 steps, 7,852 record reads,
4,151 writes, 18,970,231 sealed bytes read and 7,842,493 written to eight D1
cycles. Deliberately lost replies and hand-driven setup and rollback requests
are excluded from the scheduler totals. This is one local sample.

The reviewed code reuses the authenticated arrival tree, exact ID index,
selected typed MLS view, deferral counters, SQLite transaction and D1 lease.
A retained-image root binds immutable messages to a directory entry. During a
restore, the new namespace owns the temporary message tree and exact IDs
until the same account commit selects it. Ledger namespaces distinguish live,
retained and staging copies. Current message IDs in the one active ledger
remain authoritative. The existing terminal drain reclaims the old copy.
No additional upstream patch or D1 table was introduced.

The reviewer approved the focused tested inactive image and terminal
increment. Review found and reproduced an empty retired identity index
reopening as `null`. The fix derives the identity mode from the retired
ledger namespace and requires an index while any rows remain. The reviewer
also checked the current native invitation-admission witness, the dedicated
`watchdog-full-` image namespace, exact conflict reservation and bounded
discard. Consolidated Phase 3A approval and activation were withheld. The
remaining blockers include large genuine canonical proposal and Welcome
transitions including notification delivery, an oversized contested graph,
released old-route disposition and broader restore and terminal cases.

At `42f3054`, the image test also captured a settled image of the configured
outbound conversation. A prepared chat fenced image restoration without an
authority change. Cold reopen returned the exact signed message, a native
peer decrypted it, and receipt-only acknowledgement advanced the publication
with zero protocol hydrations, serializations or writes. The scheduler then
completed restoration and old-ledger cleanup. This adds a test of the existing
publication fence. It leaves restoration of outstanding output and custody
outside the qualified boundary.

The pinned native `deferred_peel_residence_survives_restart_and_backward_clock`
case passed in 0.40 seconds. It distinguishes deferral before the eligibility
boundary from retirement at the native deadline. It also checks that a
backward wall-clock movement preserves the remaining residence window and
that a younger input stays eligible for a later wake.

The independently archived `4eb10b3` test-only extension passed in 35.05
seconds with the unchanged Worker source at `32d20eb`. The test confirmed the
outbound publication fence and physical reclamation of both large immutable
image namespaces after a separate group's canonical forget. The final state
contained one image message root, two retained bodies, one retained directory
and four message rows. The archived source remained present at 29,731 sealed
bytes. Canonical forget freed 3,829,760 occupied bytes. SQLite allocated
5,185,536 bytes, including 4,943,872 reusable free bytes after cleanup. The
review approved these tested inactive operations and kept the consolidated
Phase 3A decision withheld.

### Exact output fences and state-only deferred accounting

The inline full-image path omitted the pending-output check applied by the
partitioned path. The correction at `147eca4491e91e87f636e3c71cf21380a205ccc5`
reuses the settled-ownership check for both representations. Both paths refused
while a genuine native chat output was owned by the group. The refusal kept the
head revision unchanged. A cold restart exposed the same exact output, then the
ordinary D1 scheduler settled its ID and restoration succeeded. The existing
multi-record fixture still compared original arrival order and retained peers.

A state-only restore also kept all 65 genuine `PeelDeferred` rows, their arrival
ordinals and 69,380 encoded quota bytes. The injected commit failure left the
previous revision, a cold reopen kept the same tally, and native replay released
it. This agrees with pinned native `RestoreScope::GroupState`, which does not
replace the message ledger. The case uses a same-epoch state-only image.

With the normal selected-runtime build prerequisites, set
`WATCHDOG_PHASE3_SCHEDULER_CASES=' '` to build the monitoring Worker and run
`probes/marmot-phase3/run.sh workerd-selected` with `WATCHDOG_PHASE3_WORKERD_TEST`
set to the following names. Leave the 65-row setting on the deferred test.

```text
scheduled_replay::active_deferred_quota_tracks_signed_input_across_rollback_and_restart
scheduled_replay::full_images_capture_and_restore_distinct_large_histories
```

The local runs took 26.24 and 64.50 seconds. An independent reviewer reproduced
both on fresh Workerd/D1 state in 22.85 and 52.63 seconds and approved this scope
at `147eca4491e91e87f636e3c71cf21380a205ccc5`. The selected WASM used for that
review has SHA-256 `edab9d7a8344655d3dbf293cb7c81cb990d8ff3143b65fd6b1d325c534096db2`.
The focused proof leaves cross-installation restore, later-epoch rewind, full
restoration with differing deferred state and larger typed-state bounds open.

### Native terminal retirement beyond 128 mutations

The exact selected baseline at `09d30a6` retained all 154,800 deferred bytes
across eight scheduler cycles with 129 genuine signed inputs. The pinned
reducer eagerly changed every applicable `PeelDeferred` message to `Failed`
and exceeded the live mutation envelope. The native storage hook in
`terminal-deferred-retirement.patch` preserves eager behavior for native
providers. MWIL validates the complete deferred tally, clears deferred
lifecycle metadata according to native SQLite behavior, and commits the
inactive group and effective `Failed` dispositions in its existing ledger
cutover. The same D1 recovery action sweeps the physical records in arrival
order, using at most four records or 256 KiB of selected bodies per step.

Against `6919742`, the optimized integrated regression passed in 20.20 seconds.
Injected pre-head failure of direct removal ingress left the old revision
and full deferred tally intact. Ordinary relay synchronization and scheduler
recovery subsequently committed the terminal transition.
The fixture lost the reply to its first physical sweep step and cold-reopened
with the cutover still active. The scheduler finished in four cycles total.
All 129 IDs, original ordinals and exact payload digests were checked before and
after materialization. Quota reached zero. Independent peer traffic continued.
The fixture reported 589,824 bytes of allocated local SQLite storage and
55,001 bytes for its largest deferred-metadata read during a write. Neither
value is a hosted resource estimate.

In `scheduled_replay::second_native_removal_remains_owned_during_incomplete_refused_repair`,
the second genuine removal entered verified custody with 60 of 66 earlier
repair rows pending, survived relay absence and restart, and advanced through
removed epoch 7 and reinstalled epoch 8. The earlier workflow uses modeled
legacy refusal dispositions for genuine signed inputs. Native and independent
peer traffic continued. An independent reproduction of `e468e0c` passed in
44.33 seconds. This covers serial ownership and bounded scheduler progress.
Cases with an already-active competing ledger cutover or the maximum native
per-group deferred metadata envelope remain separate.

`sh probes/marmot-phase3/run.sh workerd-selected` with
`WATCHDOG_PHASE3_ORDINARY_MWIL=1` executes both named regressions in the usual
selected-runtime harness. `MARMOT_INTEROP_DEFERRED_ROWS=129` selects the larger
`scheduled_replay::incoming_native_removal_retires_deferred_rows_atomically` variant.

### Integrated checkpoint and independent scope

The original selected-history failure was corrected at `09d30a6`. All 11 jobs
passed for `4ac79e5620012975289d22a87bc55c7469481001`, tested on merge commit
`647eb2f009706df373e782c9c741482d1ec7af0b`. The exact Marmot job logs
`phase3_canonical_receipt_rollback step=1 revision=155` and the successful named
selected-history regression. [Repository CI](https://github.com/nostrmash/watchdog/actions/runs/52581038213) · [Marmot job](https://github.com/nostrmash/watchdog/actions/runs/52581038213/job/162697716700) · [Gitleaks](https://github.com/nostrmash/watchdog/actions/runs/52581038228)

Independent optimized Workerd/D1 reproduction at
`b67833d872c645e2ed15250606279fe7c13bc9b6` used fresh state and a selected WASM
with SHA-256 `c7b2f67f02fee5a5a1e3ec66558cec2739444f01330d3bc7a4a13d214e4afe5f`.
The 65 matching genuine Welcomes passed in 24.31 seconds. The 129-input native
terminal case passed in 25.50 seconds. The reviewer approved publication of the
inactive synthetic checkpoint and reviewed the authenticated typed reader
fence at `b585a2a8950ca72afc3059856d8da5a61fc7880e`. Consolidated Phase 3A
approval was withheld. The 129-recipient matching Invite, large proposal
consumption and native-generated publication, genuinely oversized contested
scoring, overlapping terminal ownership and the remaining image contracts
are outside that approval.

The exact `b585a2a` selected WASM had SHA-256
`31d4fec2bc6ffbc09300bf3824a96bf43b062c8c7fe76ab7147c833edfa6acdf`.
The local matching-65 test passed in 20.10 seconds. With
`WATCHDOG_PHASE3_SCHEDULER_CASES='1024:0'` and
`MARMOT_INTEROP_REPLAY_RELAY_LOSS=required`, the autonomous replay passed in
41.72 seconds including setup. Its measured recovery took 12,931 ms at
accelerated lease eligibility and eight cycles. It settled the complete ordered
sequence of 1,031 outputs from 1,024 primary signed inputs and independent
traffic. This rerun leaves the previously recorded ordinary-cadence measurement
as the applicable cadence evidence. Local SQLite allocation was 4,993,024
bytes for that run.

### Full-image recovery after canonical deferred ownership settles

`scheduled_replay::full_image_preserves_owned_deferred_inputs_until_protocol_progress`
qualified the existing full-image fences for 65 genuine `PeelDeferred` inputs
and 69,380 encoded bytes. Both older full-image restores refused without a
revision change. State-only restore preserved the exact original payload
checks and ordinals through rollback and restart. Native input recovered
through ordinary D1 scheduling in four cycles and released the quota. The
old partitioned image then refused below the newly committed epoch floor. A
fresh settled partitioned image completed its authoritative restore, held the
quota at zero and accepted subsequent native chat.

The local test at `1def53f662aafeb8291e50dd4fad89d1d569d67a` passed in 17.87
seconds. Independent optimized Workerd/D1 reproduction passed in 31.90 seconds
and observed `fixtureImageAuthoritySwitched`. The test now asserts that marker
directly. The reviewer approved this fixture-level evidence. The test does not
establish delivery of all 65 applications to consumers or general rewind and
cross-installation restoration.

### Competing native commits with 65 application witnesses

`scheduled_replay::contested_native_fork_after_65_processed_application_witnesses`
creates 65 genuine, processed application witnesses and two native commits
from the same source epoch. The provider receives the competing commit through
ordinary relay synchronization, reopens cold and compares all original arrival
ordinals and payload digests. The fixture requires an evaluated competing
commit and successful delivery of the native successor. It also checks
independent conversation ingress.

The first isolated run at `6ea2431` left the rival `Created` while the group
still had a live convergence pass. Reopening its exact saved Workerd/D1 state
returned `converge inputs: snapshot failed: Backend("retained image dependency was not loaded")`.
The selected convergence window previously opened native anchor snapshots
without the own-commit checkpoint. The correction at `7b8d435` opens the
applicable authenticated checkpoints of the selected group from the retained
anchor floor. Native restore checks still verify the selected commit state.
The associated candidate-peel change preserves commit and proposal dependencies
and avoids reading processed applications for candidate discovery. The native
canonical scorer still sees the applicable application witnesses.

The checkpoint-only comparison at `e6768f2` passed one independently created
fork. A separate fresh run returned `resource_refused` with its competing commit
still `Created` and the successor absent. The combined build reopened that
exact copied state. Under native cutoff pacing (400 ms between local recovery
requests) it returned three waiting responses and four advancing responses,
then remained idle. The first waiting response opened 79 records and 170,344
sealed bytes. The first advancing response opened 57 records and 149,788
sealed bytes. These local copied-state samples are separate from fresh
scheduler runs.

The combined fresh regression passed locally in 16.91 seconds with the
competing record `Processed`. Independent optimized Workerd/D1 reproduction
passed in 19.70 seconds with `ConvergenceDeferred` and its native successor
`Processed`. Native `ConvergenceDeferred` means evaluated for the completed
pass and retained for possible later evidence. Independent review approved
both changes at `7b8d435` for this inactive workload. The record leaves
larger commit/proposal graphs, costs across many checkpoint bodies and durable
progress after an actual algorithmic yield open. The ordinary selected test
suite runs the named case directly.

### Consolidated checkpoint decision

The reviewer approved the inactive draft checkpoint at `b0b9817` and withheld
consolidated Phase 3A approval. The reviewed Worker replay code and candidate
selection match the independent `7b8d435` run. The matching receipt fixture
matches `c7c5401`, and the retained-image follow-up checks the actual authority
switch independently observed at `1def53f`. Required CI includes the named
matching receipt, deferred image and genuine competing-fork regressions.
Large proposal confirmation and restart-safe autonomous publication, matching
Welcome cohorts beyond 65, larger contested graphs and restart at an actual
algorithmic yield, overlapping terminal work and the remaining image contracts
continue to block the Phase 3B handoff.

The local integrated selected build at `c456d3c6cbb2d59005b6689a053640bb6d83db46`
used WASM SHA-256 `f5e29328c92456ca1764f83f56c41a73d34bebf2b41c99b8cffa287c65043421`.
The selected history and rollback case passed in 36.96 seconds, the contested
65-witness case in 13.82 seconds, matching promotion in 19.36 seconds,
autonomous matching receipt recovery in 19.70 seconds, and the deferred image
case in 16.99 seconds. The ordinary pinned native suites passed 47 runtime,
19 storage and eight peer tests. The explicitly selected native 129-artifact
and 129-proposal comparator passed in 11.74 seconds. These are isolated local
results with synthetic accounts.

On the same exact optimized build, the 1,024-primary-input scheduler regression
settled the complete ordered sequence of 1,031 outputs across eight cycles.
Recovery took 12,615 ms with accelerated lease eligibility. The isolated relay
observed the foreground alert in 635 ms and SQLite allocated 4,968,448 bytes.
This sample uses the local relay and Workerd fixture. The repository retains
the separate normal-cadence qualification.

### Dense competing commits and effective retained-image mutations

The isolated `201da82` fixture generated 65 different signed native SelfUpdates
from the same source epoch. At the published checkpoint, 20 remained `Created`
and the other 45 had not entered the selected ledger after eight cycles. Reopening
that saved synthetic account exposed `retained image rehearsal envelope exceeded`.
The native reducer had created and deleted trial images within one operation.
The original authenticated directory proves whether a durable image existed.
The correction skips only deletions of names absent from that directory. The
16-edit bound, real deletes, partitioned cleanup and head transaction are unchanged.

The 32-commit variant at `1af7a9b` completed in 19.83 seconds. Nine scheduler
cycles and a restart brought it to idle with one native winner `Processed`
and 31 alternatives `ConvergenceDeferred`. The required selected suite names
`scheduled_replay::dense_competing_commit_graph_reaches_a_canonical_disposition`
and selects 32 with `MARMOT_INTEROP_DENSE_COMMITS=32`.

The separate 65-commit run at `477874b` reached exact ledger ownership for all
65 but retained 13 as `Created` after 81 cycles. The other dispositions were
one `Processed` and 51 `ConvergenceDeferred`. Reopening its exact saved synthetic
state with diagnostic `71c962f` identified `complete MDK selector exceeds its
operation envelope`. The no-op deletion correction addresses the earlier image
mutation refusal. Completing dense frozen graphs still requires a source-bound
way to supply genuine matching rows and preserve native progress across yields.

On the exact `5e8e5e71cb0b1e446eddd51ad45820447f60af3a` selected build, the
1,024-primary-input scheduler regression also passed with normal 60-second
lease timing. Eight cycles settled the complete ordered sequence of 1,031
outputs. Measured recovery took 457,391 ms, and SQLite allocated 4,988,928 bytes.
This was a local Workerd and test-relay sample.

Independent optimized Workerd/D1 reproduction at `1af7a9b` passed the 32-commit
case in 25.44 seconds. The five scheduled cycles ended idle after cold restart,
with one `Processed` and 31 `ConvergenceDeferred` dispositions. The integrated
`fb48555faa6850370f39d580dff95911553ad4e1` build asserts those exact counts and
an idle recovery response. Locally it passed the dense case in 19.19 seconds,
the separate 65-witness competing fork in 16.43 seconds, and the deferred-image
fence and authority switch in 21.61 seconds. Its selected WASM SHA-256 was
`87e5f4a624317a5c434df1e724b9986eb8c8ea32660fd2bc0d65d2b513667a6e`.
The reviewer approved the no-op deletion filter and the 32-commit inactive
scope. The reproduced 65-commit selector refusal remains a Phase 3A blocker.

A read-only diagnostic of the same selected message query at `d85c1de`, on a
fresh local Workerd reopen of the saved synthetic state, identified the
rejected selector. Its states were `Created`, `Retryable`,
`ConvergenceDeferred` and `Processed`, with lower epoch 0, no upper epoch, and
the `WithoutProcessedApplications` content filter. This is the native hydration
read in `cold-hydration.patch`. It feeds convergence gating, application work
detection and native schedule restoration. Bounding candidate peel alone leaves
that dependency intact. Processed commits can still supply fork context.

### Dense relay fixture correction

CI run `52597314009` on draft `22c9040` passed the original selected-history
rollback at step 1 and revision 155. Its new dense fixture reported one
`Processed`, 19 `ConvergenceDeferred` and 12 absent records after 48 cycles.
Recovery reported idle. The relay page limit is 20. A full inclusive window
whose oldest timestamp repeats reports `timestamp_saturated` and retains its
cursor. The failing CI log omitted signed timestamps and the cursor hold.

Isolated diagnostic `9336545` built all 32 genuine native commits before relay
publication, with signing starting just after a clock boundary. All 32 signed
events shared one relay second. The test recorded 47 `timestamp_saturated`
holds and exactly the CI disposition counts after 48 cycles. The other 12
events remained available on the test relay outside the returned page. The
positive canonical fixture must ensure the relay offers every signed input.

Fixture `592e45b` prepares all 32 distinct native commits from the same MLS
epoch before synchronization. It bounds the number actually signed at the
same relay second to eight so the inclusive backfill can complete. The test
keeps the existing cold restart, cycle limit, exact disposition counts and
epoch assertion. On fresh local Workerd/D1 it passed in 19.07 seconds. Four
cycles reached idle with one `Processed` and 31 `ConvergenceDeferred` records.
Independent reproduction at `592e45b` passed in 22.44 seconds. It reached the
same dispositions and idle state in three cycles after cold restart.
The separate `sync_cursor_ignores_invalid_relay_timestamp_after_restart` test
passed locally and independently, preserving the existing hold behavior for a
saturated window. Independent review approved the fixture correction and
withheld consolidated Phase 3A approval.

Reproduce the two tests with `probes/marmot-phase3/run.sh workerd-selected`,
`WATCHDOG_PHASE3_SCHEDULER_CASES=' '`, `MARMOT_INTEROP_DENSE_COMMITS=32`,
`MARMOT_INTEROP_TRACE_SYNC=1`, and
`WATCHDOG_PHASE3_WORKERD_TEST='scheduled_replay::dense_competing_commit_graph_reaches_a_canonical_disposition sync_cursor_ignores_invalid_relay_timestamp_after_restart'`.
Use the pinned MDK source and the optimized ordinary monitoring bundle.

### Supplemental retained-image obligations

The fixture-only `26682cab8e4a2fdd8e640d0dbe3a81ce8b885034` build exercised
`scheduled_replay::replacement_consent_reopens_the_installed_epoch_on_the_scheduler_route`
with `MARMOT_INTEROP_REPLACEMENT_IMAGE_FENCE=1`. At epoch 5 it captured an inline
and a partitioned full image. Explicit replacement installed epoch 3 and native
traffic advanced the new copy to epoch 4 through ordinary synchronization. Both
prior images then returned `not found` without changing the new revision. The
pinned native consent reducer releases the prior copy's snapshots. Independent
fresh Workerd/D1 reproduction approved this scope in 36.77 seconds. Physical
reclamation and other replacement paths are outside this result.

The separate `840e7a8` diagnostic captured a partitioned full image after a
genuine 65-member Invite. Restore staged from that committed image and hit the
fixture's 27,500,000-byte elective admission budget, including settlement reserve.
It abandoned staging before switching authority. The saved primary local SQLite
file allocated 23,572,480 bytes, of which 5,853,184 bytes were reusable freelist
pages. That result establishes a local staging admission limit. Large restore
completion in this case and hosted capacity remain unqualified.

### Closure-sprint integration samples

Run `probes/marmot-phase3/run.sh workerd-selected` with the pinned MDK checkout,
the ordinary monitoring bundle, isolated local relays, and the following named
fixtures in `WATCHDOG_PHASE3_WORKERD_TEST`. The ordinary selected CI suite now
includes these regression cases. All durations in this table are local samples.

| Fixture and conditions | Tested revision | Result |
| --- | --- | --- |
| `scoped_founding_preserves_the_full_admitted_welcome_fanout` with eight accounts and five native devices per account across two relays | `d9d6813` runtime | 40 exact Welcomes, 7,418,410 prepared reply JSON bytes, no initial relay effect, identical ordered retry after restart, and all 40 native devices joined. The sequence took 20.625 seconds and the full test 32.19 seconds. `bda02e2` refused this same cohort with `prepared publication exceeds the supported granular envelope` before publishing. The independent `a26dd76` run reached the same result with 7,418,383 reply JSON bytes in a 19.39-second test. The subsequent authenticated envelope fence was tested separately at `b1e60b4` and in `d9d6813`. |
| `sync_cursor_ignores_invalid_relay_timestamp_after_restart`, including the saturation, relay cap, and shared-byte-budget cases | `d9d6813` | 9.75 seconds. The wider query advanced an eligible window when it recovered an earlier signed witness. A still-saturated or over-budget reply retained its cursor and reported debt. NIP-01 supplies inclusive time filters and permits a relay to return fewer results than the requested limit. The bounded attempt cannot guarantee discovery of every event on a capped relay. |
| `scheduled_replay::dense_competing_commit_graph_reaches_a_canonical_disposition` with `MARMOT_INTEROP_DENSE_COMMITS=65` | `d9d6813` | 65 distinct signed competing commits, one `Processed`, 64 `ConvergenceDeferred`, one epoch advance, and recovery `idle` after cold reopen. Five cycles and 10.769 seconds after the last relay submission. Full fixture 33.58 seconds. An independent `573a956` run reached the same exact disposition counts in 43.24 seconds. The later revisions keep all correlated cold reads in one native snapshot. Neither run proves continuation across a yielded native replay frontier. |
| `scheduled_replay::incoming_native_removal_retires_deferred_rows_atomically` with `MARMOT_INTEROP_DEFERRED_ROWS=129` and `MARMOT_INTEROP_REJOIN_DURING_RETIREMENT=1` | `677ea3d` | 129 exact deferred rows and 154,800 encoded bytes retired. A younger Welcome remained in custody while the terminal cutover was active and completed four scheduler cycles after reopen. Native peer traffic succeeded at epoch 132. Full fixture 22.52 seconds, with 614,400 allocated SQLite bytes at the sample. |
| `scheduled_replay::full_image_preserves_owned_deferred_inputs_until_protocol_progress` with `MARMOT_INTEROP_DEFERRED_ROWS=129` | `677ea3d` | State-only restore preserved the original ordinals and 137,732 encoded bytes through rollback and cold reopen. The full-image fence held while deferred work was owned. Five recovery cycles released the quota, the older floor refused, and settled restore enabled subsequent native chat. The local sample allocated 1,748,992 SQLite bytes. |

The founding sample measures encoded response JSON. It does not estimate sealed
SQLite bytes, per-attempt CPU or relay throughput. The same journal reads the
applicable immutable pages for exact retry. Each body fits the existing 512 KiB
record envelope. There is no separate staged ledger or asynchronous coordinator.
See [NIP-01 relay filtering](https://github.com/nostr-protocol/nips/blob/master/01.md#communication-between-clients-and-relays)
for the relay contract.

At `440235e`, set `MARMOT_INTEROP_PRE_SEGMENT_BUNDLE` to the verified
`bda02e2a8672720308db8ea9cc63595784f3df47` selected bundle and
`MARMOT_INTEROP_SQLITE_PROFILE=1` for the same founding test. The older v5 reader
refused readiness with HTTP 400. The new reader inspected the same committed
revision before resuming the exact retry. The full fixture passed in 19.91
seconds. SQLite allocated 10,600,448 bytes, with 4,096 reusable bytes. Twenty
`prepared_welcome` pages held 7,418,888 sealed bytes. The authenticated
preparation header held 188,282 bytes including the primary message, and the
retained receipt row held 3,836 sealed bytes. These measurements describe the
same local post-settlement file. They do not measure hosted peak resource use.

With `MARMOT_INTEROP_FOUNDING_PARTIAL=1`, exact `e4f1418` used both relay
fixtures to interrupt one account's pending five Welcomes. The relay set held
35 distinct accepted events and returned an ambiguous completion for the
remaining account. After a second cold restart, normal establishment returned
the original ordered 40-event vector, all native devices joined, and the final
phase was `relay_accepted`. The full local fixture passed in 32.63 seconds. An
earlier test incorrectly expected the accepted events on both relays. The
publication policy stops once a relay accepts, so the positive test checks the
union of exact relay event identities.

`MARMOT_INTEROP_REWIND_DEFERRED=1` extends
`scheduled_replay::contested_native_fork_after_65_processed_application_witnesses`.
At `33683df` a genuine signed application from the rival branch entered through
ordinary custody. It reached `PeelDeferred` at ordinal 70 with a charge of
1,080 encoded bytes. The local relays did not have the application. Cold reopen
preserved the charge and raw ordinal. The signed rival Commit replaced the
incumbent at the same tip epoch and the application became `Processed`. The
post-rewind count and encoded bytes were both zero. The test compared all 65
original witness ordinals and payload digests and verified ordinary traffic on
the selected branch. The optimized local fixture passed in 16.58 seconds.

`scheduled_replay::stock_leaf_capabilities_preserve_an_inbound_self_remove_without_authoring`
passed at `7d6e277` in 14.60 seconds. A native group requiring SelfRemove refused
the stock Watchdog KeyPackage with `MissingRequiredCapabilities`. The native
creator could admit the same package with the feature optional. A genuine
member proposal then reached `Created` at ordinal 4 through ordinary selected
relay sync. Native auto-commit on that mixed roster refused with
`UnsupportedProposalType` and prepared no publication. The selected reader
preserved the exact proposal across restart while another group processed a
signed application. This fixture establishes the capability boundary. It does
not exercise a supported administrator's by-reference Remove transition.

`scheduled_replay::peer_admin_commit_consumes_authenticated_remove_proposals_by_reference`
passed at `2b5c454` with one genuine Remove proposal. The fixture used the pinned
OpenMLS proposal and commit APIs and native transport wrapper. The Worker
received a signed native administrator's proposal before cold restart. Native
SQLite and selected Workerd then both marked that exact proposal `Processed`
and advanced by one epoch when the administrator's by-reference Commit arrived.
The Worker preserved the original ordinal and payload and processed a later
native chat. The full local fixture passed in 15.24 seconds. Native mixed
commits may remove an unsupported leaf and consume a SelfRemove in the same
transition. The stock-leaf check above does not exclude that case.

At `f5905fc`, `MARMOT_INTEROP_MIXED_SELF_REMOVE=1` runs the same regression
with one genuine SelfRemove and one ordinary administrator Remove targeting
the stock Watchdog leaf. Both proposals survive cold reopen with exact
identities and original ordinals. The pinned OpenMLS Commit consumes both by
reference. Native SQLite and the selected Worker agree on `Processed` and on
the epoch advance. The Worker enters the removed state, and independent chat
continues. The optimized local case passed in 14.49 seconds and used three
scheduler cycles for confirmation.

At `b7f4460`, set `MARMOT_INTEROP_REFERENCE_REMOVALS=65` for the same
administrator regression. The native author added 65 distinct targets in
ordinary signed roster generations after both observers joined. The selected
Worker retained all 65 genuine current-epoch proposals. After cold reopen, the
native SQLite observer applied the signed peer Commit and marked every proposal
`Processed`, advancing epoch 6 to 7. D1 recovery on the selected Worker
returned repeated HTTP 400 admission failures and stayed at epoch 6. The test
failed its epoch assertion in 59.40 seconds. An earlier attempt presented one
large initial Welcome and failed before admitting the proposal workload. That
earlier setup failure did not establish the proposal limit.

At `70e0b86`, the selected input-driven host stopped restoring local
SelfRemove auto-commit timers during cold hydration. The native default
still restores them. Native proposal evidence, pending publication recovery,
and the receiving reducer are unchanged. The 65-proposal fixture completed
ordinary signed application ingress in the same group after cold reopen.
The actual by-reference Commit still blocked in custody at epoch 6 with the
native SQLite reference at epoch 7 and all 65 proposals `Processed`. The
fixture took 65.48 seconds. The frozen native input seed still needs the real
proposal dependencies and the consuming Commit. That complete read remains
subject to the 64-row selected envelope. The separate positive
`cold_application_ingress_with_65_admitted_native_proposals` regression tests
the cold fix without treating it as confirmation of the blocked Commit.

The exact pinned native `large_lifecycle_native::qualification_native_true_large_staged_artifacts`
suite also passed again locally using the ordinary native interop library. It
qualified 129 matching native Welcome artifacts totaling 28,272,672 encoded
bytes, rollback, and native consumption of 129 genuine SelfRemove proposals.
The debug-profile sample took 100.10 seconds. This is native evidence and does
not replace the selected 65-proposal integration result.

At `7d6e277`, the ordinary selected-group history test again proved the
229-node incomplete selector and transaction rollback at step 1 and revision
155. The local 1,024-primary-input regression used accelerated leases and
settled all 1,031 expected outputs in exact order. It took eight cycles and
12.691 seconds from the recovery measurement boundary, with 4,927,488
allocated SQLite bytes. Ordinary chat, push trigger and receipt handling passed
in separate selected Workerd runs. The normal-cadence evidence cited earlier
continues to apply to its own fixture revision.

### Selected conversation migration

Run `scheduled_incident_reaches_official_recipient_via_combined_worker` with
`MARMOT_INTEROP_RETAINED_MIGRATION=1` in the selected Workerd harness. The fixture
imports the existing account into the inactive representation through a
separate loopback test route. The ordinary `/marmot` route stays private.
Exact `57c08db` passed in 35.87 seconds with D1 and native peer communication.
The host prepared a new target, recovered its exact Welcome after interrupted
relay publication and cold reopen, published the target test chat and push,
and cut over through the existing migration reducer. A later migration reused
the prior conversation without issuing another Welcome. The independent review
approved this scope after inspecting the implementation and recorded result.
The additional `883bd01` run passed in 36.71 seconds and also exercised
cancellation blocked by a pending exact test, idempotent cancellation after
settlement, and refusal of a changed target profile. This is separate from MWG5
storage migration in the intended release build.

### Native replay yield reference and remaining selected limitation

`WATCHDOG_PHASE3_UPSTREAM_TEST=resumable_slices_kill_with_live_state_restored_and_restart_from_durable_inputs`
with `probes/marmot-phase3/run.sh native-upstream` ran the exact pinned SQLCipher
test. At harness `f970fbd` it passed all four internal crash boundaries in 8.59
seconds. The test stops during canonical replay and candidate peel with a
one-probe slice, verifies the persisted live state after reopen, and resumes
from exact durable inputs. The earlier harness configuration executed zero
tests because the integration crate lacked the crash-hook feature. The runner
requires one passed test.

At `7c83033`, the selected provider supplied no MLS write generation. At the pin,
`canonicalize_stored_slice` and `candidate_peel_slice` fall through to complete
evaluation for that provider. The 65-commit Workerd run establishes completion
of its graph and durable input recovery. It does not exercise a native yielded
frontier. Providing a generation alone would reconstruct the in-memory frontier
on each selected request. A restart-safe operating bound requires either a
qualified complete-pass bound over existing admitted work or a native slice
handoff with authenticated source and progress. That checkpoint established neither bound.

### Final 65-proposal and native yield qualification

Use the selected `workerd` harness with the pinned MDK checkout and local
monitoring bundle. The synthetic scheduled cases build the optimized selected
runtime and execute through isolated D1 and SQLite Durable Objects.

```sh
WATCHDOG_PHASE3_MDK_SOURCE=/path/to/pinned/mdk \
WATCHDOG_PHASE3_SCHEDULER_CASES=65:0 \
WATCHDOG_PHASE3_WORKERD_TEST='scheduled_replay::peer_admin_commit_consumes_authenticated_remove_proposals_by_reference scheduled_replay::native_execution_yield_recovers_frozen_pass_after_cold_reopen' \
MARMOT_INTEROP_REFERENCE_REMOVALS=65 \
sh probes/marmot-phase3/run.sh workerd-selected
```

The first frozen-pass seed now uses authenticated pages of the pinned native
projection. The selector proof carries the original source prefix and predicate.
It merges only the effective in-transaction overlay rows. A separate complete
read later in the native application was charging the old versions of proposals
already marked `Processed` in the same transaction. The selected ledger now
excludes those original rows before charging the selector and merges their
effective versions. The existing complete-result and transaction caps stay in
place. The fixture's native SQLite observer applies the same signed Commit and
compares the final epoch and proposal dispositions.

The separate native yield case runs the genuine 65-competing-commit fixture.
It uses the native reference's one-probe quantum to reach the interruption
reliably, drops the recovery response after an actual yield, and cold-reopens
Workerd. It proves new native slices accumulate work after cold reopening and
then returns to the default quantum. The observed live epoch is unchanged
across each yielded slice. The settled graph has one `Processed`, 64
`ConvergenceDeferred`, and recovery `idle`. The winning native peer sends a
signed chat after cold recovery. The pinned SQLCipher reference independently
exercised its four crash boundaries in 11.85 seconds in this sprint.

The measurements below are local isolated Workerd samples. SQLite numbers
measure physical allocation. A preparation's sealed writes include the
existing checkpoint and authority records. The native search adds no durable
scratch record.

At `aeb61433671b4b642bccedd69079b4082188c1b6`:

| Case | Local execution | Application I/O and allocation |
| --- | --- | --- |
| 65-proposal administrator Commit | 60.53 seconds end to end. Five scheduler cycles and 25.368 seconds from the fixture's recovery boundary. One persisted 64-member preparation page, cold reopen, then final-apply rollback and successful retry. Identical redelivery reported canonical custody. | Preparation 93 reads and 3 writes, with 109,450 sealed bytes read and 20,041 written. Successful apply 342 reads and 215 writes, with 1,073,675 sealed bytes read and 614,208 written. SQLite allocated 1,056,768 bytes. |
| 65 competing commits across a native execution yield | 50.84 seconds end to end. 25 accelerated scheduler cycles and 30.531 seconds from the recovery measurement through the successor chat. Observed 14 actual yields and up to 64 accumulated native probes, including warm progress after cold reopening. | Peak measured yielded slice read 133 application records and 226,756 sealed bytes. It wrote at most 4 records and 12,872 bytes. SQLite allocated 430,080 bytes. |
| Selected-group history and charged rewind | The selected receipt proved the incomplete 229-node selector and final rollback at revision 155 in 37.34 seconds. Genuine charged rewind preserved 1,080 encoded bytes at ordinal 70 through cold restart, then processed the rival input and cleared the charge in a 15.86-second fixture. | Existing fixture instrumentation and rollback assertions remained in place. |

The unpatched workspace passed 68 library tests. Its separately selected large
native lifecycle fixture is ignored by the default library command. These
isolated measurements do not establish hosted capacity or reserve limits.

#### Larger admitted administrator Commit

Independent review found that 128 native seed projections could not fit the
12 KiB generic selector token. The projected rows now use the same authenticated
checkpoint as the scheduled custody operation, subject to the selected record
bound. The generic token retains its existing bound. Independent optimized
Workerd on `1ce5642` cold-reopened a 14,842-byte checkpoint containing 128
projections, rolled back final apply, and then matched native epoch 10 and the
126 genuine proposal dispositions. It read 101 records and 156,414 sealed
bytes during the measured preparation, and wrote 3 records and 19,859 bytes.
Final apply read 590 records and 2,176,470 bytes and wrote 398 records and
1,206,597 bytes.

The same native fixture at 129 genuine proposals admitted every input and
accepted signed traffic after a cold reopen, but its final apply at
`ae190d3` refused the physical mutation limit. Native SQLite advanced from
epoch 10 to 11. The selected provider remained at epoch 10. Run this exact scale
with the same fixture:

```sh
WATCHDOG_PHASE3_MDK_SOURCE=/path/to/pinned/mdk \
WATCHDOG_PHASE3_SCHEDULER_CASES=65:0 \
WATCHDOG_PHASE3_WORKERD_TEST=scheduled_replay::peer_admin_commit_consumes_authenticated_remove_proposals_by_reference \
MARMOT_INTEROP_REFERENCE_REMOVALS=129 \
sh probes/marmot-phase3/run.sh workerd-selected
```

The correction records only the affected proposal ordinals and the native
state update in the existing authenticated ledger cutover. It commits with
the native epoch and custody release. The fixture checks the resulting
effective states before the original records are rewritten, then cold-reopens
and lets the existing scheduler finish physical materialization. The existing
per-step envelope remains four records and 256 KiB, with the established
exception for a single valid larger record.

Optimized local Workerd at `8481d529d5ed32f1d086a71511164bb96b82ce83`
completed the Commit at epoch 11 with all 129 original ordinals and payload
digests intact. It survived final-apply rollback and duplicate signed input.
Before the sweep, a second cold reopen still returned all affected rows as
`Processed`. One scheduler cycle finished the bounded sweep, and native
signed chat then succeeded. Observed timings are 107.17 seconds end to end
and 45.418 seconds across the fixture's custody and recovery boundary.

| Measured stage | Record I/O | Sealed bytes |
| --- | --- | --- |
| Selected preparation page | 102 reads, 3 writes | 161,411 read, 20,018 written |
| Successful authoritative apply | 216 reads, 20 writes | 1,796,043 read, 663,683 written |

The measured checkpoint contained 128 projected members in 14,964 bytes.
SQLite physically allocated 1,785,856 bytes after both commit and sweep
in this sample. The sweep bound is per operation. The measured scheduler
lease served enough operations to finish it in one cycle.

#### Independent reproduction of the material candidate

The independent reviewer built `8481d529d5ed32f1d086a71511164bb96b82ce83`
from a detached source archive. The selected optimized WASM SHA-256 was
`057746baf154f2eb198ff7fd7d967e5cc002a9c0355b2084d8430e189cb80141`.

| Executed case | Result and measured recovery |
| --- | --- |
| 65 native proposals | Pinned native and selected Worker reached epoch 7 and all 65 original proposals were `Processed`. Five scheduler cycles and 21.303 seconds of measured recovery in the first independent run. Final apply read 342 records and 1,071,265 sealed bytes, and wrote 215 records and 612,581 bytes. |
| 129 native proposals | Pinned native and selected Worker reached epoch 11 and all 129 original proposals were `Processed`. Final apply read 216 records and 1,797,899 sealed bytes, and wrote 20 records and 664,018 bytes. Cold recovery and final transaction rollback passed. The 14,946-byte preparation checkpoint carried 128 projections. The sweep completed in one lease cycle, and the fixture took 106.76 seconds end to end. |
| Native yield on 65 competing commits | 15 actual native yields, 64 cumulative probes, 34 scheduler cycles and 38.749 seconds of measured recovery. Peak yielded step read 133 records and 226,690 bytes, and wrote 4 records and 12,831 bytes. The live epoch and quota survived cold reopening. One commit was `Processed`, 64 were `ConvergenceDeferred`, recovery returned idle and the winning native peer sent a signed chat. |
| Ordinary selected scheduler | The 65-primary-input scheduler regression passed in 12.19 seconds end to end. |

Review also found that environment assignments to shell functions may persist
on some shells. The CI runner isolates the plain, mixed, 65- and 129-proposal
invocations and sets the relevant scale explicitly. The reviewer verified
the four environments under both `/bin/sh` and `/bin/bash`. Each optimized
Workerd run reports the actual tested count.

#### Archived adapter regression

The first hosted run found three obsolete shared-selector calls in the
archived qualification adapter. That adapter is compiled by `workerd-buffered`.
The archive-only correction at `20bdc22` forwards exact overlay exclusions
and preserves empty exclusions for the historical deferred and epoch probes.
The independent reviewer inspected the correction and reaffirmed the
selected-provider approval. The full local archived harness passed all 13
Workerd runs. The selected harness separately passed all 39 local runs at
`93ada77`. Its source and fixture inputs are equivalent after the archive-only
correction. [Initial hosted job](https://github.com/nostrmash/watchdog/actions/runs/52712138449/job/163136776403)
## Phase 3B local release and capacity samples

`443205d` ran the existing selected-provider matched-history fixture on local
Workerd with the SQLite profiler enabled. The two formats used the same
signed history and prepared the same cold chat on independent copies of each
source. The elapsed values are individual local wall-clock samples.

| Signed history per group | Format | Application reads / writes | Sealed bytes read / written | SQLite allocated / reusable / occupied bytes | Elapsed |
| --- | --- | ---: | ---: | ---: | ---: |
| 16 selected + 16 unrelated | MWG5 | 12 / 7 | 102,855 / 70,740 | 225,280 / 57,344 / 167,936 | 219 ms |
| 16 selected + 16 unrelated | Granular | 42 / 20 | 92,151 / 34,724 | 401,408 / 8,192 / 393,216 | 199 ms |
| 65 selected + 65 unrelated | MWG5 | 12 / 7 | 159,380 / 127,799 | 339,968 / 114,688 / 225,280 | 490 ms |
| 65 selected + 65 unrelated | Granular | 42 / 20 | 94,854 / 36,669 | 614,400 / 8,192 / 606,208 | 182 ms |

The granular copies carried 59,514 and 116,173 sealed bytes of MWG5 source.
The isolated compacted allocation model without those archives was 319,488
and 462,848 bytes. The model copies were discarded without reopening them
as canonical accounts. The selected provider writes fewer sealed bytes per
chat and uses more records and occupied SQLite space. The samples give no
hosted CPU, reserve, storage reclamation or billing result.

```sh
MARMOT_INTEROP_SQLITE_PROFILE=1 WATCHDOG_PHASE3_HISTORY_CASES='16:16 65:65' \
  sh probes/marmot-phase3/run.sh workerd-selected

MARMOT_PHASE3_RETAINED_ROSTER=1 \
  WATCHDOG_PHASE3_WORKERD_TEST=alternate_admission_routes_cannot_bypass_settlement_reserve \
  sh probes/marmot-phase3/run.sh workerd-selected
```

For the distinct-build fixture, set `MARMOT_PHASE3_COMPATIBLE_WRITER`,
`MARMOT_PHASE3_ROLLBACK_READER` and `MARMOT_PHASE3_MWG5_READER` to isolated Worker
directories containing the three standalone builds. Use
`WATCHDOG_PHASE3_WORKERD_TEST=scoped_retained_images_and_prepared_chat_share_authority_commit`
with `run.sh workerd-selected`. The fixture verifies three different WASM
digests and uses the same durable state through the older-reader refusal and
the compatible rollback. Use the same named test with
`MARMOT_PHASE3_MIGRATION_READER` and a compatible build that includes staged
storage promotion to exercise the separate activation path.


The compatible migration sample used source and fixture revision `fd0767a`.
The release Marmot WASM SHA-256 was
`46709c20868f39658a2e2a8d1deef3508cd6e24be64e3defa96e0db73d5ce2df`.
The source contained two groups, 65 signed messages, and a pending ordinary
publication. A cold reopen resumed preparation. A subsequent source change
fenced promotion and bounded abort removed 21 staged records. Separate fixture
copies with a missing staged message or identity row failed page validation
with the MWG5 source still authoritative. After successful promotion, a native
peer message advanced the latest state, and the original signed retry remained
available. A repeated promotion at the older revision refused.

| Local staged migration measurement | Observed |
| --- | ---: |
| Source record | 72,151 sealed bytes |
| Reported staging steps | 16 |
| Largest staging write | 63,966 sealed bytes |
| Promotion application reads / writes | 13 / 42 |
| Promotion sealed bytes read / written | 192,639 / 155,522 |
| SQLite allocation after promotion | 421,888 bytes |
| Preparation through recovery | 5,649 ms wall time |

The sample covers restart, staged-write interruption, source changes and the
transactional authority switch. The fixture injects missing rows before their
validation page. The source decode cost, promotion footprint, and reserve at
the proposed account limit still require qualification.
Focused review traced the supported writers and accepted that validation stays
effective until promotion. Ordinary MWG5 writes change the source authority.
Abort changes or removes the authenticated stage in the same SQLite transaction
as its deletions. The reviewer separately deleted a row by editing a copied
database after validation and observed promotion succeed. The certificate
assumes SQLite preserves committed stage records between transactions.

The same staged fixture passed at selected and compatible source revision
`e097d3f`. It also exercised the ordinary authenticated sender onboarding
command after migration. A different synthetic sender secret was refused
without advancing authority. The matching sender reused the existing group
and account, obtained the exact prepared publication, and recovered native
ingress. The sixteen step sample wrote at most 64,148 sealed bytes in one
staging call. Promotion used 13 application reads and 42 writes, reading
191,701 sealed bytes and writing 155,171. SQLite allocated 421,888 bytes after
promotion. Preparation through native recovery took 5,646 ms locally.

### Compound native removal and deferred retirement

At `cfae027` the integrated case retained 65 genuine future-epoch application
inputs but stopped after 69 of its 129 genuine administrator proposals. A
recovery request returned `resource_refused` with the native complete-selector
error. The native reference consumed all proposals at epoch 10. The selected
application-drain visitor was obtaining a complete list including proposals
that its native callback cannot use.

`686c312` extends the existing selected-runtime patch with a visitor hook.
The default native implementation keeps its streaming visitor. The selected
ledger can omit known proposals and other irrelevant rows before reading
bodies. It retains applications through the current tip, every parked commit
witness, and unclassified input for native evaluation. The callback and
original order are unchanged. The narrower path retains the complete-result
bound for genuinely matching material.

```sh
WATCHDOG_PHASE3_MDK_SOURCE=/path/to/pinned/mdk \
  WATCHDOG_PHASE3_SCHEDULER_CASES=65:0 \
  WATCHDOG_PHASE3_WORKERD_TEST=scheduled_replay::peer_admin_commit_consumes_authenticated_remove_proposals_by_reference \
  MARMOT_INTEROP_REFERENCE_REMOVALS=129 MARMOT_INTEROP_COMPOUND_REMOVAL=1 \
  sh probes/marmot-phase3/run.sh workerd-selected
```

The corrected optimized local Workerd test passed in 142.46 seconds.
Watchdog and the native reference reached epoch 10 from epoch 9. All 129
proposals became Processed with exact original ordinals and payload digests.
Removal retired 65 deferred inputs as Failed and released all 69,640 encoded
quota bytes. A cold reopen between seed and apply, a forced rollback at the
final transaction, exact duplicate handling, and native traffic in an
independent group all passed. Five scheduler cycles drove the transition and
two cycles materialized the committed ledger cutover.

| Local compound removal measurement | Observed |
| --- | ---: |
| Preparation | 127 reads, 3 writes, 172,165 sealed bytes read, 20,238 written |
| Sealed preparation checkpoint | 14,903 bytes |
| Successful canonical apply | 259 reads, 145 writes, 1,887,449 sealed bytes read, 599,610 written |
| SQLite allocation at apply | 2,314,240 bytes |
| SQLite allocation after cleanup | 2,318,336 bytes |


### Near-ceiling source and release-reader rollback

The opt-in local source profile at fixture revision `c2e4fbe` used release
build `5dc53e8`. It admitted 392 genuine signed messages and reached
1,715,908 sealed MWG5 source bytes against the existing 1,900,000-byte
protocol-record limit. Migration took 76 bounded calls. It survived cold
reopen and source drift, rejected incomplete or damaged preparation, and
kept the exact pending publication and original arrival ordering.

| Local near-ceiling migration sample | Observed |
| --- | ---: |
| Largest staging write | 160,633 sealed bytes |
| Promotion application reads / writes | 13 / 42 |
| Promotion sealed bytes read / written | 3,475,549 / 1,797,491 |
| Archived MWG5 source written | 1,715,908 sealed bytes |
| Retained images / typed OpenMLS bodies written | 10,004 / 56,356 sealed bytes |
| Largest sampled Workerd `databaseSize` through promotion | 4,268,032 bytes |
| SQLite after recovery, allocated / reusable / occupied | 5,890,048 / 1,617,920 / 4,272,128 bytes |
| Preparation through recovery | 25,450 ms local wall time |

The tested 1.71 MB source size and observed overlap describe one synthetic
workload. An eligibility decision still needs the applicable hosted resource
and settlement margins. `databaseSize` and the offline SQLite page counters
are recorded separately.

Fixture revision `a95d2f9` migrated MWG5 using the release writer `bcf91a8`
and then advanced and reopened its current state. The independently built
`e6bd178` MWG5 reader refused both reading and new publication preparation.
The separately built compatible reader `e097d3f` reopened revision 83,
returned the exact prepared event without a revision write, published it
through the ordinary relay and receipt path, recovered the exact owned
ingress, and advanced to revision 88. A native peer decrypted the existing
and successor chat. The fixture mapped a reserved test relay hostname to the
loopback relay in a temporary JS frontend. The application WASM was unchanged.
The full local Workerd case passed in 16.23 seconds.

| Artifact role | Source | WASM SHA-256 |
| --- | --- | --- |
| Migration writer | `bcf91a8` | `1ee608e95c55a0baefa9cb0fcacbf4e0413ae183e23c752ee799aea1f56a8ee6` |
| Compatible application rollback | `e097d3f` | `bcb358bc1e093812b1136f50b796caa354e29715c973eb40d9d7b82122606d5a` |
| Older MWG5 reader | `e6bd178` | `c5a7882451db43f0b3b5b24c550097af2a698eb00e50461a417ee57caa68454c` |

```sh
WATCHDOG_PHASE3_MDK_SOURCE=/path/to/pinned/mdk \
  WATCHDOG_PHASE3_WORKERD_TEST=scoped_retained_images_and_prepared_chat_share_authority_commit \
  MARMOT_PHASE3_MIGRATION_READER=/path/to/compatible/writer/worker \
  MARMOT_PHASE3_ROLLBACK_READER=/path/to/distinct/compatible/worker \
  MARMOT_PHASE3_MWG5_READER=/path/to/older/worker \
  sh probes/marmot-phase3/run.sh workerd-selected
```

For the large source sample, omit the two rollback-reader variables and set
`MARMOT_PHASE3_MIGRATION_SOURCE_BYTES=1710000` and
`MARMOT_INTEROP_SQLITE_PROFILE=1`. Each artifact directory contains the
standalone Worker launch config, release bundle, and pinned Wrangler launcher.


The independent near-limit deferred case used fixture `a07b6ec` and the
compatible release build of `0e3277f`. It migrated 391 signed inputs from
a 1,714,298-byte sealed MWG5 source in 76 steps. A genuine charged
future-epoch input retained its identity, original ordinal and 1,048 encoded
bytes. On the compatible reader, the enabling Commit entered durable
custody before cold restart. Recovery advanced, allowed the native
convergence cutoff to mature, delivered one chat and reached idle after
11 calls. Its quota returned to zero and the duplicate remained canonical.

Promotion used 13 application reads and 42 writes. The local SQLite
snapshot after promotion recorded 5,898,240 allocated and 1,609,728 reusable
bytes, or 4,288,512 occupied bytes. The sample included two conversations
and retained image bodies. It recorded zero pending-output body bytes at
promotion. The independent reviewer accepted the tested cold-deferred path.


Earlier pending-output fixtures let an ordinary send drain the native
output before the decisive preflight. Fixture `f8ab2e1` moved that send
before the SelfUpdate and exact relay acceptance that create the output.
With the `bf13354` release reader, preflight measured 1,324 sealed bytes
and promotion wrote the same 1,324 bytes in `retained_live_output`.
After cold reopen, recovery settled one chat and the next call returned
idle before ordinary ingress. The separate pending publication kept its
event identity. The fixture migrated 65 signed inputs from a 92,735-byte
sealed MWG5 source in 16 steps. Promotion read 13 records (229,722 bytes)
and wrote 45 (197,483 bytes). The local run passed in 14.75 seconds.
Set `MARMOT_PHASE3_MIGRATION_PENDING_OUTPUT=1` with the release reader
fixture command above to exercise this case.

Fixture `91b5d53` combined the output case, the near-limit source and the
distinct reader on the same synthetic account. With the `69d555b` writer,
it migrated 391 signed inputs from a 1,729,938-byte sealed MWG5 source in
78 steps. Preflight and promotion agreed on 1,316 sealed output bytes.
A cold recovery call settled exactly one output. The next call advanced
the other group's deferred work and delivered zero chats. After ingress of
the enabling native Commit and a cold reopen, that group delivered its own
chat and reached idle in 11 calls. Its original ordinal survived and its
1,048-byte quota charge was released. The distinct reader then settled the
exact pending publication and advanced revision 427 to 432. The older
reader refused the migrated state.

The local combined run passed in 77.46 seconds. The largest stage wrote
159,402 sealed bytes. Promotion read 13 application records (3,504,488
bytes) and wrote 45 (1,835,296 bytes). Offline SQLite allocated 4,214,784
bytes with the validated MWG5 stage and 5,947,392 bytes after promotion,
including 1,593,344 reusable bytes in the latter measurement. The release
CI runs the combined profile with both migration options and the two
reader artifacts. These results establish local overlap and recovery for
the measured account shape.

CI merge `34d626c7b7c0a0aaa1894ec06e81e8710a315124` executed the same
profile and selected the deferred group's replay first. The output settled
once across the two calls. Promotion matched 1,319 sealed output bytes,
cold recovery released the separate 1,048-byte quota charge, and the distinct
reader advanced revision 427 to 432 while settling the exact pending event.
The compound native run consumed 129 proposals and retired 65 deferred inputs,
releasing 69,640 encoded bytes. The job reached 37 passing selected runs before
GitHub cancelled it at 70 minutes, before the final four cases and packaging.
The job allowance increases to 80 minutes for the added release builds and
qualification cases. Individual fixtures and their bounds remain in place.
[Executed CI regressions](https://github.com/nostrmash/watchdog/actions/runs/52767743203/job/163324583101)

The matched-history case was repeated at `a07b6ec` with 65 signed inputs
in each of the selected and unrelated groups. It passed in 45.68 seconds
on local Workerd. These are individual cold-send samples at the same
measurement point.

| Format | Application reads / writes | Sealed bytes read / written | SQLite allocated / reusable / occupied bytes | Local elapsed |
| --- | ---: | ---: | ---: | ---: |
| MWG5 | 12 / 7 | 159,580 / 128,242 | 339,968 / 114,688 / 225,280 | 368 ms |
| Granular | 42 / 28 | 97,050 / 39,397 | 618,496 / 8,192 / 610,304 | 379 ms |

The granular copy kept 116,248 sealed bytes of MWG5 archive. The compacted
archive-free model allocated 466,944 bytes. It was never reopened as an
authoritative account. This sample confirms lower sealed write bytes and
higher occupied storage. It establishes no hosted CPU or billing result.
