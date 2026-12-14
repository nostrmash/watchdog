#!/bin/sh
# The manifest is created from this run's digests. A published retry only
# reads the tag. A mismatched revision or a shared digest is rejected.
set -eu
cd "$(dirname "$0")/.."

bin=$(mktemp -d)
log=$(mktemp)
cp scripts/test-fixtures/release-docker.sh "$bin/docker"
chmod +x "$bin/docker"

sha=974d7f7d870c33dbe9df5cdcbc0eda4d2f092f0d
amd=$(mktemp)
arm=$(mktemp)
printf '%s\n' 'ghcr.io/nostrmash/watchdog@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa' >"$amd"
printf '%s\n' 'ghcr.io/nostrmash/watchdog@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb' >"$arm"
out=$(mktemp)
export DOCKER_LOG="$log" PATH="$bin:$PATH" EXPECTED_SHA="$sha"
: >"$log"
sh scripts/assemble-release-manifest.sh \
  ghcr.io/nostrmash/watchdog 0.4.0 v0.4.0 "$sha" "$amd" "$arm" "$out"
grep -q 'buildx imagetools create --tag ghcr.io/nostrmash/watchdog:0.4.0' "$log"
grep -q 'sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa' "$log"
grep -q 'sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb' "$log"
if grep -q 'watchdog:0.4.0-amd64' "$log" || grep -q 'watchdog:0.4.0-arm64' "$log"; then
  echo "the manifest used a movable arch tag" >&2
  exit 1
fi

: >"$log"
TAG_PRESENT=1 sh scripts/assemble-release-manifest.sh --check-only \
  ghcr.io/nostrmash/watchdog 0.4.0 v0.4.0 "$sha" "$amd" "$arm" "$out"
if grep -q 'imagetools create' "$log"; then
  echo "a published release moved the manifest" >&2
  exit 1
fi

: >"$log"
TAG_PRESENT=1 sh scripts/assemble-release-manifest.sh \
  ghcr.io/nostrmash/watchdog 0.4.0 v0.4.0 "$sha" "$amd" "$arm" "$out"
if grep -q 'imagetools create' "$log"; then
  echo "an existing manifest was created again" >&2
  exit 1
fi

: >"$log"
if TAG_DIFFERENT=1 sh scripts/assemble-release-manifest.sh \
  ghcr.io/nostrmash/watchdog 0.4.0 v0.4.0 "$sha" "$amd" "$arm" "$out" >/tmp/assemble-different.txt 2>&1; then
  echo "a different manifest was replaced" >&2
  exit 1
fi
if grep -q 'imagetools create' "$log"; then
  echo "a different manifest was written" >&2
  exit 1
fi
grep -q "different images" /tmp/assemble-different.txt

printf '%s\n' 'ghcr.io/nostrmash/watchdog@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa' >"$arm"
if sh scripts/assemble-release-manifest.sh \
  ghcr.io/nostrmash/watchdog 0.4.0 v0.4.0 "$sha" "$amd" "$arm" "$out" >/tmp/assemble-same.txt 2>&1; then
  echo "one digest was accepted for both architectures" >&2
  exit 1
fi

printf '%s\n' 'ghcr.io/nostrmash/watchdog@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb' >"$arm"
if IMAGE_REVISION="${sha}extra" sh scripts/assemble-release-manifest.sh \
  ghcr.io/nostrmash/watchdog 0.4.0 v0.4.0 "$sha" "$amd" "$arm" "$out" >/tmp/assemble-revision.txt 2>&1; then
  echo "the wrong image revision was accepted" >&2
  exit 1
fi
grep -q 'image revision is not the qualified commit' /tmp/assemble-revision.txt

if ARM_ARCHITECTURE=amd64 sh scripts/assemble-release-manifest.sh \
  ghcr.io/nostrmash/watchdog 0.4.0 v0.4.0 "$sha" "$amd" "$arm" "$out" >/tmp/assemble-platform.txt 2>&1; then
  echo "the wrong image architecture was accepted" >&2
  exit 1
fi
grep -q 'image is not linux/arm64' /tmp/assemble-platform.txt

echo "assemble manifest ok"
