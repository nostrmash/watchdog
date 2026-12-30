#!/bin/sh
# Real Linux Secret Service compatibility check. Uses a private session bus,
# keyring data directory and synthetic credentials.
set -eu
repository=$(CDPATH= cd -- "$(dirname "$0")/../../.." && pwd)
probe=$(mktemp -d)
trap 'rm -rf "$probe"' EXIT HUP INT TERM
mkdir -p "$probe/old/src" "$probe/new/src" "$probe/runtime" "$probe/keyring" "$probe/config" "$probe/account"
chmod 700 "$probe/runtime"
for implementation in old new; do
    cp "$repository/probes/mdk-storage/linux-keyring/main.rs" "$probe/$implementation/src/main.rs"
    cat > "$probe/$implementation/Cargo.toml" <<'MANIFEST'
[package]
name = "watchdog-keyring-reopen-probe"
version = "0.0.0"
edition = "2024"
publish = false
[dependencies]
marmot-account = { git = "https://github.com/marmot-protocol/mdk", rev = "ca52a04718628f08ed76b777df9c444594074182" }
MANIFEST
done
cat >> "$probe/old/Cargo.toml" <<'MANIFEST'
[target.'cfg(target_os = "linux")'.dependencies]
zbus = { version = "=5.19.0", default-features = false }
secret-service = { version = "=5.2.0", default-features = false }
zbus-secret-service-keyring-store = "=1.0.1"
MANIFEST
python3 - "$repository" "$probe/new/Cargo.toml" <<'PY'
import json
from pathlib import Path
import sys
import tomllib
repository, manifest = map(Path, sys.argv[1:])
with (repository / "crates/watchdog-marmot/Cargo.lock").open("rb") as lockfile:
    [zbus] = [entry["version"] for entry in tomllib.load(lockfile)["package"] if entry["name"] == "zbus"]
with manifest.open("a") as out:
    print(f'''[target.'cfg(target_os = "linux")'.dependencies]
zbus = {{ version = "={zbus}", default-features = false }}
secret-service = {{ version = "=6.0.0", default-features = false }}
[patch.crates-io]''', file=out)
    path = json.dumps(str(repository / "crates/watchdog-linux-keyring-compat"))
    print(f'zbus-secret-service-keyring-store = {{ path = {path} }}', file=out)
PY
for implementation in old new; do
    cargo build --manifest-path "$probe/$implementation/Cargo.toml" --target-dir "$probe/target"
    cp "$probe/target/debug/watchdog-keyring-reopen-probe" "$probe/$implementation/probe"
done
XDG_RUNTIME_DIR="$probe/runtime" XDG_DATA_HOME="$probe/keyring" XDG_CONFIG_HOME="$probe/config" \
    timeout 60 dbus-run-session -- sh -ec '
        cred=$(head -c 32 /dev/urandom | od -An -tx1 | tr -d " \n")
        printf "%s\n" "$cred" | gnome-keyring-daemon --unlock --components=secrets > /dev/null
        "$1/old/probe" seed "$1/account"
        "$1/new/probe" reopen "$1/account"
        "$1/old/probe" reopen "$1/account"
        "$1/new/probe" seed "$1/account"
        "$1/old/probe" reopen "$1/account"
    ' -- "$probe"
DBUS_SESSION_BUS_ADDRESS="unix:path=$probe/absent-bus" "$probe/new/probe" unavailable "$probe/account"
