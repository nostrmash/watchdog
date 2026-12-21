#!/bin/sh
# Use a tracked-source archive and local-only fixtures. This script never deploys.
set -eu

probe=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
repo=$(git -C "$probe" rev-parse --show-toplevel)
baseline=4fd398aacddc124ace21fbe46b2efd8f1baabfd0
mode=${1:-protocol}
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
    node "$probe/workerd-space.cjs" "$worker"
    ;;
esac
