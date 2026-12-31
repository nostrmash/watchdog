# Marmot Phase 3 protocol operation access matrix

The source baseline is the v0.5.4 merge at `09cb6818f57367d7902c38e929687cafaeb6b5b0` and MDK `ca52a04718628f08ed76b777df9c444594074182`. This matrix distinguishes observed prototype calls from source-derived dependencies. G denotes selected-group state, R denotes routes/roster/replay as applicable, A denotes account-device keys or metadata, and H denotes message/epoch evidence. P denotes the existing MWG5 preparation or receipt. An exact identity lookup always needs a verified present value or absent proof. An ordered selector needs complete authenticated coverage and stable arrival order. Budget cells describe the intended query shape and list current unbounded dependencies. Numerical per-route limits are pending equivalent bounded traces.

| Route / actual entry point | Protocol dependence and pin | Mutation / failure boundary | Bounds and qualification |
| --- | --- | --- | --- |
| Initialize `Session::generate/import`, `configure` | A identity, pending high-water and empty account authority; `EngineBuilder`, `AccountIdentityProofSigner`. | A initialization and account binding, one authority revision. Unknown format or missing committed root cannot become an empty account. | Point/small singleton set. Worker creates real group in probe. Final migration and restart test required. |
| Reopen or restart `Session::open_publications`, `engine`, `note_epochs` | Current `hydrate_all_stored_groups` opens unrelated groups. `hydrate_stable_groups_from_storage` seeds metadata, `ensure_hydrated` selects G but `hydrate_one_stored_group` scans `list_messages(G, EpochId(0))`. Engine build drains complete pending app outputs and checks rewind guards. | Hydration may repair stranded pending state and backfill committed rosters. Remain tentative until DO commit. Pending reference allocator and floors remain monotone. | Current selected and unrelated growth on full open. **Blocked by pin.** Test cold send over large selected and unrelated ledgers. Delayed canonical app, committed roster recovery, SelfRemove, pending dispatch and rewind-prefix differential cases. |
| Group create / establishment `create_conversation`, `establish_from` | A signer, group metadata, roster and old routes if reusing; `CreateGroupRequest`, `GroupStorage`, signing, HPKE and group OpenMLS writes. | New G, R, pending state and all immutable Welcomes/related P atomically. Authenticated group and operation absence; abort no relay work. | Zero unrelated payloads target. Budget per recipient/Welcome, measured maximum pending groups. Real Welcome generated in proof and joined by native peer. |
| Existing Welcome reuse `reusable_conversation_with_welcome` | Selected G, retained Welcome and previous P by exact key. Upstream `stored_sent_welcome` is point; broad group Welcome enumeration needs bounded typed candidates. | Reuse exact retained event. A matching operation cannot silently generate a new Welcome after missing evidence. | Selected lookup budget needed. Compare retained bytes and dispositions after restart. |
| Delayed/new/replacement Welcome `join_welcome`, `ingest_welcome` | A bundle lookup, exact Welcome proof, group/membership and R. Replacement `retire_commits_superseded_by_replacement_welcome` lists all H; recovery lists Failed rows for raw transport replay/release. | Upstream consumes or preserves bundles and records prior membership/replacement with output/disposition. Preserve old message relevance, same/future commits and pending output on restart. | **Blocked by pin for broad replacement.** Indexed commit candidates with upper epoch fence and a resumable invalidation step. Refused raw transport selection must filter before newest-first cap and account for the remainder. |
| KeyPackage create/repair `fresh_key_package`, `ensure_key_package_publication`, `key_package_evidence_readiness` | A signer, package-reference inventory, original/recovery reserved operations in P; engine `durably_owned_key_packages`, `KeyPackageBundleStorage`. | Bundle and signed preparation commit together. Preserve both usable owned bundles, retirement proof and exact signed retry. | Require selective engine construction and explicit byte/count bound for full usable inventory. Delayed Welcome and canonical/recovery tests. |
| Chat preparation `send_chat`, `encrypt_chat` | A binding and G, membership/epoch pin, R, candidate H required by send preflight; `Engine::send`, MLS message secrets. | Ratchet, Sent fact, optional pending convergence output, epoch floor and exact P written together. Verify existing P and retired identity before new encryption. | Ordinary send remains history-proportional through cold hydration. Proof demonstrates the denied dependency and individual changed OpenMLS records on a complete scoped fixture. |
| Exact publication retry and ordinary acknowledgement | Scoped prepared and receipt evidence in `granular/scoped.rs` (MWG5). No protocol read for a publication-only mutation. | Existing revision-fenced receipt paths and exact signed evidence. Unknown network result remains reconcilable. | Zero protocol I/O required and already regression-qualified for Phase 2B. Preserve named CI regression. |
| Fresh incoming chat / phase-appropriate historical receive `Session::ingest` | R exact transport ID and route, exact outer/content IDs, G and available epoch context, canonical application source evidence and bounded deferred capacity; `Engine::ingest`, `process_current_openmls_application`. | Mls ratchet, admitted content, processed wrapper, events/outbox and floors commit as a unit. Refused records preserve upstream replay behavior. | Current cold hydration and cold account deferred usage are broad. Historical context may touch relevant epoch anchors only. Test out-of-order, pinned epoch floor and unrelated group with deferred work. |
| Duplicate or rejected input | Exact recorded wrapper/content outcome or bounded unmatched ingress marker. Some cold entry paths still construct/hydrate engine before dedup. | Reads preserve idempotence; only protocol-owned retry/release permits reprocessing. Do not equate read failure with missing. | Point lookup target. Fresh wrapper of old content must use true canonical duplicate behavior. |
| Self-update / additions / removals / roster | `self_update`, `prepare_roster_with_presence`, `Engine::send`, `GroupStorage`, MLS group state, roster, snapshots, staged P. | Persist pending state, own commit artifacts, pending ref, publication and origin Welcomes together. Exact conflicting expected epoch refuses atomically. | G, related pending artifacts and bounded candidate H; same cold blocker. Use multiple groups and membership transitions. |
| Confirm and advance `confirm_prepared`, `confirm_published` | Exact pending ref and ciphertext from P/G, confirmed roster, matching proposal refs, staged Welcome candidates, then deferred replay. | MLS epoch plus receipt under shared authority. Never install earlier ratchet to recover. | **Blocked by pinned broad queries.** Exact source proposal and targeted Welcome normalization including legacy rows, then durable bounded ordered replay. The full-scope workerd proof confirms epoch/ciphertext and SQL abort behavior. |
| Push prepare and inbox | MWG5 indexed push settlement is publication-only; `select_push_tokens`, inbound Marmot evidence and roster changes involve A/G/R and device records. | Update membership-bound token evidence atomically with admitted inbound change. Signed trigger and retries remain the Phase 2B contract. | Point/bounded device set target. Preserve existing push ordering and late acknowledgement regressions. |
| Relay reconciliation | D1/DO selected exact P, `note_message_outcome`, `confirm_prepared` only when canonical transition requires protocol; otherwise retains protocol root. | Event immutable, no relay submission until preparation/attempt commits. Failed or ambiguous results preserve recoverability. | Ordinary settlement zero protocol I/O, MLS branch inherits confirmation blockers. |
| Scheduled sync and maintenance | `sync_plan`, `ingest`, `note_sync_page`, `ensure_key_package_publication`; groups and routes are selected via committed cursors plus exact recovery queues. MDK pending outputs and deferred account usage need bounded complete semantics. | Commit cursor progress, event ordinals, dedup and pending work with protocol mutations. Carry scheduler continuation across restart. | Metadata can page. No full archived history on account/global maintenance. Sustained-work and interruption/fairness gates pending. |
| Historical point, administrative inventory and readiness | MDK `get_message`, authenticated group/event pivots; existing bounded MWG5 readiness. Full inventory belongs to explicit staged validation or audit with target scope. | Record query must verify identity and complete predicate support. No protocol mutation during readiness or inspection. | Point access independent of retained count target. Page inventory; never make normal readiness a protocol scrub. |
| Migration and rollback | Full one-time bounded decode of current MWG5 snapshot, full inventory and typed index equivalence, publication/history commitments copied by reference. | Fenced staged verification, atomic authority swap and current-state reopen on compatible reader. | Near-envelope decode and bounded staging/promotion unqualified. Stale source, interrupted validation, restart and older-reader refusal gates pending. |

## Minimum source changes to qualify before the final adapter

1. Split the exact `hydrate_one_stored_group` message consumers into typed reads. Preserve an eligible canonical application's **historical** epoch through the tip, Sent proposal leave restoration, exact-epoch SelfRemove scheduling including `Processed` evidence, quiescent branch gating and deferred wakeup. Calls requiring a full result still receive that full result. [Hydration scan](https://github.com/marmot-protocol/mdk/blob/ca52a04718628f08ed76b777df9c444594074182/crates/cgka-engine/src/engine.rs#L2847)
2. Scope consumed proposals and staged Welcome candidates during `confirm_published`. Preserve sibling or legacy Welcome withdrawal even when its origin differs. Qualify buffered application replay with durable arrival-ordered continuation or a bounded complete live backlog that leaves every previously admitted obligation settleable. [Confirmation](https://github.com/marmot-protocol/mdk/blob/ca52a04718628f08ed76b777df9c444594074182/crates/cgka-engine/src/publish.rs#L214) · [Replay](https://github.com/marmot-protocol/mdk/blob/ca52a04718628f08ed76b777df9c444594074182/crates/cgka-engine/src/message_processor/mod.rs#L4422)
3. Use exact account-wide deferred usage from authenticated per-group accounting, and selected groups' relevant deferred metadata. Preserve blocked-group exclusion from account totals and per-group peak enforcement. Select startup output work without losing outputs following cursor interruption. Watchdog's in-transaction host projection now consumes only the exact pending event it projected. A same-ID authority upgrade survives acknowledgement of the older value and a sealed reopen. Paging, durable response-loss recovery and deferred accounting remain open. [Deferred initialization](https://github.com/marmot-protocol/mdk/blob/ca52a04718628f08ed76b777df9c444594074182/crates/cgka-engine/src/message_processor/mod.rs#L3810)
4. Add an exact bounded candidate and recovery mechanism for replacement Welcome and broad rare convergence routes. Use original classification, order, and canonical lifecycle transitions. [Replacement Welcome](https://github.com/marmot-protocol/mdk/blob/ca52a04718628f08ed76b777df9c444594074182/crates/cgka-engine/src/openmls_projection.rs#L751)
5. Override the existing snapshot, read-only snapshot, group savepoint, rewind-prefix and after-commit surfaces. Native SQLCipher is the semantic reference. Test injected nested failures and retain original message ordinals through state-only and full restore. [Provider transaction contract](https://github.com/marmot-protocol/mdk/blob/ca52a04718628f08ed76b777df9c444594074182/crates/traits/src/storage.rs#L1620)

The independent intake confirmed these structural dependencies. This matrix is the handoff for targeted review before production adapter work. Source inspection is broader than today's single cold workerd transition proof. All complete-query limits, compatibility fencing and resumed work require executable differential evidence before promotion.

## Phase 3A qualification follow-up

The isolated patch set keeps the MDK and OpenMLS pins and the released Watchdog manifests. `run.sh` applies the patches and test-only dependency additions to an exact source archive. The native suite runs unmodified upstream regressions alongside the Watchdog-specific fixtures. [Commands and evidence](../probes/marmot-phase3/README.md)

| Blocker | Qualified behavior | Remaining approval gate |
| --- | --- | --- |
| Cold hydration | Native typed queries share one read snapshot. SelfRemove state restoration and committed-roster repair execute on the pin and experiment. Previous native history-scaling observations remain a separate measurement. | Prove complete typed selection in the owned Worker provider, including old-epoch application wakeups and unrelated populated groups. The current Watchdog memory provider can still materialize the full ledger. |
| Confirmation | Consumed proposals use exact stored epoch and Created/Retryable states. Invite and sibling Welcomes use exact stored epoch and Sent state. Both leave the original canonical decoder and transition in place, including the treatment of raw legacy and mismatched-origin artifacts. | Bound the complete active candidate set and qualify it with authenticated Worker storage. Filter and batch selection must preserve native decode errors. |
| Replacement Welcome | A conservative wire-epoch filter limits classified candidates through the predecessor epoch. The runtime verifies the exact source epoch and Commit kind inside the join transaction. Unclassified rows remain visible. Native regressions preserve the removed-copy reopen allowance and canonical release ordering. | The candidate set and refused-row repair are still materialized as collections. Establish a qualified complete bound or a logical supersession fence at Welcome promotion. An interrupted repair needs its own durable descending cursor and remaining eligible-reopen allowance. |
| Buffered replay | The workerd proof commits a frozen input batch and processes fresh native peer messages in arrival order, two at a time. It atomically advances a proof-linked checkpoint with MDK effects and an exact pending output. Restart returns the committed output before further input processing. | The fixture uses `Session::ingest` on a sealed input list. Production needs a bounded authenticated selector over MDK's eligible ledger, a wake in the same commit as the lifecycle change, and a rule for late eligibility, newer arrivals, and quarantine. Preserve the canonical re-peel loop and parked dispositions. |
| Deferred accounting | Account initialization reads the pinned metadata method and sums exact payload lengths. Native multi-group quota, terminal, quarantine, and restart tests exercise existing semantics. | Enumeration still scales with deferred metadata and group count. Qualify authoritative per-group totals plus the exact sweepable account aggregate, and targeted reads for scheduled IDs. |
| Pending outputs | The native head-page query preserves original message insertion order. Ack rollback survives reopening. Older newly eligible records remain visible. A stale ack for a same-ID authority upgrade must refuse within the same transaction. | Engine construction still uses the full listing. Integrate separate bounded projection and exact revision or digest acknowledgment without hiding startup outputs from required consumers. |
| Query authentication and overlay | The workerd fixture rejects incomplete bounded batch proofs and preserves earlier committed state after an injected abort. The prior sticky outer refusal remains exercised. | Establish production point and absence proofs, dynamic selector completeness, record ownership across all OpenMLS families, and nested overlay replay against the actual provider. |
| Epoch keys and retained images | Native SQLCipher imports the exact key/value from the pinned memory codec. The fixture checks tuple precedence and separation, nested rollback, reopen, paired deletion, and state-only, full, and checkpoint restore. | Qualify the actual Durable Object importer, authenticated tuple absence before fallback, every retained image, and actual peer progression after opening migrated state. |
| Exact-ID rediscovery | Pinned native replacement-Welcome regressions release the eligible remainder for redelivery. | Watchdog needs atomic release and host receipt obsolescence plus exact-ID discovery behind advanced relay cursors. The fixed workerd batch does not test this host integration. |

A buffered replay pass is ordered by immutable arrival ordinal. Its cursor is a work checkpoint. It grants no deduplication verdict. A finite pass needs a committed ceiling and a later wake for newly eligible older entries or arrivals beyond that ceiling. The same authoritative commit must cover the canonical row effect, exact input disposition, progress, and pending output. A blocked or removed copy parks the wake. Replacement-Welcome supersession is part of the join commit. A later repair pass must not expose any superseded commit to canonical selection. Refused raw row repair walks in descending arrival order, counts only eligible rows against the pinned reopen allowance, and transfers the remainder through the authorized release path.

### Shared experimental provider results

| Runtime boundary | Actual experimental entry point | Qualified scope | Remaining production gate |
| --- | --- | --- | --- |
| Confirmation and replay wake | `stage_buffered_replay_wake` in the upstream confirm, publish-failed and Welcome transactions | Workerd confirms an actual MLS commit and atomically stages its replay wake and receipt. Injected failure preserves previous authority. | Rollback and Welcome wake delivery through the actual scheduler and all applicable group states. |
| Canonical buffered replay | `Engine::advance_buffered_replay_page` and the shared `replay_buffered_record` | Workerd queries the committed group ledger, refuses altered matching rows and an unloaded page, and resumes two-row pages after restart. A later wake handles an older raw row during an active pass or after it completes. Native SQLCipher preserves the applied removal and retryable suffix across a parked boundary. | The same request still hydrates and rewrites the compatibility message snapshot for other engine methods. Point-ID coverage, workerd removal and fork recovery, context changes and concurrent new admissions remain unqualified. |
| Refused raw and exact-ID recovery | `Engine::advance_refused_repair_page` and the existing cursor filter, relay query and `Session::ingest_event` | The shared selector filters before limiting. A real replacement commits its repair wake, source floor and exact installation fence, then reopens five legacy Failed raw rows across restart. The exact-ID relay fixture exercises release under an exhausted test allowance. | Complete bounded supersession, canonical ledger indexing of superseded rows, release of an actual replacement suffix, and host receipt integration. |
| Typed protocol import and restore | Scratch `Session::seal_protocol` and `Session::open_publications`, typed live record locator, native-compatible epoch-key codecs | Exact legacy and modern tuple identities survive sealed import and cold reopen. State-only, full and checkpoint restoration and native peer delivery execute in workerd. | Independent point absence without a complete live key inventory, bounded retained-image storage, full migration staging, overlapped capacity and older-reader refusal. |
| Output | Pending result in the same project DO transaction as the replay or exact rediscovery | A restart reloads the committed result before starting another page. Ack is fenced to the exact output revision in this fixture. | Engine startup still has broad pending-output loading. Durable production projection and same-ID authority upgrade fencing remain unqualified. |

### Isolated authoritative ledger

| Entry point | Message reads and writes | Transaction and remaining scope |
| --- | --- | --- |
| `probe_dynamic_ingest` | Account-wide exact-ID proof and typed, complete group queries. Canonical row mutations, including newly discovered IDs, go to the overlay. | Captured message delta and protocol/receipt authority commit together. Other groups need separate qualification. |
| `probe_dynamic_confirm` | Exact stored-epoch queries and complete state-filtered selectors through the ledger. | Canonical updates, wake and receipt share one revision. Broad startup outputs and large mandatory sets remain open. |
| `probe_dynamic_step` | Authenticated bounded arrival range, exact point dependencies and selector queries on the same revision. | Message delta, replay checkpoint and pending result share one commit. Full message hydration is removed from this path. |
| State-only rewind and pending output | State restore leaves the live message authority in place. New output authenticates the exact source record through the overlay. | No full ledger reconstruction. Group and retained-image data still use the compatibility scaffolding. |
| `probe_dynamic_replace` and `probe_dynamic_consent_install` | Exact signed Welcome, current group state, canonical install checks and an authenticated arrival/version cutover. The logical transition avoids the complete commit selection in the isolated path. | Group, effective dispositions and cutover wake commit together. Workerd covers trusted removal and native consent from epoch 5 to 3, followed by new ingress to 4. Production epoch projection and repeated replacement remain open. |
| `probe_dynamic_supersession_materialize` | Authenticated bounded ordinal sweep and revision-fenced write-through of canonical dispositions and exact forensic entries. | Four selected rows per experimental page. The combined transaction budget and ordered forensic delivery require further qualification. |
| `probe_dynamic_repair` | Newest-first authenticated refused raw selection under the original 64-row allowance. | Release and progress commit together. In the consolidated fixture, an old repair can drain under its original installation fence after removal. Production still needs durable deferral of the second Welcome and recovery tickets across installation changes. |
| `probe_dynamic_rediscover` | Reads the authenticated release head and fetches its exact signed ID before canonical ingress. | Relay absence preserves the committed obligation. The archive uses Watchdog’s sync planner, pager and ingest gate for exact recovery and an ordinary head-ticket race. The D1 cycle, non-head duplicates, response-loss output and cursor ownership remain open. |
| Full restore, group deletion, unbound operations | The isolated provider refuses requests outside its tested message scope. | These paths require canonical granular lifecycle support before production integration. |

### Inactive ScopedAccount selective startup

The loopback-only `MWIL` format uses authenticated encoding version 2 for the live root, owner-separated OpenMLS directories, pending group output and selector summaries. The earlier rehearsal head versions refuse the revised encoding before committing a receipt. Ordinary MWG5 dispatch cannot select either rehearsal. The one-shot synthetic importer retains the exact sealed MWG5 source separately.

| Entry point | Reads and writes | Remaining bound or gate |
| --- | --- | --- |
| `Session::engine_for` | Uses the pinned metadata seeding and exact group hydration APIs. Opens OpenMLS bodies for the selected group and account dependencies. Readiness separately opens its bound conversation and any applicable migration target. An absent bound conversation remains unavailable without blocking a surviving group. | Group directories and group records remain bounded by the eight-group rehearsal envelope. The sealed metadata still carries account-wide ingress and processed-transport markers, whose bytes can grow with unrelated traffic. The pinned selected-group hydrator still calls complete message selection, including in recovery paths. Account-wide interrupted rewind discovery can refuse because a required body is unavailable. |
| `retained::live::View` | Authenticates separate account and group key directories. Typed rows retain the exact opaque key and ownership. Only opened scopes participate in comparison, removal and commit. Unopened directory commitments carry forward. | Opened OpenMLS scopes still use complete key inventories with a per-scope rehearsal envelope. Ordinary selected-group reads exclude unrelated bodies unless required explicitly by readiness. |
| Pending output | The selected group's authenticated queue is read separately from protocol metadata. Startup can suppress prior output or present a page of at most 32 events. Ordinals and exact canonical values survive restart. Acknowledgement settles the exact visible prefix and runs the pinned authority upgrade. Historical output only updates leaf observations when the canonical current group still contains the exact leaf. | The selected queue body still opens as one bounded record. A send with selected pending output requires the existing host to consume that output first. Acknowledgement may need selected-group hydration to authenticate current leaf observation. Integration with the normal D1 cycle and larger queue paging remain open. |
| Deferred metadata | An authenticated group projection stores exact encoded payload lengths, arrival ordinals and canonical lifecycle values. The same row mutations update it in the account transaction. The engine's metadata-only calls apply the operation overlay without opening deferred payloads. | Pinned initial deferred account-quota reconstruction still reads complete deferred records. Larger metadata bounds, restoration and lifecycle accounting remain open. |
| Point and ordered selector queries | Account-wide exact ID proof, group-specific ordering and native content predicates. Each source state retains a conservative stored-epoch residue mask. Missing residues prove holes even when the interval spans the request. | Residue collisions and large complete result sets can still exhaust the bounded traversal. The reproduced same-state hole is corrected. General durable continuation is open. |
| Signed ingress, chat, MLS confirmation and receipt settlement | Existing `ScopedAccount` transaction composes live, output, retained and publication edits. Receipt-only acknowledgement requires zero protocol I/O. Exact retry and the exact same-ID output acknowledgement remain intact. | Selected terminal-history scaling is still limited by the pinned fully materialized hydration call. Wider recovery and large lifecycle transitions remain separate. |
| State-only image and checkpoint restore | Read the exact requested retained body. Scoped canonical restore preserves the live message authority. Ordinary cold send reads and writes no image bodies. | Full-message capture and restore require retained arrival ordinals. General interrupted rewind and group-wipe continuation remain open. |

`scoped_retained_images_and_prepared_chat_share_authority_commit` exercises the optimized two-group Worker with a native SQLCipher peer. `MARMOT_INTEROP_LIVE_HISTORY=1` enables the 65-message reproduction and two-page output test. An explicit row count can extend the real unrelated-history fixture. The optional `MARMOT_MWIL_V1_READER_WORKER` path accepts the exact `1271af759839cbb407366c82c9d30fcaa32f3c71` bundle for paired measurements and refusal checks. The archived workerd suite uses the same selector source for the mixed-state and same-state sparse regressions and keeps its native replay and replacement coverage.

### Selected-group hydration and transport evidence

The selected-runtime qualification archives the candidate itself, applies the
existing cold-hydration patch and the narrow selected-runtime patch to the
exact MDK source, and verifies that the resolved package versions and other
source identities are unchanged. The ordinary release build still uses the
unmodified pinned engine. The rehearsal is loopback-only in both builds.

| Pinned hydration consumer | Required ordered input | Candidate access and native guard |
| --- | --- | --- |
| `leave_request_to_restore_on_hydrate` | Locally sent SelfRemove proposal candidates in their original arrival order. | Select Sent OpenMLS commits and proposals before allocation. The pinned planner still tests membership, source epoch, and proposal author and interprets conservative unclassified results. |
| `has_unresolved_convergence_inputs_in_records` | Unresolved canonical branch evidence, plus durable pass and disband state. | Select Created, Retryable, ConvergenceDeferred and Processed OpenMLS candidates. Omit delivered applications and known non-OpenMLS payloads. Pinned classification and past/future convergence limits still decide whether the evidence gates traffic. |
| `canonical_application_from_record` | Existence of eligible inbound application traffic, including applications behind the current epoch. | Use the same candidate set and the original source-epoch, ownership and state checks. Terminal application history does not qualify. |
| `restore_self_remove_auto_commit_schedules_in_records` | Current-epoch pending proposal evidence, including Processed proposals, retaining applicable order. | Classify the typed candidates under the pinned scheduler. Keep the two filtered lists and the PeelDeferred existence check in a single storage read snapshot. |
| `mark_consumed_proposal_records_processed`, `transition_staged_invite_welcomes`, `staged_welcomes_for_evolution` | Exact stored epoch and canonical disposition. Welcome handling also needs raw legacy, typed and possibly malformed candidates. | Select the exact **stored** epoch before materializing rows. Run the existing native payload and origin checks. The Welcome query does not use a wire-content filter. |
| `ensure_peel_deferred_usage_initialized` | Exact encoded payload lengths by current deferred identity, preserving blocked-group rules and per-group peak accounting. | Use the committed deferred metadata and operation-local overlay. This still reads the complete deferred metadata of each known group when the pinned quota code initializes. |

The original selected-group refusal is reproducible with 65 genuine added
peer applications at `43f7171`, before a new cold send. The native engine
quarantines the failed hydration and reports `UnknownGroup`. The account
revision stays unchanged. `workerd-selected` exercises the same actual
`ScopedAccount` path with a native SQLCipher peer. The optimized candidate
retains exact prepared retry and tests pre-head rollback and restart of new
transport evidence, alongside ordinary publication settlement.

| Account evidence | Access after inactive import |
| --- | --- |
| Current account configuration, bounded group and retained-image directories, operational synchronization hints and latest readiness | Authenticated account and group metadata. Current OpenMLS body and directory scope is unchanged. Account-wide interrupted rewinds can still need unopened state. |
| Processed outer transport IDs | Account-wide authenticated exact lookup through the shared identity tree. Canonical message IDs and transport IDs are distinct. Canonical group wipe invalidates the appropriate owner incarnation without scanning old rows. Stale physical rows remain allocated. New evidence commits with the canonical protocol and receipt changes. |
| Ingress deduplication markers | Account-wide authenticated exact lookup. Recording a new marker updates its bounded FIFO and the point index together, preserving the existing 4,096-marker policy and duplicate ordering. The bounded FIFO is opened on insertion or eviction only. |
| Pending output and deferred usage | Existing selected-group output page and exact-value acknowledgement. The whole bounded selected-group queue record still opens when required. Deferred initialization reads metadata rather than payloads. |
| Retained MWG5 source | Exact archived sealed source stays inactive, and is omitted from ordinary reads. The synthetic importer remains limited to 4,096 messages and 4,096 processed IDs with an additional processed-evidence byte bound. This is separate from ongoing live operation. |

The inactive head uses version 3 to fence writers that do not understand the
separate evidence roots, including the previous receipt-only reader. No new
retention rule or production representation is introduced. Transport index
nodes share the existing authenticated identity implementation. The FIFO is an
ordering structure for the unchanged cap. Ordinary send requires neither the
FIFO nor transport-evidence lookups in the qualified fixture.

Typed selector traversal can return a sealed continuation before canonical
application. A step authenticates an ascending arrival prefix under the
unchanged 256-node proof allowance. Even an empty intermediate page records
an examined prefix. The continuation binds the exact predicate, exclusions
for existence queries, account, generation and authenticated commitment to the
examined group prefix. The caller can carry it through a process restart and retry the same inactive
operation or protocol-changing receipt command. No protocol mutation or
partial canonical result accompanies a continuation. A completed proof is
reopened and its selected IDs are verified before the actual transaction.
Independent groups may advance, and matching appends in the selected group
are included in a subsequent suffix. A change within the examined prefix or
a logical cutover invalidates the checkpoint, including a new match behind
the old prefix.

This mechanism bounds traversal when a complete canonical result fits the
existing 64-row and byte envelopes. Larger required result sets still need a
canonical continuation that can apply work in batches. The token can hold
up to eight proofs for an operation. It does not pin an old source or ensure
completion during sustained changes inside the examined prefix, or appends
that arrive faster than it can prove and materialize them. Scheduler-owned
work can persist the same proof mechanism by exact owner as described below.
Multi-record full restore,
terminal transitions, distinct-build rollback and hosted resource
qualification remain separate.

### Canonical buffered replay in the inactive runtime

The selected-runtime bundle also applies `live-buffered-replay.patch` to the
exact pinned MDK archive. The replay checkpoint used MWIL v4. The current
selected root uses MWIL v5 with compact message and index records. The ordinary MWG5 build
continues to use the unmodified pin. Patched native SQLCipher storage retains
eager replay unless its provider explicitly takes durable ownership.

| Canonical consumer | Result and ordering | Completion and remaining scope |
| --- | --- | --- |
| Local MLS publish confirmation and publish failure | Commit or failure, then a group-local replay wake in the same `ScopedAccount` transaction. Canonical proposals and staged Welcomes keep their exact stored-epoch queries. | The immutable publication receipt and protocol projection commit atomically. The inactive Worker qualified bounded retirement of 129 staged artifacts from other origins and the exact relay receipt recovery path. The selected provider promotes 65 matching artifacts after bounded validation through a loopback qualification entry point. Matching promotion beyond 128 mutations and large proposal consumption remain open. |
| Buffered raw ingress replay | The pinned replay reducer processes authenticated raw inputs in ascending arrival order. The worker selects at most eight records, budgets 256 KiB of selected encoded records, permits one previously admitted item up to the 512 KiB record envelope, and examines at most 256 selector nodes. | The pass, selected MDK changes, and exact pending output commit together. An empty page can advance a proved prefix. An outstanding output must be acknowledged before another batch. The per-input cap does not bound arbitrary collateral lifecycle writes. |
| Group convergence and post-Welcome replay | Branch discovery, witness and floor calculations can depend on ordered history across multiple protocol contexts. | The scheduler advances the pinned reducer and preserves an exhausted replay boundary. Exact processed redelivery during a parked pass does not reopen it. Large matching sets and other context changes remain unqualified. |
| Replacement and refused-raw repair | Atomic installation changes the visible copy. Supersession, descending repair, release and recovery preserve the original installation fence. | The integrated scheduler resumes both forms of work and serializes the next retained Welcome. The native removed-copy ring still uses a complete-result visit. |
| SelfRemove, group removal, and image operations | Current membership or restored state must be atomically visible. | Local forget detaches the selected authority before bounded cleanup. Full capture and restore preserve original ordinals within the existing single-body and mutation allowances. Large collateral terminal transitions and multi-record images remain open. |
| Pending output | Group-local order and exact canonical values govern acknowledgement, including same-ID upgrades. | The scheduler projects and acknowledges the exact current prefix in one DO commit. The backing queue remains one bounded physical record per group. |
| Incoming native membership removal | The native reducer atomically marks every applicable `PeelDeferred` row `Failed` when the selected copy becomes inactive. The rows retain their exact identities and ordinals. | Workerd/D1 qualified 129 rows and 154,800 encoded bytes. The authenticated ledger cutover clears the native deferred lifecycle and accounts for the complete deferred cohort with the committed removal. The physical pass edits up to four selected rows or 256 KiB per step. A concurrent projection still fences this bounded path. |
| Deferred quota initialization | Exact encoded lengths by identity and lifecycle are needed by the pinned accounting and sweep. | Startup uses authoritative metadata without reading deferred payload bodies. A sufficiently large deferred metadata set still needs bounded initialization or a qualified aggregate. |

A pass freezes its arrival high-water mark. Unrelated-group writes leave the
pass intact. Selected-group appends are covered by a later suffix. A changed
eligible raw record behind the cursor schedules a revisit. A new canonical
epoch or an explicit publish wake can restart the group scan because the
changed context can make earlier rows applicable. Completion under sustained
same-group context changes remains unqualified. A parked pass requires an
applicable canonical wake.

The named `canonical_receipt_drains_large_buffered_backlog` regression uses the
optimized selected-runtime bundle, signed SQLCipher peer events, and the actual
loopback Durable Object. `WATCHDOG_PHASE3_REPLAY_CASES` accepts space-separated
`row-count:content-bytes` cases. The selected runner reads patches from the
archived revision. Optional `WATCHDOG_PHASE3_BUNDLE_OUT` saves the tested Worker
bundle, its source revision and artifact hashes for local qualification.

An armed replay pass temporarily defers fresh ordinary work in that group in
the inactive driver. Deferral commits no transport identity or state. Exact
publication retry, receipt handling and unrelated groups remain available.
Passes awaiting a publish wake and parked passes do not use that fence.
Replay discovery consults the committed output pointer before opening output
or protocol bodies. An actual replay batch can open selected-group retained
epoch anchors, whose current directory allows at most 32 bodies up to 512 KiB
each. Hosted qualification and narrower anchor access remain open.

The local baseline reproductions, signed replay results and family allocation
profiles are recorded in the [batching and density checkpoint](../probes/marmot-phase3/evidence/canonical-batching.md).

### D1-owned recovery in the inactive runtime

The normal monitoring lifecycle claims its existing D1 `marmot-sync` lease per
project. The guarded MWIL sync path discovers runnable passes and pending output
from the authenticated live root. The scheduler calls one DO action at a time
for up to 48 actions, stopping before the shared 18-second cycle deadline to
leave time for relay synchronization. Completion updates to D1 sync health are
fenced by the same unexpired lease. D1 stores no replay cursor, output receipt,
or batch history. A later lease rediscovers the actual state after response loss
or process restart.

| Action | Authority and ordering | Work and limits |
| --- | --- | --- |
| Discover and schedule | DO root selects the oldest eligible action by committed revision. Pending output precedes further replay in that group. Parked groups wait for a canonical wake. | Discovery reads account metadata and the bounded live root. It opens zero output bodies. A temporary group refusal puts the group aside for the current lease. |
| Advance canonical replay | The existing MDK reducer and `ScopedAccount` commit the input effects, checkpoint, and exact new outputs together. | Each request advances one bounded page under the existing replay envelope. Incomplete scheduler proofs are sealed per owner in the existing authority and survive a D1 lease or restart. Reuse requires the exact work identity, predicate and authenticated prefix. Public receipt and consent retry still carry their separately scoped proofs. |
| Settle canonical output | The DO refreshes output authority, projects membership and push-token observations, and consumes the exact current output prefix in one transaction. Conversation text returned by manual diagnostics has no additional D1 or external consumer. | One group body, at most 32 projected events per action and the existing 512 KiB body envelope. Further replay waits until the group queue is empty. A failed projection leaves the prefix pending. |
| Resume relay ingestion | The saved route, current installation and cursor are checked before processing. A replay fence or a wake within the page holds the position of unowned inputs. A selected group can use its retained anchors for eligible delayed input. | Accepted custody retains exact bytes independently of relay availability. An unaccepted suffix holds its relay window. A fetched page for a forgotten group leaves authority unchanged. |

The normal Watchdog scheduler uses its ordinary build. The isolated test uses
the archived selected Marmot Worker bundle described above. MWIL remains
guarded by the selected build and test-only loopback setting. The ordinary
MWG5 runtime does not advertise this replay work.

### Exact ingress custody on the inactive provider

| Runtime entry | Scope and transaction | Remaining limitation |
| --- | --- | --- |
| Normal group relay page or direct signed submission | Authenticate the exact canonical transport owner first. When scoped processing is blocked, one bounded encrypted record preserves each owner's outstanding signed inputs. A relay cursor never claims unowned work. | Discovery follows the configured route, pending migration routes and applicable installed Welcome routes. Older route duplicates can report the exact existing canonical owner. |
| Account inbox relay page | The account-recipient filter runs independently of the current bound group. Verified inputs and applicable inbox cursor advancement share the SQLite commit. | The ordinary readiness refresh can open the currently bound primary group even before the Welcome target is known. |
| Scheduler custody recovery | Existing D1 lease, one authoritative queue head per action. The revision fence covers pinned MDK ownership, protocol and output edits, and removal of the exact outstanding envelope. | An owner-bound selector proof survives the lease and restart while its examined prefix remains applicable. Progress under sustained changes to relevant source data remains open. |
| Pinned account-wide Welcome | Account-level KeyPackage records seed canonical processing. A rolled-back target probe selects the applicable authenticated group or confirms new-group absence. The retry commits the join, retained anchor and output with custody transfer. | Initial join, scoped routing after installation, replacement and explicit consent passed locally. A blocked inbox head and interactions between Welcomes sharing a KeyPackage still need qualification. |
| Ordinary MWIL readiness, alert preparation, relay acknowledgement and reconciliation | Existing operation, exact prepared bytes and transport outcome. Uses the same D1 queue and scoped publication/receipt transactions as the existing pipeline. | Qualified in the optimized selected build only. |

See the [ingress qualification record](../probes/marmot-phase3/evidence/exact-ingress.md).

## Installation lifecycle increment

The [canonical lifecycle evidence](../probes/marmot-phase3/evidence/canonical-lifecycle.md)
updates the replacement, consent, joined-route and convergence entries above
for the inactive selected build. The [canonical closure register](marmot-phase3-canonical-closure.md)
records the remaining atomic and boundedness gates.


## Terminal detach and recovery proof

| Operation | Atomic state | Bounded follow-up |
| --- | --- | --- |
| Local forget | Group metadata, typed OpenMLS scopes, image ownership, current live message root and processed-transport ownership change together. Accepted custody, runnable replay, repair, output or unsettled group publication must resolve before forget. | One existing D1 recovery action removes up to eight old message or transport records, or eight audit entries. Transport scanning examines at most 96 authenticated nodes in a step and can traverse unrelated index entries over the entire cleanup. The same group ID cannot open for installation until the old locators are drained. |
| Recovery query proof | One sealed checkpoint per owner within the existing group and inbox envelope. The proof commit advances account authority without committing tentative MLS, ledger or output changes. | Reopen the current root and verify the exact work, query and inspected prefix. An unchanged prefix survives unrelated writes and later appends. A changed or shortened prefix requires a new scan. A successful canonical operation removes its proof in the same commit. This does not raise the complete-result envelope. |
| Native removed-copy ring | The existing ledger summary counts native raw `Retryable` rows. The selected oldest row is authenticated by both ordinal and identity. Native eviction and insertion share the account commit with signed custody transfer and preserve the evicted ordinal. | New summaries allow a bounded count and oldest-row walk. The tested old database crossed input 66 using an authenticated proof with one ordinal and a tally. Evictions wait for a canonical installation wake. A full custody owner leaves the old native input in place. A second genuine removal entered ordinary custody with 60 previous repair rows outstanding, survived relay loss and restart, and was followed by another native installation. The existing qualification uses modeled legacy repair dispositions. Overlapping terminal projections and prolonged refusal remain open. |
| Staged-Welcome candidate selection | The exact source epoch and `Sent` state select staged invites, staged siblings, legacy raw Welcomes and undecodable bodies. Native origin checks and publication confirmation still share one account transaction. | The existing authenticated summary excludes ordinary own-echo markers for newly written nodes. An older node uses the conservative proof. The 65-chat self-update advanced with two selected message reads. The matching fixture crossed 7.14 MB of encoded artifacts and persisted the native preparation descriptor with the exact commit. Larger matching loopback Invite sets remain outside the demonstrated promotion case. Ordinary founding separately qualifies exact publication of its maximum 40 Welcomes. |
| Candidate branch peel discovery | Native commit classification, retained floors and source-epoch fork detection apply in the selected read scope. A contested graph is revalidated against the commit and proposal seed before peel context enumeration. Canonical scoring separately uses the full applicable seed. | The uncontested check selects commits and still submits unclassified rows for native validation. The tested route advanced from epoch 9 to 10 after 66 repaired inputs and accepted another genuine peer chat. The 65-witness competing fork passed after opening only applicable own-commit checkpoints and narrowing candidate peel to commits and proposals. Canonical scoring still uses application witnesses. The 32-commit dense case stays within the 16-image-edit cap by excluding net-absent trial deletions against the authenticated directory. The distinct selected cold-hydration fix qualifies 65 competing commits after reopen. The final convergence regression also reaches actual native yields, reopens cold and drains the same graph through D1. |
| Full retained image | The directory points to immutable group metadata, typed MLS values and optional authenticated message-tree authority. Capture publishes only after validating the exact selected source. Restore binds to native invitation admission and switches the staged message tree, exact identity pointers, deferred aggregates and selected protocol state together. | Each page copies up to eight ordered rows and examines at most 64 selector nodes. Old or abandoned trees drain through the existing D1 recovery lease. The older inline reader remains for small images. The multi-record path covers the image's message history. Typed MLS metadata remains under the existing record limits. Inline and partitioned capture and restore use the same settled-publication, custody, replay, repair and pending-output boundary. The exact-output fence and eventual scheduler settlement passed after a cold restart. Explicit replacement consent retires prior-installation images of both formats. The separate 65-member same-installation restore qualifies at the higher synthetic comparison budget. |
| Deferred quota initialization | The authenticated metadata pointer carries the exact count and encoded payload size. The selected provider applies pending overlay changes, including nested savepoint rollback. MDK retains its existing charging rule for sweepable groups. | Native admission now uses that projection for the active group as well as read-only groups. Current-format summaries need no deferred metadata body for initialization. Mutating and sweeping a deferred set still use its per-ID metadata and retain the existing record limits. An older pointer can still load its metadata body. A state-only restore preserves the live deferred ledger, exact tally and original ordinals. Later-epoch rewind, replacement and full-image deferred differences remain unqualified. |


### Reachable and conditional native transitions

| Path | Runtime scope | Open condition |
| --- | --- | --- |
| Existing-group native Invite | The ordinary host establishes a new bound conversation via `Session::create_conversation` or reuses the authorized group. The matching staged-Welcome fixture exercises an opt-in native Invite through the loopback rehearsal route. | Persisted admitted artifacts still require canonical handling. Complete matching confirmation above 128 mutations remains unqualified. The fixture establishes promotion and a native join using the stored artifact. Per-recipient relay publication is outside the proof. |
| Local SelfRemove auto-publication | The ordinary engine uses an empty `FeatureRegistry`. The pinned synthetic peer accepted a standalone SelfRemove proposal, but a stock local leaf refused to author its commit with `UnsupportedProposalType`, before and after reopen. The Watchdog scheduler's inputs-only convergence call also leaves the native timer outside its scope. | In a capable native reference the 129 proposals are genuine. A separate capable native reproduction retained the exact signed auto-commit and projected epoch, then reopened without a recoverable pending publication. A reachable host capable of this transition needs restart-safe exact journal ownership, plus bounded matching and disposition against the pre-transition group. Watchdog does not enable this local authoring capability. The required incoming administrator and mixed removal cases have separate integrated qualification, including the 65- and 129-proposal administrator Commits. |
| Candidate peeling and contested scoring | Ordinary peer ingress may receive competing commits. Candidate peeling discovers readable branch contexts. The canonical scorer separately uses admitted application witnesses to select and reconcile branches. | A genuine fork with 65 processed application witnesses completed in the pinned native reference and optimized Workerd with the scoped checkpoint and peel changes. The test asserts an evaluated competing disposition and native successor progress after restart. The final selected regressions cover the genuine 65-proposal Commit and the 65-commit graph across an actual native yield and cold reopening. |

### Inactive build maintenance inventory

The integrated candidate at `04b3401` adds 13,386 lines in 29 runtime or
provider source paths against merge base `5c32d7353d3858c232e59a9f1b7a1eea22fcad60`.
This path-based upper bound includes inline tests and excludes separate
integration fixtures, patch files and historical evidence. The selected build
applies the following MDK patches to the exact pin in the order encoded by
`scripts/apply-marmot-selected-patches.sh`. The ordinary MWG5 build still uses the unpatched
pins. Experimental query, buffered replay and OpenMLS epoch tuple patches in
the harness's other modes are separate qualification tools.

| Selected patch | Native surface and maintenance impact |
| --- | --- |
| `cold-hydration.patch` | Defers work when a host has opened one selected group. Follow pinned startup and pending-state invariants. |
| `selected-cold-hydration.patch` | Separates selected proposal scheduling, runnable applications, and commit and witness discovery inside one read snapshot. The input-only Watchdog opener omits rebuilding local SelfRemove timers. Native default hydration keeps those timers and SQLite uses matching selectors. The narrower queries and explicit host scope are upstream contribution candidates. |
| `selected-runtime.patch` | Exposes selected canonical hydration and narrower semantic selectors. The application-drain visitor skips known irrelevant proposal bodies and retains native classification. Default providers retain their native visitor. Upstream scoped visitor support could replace the hook. Recheck when native consumers or selectors change. |
| `readonly-deferred-accounting.patch` | Uses scoped read-only deferred usage while preserving native charging. Recheck quota selection and account/group scope. |
| `live-buffered-replay.patch` | Allows the host to own bounded canonical replay and confirmation wakeups. Maintain the native reduction and receipt boundary. |
| `account-welcome-scope.patch` | Opens the applicable inbox and conversation scope for canonical Welcome processing. Maintain routing and native lookup requirements. |
| `replacement-supersession.patch` | Exposes the pinned supersession classifier for an atomic installed-state change with bounded host materialization. Maintain installation identity and retained-floor rules. |
| `live-refused-repair.patch` | Lets the host own bounded replacement repair and exact released-input transfer using the native allowance and ordering. Follow native repair eligibility. |
| `scoped-group-create.patch` | Lets a host use a provisional group ID for the first native creation transaction. Preserve exact identity and normal engine creation. |
| `owned-ingress.patch` | Uses exact already-owned transport in the scoped canonical engine. Maintain signed identity and duplicate behavior. |
| `removed-ring.patch` | Exposes an exact count and oldest-row access for the native removed-copy ring. Preserve the native capacity and release transition. |
| `active-deferred-accounting.patch` | Uses the authoritative scoped aggregate for active startup. Maintain exact native charging and per-record retirement access. |
| `staged-welcome-selection.patch` | Reuses the native staged-artifact reducer behind bounded host validation. The loopback Invite fixture also uses the existing native restart descriptor to keep preparation with its exact journaled commit. Follow native classification and publication recovery. |
| `terminal-deferred-retirement.patch` | Lets the host carry a complete terminal deferred retirement in the existing cutover. Native providers retain eager behavior. Recheck lifecycle metadata and the transition that removes quota. |
| `candidate-peel-commit-selection.patch` | Narrows fork discovery and candidate peeling while preserving canonically applicable witnesses. The native seed callback lets the selected provider prepare classified dependencies through authenticated selector pages. An opt-in background slice capability and opaque native continuation let the selected provider resume native execution with its existing source validation. Ordinary native providers retain their default scheduling and storage behavior. |

The terminal and image paths add no record family or scheduler. They extend an
existing ledger cutover with a terminal deferred disposition, journal the native Invite
fixture with the existing evolution record, and share the existing image
settlement check across both representations. Qualification-only fixture
commands remain loopback-scoped. The previously isolated candidate edit now qualifies the 65-witness case with the scoped checkpoint correction. Live typed values
that outgrow the legacy hex JSON may use exact byte encoding inside the same
authenticated 512 KiB record. Their first write marks the authenticated live
root so older selected readers refuse that root before reading typed bodies.
Typed retained-image bodies keep their existing envelope and representation. Intended-build integration and
retirement of historical compatibility modes require separate qualification.

### Segmented founding publications

Ordinary founding can authorize eight accounts and discover up to five eligible
devices per account. The selected provider keeps oversized prepared Welcomes in
sealed `prepared_welcome` pages under the existing operation key. The ordinary
`prepared` row authenticates the ordered pointers. The account transaction opens
and writes the existing publication, binding, revision and canonical protocol
state together. Readiness and publication ownership checks use the header. Exact
publication retries reopen the ordered bodies. Their total is bounded by the
same admitted fanout.

Accounts with only inline preparations keep their existing inactive envelope.
The first segmented write selects the new authenticated envelope in the same
transaction so previous inactive readers refuse at the account boundary. Later
compatible reads and writes preserve that envelope. The ordinary MWG5 format
keeps its existing writer and reader. The body pages require no new scheduler,
continuation, or independent authority. Standard Welcome retention still applies.

### Selected conversation migration

The host opens the active source or saved target for exact profile validation.
It rechecks the persisted source when relay discovery returns. A new target uses
the existing provisional group and journals the prepared Welcome with its
pending binding before publication. A reused target keeps the original Welcome
evidence. The existing migration reducers read the exact target test and source
settlement evidence and commit the binding through the same account transaction.
The ordinary scheduler already discovers the pending target routes. No new
record family, publication queue, or scheduler is needed.

### Final convergence operations

| Operation | Preparation and authority | Execution boundary |
| --- | --- | --- |
| Open the native convergence pass | Use the existing group ledger selector and sealed recovery proof. Verify each page against the current prefix and message identity index. Accumulate the native projection of proposal, commit and applicable application records. Keep original message bodies with the message ledger. | The selected page retains the existing proof-node, row and byte bounds. The native engine receives the complete ordered seed, including effective transaction-overlay rows. Frozen resolution verifies the original records before apply. |
| Apply the administrator Commit | The native reducer applies the selected result with the original proposal references. Selectors in the same transaction count effective rows by excluding the physical versions superseded by the overlay. If the physical mutation budget is exceeded, only unchanged proposal bodies with native-emitted `Processed` dispositions qualify for the existing ledger cutover. It records their exact original ordinals. | Authoritative states, outputs and custody remain behind the existing `ScopedAccount` commit. Committed proposal dispositions are immediately visible through the ledger. The existing scheduler materializes at most four bodies per cutover step. The genuine 65-proposal case covers a lost response, cold reopen, final rollback, identical redelivery and subsequent native chat. |
| Advance native convergence | The D1 lease still selects the group and the Durable Object still owns its durable frozen pass and exact inputs. The operation-scoped engine can take back its native speculative search from the same isolate when the source still matches. | On a native yield the live state is restored, the group can run again within the current lease, and its existing order moves behind older runnable work. Cold recovery may repeat discarded speculative probes before making further progress. Settlement of a frozen native pass schedules one cutoff check in a fresh scoped transaction because another admitted input can sit beyond its frozen membership. The native idle and parked paths end the recheck. The 65-commit fixture checks actual yields, restart, accumulated work and ordinary peer traffic. |

The intended release reports `nativeYieldProbes` only after a committed
`ConvergenceStep::Yielded`. The existing scheduler aggregate counts these
observations and records the highest accumulated probe count. The count is
diagnostic and carries no replay authority.

Both additions reuse existing durable records. The recovery checkpoint carries
bounded projections under the existing selected application-record ceiling. The
ordinary selector token and unrelated recovery proofs keep their small limits.
A multi-page native seed runs through scheduled recovery. Native scratch is process-local and
used only in the selected scheduler path. Hosted sizing and compatible-build
rollback while work is pending belong to Phase 3B.


### Phase 3B release and migration candidate

The compound removal path combines the existing convergence seed and terminal
ledger cutover. The native application drain selects eligible applications
and parked commit witnesses without materializing unrelated proposal bodies.
The local positive case consumes 129 proposals and retires 65 deferred inputs
with exact original identities, quota release, rollback, and cold reopen.
[Compound qualification](../probes/marmot-phase3/evidence/canonical-lifecycle.md#compound-native-removal-and-deferred-retirement)

| Operation | Preparation and authority | Qualified execution boundary |
| --- | --- | --- |
| Open an existing account in the compatible Worker | The release profile uses the same scoped provider, typed storage, and journal. Format and reader compatibility come from the authenticated account marker. | Local Workerd and disposable Cloudflare both reopened the latest MWIL authority using a distinct compatible build. The independently built MWG5 reader refused. The compatible rollback floor for an actual deployment remains a Phase 3C gate. |
| Prepare existing MWG5 storage for promotion | The existing activation grant binds the complete source revision and writer. The MWG5 head remains authoritative. Stage pages write the new live ledger, processed transport ownership, and applicable deferred data, then validate the exact staged rows. | The local fixture resumes after cold reopen and refuses missing staged rows on validation. The exact Linux release staged a 1,771,640-byte sealed source in 80 steps with an existing sealed native output, three unsettled publications, and deferred ingress. Each page still decodes the bounded MWG5 source. |
| Promote or abort migration | The source is rechecked before the visible transaction. Promotion attaches the prepared root, preserves the publication journal, archives the original source, and advances the same account head. Abort is fenced to the prepared revision and deletes up to 64 rows per step. | The local fixture checks stale rejection, bounded abort, repeated promotion refusal, native peer continuity and preservation of the prepared publication. In the hosted case the existing output and deferred input each settled once across two cold reopens. Four exact publication obligations settled after the budget refused a fifth. The refused alert and its push then settled. |

[Hosted measurements and reproduction](../probes/marmot-phase3/evidence/hosted-phase3b.md)
