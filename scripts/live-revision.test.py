#!/usr/bin/env python3
"""Regression cases for configuration-only Worker provenance."""

import json
import subprocess
import tempfile
from pathlib import Path

SHA_A = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
SHA_B = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
SHA_C = "cccccccccccccccccccccccccccccccccccccccc"
ETAG = "ee2f1a0d846b278a7731bc9ef169edaeec3e1073a797589cbf6953ec6ee3acc9"
OTHER = "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"
DATABASE = "fbb00d08-4cd1-40a3-a4c5-437a439c1a09"
NAMESPACE = "b47d426a56c1400394b9006a7225c355"
ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts" / "live-revision.py"


def version(vid, number, created, message, etag, revision, database=DATABASE, namespace=NAMESPACE):
    bindings = [
        {"name": "DB", "type": "d1", "id": database, "database_id": database},
        {
            "name": "MARMOT_SENDER",
            "type": "durable_object_namespace",
            "namespace_id": namespace,
        },
    ]
    if revision is not None:
        bindings.append({"name": "WATCHDOG_REVISION", "type": "plain_text", "text": revision})
    return {
        "id": vid,
        "number": number,
        "metadata": {"created_on": created},
        "annotations": {
            "workers/message": message,
            "workers/triggered_by": "version_upload" if message else "secret",
        },
        "resources": {"script": {"etag": etag}, "bindings": bindings},
    }


def document(active_id, versions, message="", percentage=100, scheduler=None, extra_slots=None):
    slots = [{"version_id": active_id, "percentage": percentage}]
    if extra_slots:
        slots.extend(extra_slots)
    body = {
        "deployment": {
            "id": "deploy-1",
            "created_on": "2026-12-14T12:25:18.539518Z",
            "annotations": {"workers/message": message, "workers/triggered_by": "secret"},
            "versions": slots,
        },
        "versionCatalog": versions,
        "expected": {"databaseId": DATABASE, "namespaceId": NAMESPACE},
    }
    if scheduler is not None:
        body["schedulerRevision"] = scheduler
    return body


def run(body):
    with tempfile.NamedTemporaryFile("w", suffix=".json", delete=False) as handle:
        json.dump(body, handle)
        path = handle.name
    return subprocess.run(
        ["python3", str(SCRIPT), path],
        text=True,
        capture_output=True,
        check=False,
    )


def expect_sha(body, sha):
    result = run(body)
    if result.returncode != 0 or result.stdout.strip() != sha:
        raise SystemExit(
            f"expected {sha}, got {result.returncode} {result.stdout!r} {result.stderr!r}"
        )


def expect_error(body, reason):
    result = run(body)
    if result.returncode != 3 or reason not in result.stderr:
        raise SystemExit(
            f"expected {reason}, got {result.returncode} {result.stdout!r} {result.stderr!r}"
        )


annotated = version("v-annotated", 55, "2026-12-14T07:41:06Z", SHA_A, ETAG, SHA_A)
active = version("v-active", 57, "2026-12-14T12:25:18Z", "", ETAG, SHA_A)
middle = version("v-middle", 56, "2026-12-14T12:09:02Z", "", ETAG, SHA_A)
decoy = version("v-decoy", 56, "2026-12-14T12:09:02Z", SHA_B, OTHER, SHA_B)

expect_sha(
    document("v-annotated", [annotated], message=SHA_A, scheduler=SHA_A),
    SHA_A,
)
expect_sha(
    document("v-active", [active, middle, annotated, decoy], scheduler=SHA_A),
    SHA_A,
)
expect_sha(document("v-active", [active, annotated]), SHA_A)
expect_error(
    document(
        "v-active",
        [version("v-active", 57, "2026-12-14T12:25:18Z", "", OTHER, SHA_A), annotated],
    ),
    "unknown code deployment",
)
expect_error(
    document(
        "v-active",
        [version("v-active", 57, "2026-12-14T12:25:18Z", "", ETAG, SHA_B), annotated],
    ),
    "forged revision binding",
)
expect_error(
    document(
        "v-active",
        [
            version("v-active", 57, "2026-12-14T12:25:18Z", "", ETAG, SHA_A, database="other-db"),
            annotated,
        ],
    ),
    "unexpected resource identity",
)
expect_error(
    document(
        "v-active",
        [
            {
                "id": "v-active",
                "number": 57,
                "metadata": {"created_on": "2026-12-14T12:25:18Z"},
                "annotations": {},
                "resources": {"script": {}, "bindings": []},
            }
        ],
    ),
    "missing version metadata",
)
expect_error(
    document("v-active", [active], extra_slots=[{"version_id": "v-other", "percentage": 50}]),
    "multiple active versions",
)
expect_error(document("v-missing", [annotated]), "missing version metadata")
expect_error(
    document("v-annotated", [annotated], message=SHA_B),
    "inconsistent revision binding",
)
expect_error(
    document("v-active", [active, annotated], scheduler=SHA_C),
    "scheduler revision disagrees",
)
expect_error(
    document(
        "v-active",
        [
            active,
            version("v-bad", 55, "2026-12-14T07:41:06Z", SHA_A, ETAG, SHA_B),
        ],
    ),
    "inconsistent revision binding",
)
bare = version("v-active", 57, "2026-12-14T12:25:18Z", "", ETAG, None)
expect_sha(document("v-active", [bare, annotated]), SHA_A)
expect_sha(document("v-active", [active, annotated], scheduler=""), SHA_A)

summary_left = ROOT / "scripts" / "live-revision.py"
with tempfile.TemporaryDirectory() as temp:
    left = Path(temp) / "left.json"
    right = Path(temp) / "right.json"
    changed = Path(temp) / "changed.json"
    payload = {
        "sha": SHA_A,
        "versionId": "v-active",
        "kind": "configuration-only",
        "etag": ETAG,
        "databaseId": DATABASE,
        "namespaceId": NAMESPACE,
    }
    left.write_text(json.dumps(payload))
    right.write_text(json.dumps(payload))
    other = dict(payload)
    other["versionId"] = "v-other"
    changed.write_text(json.dumps(other))
    same = subprocess.run(
        ["python3", str(SCRIPT), "--compare", str(left), str(right)],
        text=True,
        capture_output=True,
        check=False,
    )
    if same.returncode != 0:
        raise SystemExit(f"same identity was rejected: {same.stderr}")
    diff = subprocess.run(
        ["python3", str(SCRIPT), "--compare", str(left), str(changed)],
        text=True,
        capture_output=True,
        check=False,
    )
    if diff.returncode != 3 or "configuration changed during deployment preparation" not in diff.stderr:
        raise SystemExit(f"changed identity was accepted: {diff.returncode} {diff.stderr}")

deploy = (ROOT / "scripts" / "production-deploy.sh").read_text()
evidence = (ROOT / "scripts" / "production_evidence.py").read_text()
for needle in ("--collect", "--recheck", "--compare"):
    if needle not in deploy:
        raise SystemExit(f"production-deploy.sh does not {needle}")
if "--collect" not in evidence:
    raise SystemExit("production evidence does not use the live revision collector")
if "deployments status" in evidence and "live-revision" not in evidence:
    raise SystemExit("production evidence still reads the deployment message directly")

print("live revision ok")
