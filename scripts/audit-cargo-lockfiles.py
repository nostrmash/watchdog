#!/usr/bin/env python3
"""Audit every maintained Cargo lockfile and apply bounded advisory dispositions.

Vulnerabilities fail the run unless a current disposition names the same
advisory, package, version, and lockfile. Warnings are printed and must be
present in the disposition register, but they do not fail the run. Stale
accepted vulnerabilities fail the run. JavaScript audits are out of scope.
"""

from __future__ import annotations

import json
import subprocess
import sys
from datetime import date
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DISPOSITIONS = ROOT / "security" / "advisory-dispositions.json"
LOCKFILES = [
    "Cargo.lock",
    "crates/watchdog-marmot/Cargo.lock",
    "crates/watchdog-marmot-worker/Cargo.lock",
    "probes/mdk-engine/Cargo.lock",
    "probes/mdk-storage/Cargo.lock",
    "probes/mls-durable/Cargo.lock",
]


def load_dispositions() -> list[dict]:
    data = json.loads(DISPOSITIONS.read_text())
    findings = data.get("findings")
    if not isinstance(findings, list):
        raise SystemExit("security/advisory-dispositions.json is missing findings")
    return findings


def audit(lockfile: str) -> dict:
    result = subprocess.run(
        ["cargo", "audit", "--json", "--file", lockfile],
        cwd=ROOT,
        capture_output=True,
        text=True,
    )
    stdout = result.stdout.strip()
    if not stdout:
        sys.stderr.write(result.stderr)
        raise SystemExit(f"cargo audit produced no JSON for {lockfile}")
    try:
        return json.loads(stdout)
    except json.JSONDecodeError as exc:
        sys.stderr.write(result.stderr)
        raise SystemExit(f"cargo audit JSON for {lockfile} could not be parsed: {exc}") from exc


def warning_entries(report: dict) -> list[dict]:
    warnings = report.get("warnings") or {}
    entries: list[dict] = []
    if isinstance(warnings, dict):
        for group in warnings.values():
            if isinstance(group, list):
                entries.extend(group)
    return entries


def finding_key(advisory_id: str, package: str, version: str, lockfile: str) -> tuple[str, str, str, str]:
    return (advisory_id, package, version, lockfile)


def main() -> int:
    today = date.today()
    dispositions = load_dispositions()
    documented = {}
    accepted = {}
    for entry in dispositions:
        for lockfile in entry.get("lockfiles") or []:
            documented[finding_key(entry["id"], entry["package"], entry["version"], lockfile)] = entry
        for lockfile in entry.get("acceptedForLockfiles") or []:
            accepted[finding_key(entry["id"], entry["package"], entry["version"], lockfile)] = entry

    failures: list[str] = []
    seen_accepted: set[tuple[str, str, str, str]] = set()

    for lockfile in LOCKFILES:
        print(f"==> cargo audit {lockfile}")
        human = subprocess.run(["cargo", "audit", "--file", lockfile], cwd=ROOT)
        report = audit(lockfile)
        vulnerabilities = (report.get("vulnerabilities") or {}).get("list") or []
        warnings = warning_entries(report)

        for item in warnings:
            advisory = item.get("advisory") or {}
            package = item.get("package") or {}
            key = finding_key(advisory.get("id", ""), package.get("name", ""), package.get("version", ""), lockfile)
            if key not in documented:
                failures.append(
                    f"{lockfile}: undocumented {item.get('kind')} {advisory.get('id')} "
                    f"{package.get('name')} {package.get('version')}"
                )

        for item in vulnerabilities:
            advisory = item.get("advisory") or {}
            package = item.get("package") or {}
            key = finding_key(advisory.get("id", ""), package.get("name", ""), package.get("version", ""), lockfile)
            disposition = accepted.get(key)
            if disposition is None:
                failures.append(
                    f"{lockfile}: vulnerability {advisory.get('id')} "
                    f"{package.get('name')} {package.get('version')}"
                )
                continue
            review = date.fromisoformat(disposition["nextReview"])
            if review < today:
                failures.append(
                    f"{lockfile}: accepted {advisory.get('id')} review date {disposition['nextReview']} has passed"
                )
                continue
            seen_accepted.add(key)
            print(
                f"accepted until {disposition['nextReview']}: {advisory.get('id')} "
                f"{package.get('name')} {package.get('version')} in {lockfile}"
            )

        if human.returncode not in (0, 1) and not vulnerabilities:
            failures.append(f"{lockfile}: cargo audit exited {human.returncode}")

    for key, disposition in accepted.items():
        if key not in seen_accepted:
            failures.append(
                f"stale accepted advisory {disposition['id']} {disposition['package']} "
                f"{disposition['version']} in {key[3]}"
            )

    if failures:
        print("\nCargo lockfile audit failed:", file=sys.stderr)
        for failure in failures:
            print(f"  {failure}", file=sys.stderr)
        return 1

    print("\nAll six Cargo lockfiles were audited. Documented warnings remain visible.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
