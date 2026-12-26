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
git -C "$repo" archive "$baseline" | tar -xf - -C "$scratch"
cd "$scratch"
printf 'baseline=%s\n' "$baseline"
uname -s -m
node --version
python3 --version
worker-build --version
rustc -Vv
python3 "$fixtures/install.py"
workspace=crates/watchdog-marmot-worker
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
