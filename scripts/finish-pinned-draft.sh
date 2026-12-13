#!/bin/sh
# Publish a draft whose notes already name the registry tags.
#
# This does not upload archives and does not create a manifest. A second
# build's digests are ignored. An empty draft is left unpublished.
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
case "$action" in
  published)
    exec sh "$root/confirm-published-release.sh" "$repo" "$version" "$tag" "$sha"
    ;;
  draft) ;;
  *)
    echo "release $tag is not a draft" >&2
    exit 1
    ;;
esac
payload_file=$(mktemp)
printf '%s' "$payload" >"$payload_file"
python3 - "$tag" "$payload_file" <<'PY'
import json
import sys

tag, path = sys.argv[1:]
decoder = json.JSONDecoder()
raw = open(path, encoding="utf-8").read()
index = 0
found = None
while index < len(raw):
    while index < len(raw) and raw[index].isspace():
        index += 1
    if index >= len(raw):
        break
    value, end = decoder.raw_decode(raw, index)
    index = end
    rows = value if isinstance(value, list) else [value]
    for row in rows:
        if isinstance(row, dict) and row.get("tag_name") == tag:
            found = row
if found is None:
    sys.exit("release is missing")
present = set()
for asset in found.get("assets") or []:
    if isinstance(asset, dict) and asset.get("name"):
        present.add(asset["name"])
required = {
    "watchdog-linux-amd64.tar.gz",
    "watchdog-linux-arm64.tar.gz",
    "SHA256SUMS",
    "IMAGE-INSPECT",
}
if not required <= present:
    sys.exit("draft is missing the tested archives")
PY
rm -f "$payload_file"
amd=$(mktemp)
arm=$(mktemp)
out=$(mktemp)
printf '%s' "$payload" | python3 "$root/release-note-digests.py" "$tag" "$sha" "$repo" "$amd" "$arm"
sh "$root/assemble-release-manifest.sh" --check-only \
  "$repo" "$version" "$tag" "$sha" "$amd" "$arm" "$out"
assets=$(mktemp -d)
gh release download "$tag" --repo "$gh_repo" --dir "$assets" \
  --pattern 'watchdog-linux-amd64.tar.gz' \
  --pattern 'watchdog-linux-arm64.tar.gz' \
  --pattern 'SHA256SUMS' \
  --pattern 'IMAGE-INSPECT'
(cd "$assets" && sha256sum -c SHA256SUMS)
sh "$root/publish-draft-release.sh" "$tag"
rm -f "$amd" "$arm" "$out"
