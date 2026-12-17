#!/bin/sh
# Automatable v0.5.0 gates that run locally without production access or browser jobs.
# Browser qualifications (setup, dashboard) and image jobs still require full CI on main.
# See docs/operational-acceptance-checklist.md.
set -eu
cd "$(dirname "$0")/.."

echo "== migration ledger =="
sh scripts/check-migrations.sh

echo "== deploy gate fixtures =="
sh scripts/deploy-gate.test.sh

echo "== production verification fixtures =="
sh scripts/verify-production.test.sh

echo "== production evidence fixtures =="
sh scripts/production-evidence.test.sh

echo "== vendor sustained scoring fixtures =="
sh scripts/vendor-sustained.test.sh

if [ "${OPERATIONAL_ACCEPTANCE_HOSTED:-}" = "1" ]; then
  echo "== hosted operator CLI lifecycle =="
  tests/runtime/hosted-lifecycle.sh
fi

echo "operational acceptance (local automatable gates): pass"