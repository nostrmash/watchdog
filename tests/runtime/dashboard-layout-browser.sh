#!/bin/sh
# Checks the layout and the accessibility of the operator console in Chrome
# against sanitized fixtures, at every reference viewport and in both themes.
# axe-core is a development dependency, so `pnpm install` has to have run.
# The fixture token is not printed and production is not contacted.
set -eu
root=$(CDPATH= cd -- "$(dirname "$0")/../.." && pwd)
cd "$root"

if ! command -v node >/dev/null 2>&1; then
  echo "node is required" >&2
  exit 1
fi
if [ ! -f node_modules/axe-core/axe.min.js ]; then
  echo "axe-core is not installed. Run pnpm install first." >&2
  exit 1
fi
if [ -z "${CHROME:-}" ]; then
  for candidate in /usr/local/bin/google-chrome /usr/bin/google-chrome google-chrome-stable chromium chromium-browser "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"; do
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

export CHROME
node tests/dashboard-layout-browser.mjs
