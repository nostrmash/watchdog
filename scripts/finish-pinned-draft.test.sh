#!/bin/sh
# A draft is published only when its notes match the registry tags and its
# archives match SHA256SUMS. This path does not upload or create a tag.
set -eu
cd "$(dirname "$0")/.."

bin=$(mktemp -d)
log=$(mktemp)
sha=974d7f7d870c33dbe9df5cdcbc0eda4d2f092f0d
amd_digest=ghcr.io/nostrmash/watchdog@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
arm_digest=ghcr.io/nostrmash/watchdog@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb
notes=$(printf '## Install\n\nlinux/amd64: `%s`\nlinux/arm64: `%s`\nCommit: `%s`\n' "$amd_digest" "$arm_digest" "$sha")
assets='["watchdog-linux-amd64.tar.gz","watchdog-linux-arm64.tar.gz","SHA256SUMS","IMAGE-INSPECT"]'

python3 - "$bin/draft.json" "$notes" "$assets" <<'PY'
import json
import sys
path, notes, assets = sys.argv[1:]
with open(path, "w", encoding="utf-8") as handle:
    json.dump([{
        "tag_name": "v0.4.0",
        "draft": True,
        "body": notes,
        "assets": [{"name": name} for name in json.loads(assets)],
    }], handle)
PY
python3 - "$bin/empty.json" <<'PY'
import json
import sys
with open(sys.argv[1], "w", encoding="utf-8") as handle:
    json.dump([{"tag_name": "v0.4.0", "draft": True, "body": "", "assets": []}], handle)
PY
python3 - "$bin/published.json" "$notes" <<'PY'
import json
import sys
path, notes = sys.argv[1:]
with open(path, "w", encoding="utf-8") as handle:
    json.dump([{"tag_name": "v0.4.0", "draft": False, "body": notes, "assets": []}], handle)
PY

cat >"$bin/gh" <<'EOF'
#!/bin/sh
set -eu
printf '%s\n' "$*" >> "$GH_LOG"
if [ "$1" = "api" ]; then
  cat "$GH_API_BODY"
  exit 0
fi
if [ "$1" = "release" ] && [ "$2" = "download" ]; then
  dir=
  prev=
  for arg in "$@"; do
    if [ "$prev" = "--dir" ]; then
      dir=$arg
    fi
    prev=$arg
  done
  printf 'amd\n' >"$dir/watchdog-linux-amd64.tar.gz"
  printf 'arm\n' >"$dir/watchdog-linux-arm64.tar.gz"
  printf 'inspect\n' >"$dir/IMAGE-INSPECT"
  (
    cd "$dir"
    sha256sum watchdog-linux-amd64.tar.gz watchdog-linux-arm64.tar.gz > SHA256SUMS
  )
  exit 0
fi
if [ "$1" = "release" ] && [ "$2" = "edit" ]; then
  exit 0
fi
echo "unexpected gh $*" >&2
exit 1
EOF
cat >"$bin/docker" <<'EOF'
#!/bin/sh
set -eu
printf '%s\n' "$*" >> "$DOCKER_LOG"
if [ "$1" = "buildx" ] && [ "$2" = "imagetools" ] && [ "$3" = "create" ]; then
  echo "a pinned draft created a tag" >&2
  exit 1
fi
if [ "$1" = "buildx" ] && [ "$2" = "imagetools" ] && [ "$3" = "inspect" ]; then
  ref=$4
  case "$ref" in
    *@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa)
      printf '%s\n' "Platform: linux/amd64" "org.opencontainers.image.revision: ${EXPECTED_SHA}"
      ;;
    *@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb)
      printf '%s\n' "Platform: linux/arm64" "org.opencontainers.image.revision: ${EXPECTED_SHA}"
      ;;
    ghcr.io/nostrmash/watchdog:0.4.0|ghcr.io/nostrmash/watchdog:v0.4.0)
      printf '%s\n' \
        "ghcr.io/nostrmash/watchdog@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" \
        "ghcr.io/nostrmash/watchdog@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
      ;;
    *)
      echo "unexpected inspect $ref" >&2
      exit 1
      ;;
  esac
  exit 0
fi
echo "unexpected docker $*" >&2
exit 1
EOF
chmod +x "$bin/gh" "$bin/docker"
export GH_LOG="$log" DOCKER_LOG="$log" PATH="$bin:$PATH" EXPECTED_SHA="$sha" GITHUB_REPOSITORY=nostrmash/watchdog

: >"$log"
GH_API_BODY="$bin/draft.json" sh scripts/finish-pinned-draft.sh \
  ghcr.io/nostrmash/watchdog 0.4.0 v0.4.0 "$sha"
grep -q 'release edit v0.4.0 --repo nostrmash/watchdog --draft=false' "$log"
if grep -q 'release upload' "$log" || grep -q 'imagetools create' "$log"; then
  echo "finishing a draft replaced its images or archives" >&2
  exit 1
fi

: >"$log"
if GH_API_BODY="$bin/empty.json" sh scripts/finish-pinned-draft.sh \
  ghcr.io/nostrmash/watchdog 0.4.0 v0.4.0 "$sha" >/tmp/finish-empty.txt 2>&1; then
  echo "an empty draft was published" >&2
  exit 1
fi
if grep -q 'release edit' "$log" || grep -q 'imagetools create' "$log"; then
  echo "an empty draft was changed" >&2
  exit 1
fi

: >"$log"
GH_API_BODY="$bin/published.json" sh scripts/finish-pinned-draft.sh \
  ghcr.io/nostrmash/watchdog 0.4.0 v0.4.0 "$sha"
if grep -q 'release edit' "$log" || grep -q 'imagetools create' "$log"; then
  echo "an already published release was changed" >&2
  exit 1
fi

echo "finish pinned draft ok"
