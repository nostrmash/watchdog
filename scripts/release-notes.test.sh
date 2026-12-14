#!/bin/sh
# Release notes come from the tagged version section. Unreleased text stays out.
# The published 0.4.0 section includes the features that landed on 67b7a1e.
set -eu
cd "$(dirname "$0")/.."

amd=$(mktemp)
arm=$(mktemp)
printf '%s\n' 'ghcr.io/nostrmash/watchdog@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa' >"$amd"
printf '%s\n' 'ghcr.io/nostrmash/watchdog@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb' >"$arm"
notes=$(mktemp)
sh scripts/release-notes.sh CHANGELOG.md v0.4.0 \
  67b7a1e3f83e6107ef780c6eccd31eff411a3598 \
  ghcr.io/nostrmash/watchdog:0.4.0 "$amd" "$arm" >"$notes"
grep -q 'A D1 catalog publish stores its revision' "$notes"
grep -q 'Earlier draft, included in the published source' "$notes"
grep -q '67b7a1e3f83e6107ef780c6eccd31eff411a3598' "$notes"
grep -q 'NOTIFY_<PROJECT>_EMAIL' "$notes"
grep -q 'nostr_relay' "$notes"
grep -q 'nostr-watchdog-linux-amd64.tar.gz' "$notes"
grep -q 'sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa' "$notes"
if grep -q 'Transport-health notices use the same recipient-bound' "$notes"; then
  echo "release notes include work that is not in 0.4.0" >&2
  exit 1
fi

empty=$(mktemp)
cat >"$empty" <<'EOF'
# Changelog

## Unreleased

- later
EOF
if sh scripts/release-notes.sh "$empty" v0.4.0 abc image "$amd" "$arm" >/tmp/release-notes-missing.txt 2>&1; then
  echo "a changelog without 0.4.0 was accepted" >&2
  exit 1
fi

echo "release notes ok"
