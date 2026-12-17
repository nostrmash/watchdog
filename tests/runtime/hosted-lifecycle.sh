#!/bin/sh
# Qualifies the hosted operator CLI on an isolated memory account.
# Cloudflare API provisioning and wrangler deploy stay in unit tests.
set -eu
root=$(CDPATH= cd -- "$(dirname "$0")/../.." && pwd)
cd "$root"

cargo build --locked --release -p watchdog-native --bin watchdog-hosted
bin=./target/release/watchdog-hosted

dir=$(mktemp -d)
cleanup() {
  rm -rf "$dir"
}
trap cleanup EXIT INT TERM

ledger=$dir/ledger.json
db_ada=$dir/ada.sqlite
db_restore=$dir/restore.sqlite
export_ada=$dir/ada-backup.json
export_bea=$dir/bea-backup.json

run() {
  "$bin" "$@"
}

# Plan names a customer stack and refuses production-shaped ids.
planned=$(run plan --customer ada --name Ada)
echo "$planned" | grep -q watchdog-ada
echo "$planned" | grep -qv nostr-watchdog
if run plan --customer watchdog --name Bad 2>/dev/null; then
  echo "production-shaped customer id was accepted" >&2
  exit 1
fi

# Dry run writes no ledger.
run apply --customer ada --name Ada --ledger "$ledger" | grep -q 'dry run'
test ! -f "$ledger"

# First apply provisions the memory stack.
run apply --customer ada --name Ada --ledger "$ledger" --execute | grep -q applied
test -f "$ledger"
run status --customer ada --name Ada --ledger "$ledger" | grep -q applied

# Idempotent apply does not grow the stack.
run apply --customer ada --name Ada --ledger "$ledger" --execute | grep -q applied

# Upgrade applies pending migrations to the customer database file.
schema=0001_init,0002_hardening
run upgrade --customer ada --name Ada --ledger "$ledger" --schema "$schema" --database "$db_ada" |
  grep -q 'dry run'
test ! -f "$db_ada"
run upgrade --customer ada --name Ada --ledger "$ledger" --schema "$schema" --database "$db_ada" --execute |
  grep -q 'applied 2'

# Operational backup and restore into a replacement database.
run backup --customer ada --name Ada --database "$db_ada" --out "$export_ada" | grep -q 'dry run'
run backup --customer ada --name Ada --database "$db_ada" --out "$export_ada" --execute | grep -q backed
run restore --customer ada --name Ada --ledger "$ledger" --database "$db_restore" --backup "$export_ada" --execute |
  grep -q restored
test -f "$db_restore"

config=$dir/customer.toml
cat >"$config" <<'EOF'
name = "watchdog-ada"
account_id = "0123456789abcdef0123456789abcdef"

[[d1_databases]]
binding = "DB"
database_name = "watchdog-ada-db"
database_id = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"
EOF
run d1-migrations-apply --customer ada --name Ada --wrangler-config "$config" 2>&1 | grep -q incomplete
python3 - "$ledger" <<'PY'
import json, pathlib, sys
path = pathlib.Path(sys.argv[1])
text = path.read_text().replace("local-database-1", "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa")
path.write_text(text)
PY
run deploy --customer ada --name Ada --ledger "$ledger" --account-id 0123456789abcdef0123456789abcdef \
  --wrangler-config "$config" | grep -q 'dry run'
run activate --customer ada --name Ada --ledger "$ledger" 2>&1 | grep -q 'not verified'

# Offboarding requires a current export of the live database.
run destroy --customer ada --name Ada --ledger "$ledger" --execute --confirm-destroy 2>/dev/null &&
  exit 1 || true
printf '%s' "$export_ada" >"$dir/stale.json"
run destroy --customer ada --name Ada --ledger "$ledger" --backup "$dir/stale.json" --database "$db_restore" \
  --execute --confirm-destroy 2>/dev/null && exit 1 || true
run backup --customer ada --name Ada --database "$db_ada" --out "$export_ada" --execute | grep -q backed
run destroy --customer ada --name Ada --ledger "$ledger" --backup "$export_ada" --database "$db_ada" \
  --execute --confirm-destroy | grep -q destroyed
run status --customer ada --name Ada --ledger "$ledger" | grep -q 'not applied'

# A second customer stays isolated on the same ledger.
run apply --customer bea --name Bea --ledger "$ledger" --execute | grep -q applied
run backup --customer bea --name Bea --database "$db_ada" --out "$export_bea" --execute | grep -q backed
run destroy --customer bea --name Bea --ledger "$ledger" --backup "$export_ada" --database "$db_ada" \
  --execute --confirm-destroy 2>/dev/null && exit 1 || true
run destroy --customer bea --name Bea --ledger "$ledger" --backup "$export_bea" --database "$db_ada" \
  --execute --confirm-destroy | grep -q destroyed

# A ledger that records a Cloudflare account cannot be deleted through memory.
run apply --customer cle --name Cle --ledger "$ledger" --execute | grep -q applied
python3 - "$ledger" <<'PY'
import json, pathlib, sys
path = pathlib.Path(sys.argv[1])
data = json.loads(path.read_text())
for stack in data.get("stacks", []):
    if stack.get("customer_id") == "cle":
        stack["account_id"] = "0123456789abcdef0123456789abcdef"
path.write_text(json.dumps(data))
PY
run backup --customer cle --name Cle --database "$db_ada" --out "$dir/cle.json" --execute | grep -q backed
run destroy --customer cle --name Cle --ledger "$ledger" --backup "$dir/cle.json" --database "$db_ada" \
  --execute --confirm-destroy 2>&1 | grep -q 'memory ledger'

echo "hosted lifecycle qualification passed"