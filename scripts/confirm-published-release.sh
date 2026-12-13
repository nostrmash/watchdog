#!/bin/sh
# Read a published release and its registry tags. Do not create a tag,
# upload an asset, or edit the release. A new build's digests are not
# compared, because a rebuild is a different image.
set -eu

repo=${1:?repo}
version=${2:?version}
tag=${3:?tag}
sha=${4:?sha}
gh_repo=${GITHUB_REPOSITORY:?}
root=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
payload=$(gh api --paginate "repos/${gh_repo}/releases?per_page=100")
if [ -z "$payload" ]; then
  echo "the release list was empty" >&2
  exit 1
fi
action=$(printf '%s' "$payload" | python3 "$root/classify-release.py" "$tag" | awk 'NR == 1 { print; exit }')
if [ "$action" != published ]; then
  echo "release $tag is not published" >&2
  exit 1
fi
amd=$(mktemp)
arm=$(mktemp)
out=$(mktemp)
printf '%s' "$payload" | python3 "$root/release-note-digests.py" "$tag" "$sha" "$repo" "$amd" "$arm"
sh "$root/assemble-release-manifest.sh" --check-only \
  "$repo" "$version" "$tag" "$sha" "$amd" "$arm" "$out"
rm -f "$amd" "$arm" "$out"
