#!/bin/sh
# Opens /dashboard in Chrome against a real server with its own database,
# signs in, and walks the operator sections. The operator token and the
# catalog seal key are per-run fixtures. They are not printed.
set -eu
root=$(CDPATH= cd -- "$(dirname "$0")/../.." && pwd)
cd "$root"

if ! command -v node >/dev/null 2>&1; then
  echo "node is required" >&2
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

export OPERATOR_TOKEN="dashboard-browser-operator-token"
export CHROME
port=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1]); s.close()')
export WATCHDOG_PORT="$port"
export BASE_URL="http://127.0.0.1:${port}"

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

data=$(mktemp -d)
cleanup() {
  if [ -n "${server_pid:-}" ]; then kill "$server_pid" 2>/dev/null || true; wait "$server_pid" 2>/dev/null || true; fi
  rm -rf "$data"
}
trap cleanup EXIT

export DATABASE_PATH="${data}/watchdog.sqlite"
# Settings are read only by a server that holds a seal key.
CATALOG_SEAL_KEY=$(python3 -c 'import secrets; print(secrets.token_hex(32))')
export CATALOG_SEAL_KEY
export LISTEN_ADDR="127.0.0.1:${port}"
export ENABLE_SFS_WEB=true

"$bin" >/dev/null 2>&1 &
server_pid=$!

deadline=$(( $(date +%s) + 30 ))
while ! curl -fsS --max-time 1 "${BASE_URL}/dashboard" >/dev/null 2>&1; do
  if ! kill -0 "$server_pid" 2>/dev/null; then
    echo "the server exited before the dashboard was ready" >&2
    exit 1
  fi
  if [ "$(date +%s)" -ge "$deadline" ]; then
    echo "the dashboard did not become ready in time" >&2
    exit 1
  fi
  sleep 0.2
done

echo "dashboard browser qualification on 127.0.0.1:${port}"
node tests/dashboard-browser.mjs