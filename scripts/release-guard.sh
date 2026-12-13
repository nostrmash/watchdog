#!/bin/sh
# One publisher for a release tag.
#
# claim creates refs/release-guards/<tag> pointing at the qualified commit.
# The create is atomic: a second caller gets "held" and must not write a
# registry tag. release deletes that ref only when both registry tags are
# still absent, so a failed attempt can retry and a tag that was created
# cannot be claimed again.
set -eu

action=${1:?action}
tag=${2:?tag}
repo=${GITHUB_REPOSITORY:?}
printf '%s' "$tag" | grep -Eq '^v[0-9]+\.[0-9]+\.[0-9]+$'
guard="refs/release-guards/${tag}"

case "$action" in
  claim)
    sha=${3:?sha}
    printf '%s' "$sha" | grep -Eq '^[0-9a-f]{40}$'
    out=$(mktemp)
    err=$(mktemp)
    if gh api --method POST "repos/${repo}/git/refs" -f ref="$guard" -f sha="$sha" >"$out" 2>"$err"; then
      rm -f "$out" "$err"
      echo claimed
      exit 0
    fi
    if grep -F -q 'already exists' "$err" || grep -F -q 'already exists' "$out"; then
      rm -f "$out" "$err"
      echo held
      exit 0
    fi
    cat "$err" >&2
    rm -f "$out" "$err"
    exit 1
    ;;
  release)
    image_repo=${3:?image repo}
    version=${4:?version}
    printf '%s' "$version" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$'
    for name in "$version" "$tag"; do
      err=$(mktemp)
      if docker buildx imagetools inspect "${image_repo}:${name}" >/dev/null 2>"$err"; then
        rm -f "$err"
        echo "keeping the guard because ${image_repo}:${name} exists" >&2
        exit 0
      fi
      if ! grep -Eq 'manifest unknown|no such manifest|not found|MANIFEST_UNKNOWN' "$err"; then
        cat "$err" >&2
        rm -f "$err"
        echo "not releasing the guard; the registry lookup failed" >&2
        exit 1
      fi
      rm -f "$err"
    done
    gh api --method DELETE "repos/${repo}/git/refs/release-guards/${tag}" >/dev/null
    ;;
  *)
    echo "unknown guard action" >&2
    exit 1
    ;;
esac
