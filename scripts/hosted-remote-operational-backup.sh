#!/usr/bin/env bash
# Build a version 2 operational backup from a remote customer D1 export.
# Requires: node (npx wrangler), sqlite3, and watchdog-hosted on PATH or
# WATCHDOG_HOSTED_BIN. Does not touch production. Refuses a production database
# file name through watchdog-hosted itself.
set -euo pipefail

usage() {
  echo "usage: $0 --customer ID --name NAME --wrangler-config PATH --sql PATH --backup PATH [--execute]" >&2
  exit 1
}

customer=""
name=""
config=""
sql=""
backup=""
execute=0
hosted_bin="${WATCHDOG_HOSTED_BIN:-watchdog-hosted}"

while [ $# -gt 0 ]; do
  case "$1" in
    --customer) customer=$2; shift 2 ;;
    --name) name=$2; shift 2 ;;
    --wrangler-config) config=$2; shift 2 ;;
    --sql) sql=$2; shift 2 ;;
    --backup) backup=$2; shift 2 ;;
    --execute) execute=1; shift ;;
    *) usage ;;
  esac
done

[ -n "$customer" ] && [ -n "$name" ] && [ -n "$config" ] && [ -n "$sql" ] && [ -n "$backup" ] || usage
[ -f "$config" ] || { echo "wrangler config is missing" >&2; exit 1; }

common=(
  --customer "$customer"
  --name "$name"
  --wrangler-config "$config"
)

if [ "$execute" -eq 0 ]; then
  "$hosted_bin" d1-export "${common[@]}" --output "$sql"
  echo "dry run: sqlite3 would import $sql then watchdog-hosted backup --database <sqlite> --out $backup --execute"
  exit 0
fi

"$hosted_bin" d1-export "${common[@]}" --output "$sql" --execute"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
db="$work/customer.sqlite"

if ! sqlite3 "$db" <"$sql"; then
  echo "sqlite import failed" >&2
  exit 1
fi

"$hosted_bin" backup "${common[@]}" --database "$db" --out "$backup" --execute"
echo "wrote $backup"