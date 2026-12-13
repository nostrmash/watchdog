#!/bin/sh
# The guard ref is claimed once. A second caller is held and does not delete
# it. The ref is removed only when both registry tags are absent.
set -eu
cd "$(dirname "$0")/.."

bin=$(mktemp -d)
log=$(mktemp)
cat >"$bin/gh" <<'EOF'
#!/bin/sh
set -eu
printf '%s\n' "$*" >> "$GH_LOG"
if [ "$1" = "api" ] && [ "$2" = "--method" ] && [ "$3" = "POST" ]; then
  case "${GH_POST:-ok}" in
    exists)
      echo '{"message":"Reference already exists"}' >&2
      exit 1
      ;;
    fail)
      echo '{"message":"Server Error"}' >&2
      exit 1
      ;;
  esac
  exit 0
fi
if [ "$1" = "api" ] && [ "$2" = "--method" ] && [ "$3" = "DELETE" ]; then
  exit 0
fi
echo "unexpected gh $*" >&2
exit 1
EOF
cat >"$bin/docker" <<'EOF'
#!/bin/sh
set -eu
if [ "$1" = "buildx" ] && [ "$2" = "imagetools" ] && [ "$3" = "inspect" ]; then
  case "${TAG_LOOKUP:-missing}" in
    missing)
      echo "manifest unknown" >&2
      exit 1
      ;;
    present)
      exit 0
      ;;
    error)
      echo "registry unavailable" >&2
      exit 1
      ;;
  esac
fi
echo "unexpected docker $*" >&2
exit 1
EOF
chmod +x "$bin/gh" "$bin/docker"

sha=974d7f7d870c33dbe9df5cdcbc0eda4d2f092f0d
export GH_LOG="$log" PATH="$bin:$PATH" GITHUB_REPOSITORY=nostrmash/watchdog

: >"$log"
result=$(sh scripts/release-guard.sh claim v0.4.0 "$sha")
test "$result" = "claimed"
grep -q 'api --method POST repos/nostrmash/watchdog/git/refs' "$log"
grep -q 'ref=refs/release-guards/v0.4.0' "$log"
grep -q "sha=$sha" "$log"
if grep -q 'method DELETE' "$log"; then
  echo "a new claim deleted the guard" >&2
  exit 1
fi

: >"$log"
result=$(GH_POST=exists sh scripts/release-guard.sh claim v0.4.0 "$sha")
test "$result" = "held"
if grep -q 'method DELETE' "$log"; then
  echo "a held guard was deleted" >&2
  exit 1
fi

if GH_POST=fail sh scripts/release-guard.sh claim v0.4.0 "$sha" >/tmp/release-guard-fail.txt 2>&1; then
  echo "a claim error was treated as held" >&2
  exit 1
fi

if sh scripts/release-guard.sh claim v0.4.0-extra "$sha" >/tmp/release-guard-tag.txt 2>&1; then
  echo "a non-release tag was claimed" >&2
  exit 1
fi

: >"$log"
TAG_LOOKUP=missing sh scripts/release-guard.sh release v0.4.0 ghcr.io/nostrmash/watchdog 0.4.0
grep -q 'api --method DELETE repos/nostrmash/watchdog/git/refs/release-guards/v0.4.0' "$log"

: >"$log"
TAG_LOOKUP=present sh scripts/release-guard.sh release v0.4.0 ghcr.io/nostrmash/watchdog 0.4.0
if grep -q 'method DELETE' "$log"; then
  echo "an existing registry tag lost its guard" >&2
  exit 1
fi

: >"$log"
if TAG_LOOKUP=error sh scripts/release-guard.sh release v0.4.0 ghcr.io/nostrmash/watchdog 0.4.0 >/tmp/release-guard-lookup.txt 2>&1; then
  echo "a registry lookup failure released the guard" >&2
  exit 1
fi
if grep -q 'method DELETE' "$log"; then
  echo "a registry lookup failure deleted the guard" >&2
  exit 1
fi

echo "release guard ok"
