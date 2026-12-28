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
