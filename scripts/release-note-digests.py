#!/usr/bin/env python3
"""Write the digest pair recorded in one release's notes.

Stdin is the `gh api` releases payload. Arguments are the tag, the qualified
commit, the image repository, and the two output paths. The notes have to
name that commit and one linux/amd64 digest and one linux/arm64 digest.
"""

import json
import re
import sys


def releases(raw):
    decoder = json.JSONDecoder()
    index = 0
    while index < len(raw):
        while index < len(raw) and raw[index].isspace():
            index += 1
        if index >= len(raw):
            break
        value, end = decoder.raw_decode(raw, index)
        index = end
        rows = value if isinstance(value, list) else [value]
        for row in rows:
            if isinstance(row, dict) and "tag_name" in row:
                yield row


def digest(repo, value):
    prefix = repo + "@sha256:"
    if not value.startswith(prefix) or len(value) != len(prefix) + 64:
        sys.exit("release notes digest is not for this repository")
    if any(char not in "0123456789abcdef" for char in value[-64:]):
        sys.exit("release notes digest is not hexadecimal")
    return value


def main():
    tag, sha, repo, amd_path, arm_path = sys.argv[1:]
    found = [row for row in releases(sys.stdin.read()) if row.get("tag_name") == tag]
    if len(found) != 1:
        sys.exit("release notes are not for one tag")
    body = found[0].get("body") or ""
    commit = re.search(r"^Commit: `([0-9a-f]{40})`$", body, re.M)
    amd = re.search(r"^linux/amd64: `([^`]+)`$", body, re.M)
    arm = re.search(r"^linux/arm64: `([^`]+)`$", body, re.M)
    if commit is None or amd is None or arm is None:
        sys.exit("release notes do not name the image digests")
    if commit.group(1) != sha:
        sys.exit("release notes name a different commit")
    amd_digest = digest(repo, amd.group(1))
    arm_digest = digest(repo, arm.group(1))
    if amd_digest == arm_digest:
        sys.exit("release notes use one digest for both architectures")
    with open(amd_path, "w", encoding="utf-8") as amd_file:
        amd_file.write(amd_digest + "\n")
    with open(arm_path, "w", encoding="utf-8") as arm_file:
        arm_file.write(arm_digest + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
