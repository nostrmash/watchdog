#!/bin/sh
# Build the release reader from committed Watchdog source and the pinned MDK.
set -eu
repo=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
revision=$(git -C "$repo" rev-parse HEAD)
mdk_pin=ca52a04718628f08ed76b777df9c444594074182
openmls_pin=6100df3fb1d8c3eeab53e349fcbd621f98c44fe2
temp_root=$(CDPATH= cd -- "${TMPDIR:-/tmp}" && pwd -P)
scratch="$temp_root/watchdog-marmot-reader-$revision"
# Cargo keys path dependencies by their location. Serialize builds of the
# same revision in one temp root and start each one with a fresh directory.
mkdir -m 700 -- "$scratch"
cache=$(CDPATH= cd -- "${CARGO_HOME:-$HOME/.cargo}" && pwd -P)
trap 'rm -rf -- "$scratch"' EXIT

mkdir "$scratch/source" "$scratch/mdk"
git -C "$repo" archive "$revision" | tar -xf - -C "$scratch/source"
workspace="$scratch/source/crates/watchdog-marmot-worker"
cd "$scratch/source"

cargo metadata --locked --format-version 1 --manifest-path "$workspace/Cargo.toml" > "$scratch/metadata.json"
mdk_source=$(python3 - "$scratch/metadata.json" "$mdk_pin" "$openmls_pin" <<'PY'
import json
from pathlib import Path
import sys

manifest, mdk_pin, openmls_pin = sys.argv[1:]
packages = json.loads(Path(manifest).read_text())["packages"]
engines = [item for item in packages if item["name"] == "cgka-engine"]
assert len(engines) == 1 and engines[0]["source"].endswith("#" + mdk_pin)
mls = [item for item in packages if item["name"] in {"openmls", "openmls_traits", "openmls_memory_storage"}]
assert len(mls) == 3 and all(item["source"].endswith("#" + openmls_pin) for item in mls)
print(Path(engines[0]["manifest_path"]).parents[2])
PY
)
git -C "$mdk_source" archive "$mdk_pin" | tar -xf - -C "$scratch/mdk"
{
    printf 'watchdog_source=%s\nmdk=%s\nopenmls=%s\n' "$revision" "$mdk_pin" "$openmls_pin"
    printf 'profile=marmot-compatible-reader\n'
    rustc --version
    cargo --version
    worker-build --version
    node --version
    sh scripts/apply-marmot-selected-patches.sh "$scratch/mdk"
} > "$scratch/identity"

# Cargo applies the committed patch series as a build input. The Watchdog
# manifests and checked-in lockfile in the source archive stay intact.
mkdir "$workspace/.cargo"
cat > "$workspace/.cargo/config.toml" <<'TOML'
[patch."https://github.com/marmot-protocol/mdk"]
cgka-engine = { path = "../../../mdk/crates/cgka-engine" }
cgka-traits = { path = "../../../mdk/crates/traits" }
fs-private = { path = "../../../mdk/crates/fs-private" }
marmot-forensics = { path = "../../../mdk/crates/marmot-forensics" }
media-store = { path = "../../../mdk/crates/media-store" }
storage-sqlite = { path = "../../../mdk/crates/storage-sqlite" }
transport-nostr-peeler = { path = "../../../mdk/crates/transport-nostr-peeler" }
TOML
cp "$workspace/Cargo.lock" "$scratch/baseline.lock"
(
    cd "$workspace"
    cargo update --offline -p cgka-engine
)
python3 probes/marmot-phase3/verify-experiment-lock.py "$scratch/baseline.lock" "$workspace/Cargo.lock"

# Keep compiled source paths stable across disposable build directories.
export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }--cfg mdk_selected_queries --cfg marmot_compatible_reader --remap-path-prefix=$scratch=/marmot-release --remap-path-prefix=$cache=/cargo"
export WATCHDOG_MARMOT_READER_REVISION="$revision"
sh "$workspace/worker/build-release.sh"
(
    cd "$workspace/worker/build"
    shasum -a 256 index_bg.wasm index.js worker/shim.mjs
) >> "$scratch/identity"
cp "$scratch/identity" "$workspace/worker/build/reader-build.txt"
cat "$scratch/identity"

output="$repo/crates/watchdog-marmot-worker/worker/build"
rm -rf -- "$output"
cp -R "$workspace/worker/build" "$output"
