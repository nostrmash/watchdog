#!/bin/sh
# Builds the operator console into crates/watchdog-engine/ui-dist.
# Node is a compile-time tool only. The native binary and the Worker embed
# the resulting files and do not run Node.
set -eu
root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
cd "$root"
if [ ! -f frontend/pnpm-lock.yaml ]; then
  echo "frontend/pnpm-lock.yaml is missing" >&2
  exit 1
fi
pnpm --dir frontend install --frozen-lockfile
pnpm --dir frontend build
