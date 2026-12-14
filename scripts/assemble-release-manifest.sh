#!/bin/sh
# Build one multi-arch manifest from the two images this run pushed.
#
# The sources are registry digests, not movable tags. A tag that already
# points at different images is left untouched. GHCR has no compare-and-swap
# for tags, so the caller must claim scripts/release-guard.sh before the
# first create. After a create, both tags are read back and rejected unless
# they name the expected platform manifests. The caller must not publish the GitHub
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
  manifest=$(docker buildx imagetools inspect --raw "$ref") || return 1
  # A push can return a single manifest or an index with an attestation.
  # Buildx flattens source indexes when it creates the release index.
  digest=$(printf '%s\n' "$manifest" | jq -er --arg arch "$platform" --arg source "${ref##*@}" '
    if (.manifests | type) == "array" then
      [.manifests[] | select(.platform.os == "linux" and .platform.architecture == $arch) | .digest]
      | select(length == 1) | .[0]
    elif .config.digest then $source
    else empty end
    | select(type == "string" and test("^sha256:[0-9a-f]{64}$"))
  ') || {
    echo "image is not linux/${platform}" >&2
    return 1
  }
  config=$(docker buildx imagetools inspect --format '{{json .Image}}' "${repo}@${digest}") || return 1
  if ! printf '%s\n' "$config" | jq -e --arg arch "$platform" '.os == "linux" and .architecture == $arch' >/dev/null; then
    echo "image is not linux/${platform}" >&2
    return 1
  fi
  if ! printf '%s\n' "$config" | jq -e --arg sha "$sha" '.config.Labels["org.opencontainers.image.revision"] == $sha' >/dev/null; then
    echo "image revision is not the qualified commit" >&2
    return 1
  fi
  printf '%s\n' "$digest"
}

amd_manifest=$(inspect_platform amd64 "$amd")
arm_manifest=$(inspect_platform arm64 "$arm")

version_ref="${repo}:${version}"
name_ref="${repo}:${tag}"

tag_state() {
  ref=$1
  report=$(mktemp)
  err=$(mktemp)
  if docker buildx imagetools inspect --raw "$ref" >"$report" 2>"$err"; then
    if jq -e --arg amd "$amd_manifest" --arg arm "$arm_manifest" '
      [.manifests[] | select(.platform.os == "linux" and .platform.architecture == "amd64") | .digest] == [$amd]
      and [.manifests[] | select(.platform.os == "linux" and .platform.architecture == "arm64") | .digest] == [$arm]
    ' "$report" >/dev/null; then
      state=match
    else
      state=differ
    fi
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
if [ "$(tag_state "$version_ref")" != match ] || [ "$(tag_state "$name_ref")" != match ]; then
  echo "release tags do not contain this run's platform manifests" >&2
  exit 1
fi
docker buildx imagetools inspect "$version_ref" >"$out"
cat "$out"
