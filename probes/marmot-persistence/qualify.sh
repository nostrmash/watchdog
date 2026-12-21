#!/bin/sh
# Use a tracked-source archive and local-only fixtures. This script never deploys.
set -eu

probe=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
repo=$(git -C "$probe" rev-parse --show-toplevel)
baseline=4fd398aacddc124ace21fbe46b2efd8f1baabfd0
mode=${1:-protocol}
if [ "$#" -gt 2 ]; then
  echo "usage: $0 [protocol|ceiling|codec|space] [output-directory]" >&2
  exit 2
fi
if [ "$#" -eq 2 ]; then
  mkdir -p "$2"
  report=$(CDPATH= cd -- "$2" && pwd)
  exec > "$report/$mode.log" 2>&1
fi
if ! git -C "$repo" cat-file -e "$baseline^{commit}" 2>/dev/null; then
  git -C "$repo" fetch --no-tags --depth=1 https://github.com/nostrmash/watchdog.git "$baseline"
fi
# The local fixture config and relay never use a real account binding.
unset CLOUDFLARE_API_TOKEN CLOUDFLARE_ACCOUNT_ID CLOUDFLARE_API_KEY CLOUDFLARE_EMAIL
unset CF_API_TOKEN CF_API_KEY WRANGLER_API_TOKEN WRANGLER_HYPERDRIVE_LOCAL_CONNECTION_STRING_DB
printf 'fixture=%s baseline=%s\n' "$mode" "$baseline"
uname -sm
rustc -V
node -v
npm -v
python3 --version
case "$mode" in
  protocol|ceiling|codec|space) ;;
  *) echo "usage: $0 [protocol|ceiling|codec|space]" >&2; exit 2 ;;
esac
scratch=$(mktemp -d "${TMPDIR:-/tmp}/watchdog-marmot-qualification.XXXXXXXX")
trap 'rm -rf -- "$scratch"' EXIT
git -C "$repo" archive "$baseline" | tar -xf - -C "$scratch"
cd "$scratch"

workspace=crates/watchdog-marmot-worker
interop="$workspace/interop"
worker="$workspace/worker"
export WRANGLER_SEND_METRICS=false
export CARGO_INCREMENTAL=0

case "$mode" in
  protocol)
    cp "$probe/fixtures/lifecycle_qualification.rs" "$interop/src/"
    printf '\n#[cfg(test)]\nmod lifecycle_qualification;\n' >> "$interop/src/lib.rs"
    cargo test --manifest-path "$workspace/Cargo.toml" --locked --release \
      -p marmot-worker-interop --lib lifecycle_qualification -- --nocapture
    cargo test --manifest-path "$workspace/Cargo.toml" --locked --release \
      -p marmot-worker-interop --test two_member
    ;;
  ceiling)
    npm ci --no-audit --no-fund --prefix "$worker"
    sh "$worker/build-release.sh"
    mkdir -p "$worker/ceiling-qualification/baseline"
    cp -R "$worker/build/." "$worker/ceiling-qualification/baseline/"
    git apply "$probe/fixtures/ceiling.patch"
    sh "$worker/build-release.sh"
    cargo test --manifest-path "$workspace/Cargo.toml" --locked --release \
      -p marmot-worker-interop --test workerd_conversation \
      synthetic_backlog_qualifies_two_megabytes_and_reports_expiry \
      -- --ignored --nocapture --test-threads=1
    ;;
  codec)
    mkdir -p "$interop/examples" "$scratch/results"
    cp "$probe/fixtures/storage_assessment.rs" "$interop/examples/"
    cat >> "$interop/Cargo.toml" <<'DEPS'
mdk-do-storage = { path = "../storage" }
chacha20poly1305 = { workspace = true }
miniz_oxide = "=0.8.9"
rusqlite = "=0.40.2"
rmp-serde = "=1.3.1"
DEPS
    # Cargo adds the harness-only dependency edges in this archive.
    cargo run --manifest-path "$workspace/Cargo.toml" --release \
      -p marmot-worker-interop --example storage_assessment -- "$scratch/results"
    ;;
  space)
    npm ci --no-audit --no-fund --prefix "$worker"
    node "$probe/workerd-space.mjs" "$worker"
    ;;
esac
