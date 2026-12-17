#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
root=tests/fixtures/vendor-sustained

python3 scripts/vendor_sustained_check.py --dir "$root" --streak 3 >/tmp/vendor-sustained.json
python3 -c 'import json,sys; assert json.load(open(sys.argv[1]))["pass"] is True' /tmp/vendor-sustained.json

if python3 scripts/vendor_sustained_check.py "$root/hour-01.json" "$root/hour-02.json" >/tmp/vendor-short.json; then
  echo "two snapshots should not pass a streak of 3" >&2
  exit 1
fi

python3 scripts/vendor_sustained_check.py \
  "$root/hour-04.json" "$root/hour-05.json" "$root/hour-06.json" >/tmp/vendor-exact.json
python3 -c 'import json,sys; assert json.load(open(sys.argv[1]))["pass"] is True' /tmp/vendor-exact.json

echo "vendor sustained check tests passed"