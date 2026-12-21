# Marmot Phase 2B reader and activation qualification

The production legacy envelope remains 1,500,000 sealed bytes. Phase 2B adds an adaptive authenticated history and an encrypted, ordered attempt representation in the existing project Durable Object. The operator path is disabled by default. Local diagnostic and fault-injection commands have a separate loopback guard.

## Reader compatibility

| Build                                                                  | Legacy `MWDO`    | Granular `MWGP`                            | Adaptive `MWG2`                                                                 | Adaptive with paged attempts `MWG3`                                                   |
| ---------------------------------------------------------------------- | ---------------- | ------------------------------------------ | ------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------- |
| Original `4fd398aacddc124ace21fbe46b2efd8f1baabfd0`                    | Reads and writes | Rejected in the Phase 2A workerd rehearsal | Unsupported                                                                     | Unsupported                                                                           |
| Integrated #181, main merge `4954d915070a805d69b8d9194a54d7896ab57d54` | Reads and writes | Reads and writes                           | Rejected by the same Phase 2A reader lineage                                    | Unsupported                                                                           |
| Historical local floor `853e094a074b9aff292900e2726ef879caf311c8`      | Reads and writes | Reads and writes                           | Reopened current state and accepted a native peer message in the advanced epoch | Unsupported                                                                           |
| Phase 2B closure candidate                                             | Reads and writes | Reads and writes                           | Reads and writes                                                                | Supported by the candidate, pending a distinct deployable reader and writer rehearsal |

The `MWG3` marker protects the new receipt representation from readers that only understand `MWG2`. Its authenticated head requires both the adaptive history descriptor and the segmented-attempts flag. Only the authenticated active representation may be opened. Legacy copies and staged generations never act as alternate writable authorities. #181 is insufficient as a rollback target after adaptive history promotion. The earlier distinct-build rehearsal establishes `MWG2` compatibility only.

## Storage and transaction contract

`marmot_granular` has one `WITHOUT ROWID` primary key on `(generation, family, name)`. The authority row binds account, project, revision, generation and format. The adaptive descriptor contains a root pointer and aggregate counters. Each pointer binds the exact ciphertext digest, version and length. AEAD binds project, account, family, generation, logical identity and record revision. SQL exposes family, generation, exact historical operation ID as in legacy, route prefix, account-scoped publication and attempt keys, revision and size. Payload, credentials, retry events and recipients remain encrypted. Off-path corruption requires a lookup or a scrub for that scope.

An authenticated history lookup opens a single route through sorted bounded prefix pages and verifies the exact fact and original payload binding. Leaves hold 16 identities, branch fanout is at most 17, page plaintext is at most 12 KiB, fact plaintext at most 64 KiB, and the authority head is at most 4 KiB before sealing. A keyed route with an exact-ID suffix distinguishes controlled collisions. The maximum route is 321 characters. Selected-scope absence rejects an orphan row for the queried identity. Retirement writes the exact fact, page changes, live publication changes, protocol changes when necessary, and the head CAS in one synchronous transaction.

In `MWG3`, the mutable receipt links to an authenticated ordered attempt tree with 16 entries per leaf and a fixed maximum branch depth. Every old attempt remains recoverable in insertion order. A small encrypted index maps an attempt ID to a candidate position. A point update verifies that position and exact attempt ID through the authenticated root. A missing hint cannot authorize absence. The eligible positive chat receipt path updates one leaf, its ancestors, the receipt, its directory page and the head. It preserves the immutable prepared material and performs zero protocol reads or writes. The canonical paths for new attempt calculation, some duplicate or uncertain outcomes, Welcome, push and combined protocol operations may still hydrate the full attempt evidence. The archived root preserves attempt evidence after retirement. General bounded hydration across all of these paths remains an activation gate.

In granular adaptive mode, admission compares the candidate journal identities with the authenticated committed directory, using the normalized operation actually prepared by the runtime. Conversation establishment, migration Welcome, roster and derived migration-test operations go through this path. An exact retry or existing operation remains distinct from fresh admission. The canonical repair KeyPackage has a distinct durable identity. SQLite transaction rollback preserves protocol state, revision, history and prepared ciphertext if elective admission is denied. Relay effects may follow the authoritative commit only.

## Resource evidence and proposed limits

The [actual 100,000-fact local workerd fixture](../probes/marmot-phase2b/history-workerd-853e094.json) crossed the frozen-bucket limit at 55,350 facts in the comparison. The adaptive case used about 130.13 MB sealed and 506.99 MB as reported by SQLite. The sampled positive proof used at most eight application-record reads. A 1,958-byte root and 1,201-byte head served the last measured batch. Approximate planning on that same distribution, excluding other state and staging, is 0.34 MB for 67 facts, 50.7 MB for 10,000, 507 MB for 100,000, 2.53 GB for 500,000 and 5.07 GB for one million. Only the 100,000 case was measured in that run. Use `run.sh layout` to compare workerd-reported size, sealed family payload, native SQLite page classes and reusable pages on a stopped synthetic fixture. SQLite-reported size, native file allocation, reusable pages and billed usage have different semantics.

The provisional activation policy uses candidate SQLite size plus a shared allowance for two protocol envelopes and authority overhead, and a per-unresolved-operation allowance for receipt, index, retirement and worst-case history writes. It currently estimates 3,808,192 shared bytes and 4,761,530 bytes per unresolved publication. A real 15 MB local policy test exercises denial while confirmations and inbound progress can commit. That is a logical allocation check. Net growth, resident execution cost, long-lived receipt append amplification and multiple simultaneous settlement obligations still need a production envelope. There is no approved production budget. Retry material remains available when SQLite rejects a transaction. Provider error text is best-effort diagnostic information.

Daily rollups reuse the transport health projection. There are at most 90 UTC days, each with first, last, minimum, maximum, peak debt, revision range and observation count. Forecasts use a contiguous 28-day comparable series and endpoint medians. A change to format, generation or envelope starts a new series. Invalid or stale observations suppress the forecast. Keep protocol, receipts, publication preparation, history, reserve and SQLite values distinct. Rejection diagnostics are best effort and can have gaps. See the [capacity observability contract](marmot-capacity-observability.md).

[Cloudflare documents](https://developers.cloudflare.com/durable-objects/platform/limits/) an 8 MB row, BLOB or string limit and a 10 GB SQLite Durable Object limit. Watchdog's provisional 1.9 MB sealed protocol envelope is an inactive application limit. A platform row acceptance test cannot establish decoded WASM memory, CPU or safe transaction size. The [SQLite API](https://developers.cloudflare.com/durable-objects/api/sqlite-storage-api/#transactionsync) provides synchronous transactional rollback on an exception. Local injected failures and stopped workerd processes cover defined transaction boundaries. Arbitrary hosted isolate termination, full-quota behavior, billing and peak isolate memory remain separate evidence requirements. [Cloudflare pricing](https://developers.cloudflare.com/durable-objects/platform/pricing/#sqlite-storage-backend).

## Qualification commands

Run from the candidate revision with the pinned Rust and JS tooling. Each local run archives the exact candidate into a scratch directory with test credentials and asserts that each requested test ran. Capture the aggregate output before the scratch directory is removed.

```sh
sh probes/marmot-phase2b/run.sh quick
sh probes/marmot-phase2b/run.sh combined
sh probes/marmot-phase2b/run.sh scale
sh probes/marmot-phase2b/run.sh layout
sh probes/marmot-phase2b/run.sh max-legacy
sh probes/marmot-phase2b/run.sh rollback
```

The earlier [65,536-fact workerd conversion](../probes/marmot-phase2b/maximum-legacy-workerd-b2ea30f.json) took 119.4 s with a small protocol fixture. The `combined` workload uses two real MLS groups, outstanding Welcome and self-update operations, a near-capacity protocol, and all 256 legacy history buckets. Legacy history validation now verifies the authenticated staging commitment plus source writer, revision and floors without reading the protocol BLOB. Final promotion reopens and checks the exact source digest, staged equivalence, validated inventory and the authoritative CAS. The adaptive conversion import and validation use bounded progress and reject drift in the history source.

`sh probes/marmot-phase2b/hosted.sh /path/to/aggregate-output` uses separately generated credentials and a disposable Worker and SQLite class. It requires the already built exact candidate bundle, an authorized Cloudflare account with workers.dev, and spending approval. It has no production bindings or real relay, uses a 1,500 ms CPU limit and deletes its disposable resources. Transport latency includes the client and network. The optional `MARMOT_INTEROP_ROW_ENVELOPE=1` probe is a separate outcome from the receipt run.

## Owner-approved one-account activation

The following sequence becomes operational only after an exact compatible reader is deployed and verified, the writer and rollback artifacts support every intended marker, the accepted budget and qualifications are recorded, and the owner explicitly approves the selected production account. Choose the account using current readiness, obligations, independent fallback, authoritative format and headroom. SmartFlowSocial is the initial candidate only while the observed relative risk remains lower. Keep the second account out of scope.

1. Record the deployed Git SHA and Worker version, rollback build and version, account public identity, source generation and revision, fallback readiness, protocol and history sizes, pending operation count and age, budget, migration headroom and approval reference. Resolve active notification incidents first. Keep activation bindings absent until this gate passes. After approval, set the purpose-specific token, single project and approved bytes on the compatible application release through the existing protected release procedure. Never turn on the loopback test flag in production.
2. Use the existing operator credential **and** the separate purpose-specific token on `POST /v1/marmot/persistence-activation`. Send exactly the following fields as JSON, taking public account identity and revisions from fresh authenticated readiness. Pass the credentials from protected storage without placing them on a command line or in the audit record.

```json
{
  "project": "APPROVED_PROJECT",
  "accountHex": "VERIFIED_ACCOUNT_PUBLIC_KEY",
  "expectedGeneration": 0,
  "expectedRevision": 123,
  "source": "MWDO",
  "target": "MWGP",
  "action": "preflight",
  "approvalId": "RECORDED_APPROVAL"
}
```

3. Require `withinBudget: true`. Run `stage`, then `validate` until `historyReady`, then explicitly request `promote`. On ambiguous response, inspect the current marker and revision before another action. Every step fences the source marker, generation and revision. Staging is idempotent on an unchanged source. For source drift, stop promotion. Re-run preflight and `abort` against the fresh source fence until the inactive copy is gone, then restart in a quiet window. The live authority continues serving until promotion.
4. Check the `MWGP` authoritative revision and exact retry evidence. Start a new plan with that revision, generation `1`, source `MWGP` and target `MWG3`. Run preflight, then bounded `stage` calls through import and exact validation until `ready: true`. Repeat preflight and separately request `promote`. Retirement changes the source history commitment and can require a controlled quiet window. Use an audited pause and existing fallback when the source cannot stabilize. The provisional staging allowance is 8,192 bytes per retired fact for adaptive conversion, plus current storage and settlement allowance. Verify measurements and budget for the actual account before using it.
5. Reopen through the deployed compatible reader. Check account and group identity, committed revision, retry material, historical membership and absence, incoming/outgoing peer exchange, push and fallback, reconciliation, scheduler and readiness. Observe relevant normal cycles. Retain the approved evidence, then disable the purpose-specific deployment bindings through the protected rollout procedure.
6. Pause on scope, format, identity or revision drift, unexplained retry or replay changes, integrity errors, loss of a configured fallback, abnormal debt, breached reserve, resource behavior outside the qualified envelope or delivery regression. Before promotion the old authority stays live. After promotion stop further migration and use the exact compatible application rollback build against **current** committed state.

Legacy publication and history copies are retained. The bounded abort paths may remove inactive staging while checking active authority. Deletion of a superseded copy after production conversion requires separate authorization, verified equivalence of every historical fact and proof that the deployed rollback floor does not need the copy. Never restore a pre-migration snapshot after an account has advanced. A restored older database can authenticate internally. Administrative restoration requires an operational hold, independent freshness evidence and reconciliation of externalized operations before the protocol writer resumes.

## Release gates

Close Phase 2A only against the integrated CI run that explicitly invokes the focused granular and migrated autonomous workloads. Phase 2B activation still requires a distinct deployed `MWG3` rollback floor, bounded attempt processing for every mandatory route, maximum legitimate legacy-publication preflight and adoption criteria, a realistic multi-obligation settlement budget and a qualified production WASM protocol envelope. Hosted synthetic receipt evidence does not establish those gates. An owner approval request follows completion of the gates. The adaptive history retains all retired facts, and this work adds no historical MDK deletion. Scheduler fairness and exact-ID rediscovery past an advanced transport cursor remain later programme gates.
