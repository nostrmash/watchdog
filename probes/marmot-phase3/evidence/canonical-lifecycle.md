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
