#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
sh scripts/operational-acceptance.sh
echo "operational acceptance test wrapper ok"