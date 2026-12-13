#!/bin/sh
# Build one multi-arch manifest from the two digests this run pushed.
#
# The sources are registry digests, not movable tags. A tag that already
# points at different images is left untouched. GHCR has no compare-and-swap
# for tags, so the caller must claim scripts/release-guard.sh before the
# first create. After a create, both tags are read back and rejected unless
# they still name these digests. The caller must not publish the GitHub
# release when this script fails.
#
# --check-only reads both release tags and does not create or replace them.
set -eu

check_only=0
if [ "${1:-}" = "--check-only" ]; then
  check_only=1
  shift
fi
repo=${1:?repo}
version=${2:?version}
tag=${3:?tag}
sha=${4:?sha}
amd_file=${5:?amd64 digest file}
arm_file=${6:?arm64 digest file}
out=${7:?inspect output}

amd=$(tr -d '[:space:]' <"$amd_file")
arm=$(tr -d '[:space:]' <"$arm_file")
python3 - "$repo" "$amd" "$arm" <<'PY'
import sys

repo, amd, arm = sys.argv[1:]

def check(ref):
    prefix = repo + "@sha256:"
    if not ref.startswith(prefix) or len(ref) != len(prefix) + 64:
        sys.exit("digest is not a registry digest for this repository")
    if any(char not in "0123456789abcdef" for char in ref[-64:]):
        sys.exit("digest is not hexadecimal")

check(amd)
check(arm)
if amd == arm:
    sys.exit("the two architectures have the same digest")
PY

inspect_platform() {
  platform=$1
  ref=$2
  report=$(mktemp)
  docker buildx imagetools inspect "$ref" >"$report"
  if ! grep -q "Platform: linux/${platform}" "$report" \
    && ! grep -q "Architecture: ${platform}" "$report"; then
    echo "image is not linux/${platform}" >&2
    rm -f "$report"
    exit 1
  fi
  if ! grep -F "org.opencontainers.image.revision" "$report" | grep -F -q "$sha"; then
    echo "image revision is not the qualified commit" >&2
    rm -f "$report"
    exit 1
  fi
  rm -f "$report"
}

inspect_platform amd64 "$amd"
inspect_platform arm64 "$arm"

version_ref="${repo}:${version}"
name_ref="${repo}:${tag}"

tag_state() {
  ref=$1
  report=$(mktemp)
  err=$(mktemp)
  if docker buildx imagetools inspect "$ref" >"$report" 2>"$err"; then
    state=match
    for ref_digest in "$amd" "$arm"; do
      short=${ref_digest##*@}
      if ! grep -F -q "$short" "$report"; then
        state=differ
      fi
    done
  elif grep -Eq 'manifest unknown|no such manifest|not found|MANIFEST_UNKNOWN' "$err"; then
    state=absent
  else
    cat "$err" >&2
    rm -f "$report" "$err"
    echo "could not read ${ref}" >&2
    exit 1
  fi
  rm -f "$report" "$err"
  printf '%s\n' "$state"
}

require_same() {
  ref=$1
  report=$2
  for ref_digest in "$amd" "$arm"; do
    short=${ref_digest##*@}
    if ! grep -F -q "$short" "$report"; then
      echo "manifest does not contain this run's digest" >&2
      exit 1
    fi
  done
}

version_state=$(tag_state "$version_ref") || exit 1
name_state=$(tag_state "$name_ref") || exit 1
if [ "$version_state" = differ ] || [ "$name_state" = differ ]; then
  echo "registry tag already points at different images" >&2
  exit 1
fi
if [ "$check_only" -eq 1 ]; then
  if [ "$version_state" != match ] || [ "$name_state" != match ]; then
    echo "registry tag is missing" >&2
    exit 1
  fi
else
  if [ "$version_state" = absent ]; then
    docker buildx imagetools create --tag "$version_ref" "$amd" "$arm"
  fi
  if [ "$name_state" = absent ]; then
    docker buildx imagetools create --tag "$name_ref" "$amd" "$arm"
  fi
fi
docker buildx imagetools inspect "$version_ref" | tee "$out"
name_report=$(mktemp)
docker buildx imagetools inspect "$name_ref" >"$name_report"
require_same "$version_ref" "$out"
require_same "$name_ref" "$name_report"
rm -f "$name_report"
