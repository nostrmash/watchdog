#!/bin/sh
# Build and test a synthetic experiment in an archive. All endpoints are local.
set -eu
fixtures=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
repo=$(git -C "$fixtures" rev-parse --show-toplevel)
baseline=09cb6818f57367d7902c38e929687cafaeb6b5b0
if ! git -C "$repo" cat-file -e "$baseline^{commit}" 2>/dev/null; then
  git -C "$repo" fetch --no-tags --depth=1 https://github.com/nostrmash/watchdog.git "$baseline"
fi
scratch=$(mktemp -d "${TMPDIR:-/tmp}/watchdog-records.XXXXXXXX")
trap 'rm -rf -- "$scratch"' EXIT
unset CLOUDFLARE_API_TOKEN CLOUDFLARE_ACCOUNT_ID CLOUDFLARE_API_KEY CLOUDFLARE_EMAIL CF_API_TOKEN CF_ACCOUNT_ID MARMOT_STORAGE_KEY MARMOT_OPERATOR_TOKEN OPERATOR_TOKEN
export WRANGLER_SEND_METRICS=false CARGO_INCREMENTAL=0
export NO_PROXY=127.0.0.1,localhost no_proxy=127.0.0.1,localhost
mkdir "$scratch/candidate"
git -C "$repo" archive "$baseline" | tar -xf - -C "$scratch/candidate"
cd "$scratch/candidate"
printf 'baseline=%s\n' "$baseline"
uname -s -m
node --version
python3 --version
worker-build --version
rustc -Vv
python3 "$fixtures/install.py"
workspace=crates/watchdog-marmot-worker
mode=${1:-workerd}
if [ "$mode" = native-query-experiment ]; then
  mdk_pin=ca52a04718628f08ed76b777df9c444594074182
  mdk_source=${WATCHDOG_PHASE3_MDK_SOURCE:?Point to a local checkout of the exact pinned MDK revision}
  test "$(git -C "$mdk_source" rev-parse HEAD)" = "$mdk_pin"
  mkdir ../.phase3-mdk
  git -C "$mdk_source" archive "$mdk_pin" | tar -xf - -C ../.phase3-mdk
  git -C ../.phase3-mdk apply "$fixtures/cold-hydration.patch"
  cp "$workspace/Cargo.lock" "$workspace/Cargo.lock.baseline"
  cat >> "$workspace/Cargo.toml" <<'PATCH'

# This source experiment is installed only in the temporary archive.
[patch."https://github.com/marmot-protocol/mdk"]
cgka-engine = { path = "../../../.phase3-mdk/crates/cgka-engine" }
cgka-traits = { path = "../../../.phase3-mdk/crates/traits" }
fs-private = { path = "../../../.phase3-mdk/crates/fs-private" }
marmot-forensics = { path = "../../../.phase3-mdk/crates/marmot-forensics" }
media-store = { path = "../../../.phase3-mdk/crates/media-store" }
storage-sqlite = { path = "../../../.phase3-mdk/crates/storage-sqlite" }
transport-nostr-peeler = { path = "../../../.phase3-mdk/crates/transport-nostr-peeler" }
PATCH
  cargo update --offline --manifest-path "$workspace/Cargo.toml" -p cgka-engine
  python3 "$fixtures/verify-experiment-lock.py" "$workspace/Cargo.lock.baseline" "$workspace/Cargo.lock"
  mode=native
fi
case "$mode" in
  native)
    cargo test --manifest-path "$workspace/Cargo.toml" --locked --release \
      -p marmot-worker-interop --test workerd_conversation \
      pinned_native_history_lookups_and_chat_beyond_snapshot_limit \
      -- --exact --nocapture --test-threads=1
    exit
    ;;
  workerd) ;;
  *) printf 'usage: %s [native|native-query-experiment|workerd]\n' "$0" >&2; exit 2 ;;
esac
if [ -n "${WATCHDOG_PHASE3_NODE_MODULES:-}" ]; then
  ln -s "$WATCHDOG_PHASE3_NODE_MODULES" "$workspace/worker/node_modules"
else
  npm ci --no-audit --no-fund --prefix "$workspace/worker"
fi
node -e 'const p=require("./crates/watchdog-marmot-worker/worker/package-lock.json"); for (const n of ["wrangler", "workerd"]) console.log(`${n}=${p.packages[`node_modules/${n}`].version}`)'
sh "$workspace/worker/build-release.sh"
cargo test --manifest-path "$workspace/Cargo.toml" --locked --release \
  -p marmot-worker-interop --test workerd_conversation \
  granular_records_in_workerd_survive_restart_and_reject_corruption \
  -- --ignored --exact --nocapture --test-threads=1
