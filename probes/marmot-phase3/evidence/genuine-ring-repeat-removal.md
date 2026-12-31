# Second native removal during genuine ring recovery

Run the optimized selected Marmot Worker and ordinary monitoring Worker via
`probes/marmot-phase3/run.sh workerd-selected` with the pinned MDK source,
`WATCHDOG_PHASE3_SCHEDULER_CASES=' '`, `MARMOT_INTEROP_RING_REPEAT_REMOVAL=1`, and
`WATCHDOG_PHASE3_WORKERD_TEST=scheduled_replay::native_removed_ring_evicts_oldest_and_resumes_released_inputs_after_rejoin`.
The named test uses a fresh isolated D1 and Durable Object database.

At exact `10bd7e5`, the first native rejoin had installed while 104 of the 259
genuine ring inputs were still awaiting completed transport evidence. A genuine
second removal entered ordinary durable custody without a relay copy and without
changing the installed epoch. Independent group ingress completed. After cold
restart, the previous work drained and the second removal reached epoch 7. A
fresh native Welcome installed epoch 8, followed by ordinary peer traffic.

The four measured recovery cycles settled all 259 expected application IDs in
exact order. The oldest eviction retained its original ordinal in custody.
The local run passed in 48.53 seconds, with 1,687,552 allocated SQLite bytes at
the measured boundary, up to 163,178 bytes read and 24,593 bytes written per
sampled native ring insertion. An initial run counted only post-restart output
because the Workerd launcher truncates its log. The corrected test combines both
chronological segments before asserting the entire sequence.

Independent optimized Workerd/D1 reproduction at exact `10bd7e5` passed in
48.98 seconds. It observed the same pending count, four recovery cycles, epochs,
and all 259 ordered outputs. The reviewer approved the bounded sequential case.
Concurrent same-group terminal projections remain unqualified. This supplemental
fixture is outside the published PR checkpoint and Phase 3A remains unapproved.
