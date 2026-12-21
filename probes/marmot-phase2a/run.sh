#!/bin/sh
# Test the exact committed candidate with loopback-only Wrangler and synthetic state.
set -eu
probe=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
repo=$(git -C "$probe" rev-parse --show-toplevel)
revision=$(git -C "$repo" rev-parse HEAD)
baseline=4fd398aacddc124ace21fbe46b2efd8f1baabfd0
scratch=$(mktemp -d "${TMPDIR:-/tmp}/watchdog-phase2a.XXXXXXXX")
trap 'rm -rf -- "$scratch"' EXIT
unset CLOUDFLARE_API_TOKEN CLOUDFLARE_ACCOUNT_ID CLOUDFLARE_API_KEY CLOUDFLARE_EMAIL CF_API_KEY CF_API_TOKEN MARMOT_STORAGE_KEY MARMOT_OPERATOR_TOKEN OPERATOR_TOKEN MARMOT_PHASE2A_LEGACY_WORKER
export WRANGLER_SEND_METRICS=false CARGO_INCREMENTAL=0 NO_PROXY=127.0.0.1,localhost no_proxy=127.0.0.1,localhost
workspace=crates/watchdog-marmot-worker
mode=${1:-quick}
case "$mode" in quick|extended) ;; *) echo 'usage: run.sh [quick|extended]' >&2; exit 2 ;; esac
printf 'candidate=%s baseline=%s mode=%s\n' "$revision" "$baseline" "$mode"
uname -sm
rustc -Vv
node --version
worker-build --version
mkdir "$scratch/candidate"
git -C "$repo" archive "$revision" | tar -xf - -C "$scratch/candidate"
cd "$scratch/candidate"
npm ci --no-audit --no-fund --prefix "$workspace/worker"
sh "$workspace/worker/build-release.sh"
qualify() {
  cargo test --manifest-path "$workspace/Cargo.toml" --locked --release \
    -p marmot-worker-interop --test workerd_conversation "$1" -- --ignored --exact --nocapture --test-threads=1
}
if [ "$mode" = quick ]; then
  qualify granular_publications_migrate_and_commit_canonical_receipts
else
  if ! git -C "$repo" cat-file -e "$baseline^{commit}" 2>/dev/null; then
    git -C "$repo" fetch --no-tags --depth=1 https://github.com/nostrmash/watchdog.git "$baseline"
  fi
  mkdir "$scratch/baseline"
  git -C "$repo" archive "$baseline" | tar -xf - -C "$scratch/baseline"
  export MARMOT_PHASE2A_LEGACY_WORKER="$scratch/baseline/$workspace/worker"
  npm ci --no-audit --no-fund --prefix "$MARMOT_PHASE2A_LEGACY_WORKER"
  sh "$MARMOT_PHASE2A_LEGACY_WORKER/build-release.sh"
  unset MARMOT_PHASE2A_ACTIVE MARMOT_PHASE2A_FIXTURE_BYTES
  (MARMOT_PHASE2A_ACTIVE=124 qualify granular_publications_migrate_and_commit_canonical_receipts)
  for bytes in 875000 1220000; do
    (MARMOT_PHASE2A_FIXTURE_BYTES=$bytes qualify granular_publications_migrate_and_commit_canonical_receipts)
  done
  (MARMOT_PHASE2A_ACTIVE=124 MARMOT_PHASE2A_FIXTURE_BYTES=875000 qualify granular_publications_migrate_and_commit_canonical_receipts)
  MARMOT_INTEROP_GRANULAR=1 qualify autonomous_delivery_discovers_tokens_and_publishes_the_trigger
fi
