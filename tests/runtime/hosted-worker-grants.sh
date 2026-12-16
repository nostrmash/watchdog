#!/bin/sh
# Worker runtime: hosted credential grants on catalog publication.
set -eu
root=$(CDPATH= cd -- "$(dirname "$0")/../.." && pwd)
cd "$root"
if ! command -v worker-build >/dev/null 2>&1; then
  echo "worker-build is not installed" >&2
  exit 1
fi

persist=$(mktemp -d)
cleanup() {
  if [ -n "${worker_pid:-}" ]; then
    kill "$worker_pid" 2>/dev/null || true
    wait "$worker_pid" 2>/dev/null || true
  fi
  rm -rf "$persist"
}
trap cleanup EXIT INT TERM

config="$persist/wrangler.toml"
sed \
  -e "s#migrations_dir = \"migrations\"#migrations_dir = \"${root}/migrations\"#" \
  -e "s#main = \"crates/watchdog-worker/build/worker/shim.mjs\"#main = \"${root}/crates/watchdog-worker/build/worker/shim.mjs\"#" \
  wrangler.runtime-test.toml >"$config"
issued="cred-sender-orders=sender@orders,cred-enable-orders=enable@orders,cred-target-orders=target@orders,cred-target-other=target@orders,cred-probe-orders=probe@orders>cred-target-orders"
{
  echo 'HOSTED_INSTANCE = "true"'
  echo "HOSTED_ISSUED_CREDENTIALS = \"${issued}\""
  echo 'WATCHDOG_RUNTIME = "cloudflare"'
} >>"$config"

if [ ! -f crates/watchdog-worker/build/worker/shim.mjs ]; then
  worker-build --dev --no-opt --out-dir build crates/watchdog-worker
fi
test -f crates/watchdog-worker/build/worker/shim.mjs

db=nostr-watchdog-runtime-test
npx --yes wrangler@4.166.0 d1 migrations apply "$db" --local --persist-to "$persist" --config "$config"

worker_port=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1]); s.close()')
npx --yes wrangler@4.166.0 dev --test-scheduled --config "$config" --port "$worker_port" --ip 127.0.0.1 --persist-to "$persist" >"$persist/wrangler.log" 2>&1 &
worker_pid=$!
i=0
while [ "$i" -lt 60 ]; do
  if curl -fsS "http://127.0.0.1:${worker_port}/healthz" >/dev/null 2>&1; then
    break
  fi
  if ! kill -0 "$worker_pid" 2>/dev/null; then
    cat "$persist/wrangler.log" >&2
    exit 1
  fi
  i=$((i + 1))
  sleep 1
done

auth=$(sed -n 's/^OPERATOR_TOKEN = "\(.*\)"$/\1/p' "$config")
base="http://127.0.0.1:${worker_port}"
python3 - "$persist/binding.json" <<'PY'
import json, pathlib, sys
document = {
    "version": 1,
    "projects": [{"id": "orders", "name": "Orders", "senderSecret": "ORDERS_BOT_NSEC"}],
    "monitors": [{
        "id": "orders-api",
        "project": "orders",
        "name": "Orders API",
        "kind": "http",
        "enableVar": "ORDERS_ENABLED",
        "severity": "critical",
        "http": {"urlVar": "ORDERS_URL", "path": "/ready"},
    }],
}
pathlib.Path(sys.argv[1]).write_text(json.dumps({"document": json.dumps(document)}))
PY
code=$(curl -sS -o "$persist/binding.out" -w "%{http_code}" -X POST \
  -H "authorization: Bearer ${auth}" -H "content-type: application/json" \
  --data @"$persist/binding.json" "$base/v1/catalog")
test "$code" = "400"
grep -qE 'was not issued|operator layer' "$persist/binding.out"

python3 - "$persist/misdirected.json" <<'PY'
import json, pathlib, sys
document = {
    "version": 1,
    "projects": [{"id": "orders", "name": "Orders", "senderSecret": "cred-sender-orders"}],
    "monitors": [{
        "id": "orders-api",
        "project": "orders",
        "name": "Orders API",
        "kind": "http",
        "enableVar": "cred-enable-orders",
        "severity": "critical",
        "http": {
            "urlVar": "cred-target-other",
            "path": "/ready",
            "bearerSecret": "cred-probe-orders",
        },
    }],
}
pathlib.Path(sys.argv[1]).write_text(json.dumps({"document": json.dumps(document)}))
PY
code=$(curl -sS -o "$persist/misdirected.out" -w "%{http_code}" -X POST \
  -H "authorization: Bearer ${auth}" -H "content-type: application/json" \
  --data @"$persist/misdirected.json" "$base/v1/catalog")
test "$code" = "400"
grep -q 'credential_destination_mismatch' "$persist/misdirected.out"

echo "hosted worker grant suite passed"