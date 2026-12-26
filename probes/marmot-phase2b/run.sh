#!/bin/sh
# Exercise committed candidate code against disposable local Durable Objects.
set -eu
probe=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
repo=$(git -C "$probe" rev-parse --show-toplevel)
candidate=$(git -C "$repo" rev-parse HEAD)
floor=853e094a074b9aff292900e2726ef879caf311c8
segmented_floor=e80af21bd98bb7fa8a53f1340c144dbfde91dd63
phase2a=9f746e1e162d3851a711b3b64612fd8afa2c45f5
scratch=$(mktemp -d "${TMPDIR:-/tmp}/watchdog-phase2b.XXXXXXXX")
trap 'rm -rf -- "$scratch"' EXIT
unset CLOUDFLARE_API_TOKEN CLOUDFLARE_ACCOUNT_ID CLOUDFLARE_API_KEY CLOUDFLARE_EMAIL CF_API_KEY CF_API_TOKEN MARMOT_STORAGE_KEY MARMOT_OPERATOR_TOKEN OPERATOR_TOKEN MARMOT_PHASE2A_LEGACY_WORKER MARMOT_PHASE2A_READER_WORKER MARMOT_HISTORY_READER_WORKER MARMOT_EXPERIMENTAL_MWG5_READER_WORKER
unset MARMOT_INTEROP_HISTORY_FACTS MARMOT_INTEROP_MAX_LEGACY_HISTORY MARMOT_INTEROP_PRESSURE MARMOT_INTEROP_GRANULAR MARMOT_INTEROP_ADAPTIVE MARMOT_PHASE2A_ACTIVE MARMOT_PHASE2A_FIXTURE_BYTES
unset MARMOT_INTEROP_COMBINED_LEGACY MARMOT_INTEROP_LAYOUT MARMOT_INTEROP_ROW_ENVELOPE MARMOT_ISOLATED_QUALIFICATION_URL MARMOT_ISOLATED_QUALIFICATION_TOKEN
unset MARMOT_INTEROP_OVERSIZED_LEGACY_RECEIPT MARMOT_INTEROP_SEGMENTED_ROLLBACK
unset MARMOT_INTEROP_INDEXED_LARGE MARMOT_INTEROP_INDEXED_COMBINED MARMOT_INTEROP_INDEXED_AUTONOMOUS
unset MARMOT_INTEROP_INDEXED_COMBINED_RECEIPT MARMOT_INTEROP_INDEXED_PROTOCOL_LOAD
unset MARMOT_INTEROP_INDEXED_WELCOMES MARMOT_INTEROP_M01_EXTENDED MARMOT_INTEROP_COMBINED_PRESSURE
unset MARMOT_INTEROP_INDEXED_EXTENDED MARMOT_INTEROP_OUTCOME_COMBINED MARMOT_INTEROP_OUTCOME_AUTONOMOUS
export WRANGLER_SEND_METRICS=false CLOUDFLARE_CF_FETCH_ENABLED=false CARGO_INCREMENTAL=0 NO_PROXY=127.0.0.1,localhost no_proxy=127.0.0.1,localhost
workspace=crates/watchdog-marmot-worker
mode=${1:-quick}
case "$mode" in quick|scale|layout|rollback|rollback-segmented|rollback-indexed|rollback-outcome|max-legacy|combined|indexed-combined|outcome-combined|row-envelope|indexed-large|indexed-extended|indexed-autonomous|push-lifecycle|combined-pressure) ;; *) echo 'usage: run.sh [quick|scale|layout|rollback|rollback-segmented|rollback-indexed|rollback-outcome|max-legacy|combined|indexed-combined|outcome-combined|row-envelope|indexed-large|indexed-extended|indexed-autonomous|push-lifecycle|combined-pressure]' >&2; exit 2 ;; esac
if [ "$mode" = rollback-segmented ]; then
  phase2a=$floor
  floor=$segmented_floor
fi
if [ "$mode" = rollback-outcome ]; then
  phase2a=fd9fbb44a74d7e2ef8ec78b350f138dc9ee44177
  experimental=9e6bb212bf8a826e965a799e4bacf4fdf9c1829a
  floor=${MARMOT_COMPATIBLE_READER_REVISION:-80f153243f833ff2f1e17d1d614c226bf844c78a}
  if [ "$candidate" = "$floor" ]; then
    echo 'The compatible rollback rehearsal requires a distinct reader revision.' >&2
    exit 2
  fi
fi
if [ "$mode" = rollback-indexed ]; then
  phase2a=b12f4d125c8bcc360a4f263a43c2f79c459617e0
  floor=a7548a83867e3e748c861beda36a9ad3ab322f78
fi
bundle() {
  destination=$1
  revision=$2
  if ! git -C "$repo" cat-file -e "$revision^{commit}" 2>/dev/null; then
    git -C "$repo" fetch --no-tags --depth=1 origin "$revision"
  fi
  mkdir "$destination"
  git -C "$repo" archive "$revision" | tar -xf - -C "$destination"
  npm ci --no-audit --no-fund --prefix "$destination/$workspace/worker"
  # Separate target directories prevent Cargo from reusing a path dependency
  # compiled from a different revision with the same package version.
  CARGO_TARGET_DIR="$destination/.qualification-target" sh "$destination/$workspace/worker/build-release.sh"
  rm -rf -- "$destination/.qualification-target"
}
qualify() {
  log="$scratch/$1.log"
  cargo test --manifest-path "$workspace/Cargo.toml" --locked --release \
    -p marmot-worker-interop --test workerd_conversation "$1" -- \
    --ignored --exact --nocapture --test-threads=1 > "$log" 2>&1 || { cat "$log"; exit 1; }
  cat "$log"
  grep -Fx 'running 1 test' "$log" > /dev/null
  grep -F 'test result: ok. 1 passed; 0 failed' "$log" > /dev/null
}
printf 'candidate=%s mode=%s readerFloor=%s phase2a=%s\n' "$candidate" "$mode" "$floor" "$phase2a"
uname -sm
rustc -Vv
node --version
worker-build --version
bundle "$scratch/candidate" "$candidate"
cd "$scratch/candidate"
case "$mode" in
  quick)
    qualify adaptive_history_scales_and_fails_closed_in_workerd
    qualify bounded_legacy_history_conversion_resumes_in_workerd
    MARMOT_INTEROP_PRESSURE=1 qualify granular_publications_migrate_and_commit_canonical_receipts
    qualify long_lived_attempts_settle_without_a_single_receipt_blob
    qualify indexed_chat_attempts_append_and_settle_without_a_history_scan
    qualify outcome_format_preserves_multiple_settlements_under_admission_pressure
    qualify indexed_attempt_archive_is_anchored_to_the_retired_fact
    MARMOT_INTEROP_OVERSIZED_LEGACY_RECEIPT=1 qualify long_lived_attempts_settle_without_a_single_receipt_blob
    qualify persistence_activation_is_fenced_and_default_disabled
    qualify alternate_admission_routes_cannot_bypass_settlement_reserve
    MARMOT_INTEROP_GRANULAR=1 MARMOT_INTEROP_ADAPTIVE=1 MARMOT_INTEROP_OUTCOME_AUTONOMOUS=1 qualify autonomous_delivery_discovers_tokens_and_publishes_the_trigger
    ;;
  scale)
    MARMOT_INTEROP_HISTORY_FACTS=100000 qualify adaptive_history_scales_and_fails_closed_in_workerd
    ;;
  layout)
    MARMOT_INTEROP_LAYOUT=1 MARMOT_INTEROP_HISTORY_FACTS=10000 qualify adaptive_history_scales_and_fails_closed_in_workerd
    ;;
  max-legacy)
    MARMOT_INTEROP_MAX_LEGACY_HISTORY=1 qualify bounded_legacy_history_conversion_resumes_in_workerd
    ;;
  combined|indexed-combined|outcome-combined)
    if [ "$mode" = indexed-combined ]; then export MARMOT_INTEROP_INDEXED_COMBINED=1; fi
    if [ "$mode" = outcome-combined ]; then export MARMOT_INTEROP_OUTCOME_COMBINED=1; fi
    MARMOT_PHASE2A_ACTIVE=20 MARMOT_PHASE2A_FIXTURE_BYTES=1300000 MARMOT_INTEROP_COMBINED_LEGACY=1 \
      qualify granular_publications_migrate_and_commit_canonical_receipts
    ;;
  row-envelope)
    MARMOT_INTEROP_ROW_ENVELOPE=1 qualify long_lived_attempts_settle_without_a_single_receipt_blob
    ;;
  indexed-large)
    MARMOT_INTEROP_INDEXED_LARGE=1 \
      qualify indexed_chat_attempts_append_and_settle_without_a_history_scan
    ;;
  indexed-extended)
    MARMOT_INTEROP_INDEXED_EXTENDED=1 \
      qualify indexed_chat_attempts_append_and_settle_without_a_history_scan
    ;;
  indexed-autonomous)
    MARMOT_INTEROP_GRANULAR=1 MARMOT_INTEROP_ADAPTIVE=1 MARMOT_INTEROP_INDEXED_AUTONOMOUS=1 \
      qualify autonomous_delivery_discovers_tokens_and_publishes_the_trigger
    ;;
  push-lifecycle)
    MARMOT_INTEROP_GRANULAR=1 MARMOT_INTEROP_ADAPTIVE=1 MARMOT_INTEROP_OUTCOME_AUTONOMOUS=1 MARMOT_INTEROP_M01_EXTENDED=1 qualify autonomous_delivery_discovers_tokens_and_publishes_the_trigger
    ;;
  combined-pressure)
    MARMOT_INTEROP_COMBINED_PRESSURE=1 qualify outcome_format_preserves_multiple_settlements_under_admission_pressure
    ;;
  rollback)
    bundle "$scratch/reader" "$floor"
    bundle "$scratch/phase2a" "$phase2a"
    export MARMOT_HISTORY_READER_WORKER="$scratch/reader/$workspace/worker"
    export MARMOT_PHASE2A_READER_WORKER="$scratch/phase2a/$workspace/worker"
    qualify granular_publications_migrate_and_commit_canonical_receipts
    MARMOT_INTEROP_GRANULAR=1 MARMOT_INTEROP_ADAPTIVE=1 qualify autonomous_delivery_discovers_tokens_and_publishes_the_trigger
    ;;
  rollback-segmented)
    bundle "$scratch/reader" "$floor"
    bundle "$scratch/older" "$phase2a"
    MARMOT_INTEROP_SEGMENTED_ROLLBACK=1 MARMOT_HISTORY_READER_WORKER="$scratch/reader/$workspace/worker" \
      MARMOT_PHASE2A_READER_WORKER="$scratch/older/$workspace/worker" \
      qualify granular_publications_migrate_and_commit_canonical_receipts
    ;;
  rollback-outcome)
    bundle "$scratch/reader" "$floor"
    bundle "$scratch/older" "$phase2a"
    bundle "$scratch/experimental" "$experimental"
    MARMOT_HISTORY_READER_WORKER="$scratch/reader/$workspace/worker" \
      MARMOT_PHASE2A_READER_WORKER="$scratch/older/$workspace/worker" \
      MARMOT_EXPERIMENTAL_MWG5_READER_WORKER="$scratch/experimental/$workspace/worker" \
      qualify outcome_format_preserves_multiple_settlements_under_admission_pressure
    MARMOT_HISTORY_READER_WORKER="$scratch/reader/$workspace/worker" \
      qualify journal_pressure_transfers_attempt_archive_without_hydrating_it
    ;;
  rollback-indexed)
    bundle "$scratch/reader" "$floor"
    bundle "$scratch/older" "$phase2a"
    MARMOT_INTEROP_INDEXED_COMBINED=1 MARMOT_INTEROP_COMBINED_LEGACY=1 MARMOT_PHASE2A_ACTIVE=20 \
      MARMOT_PHASE2A_FIXTURE_BYTES=1300000 MARMOT_HISTORY_READER_WORKER="$scratch/reader/$workspace/worker" \
      MARMOT_PHASE2A_READER_WORKER="$scratch/older/$workspace/worker" \
      qualify granular_publications_migrate_and_commit_canonical_receipts
    ;;
esac
