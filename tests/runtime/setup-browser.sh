#!/bin/sh
# Opens /setup in Chrome and clicks through project creation to the point
# where monitoring stays paused. The seal key is a per-run fixture. It is
# never printed, and this script does not send an alert.
set -eu
runtime=${1:?native or worker}
root=$(CDPATH= cd -- "$(dirname "$0")/../.." && pwd)
cd "$root"

if ! command -v openssl >/dev/null 2>&1 || ! command -v node >/dev/null 2>&1; then
  echo "openssl and node are required" >&2
  exit 1
fi
if [ -z "${CHROME:-}" ]; then
  for candidate in /usr/local/bin/google-chrome /usr/bin/google-chrome google-chrome-stable chromium chromium-browser; do
    if command -v "$candidate" >/dev/null 2>&1; then
      CHROME=$(command -v "$candidate")
      break
    fi
    if [ -x "$candidate" ]; then
      CHROME=$candidate
      break
    fi
  done
fi
if [ -z "${CHROME:-}" ] || [ ! -x "$CHROME" ]; then
  echo "Chrome was not found. Set CHROME to the browser binary." >&2
  exit 1
fi

umask 077
seal=$(openssl rand -hex 32)
export CATALOG_SEAL_KEY="$seal"
unset PUBLIC_STATUS_PAGE
export OPERATOR_TOKEN="setup-browser-operator-token"
export CHROME
export WATCHDOG_RUNTIME="$runtime"
port=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1]); s.close()')
export WATCHDOG_PORT="$port"
export BASE_URL="http://127.0.0.1:${port}"

if [ "$runtime" = "native" ]; then
  if [ -n "${WATCHDOG_TEST_BINARY:-}" ]; then
    bin=$WATCHDOG_TEST_BINARY
  else
    cargo build --locked -p watchdog-native
    bin="$root/target/debug/nostr-watchdog"
  fi
  if [ ! -x "$bin" ]; then
    echo "the watchdog binary is missing" >&2
    exit 1
  fi
  export WATCHDOG_BIN="$bin"
  data=$(mktemp -d)
  export DATABASE_PATH="${data}/watchdog.sqlite"
  export LISTEN_ADDR="127.0.0.1:${port}"
elif [ "$runtime" = "worker" ]; then
  if [ ! -f crates/watchdog-worker/build/worker/shim.mjs ]; then
    if ! command -v worker-build >/dev/null 2>&1; then
      echo "worker-build is not installed. cargo install worker-build --locked" >&2
      exit 1
    fi
    echo "building the worker bundle"
    if ! worker-build --dev --no-opt --out-dir build crates/watchdog-worker; then
      staged="crates/watchdog-worker/build/.tmp/worker/shim.mjs"
      if [ ! -f "$staged" ]; then
        echo "worker bundle was not produced" >&2
        exit 1
      fi
      rm -rf crates/watchdog-worker/build/worker
      cp -R crates/watchdog-worker/build/.tmp/worker crates/watchdog-worker/build/worker
    fi
  fi
  test -f crates/watchdog-worker/build/worker/shim.mjs
  persist=$(mktemp -d)
  export WATCHDOG_PERSIST="$persist"
  config="${persist}/wrangler.toml"
  export WATCHDOG_WORKER_CONFIG="$config"
  CATALOG_SEAL_KEY="$seal" WATCHDOG_WORKER_CONFIG="$config" WATCHDOG_ROOT="$root" python3 - <<'PY'
import os
from pathlib import Path
root = Path(os.environ["WATCHDOG_ROOT"])
text = (root / "wrangler.runtime-test.toml").read_text()
replacements = {
    'PUBLIC_STATUS_PAGE = "true"': 'PUBLIC_STATUS_PAGE = "false"',
    'WATCHDOG_ENABLED = "true"': 'WATCHDOG_ENABLED = "false"',
    'ALERTS_ENABLED = "true"': 'ALERTS_ENABLED = "false"',
    'OPERATOR_TOKEN = "runtime-operator-token"': 'OPERATOR_TOKEN = "setup-browser-operator-token"',
    'main = "crates/watchdog-worker/build/worker/shim.mjs"': f'main = "{root}/crates/watchdog-worker/build/worker/shim.mjs"',
    'migrations_dir = "migrations"': f'migrations_dir = "{root}/migrations"',
}
for old, new in replacements.items():
    if old not in text:
        raise SystemExit("runtime config is missing a required setting")
    text = text.replace(old, new, 1)
text += '\nCATALOG_SEAL_KEY = "' + os.environ["CATALOG_SEAL_KEY"] + '"\n'
path = Path(os.environ["WATCHDOG_WORKER_CONFIG"])
path.write_text(text)
os.chmod(path, 0o600)
PY
  echo "applying D1 migrations"
  if ! npx --yes wrangler@4.166.0 d1 migrations apply nostr-watchdog-runtime-test \
    --local --persist-to "$persist" --config "$config" >"${persist}/migrate.log" 2>&1; then
    sed "s/${seal}/[redacted]/g" "${persist}/migrate.log" >&2
    exit 1
  fi
else
  echo "runtime must be native or worker" >&2
  exit 1
fi

echo "setup browser test (${runtime}) on 127.0.0.1:${port}"
node tests/setup-browser.mjs
