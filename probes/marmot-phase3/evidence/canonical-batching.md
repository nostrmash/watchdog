# Inactive MWIL canonical batching and density checkpoint

The integrated implementation remains in draft [PR #192](https://github.com/nostrmash/watchdog/pull/192).
The maintenance base is `700513d20cf8ad2f9757c2a044022bd657c3f4cf`.
The previous independently reviewed implementation remains reproducible at
`9a30ff15830caae1ed27bb659aa1ade6e694cbb2`.

## Canonical replay

The independent baseline harness only adapted the synthetic test at
`af065595953e2235e5ab415ff917cb3cceae6392`, which retains the previous
implementation after the dependency-only merge from main. It used the
optimized selected-runtime bundle with WASM SHA-256
`dadfaf0a4db9403b9af6281426d61175c918dbd71c50c27b20e8197b1681e122`.

| Signed peer inputs | Signed transport bytes | Baseline result |
| ---: | ---: | --- |
| 32 small | 30,208 | Receipt committed and the epoch advanced |
| 64 small | 60,416 | Required 128-plus message mutations. The receipt rolled back |
| 65 small | 61,360 | Proof stopped at 64 matches. Retrying the continuation refused without writes |
| 32 larger | 542,208 | Proof stopped at nine matches because of bytes. Retrying the continuation refused without writes |

Every refused receipt preserved the committed epoch and revision. The prior
HTTP 200 proof responses did not settle the receipt. The 65-row first proof
visited eight selector nodes with zero writes. The 32-row byte case visited
four nodes with zero writes.

`canonical_receipt_drains_large_buffered_backlog` runs in the actual workerd
Durable Object with a pinned native SQLCipher peer. At the published MWIL v4
checkpoint [5004976](https://github.com/nostrmash/watchdog/commit/5004976b47f34e791ca64ee9068a359ef7123933),
the signed replay cases completed as follows.

| Signed inputs | Signed transport bytes | Committed batches | Largest output page | Peak sealed bytes read per batch |
| ---: | ---: | ---: | ---: | ---: |
| 32 small | 30,208 | 6 | 8 | 417,648 |
| 64 small | 60,416 | 10 | 8 | 499,020 |
| 65 small | 61,360 | 11 | 8 | 502,427 |
| 65 larger | 711,360 | 12 | 7 | 933,968 |
| 256 small | 241,664 | 34 | 8 | 680,284 |
| 1,024 small | 966,752 | 130 | 8 | 792,758 |
| 10 individually large | 742,800 | 12 | 1 | 654,324 |

The v4 artifact SHA-256 is
`546fb63865b02a283add671580f2b94475e5866cf57e5fff371a54ddf652d673`.
The tests check exact ordered decoded output, rollback at the receipt and
before the first page head update, process restart, duplicate request and
output response loss, independent second-group ingress and peer decryption
after the pass. The compact MWIL v5 runtime also defers fresh ordinary work
in the selected group during runnable replay. The actual signed transport
is retried after replay as ingress without advancing authority at the
earlier refusal. Existing exact publication retry and retired-operation
classification retain their established paths.

The compact v5 build at `44c5bba` reproduced the same 32 byte-heavy
signed inputs as the baseline. Its 542,208 B completed in 10 batches,
with at most four outputs, two retained anchors and 310,565 sealed bytes
read per batch. The 65-small-input case drained in 11 batches. The selected
group history fixture also exercised receipt continuation at 229 then 89
selector nodes before a single committed epoch advance.

## SQLite allocation

The [machine-readable profiles](sqlite-density.jsonl) include actual page
counts, SQLite freelist bytes, `dbstat` table and index allocation by page
type, and per-family record counts, sealed payload bytes and name bytes.
SQLite allocation based on total pages includes freelist bytes. Watchdog's
printed `databaseBytes` describes occupied pages. The one-shot synthetic
import commits its archived source and active representation in one
transaction, so it has no separately committed staging image to profile.
The compact models are independent offline backup copies with `VACUUM`.
The archive-free model omits the archive only in that measurement copy and
is never served. It describes page density, not a supported account format.

The four measured target families were the MDK payloads, authenticated
arrival selectors, native message identity tree and the processed transport
identity tree. The same compact codec also covers the small ingress identity
tree because it uses the identical node representation. For the 1,024
selected-message steady fixture, these four families fell from 3,257,690 to
1,316,787 sealed bytes. The archive remained around 663 KB sealed. The
ordinary table and its SQLite primary-key index remain unchanged. The SQLite
page profiler can attribute physical pages to the shared table and index.
Physical pages cannot be apportioned exactly among families sharing them.

The codec keeps the original encryption scope and the authenticated index
digests. A flag inside the encrypted record distinguishes compressed JSON
from plain JSON. Compression falls back to the original bytes if it offers
no savings. Query and replay budgets still count decoded sizes. Ledger
links verify the exact decoded length, and identity nodes keep the existing
16 KiB decoded cap. Unpatched workers use the previous inactive envelope
and refuse the v5 head. The ordinary MWG5 build retains its pinned,
unpatched dependencies and format.

The storage sweep used the same fixture construction at `146a9c2` and
`93560fa`. The latter contains compact encoding before the later replay
preflight and identity-node envelope correction. The synthetic identities
use different signed bytes between runs.

| Genuine history, selected + unrelated | MWG5 occupied | Prior MWIL occupied | Compact MWIL occupied | Compact MWIL vacuumed, with / without archive |
| --- | ---: | ---: | ---: | ---: |
| 256 + 256 | 454,656 B | 2,875,392 B | 1,679,360 B | 1,531,904 / 1,183,744 B |
| 1,024 + 0 | 774,144 B | 5,140,480 B | 2,899,968 B | 2,633,728 / 1,970,176 B |
| 0 + 1,024 | 761,856 B | 5,169,152 B | 2,891,776 B | 2,629,632 / 1,978,368 B |
| 1,536 + 0 | 1,089,536 B | 7,536,640 B | 4,100,096 B | 3,731,456 / 2,752,512 B |

Occupied pages fell by 42–46%. On the 1,024 selected fixture, the full
allocated file went from 5,771,264 B to 3,543,040 B. The table's overflow
pages fell from 1,339,392 B to 749,568 B. The SQLite primary-key index
stayed at 155,648 B. The archive's physical cost in the equivalent
vacuumed v5 copies was 663,552 B. Between 1,024 and 1,536 selected messages, the archive-free compact
copies added 1,528 B per additional genuine application input. This
local observation does not establish a production growth rate.

## Reproduction

Run these commands from a clean checkout of the desired candidate. Set
`WATCHDOG_PHASE3_MDK_SOURCE` to an exact local checkout of the pinned MDK
revision. The selected runner verifies the pin and takes patches from the
archived Watchdog revision. It uses npm's locked workerd package.

```sh
cargo test --locked --manifest-path crates/watchdog-marmot-worker/Cargo.toml \
  -p mdk-do-storage -p marmot-worker-runtime --lib

WATCHDOG_PHASE3_REPLAY_CASES='32:0 64:0 65:0 32:15000 65:7500 256:0 1024:0' \
  MARMOT_INTEROP_LIVE_HISTORY=1 MARMOT_INTEROP_SELECTOR_COLLISION=1 \
  MARMOT_INTEROP_INGRESS_FIFO=1 sh probes/marmot-phase3/run.sh workerd-selected

WATCHDOG_PHASE3_HISTORY_CASES='256:256 1024:0 0:1024 1536:0' \
  MARMOT_INTEROP_SQLITE_PROFILE=1 sh probes/marmot-phase3/run.sh workerd-selected
```

Local timing depends on the workerd build, fixture and concurrent CPU
load. Sealed application bytes exclude SQLite key and page overhead.
These measurements do not establish hosted latency, memory, quota or billing.

## Closure register

| Gate | State | Evidence or open requirement |
| --- | --- | --- |
| Buffered application replay after a local MLS publish receipt | PASS | Integrated signed-peer replay table above. The receipt and replay ownership commit in the same revision |
| General complete-result execution | BLOCKED | Complete same-epoch consumed proposals and staged Welcomes, convergence, replacement and terminal lifecycle need canonical bounded operations |
| Deferred initial quota | BLOCKED | Exact lengths come from authenticated metadata. The complete bounded record per group is still opened during initialization |
| Pending output | BLOCKED | Exact acknowledgement and paged projection remain qualified. Replay backpressure can read the authority pointer without opening the queue. The selected queue still has one physical body |
| D1 recovery, non-head duplicates and downstream response loss | BLOCKED | Adopt the pass through the existing host scheduler, retaining relay cursors until durable ownership and qualifying fair output settlement |
| Successive Replacement Welcome and consent | BLOCKED | Integrate active installation, effective supersession, exact refused repair and D1-owned rediscovery |
| Terminal removal and full-image lifecycle | BLOCKED | Bound collateral canonical writes, capture and full restore while preserving the authoritative visible transition |
| Migration, hosted bounds and distinct-build rollback | BLOCKED | Rehearse resumable conversion, resource and settlement limits, and current-state reopening by a distinct compatible build |
| Final Phase 3A and Phase 3B approval | NOT RUN | Both require the remaining runtime and qualification gates |
