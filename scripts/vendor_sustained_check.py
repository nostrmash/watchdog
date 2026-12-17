#!/usr/bin/env python3
"""Score vendor sustained recovery from vendor_checks snapshots.

Each snapshot is JSON in the shape returned by D1 (`results` rows) or a list of
rows. Pass when at least three consecutive snapshots show complete coverage for
both production vendor monitors, with no error_code on either row.

This does not call GitHub or production. Point it at exports you already have.
"""

import json
import sys
from pathlib import Path

REQUIRED_MONITORS = ("sfs-alby-hub", "sfs-btcpay")
DEFAULT_STREAK = 3


def d1_rows(payload):
    rows = []

    def walk(node):
        if isinstance(node, dict) and isinstance(node.get("results"), list):
            rows.extend(node["results"])
        elif isinstance(node, list):
            for value in node:
                walk(value)
        elif isinstance(node, dict):
            for value in node.values():
                walk(value)

    walk(payload)
    return rows


def load_snapshot(path: Path):
    return json.loads(path.read_text())


def row_complete(row):
    if row.get("monitor_id") not in REQUIRED_MONITORS:
        return None
    if row.get("coverage") != "complete":
        return False
    if row.get("error_code"):
        return False
    return True


def snapshot_complete(payload):
    by_id = {}
    for row in d1_rows(payload):
        monitor_id = row.get("monitor_id")
        if monitor_id in REQUIRED_MONITORS:
            by_id[monitor_id] = row
    for monitor_id in REQUIRED_MONITORS:
        row = by_id.get(monitor_id)
        if not row or not row_complete(row):
            return False
    return True


def longest_complete_streak(flags):
    best = 0
    current = 0
    for flag in flags:
        if flag:
            current += 1
            best = max(best, current)
        else:
            current = 0
    return best


def parse_args(argv):
    streak_need = DEFAULT_STREAK
    paths = []
    index = 1
    if len(argv) < 2:
        return None, None, 2
    if argv[1] in ("-h", "--help"):
        return None, None, 2
    if argv[1] == "--dir":
        if len(argv) < 3:
            return None, None, 2
        paths = sorted(Path(argv[2]).glob("**/*.json"))
        index = 3
    else:
        while index < len(argv) and not argv[index].startswith("--"):
            paths.append(Path(argv[index]))
            index += 1
    while index < len(argv):
        if argv[index] == "--streak" and index + 1 < len(argv):
            streak_need = int(argv[index + 1])
            index += 2
        else:
            print(f"unknown argument: {argv[index]}", file=sys.stderr)
            return None, None, 2
    return paths, streak_need, 0


def main(argv):
    paths, streak_need, code = parse_args(argv)
    if code != 0:
        print(
            "usage: vendor_sustained_check.py SNAPSHOT.json [SNAPSHOT.json ...]\n"
            "   or: vendor_sustained_check.py --dir HOURLY_DIR [--streak N]\n"
            f"Default streak is {DEFAULT_STREAK} consecutive complete snapshots.",
            file=sys.stderr,
        )
        return 2 if paths is None else code

    if not paths:
        print("no snapshots", file=sys.stderr)
        return 2

    flags = []
    details = []
    for path in paths:
        try:
            ok = snapshot_complete(load_snapshot(path))
        except (OSError, json.JSONDecodeError) as error:
            print(f"{path}: unreadable ({error})", file=sys.stderr)
            return 1
        flags.append(ok)
        details.append((path.name, ok))

    streak = longest_complete_streak(flags)
    report = {
        "snapshots": len(paths),
        "longestCompleteStreak": streak,
        "requiredStreak": streak_need,
        "pass": streak >= streak_need,
        "order": [{"name": name, "complete": complete} for name, complete in details],
    }
    print(json.dumps(report, indent=2))
    return 0 if report["pass"] else 1


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))