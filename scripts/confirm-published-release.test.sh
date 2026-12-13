#!/bin/sh
# A published release is read from its notes. The registry tags are not
# created, and the release is not edited.
set -eu
cd "$(dirname "$0")/.."

bin=$(mktemp -d)
log=$(mktemp)
sha=974d7f7d870c33dbe9df5cdcbc0eda4d2f092f0d
amd_digest=ghcr.io/nostrmash/watchdog@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
arm_digest=ghcr.io/nostrmash/watchdog@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb
notes=$(printf '## Install\n\nlinux/amd64: `%s`\nlinux/arm64: `%s`\nCommit: `%s`\n' "$amd_digest" "$arm_digest" "$sha")

python3 - "$bin/published.json" "$notes" <<'PY'
import json
import sys
path, notes = sys.argv[1:]
with open(path, "w", encoding="utf-8") as handle:
    json.dump([{"tag_name": "v0.4.0", "draft": False, "body": notes, "assets": []}], handle)
PY
python3 - "$bin/draft.json" <<'PY'
import json
import sys
with open(sys.argv[1], "w", encoding="utf-8") as handle:
    json.dump([{"tag_name": "v0.4.0", "draft": True, "body": "", "assets": []}], handle)
PY

cat >"$bin/gh" <<'EOF'
#!/bin/sh
set -eu
printf '%s\n' "$*" >> "$GH_LOG"
if [ "$1" = "api" ]; then
  cat "$GH_API_BODY"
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
  echo "a published release created a tag" >&2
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
      if [ "${TAG_DIFFERENT:-}" = "1" ]; then
        printf '%s\n' "ghcr.io/nostrmash/watchdog@sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"
      else
        printf '%s\n' \
          "ghcr.io/nostrmash/watchdog@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" \
          "ghcr.io/nostrmash/watchdog@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
      fi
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
GH_API_BODY="$bin/published.json" sh scripts/confirm-published-release.sh \
  ghcr.io/nostrmash/watchdog 0.4.0 v0.4.0 "$sha"
if grep -q 'imagetools create' "$log" || grep -q 'release edit' "$log" || grep -q 'release upload' "$log"; then
  echo "a published release was changed" >&2
  exit 1
fi

: >"$log"
if GH_API_BODY="$bin/draft.json" sh scripts/confirm-published-release.sh \
  ghcr.io/nostrmash/watchdog 0.4.0 v0.4.0 "$sha" >/tmp/confirm-draft.txt 2>&1; then
  echo "a draft was treated as published" >&2
  exit 1
fi

: >"$log"
if TAG_DIFFERENT=1 GH_API_BODY="$bin/published.json" sh scripts/confirm-published-release.sh \
  ghcr.io/nostrmash/watchdog 0.4.0 v0.4.0 "$sha" >/tmp/confirm-different.txt 2>&1; then
  echo "a moved published tag was accepted" >&2
  exit 1
fi
if grep -q 'imagetools create' "$log"; then
  echo "a moved published tag was rewritten" >&2
  exit 1
fi

echo "confirm published release ok"
