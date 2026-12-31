# Retained image after a native 65-member Invite

This supplement runs on fresh local D1 and Durable Object state. No production
capacity settings are changed. From the isolated `840e7a8` diagnostic build,
run `probes/marmot-phase3/run.sh workerd-selected` with the selected MDK source,
ordinary monitoring bundle, `WATCHDOG_PHASE3_SCHEDULER_CASES=' '`,
`MARMOT_INTEROP_MATCHING_WELCOMES=65`, and
`WATCHDOG_PHASE3_WORKERD_TEST=scheduled_replay::full_image_preserves_the_typed_state_of_a_large_native_invite`.

The native Invite promoted 65 matching artifacts and the partitioned full image
became visible. A restore scheduled successfully, then restore staging reached
the fixture's 27,500,000-byte elective admission budget, including settlement
reserve. The scheduler abandoned and drained staging without switching live
authority. The positive restore assertion failed as expected for this
diagnostic. One local sample took 29.82 seconds. Its two logged recovery cycles
read 14,720,108 and 13,717,129 application bytes and wrote 6,149,838 and 338,974
bytes respectively. The saved primary SQLite file after the test allocated
23,572,480 bytes, including 5,853,184 bytes on its reusable freelist. These are
local measurements, distinct from physical hosted capacity and accounting.

This establishes committed capture at this typed state size and an elective
staging capacity limit at the 27,500,000-byte budget.

## Completed restore at a separate local budget

Exact fixture `fd57634` adds `MARMOT_INTEROP_IMAGE_CAPACITY_COMPARISON=1`, which
uses a synthetic 32,000,000-byte budget for this case. It retains the default
27,500,000-byte refusal fixture and the same Worker, typed record bounds, and
settlement reserve calculation. The comparison budget covers the measured
retained and live records, one staged message copy, and reserve. It does not
estimate the minimum safe budget or change ordinary admission.

Local Workerd/D1 passed in 26.80 seconds. It measured 9,261,056 allocated SQLite
bytes before capture, 17,711,104 after capture, and 22,437,888 after restore.
The test saw the authority-switch marker, compared all 65 original signed
artifact fields and ordinals, and accepted a subsequent native peer chat.
Independent fresh reproduction at exact `fd57634` passed in 30.21 seconds.
Its allocation samples were 9,265,152, 17,702,912, and 22,433,792 bytes.

The reviewer approved the bounded same-installation case with this fixture
budget. The unchanged typed record bounds permit this state. The original
lower-budget refusal still holds. These are allocation samples, not peak or
hosted capacity qualification. This case does not cover every admitted typed
state, cross-installation restore, or unsettled obligations. Phase 3A remains
unapproved.

A separate fixture-only branch `qualify/phase3-cross-installation-image` at
`26682ca` ran
`scheduled_replay::replacement_consent_reopens_the_installed_epoch_on_the_scheduler_route`
with `MARMOT_INTEROP_REPLACEMENT_IMAGE_FENCE=1`. At epoch 5 it captured inline
and partitioned full images. Explicit native consent replaced the copy with
epoch 3, then scheduler-driven native traffic advanced it to epoch 4. Both
older images returned `not found` without changing the new revision. The pinned
native explicit-consent reducer releases the prior copy's snapshots. Independent
fresh Workerd/D1 reproduction at exact `26682cab8e4a2fdd8e640d0dbe3a81ce8b885034`
passed in 36.77 seconds and approved this scope. Physical reclamation and other
forms of replacement remain outside this result. The reviewer withheld Phase 3A
approval and identified large restore staging as an open requirement.
