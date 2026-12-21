#!/bin/sh
# Exercise committed candidate code against disposable local Durable Objects.
set -eu
probe=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
repo=$(git -C "$probe" rev-parse --show-toplevel)
candidate=$(git -C "$repo" rev-parse HEAD)
floor=853e094a074b9aff292900e2726ef879caf311c8
phase2a=9f746e1e162d3851a711b3b64612fd8afa2c45f5
scratch=$(mktemp -d "${TMPDIR:-/tmp}/watchdog-phase2b.XXXXXXXX")
trap 'rm -rf -- "$scratch"' EXIT
unset CLOUDFLARE_API_TOKEN CLOUDFLARE_ACCOUNT_ID CLOUDFLARE_API_KEY CLOUDFLARE_EMAIL CF_API_KEY CF_API_TOKEN MARMOT_STORAGE_KEY MARMOT_OPERATOR_TOKEN OPERATOR_TOKEN MARMOT_PHASE2A_LEGACY_WORKER MARMOT_PHASE2A_READER_WORKER MARMOT_HISTORY_READER_WORKER
unset MARMOT_INTEROP_HISTORY_FACTS MARMOT_INTEROP_MAX_LEGACY_HISTORY MARMOT_INTEROP_PRESSURE MARMOT_INTEROP_GRANULAR MARMOT_INTEROP_ADAPTIVE MARMOT_PHASE2A_ACTIVE MARMOT_PHASE2A_FIXTURE_BYTES
export WRANGLER_SEND_METRICS=false CLOUDFLARE_CF_FETCH_ENABLED=false CARGO_INCREMENTAL=0 NO_PROXY=127.0.0.1,localhost no_proxy=127.0.0.1,localhost
workspace=crates/watchdog-marmot-worker
mode=${1:-quick}
case "$mode" in quick|scale|rollback|max-legacy) ;; *) echo 'usage: run.sh [quick|scale|rollback|max-legacy]' >&2; exit 2 ;; esac
bundle() {
  destination=$1
  revision=$2
  if ! git -C "$repo" cat-file -e "$revision^{commit}" 2>/dev/null; then
    git -C "$repo" fetch --no-tags --depth=1 origin "$revision"
  fi
  mkdir "$destination"
  git -C "$repo" archive "$revision" | tar -xf - -C "$destination"
  npm ci --no-audit --no-fund --prefix "$destination/$workspace/worker"
  sh "$destination/$workspace/worker/build-release.sh"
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
    MARMOT_INTEROP_GRANULAR=1 MARMOT_INTEROP_ADAPTIVE=1 qualify autonomous_delivery_discovers_tokens_and_publishes_the_trigger
    ;;
  scale)
    MARMOT_INTEROP_HISTORY_FACTS=100000 qualify adaptive_history_scales_and_fails_closed_in_workerd
    ;;
  max-legacy)
    MARMOT_INTEROP_MAX_LEGACY_HISTORY=1 qualify bounded_legacy_history_conversion_resumes_in_workerd
    ;;
  rollback)
    bundle "$scratch/reader" "$floor"
    bundle "$scratch/phase2a" "$phase2a"
    export MARMOT_HISTORY_READER_WORKER="$scratch/reader/$workspace/worker"
    export MARMOT_PHASE2A_READER_WORKER="$scratch/phase2a/$workspace/worker"
    qualify granular_publications_migrate_and_commit_canonical_receipts
    MARMOT_INTEROP_GRANULAR=1 MARMOT_INTEROP_ADAPTIVE=1 qualify autonomous_delivery_discovers_tokens_and_publishes_the_trigger
    ;;
esac
