#!/usr/bin/env python3
"""Print the source commit of the Worker that is serving traffic.

A deployment whose workers/message ends in a 40-hex commit is that commit.
An emergency message may put the reason first and the commit last.

A configuration-only version has no workers/message. Its source is the newest
older annotated version with the same script etag and the same D1 database and
Durable Object namespace. WATCHDOG_REVISION is compared with that result. It
is never enough on its own. The checks scheduler is the same kind of
corroboration when a revision was recorded there.

The script exits 0 and prints nothing when the Worker has no deployment. It
exits 3 when a deployment exists and the source cannot be proved. It does not
print binding values.
"""

import json
import os
import re
import subprocess
import sys

PATTERN = re.compile(r"^[0-9a-fA-F]{40}$")
EXPECTED_DATABASE_ID = "fbb00d08-4cd1-40a3-a4c5-437a439c1a09"
EXPECTED_NAMESPACE_ID = "b47d426a56c1400394b9006a7225c355"
SUMMARY_KEYS = ("sha", "versionId", "kind", "etag", "databaseId", "namespaceId")


class Unreadable(Exception):
    pass


def sha_from_message(message):
    for token in reversed(str(message).split()):
        if PATTERN.match(token):
            return token.lower()
    return ""


def message_of(node):
    if not isinstance(node, dict):
        return ""
    annotations = node.get("annotations") or {}
    if isinstance(annotations, dict):
        return annotations.get("workers/message") or ""
    return ""


def deployments(data):
    if isinstance(data, dict):
        result = data.get("result")
        if isinstance(result, dict) and isinstance(result.get("deployments"), list):
            return result["deployments"]
        if isinstance(data.get("deployments"), list):
            return data["deployments"]
        if any(key in data for key in ("created_on", "annotations", "versions")):
            return [data]
    if isinstance(data, list):
        return data
    return []


def percentage(item):
    try:
        return float(item.get("percentage") or 0)
    except (TypeError, ValueError):
        return 0.0


def active_slots(deployment):
    versions = deployment.get("versions") if isinstance(deployment, dict) else None
    if not isinstance(versions, list):
        return []
    return [item for item in versions if isinstance(item, dict) and percentage(item) > 0]


def binding(version, name):
    resources = version.get("resources") if isinstance(version, dict) else None
    if not isinstance(resources, dict):
        return None
    for item in resources.get("bindings") or []:
        if isinstance(item, dict) and item.get("name") == name:
            return item
    return None


def script_etag(version):
    resources = version.get("resources") if isinstance(version, dict) else None
    if not isinstance(resources, dict):
        return ""
    script = resources.get("script") or {}
    if not isinstance(script, dict):
        return ""
    return str(script.get("etag") or "")


def resource_ids(version):
    database = binding(version, "DB") or {}
    durable = binding(version, "MARMOT_SENDER") or {}
    database_id = str(database.get("id") or database.get("database_id") or "")
    other = str(database.get("database_id") or database.get("id") or "")
    if database_id and other and database_id != other:
        raise Unreadable("unexpected resource identity")
    namespace = str(durable.get("namespace_id") or durable.get("namespaceId") or "")
    return database_id, namespace


def revision_binding(version):
    item = binding(version, "WATCHDOG_REVISION")
    if item is None:
        return None
    text = str(item.get("text") or "")
    if text == "":
        return ""
    if text == "invalid" or not PATTERN.match(text):
        return "invalid"
    return text.lower()


def version_sort_key(version):
    number = version.get("number")
    if not isinstance(number, int):
        number = -1
    created = ""
    metadata = version.get("metadata") if isinstance(version, dict) else None
    if isinstance(metadata, dict):
        created = str(metadata.get("created_on") or "")
    if not created:
        created = str(version.get("created_on") or "")
    return (number, created)


def is_older(candidate, active):
    return version_sort_key(candidate) < version_sort_key(active)


def expected_resources(data):
    expected = data.get("expected") if isinstance(data, dict) else None
    if not isinstance(expected, dict):
        return EXPECTED_DATABASE_ID, EXPECTED_NAMESPACE_ID
    database = str(expected.get("databaseId") or EXPECTED_DATABASE_ID)
    namespace = str(expected.get("namespaceId") or EXPECTED_NAMESPACE_ID)
    return database, namespace


def require_agreement(label, actual, proven):
    if actual is None or actual == "":
        return
    if actual != proven:
        raise Unreadable(label)


def resolve_legacy(data):
    rows = deployments(data)
    if rows:
        def stamp(item):
            if isinstance(item, dict):
                return str(item.get("created_on") or "")
            return ""

        newest = max(rows, key=stamp)
        slots = active_slots(newest)
        if len(slots) > 1 or (len(slots) == 1 and percentage(slots[0]) != 100):
            raise Unreadable("multiple active versions")
        found = sha_from_message(message_of(newest))
        if found:
            return found
        raise Unreadable("the live deployment identity cannot be read")
    if data in ({}, [], None):
        return ""
    raise Unreadable("the live deployment identity cannot be read")


def resolve_catalog(data):
    deployment = data.get("deployment")
    if not isinstance(deployment, dict):
        raise Unreadable("missing version metadata")
    catalog = data.get("versionCatalog")
    if not isinstance(catalog, list):
        raise Unreadable("missing version metadata")
    slots = active_slots(deployment)
    if not slots and not deployment.get("id") and not message_of(deployment):
        return ""
    if len(slots) != 1 or percentage(slots[0]) != 100:
        raise Unreadable("multiple active versions")
    active_id = str(slots[0].get("version_id") or "")
    if not active_id:
        raise Unreadable("missing version metadata")
    matches = [item for item in catalog if isinstance(item, dict) and item.get("id") == active_id]
    if len(matches) != 1:
        raise Unreadable("missing version metadata")
    active = matches[0]
    etag = script_etag(active)
    if not etag:
        raise Unreadable("missing version metadata")
    database_id, namespace_id = resource_ids(active)
    expected_database, expected_namespace = expected_resources(data)
    if database_id != expected_database or namespace_id != expected_namespace:
        raise Unreadable("unexpected resource identity")
    if not database_id or not namespace_id:
        raise Unreadable("unexpected resource identity")

    own_message = sha_from_message(message_of(active))
    deployment_message = sha_from_message(message_of(deployment))
    if own_message:
        proven = own_message
        if deployment_message and deployment_message != proven:
            raise Unreadable("inconsistent revision binding")
    else:
        candidates = []
        for item in catalog:
            if not isinstance(item, dict) or item.get("id") == active_id:
                continue
            if not is_older(item, active):
                continue
            if script_etag(item) != etag:
                continue
            item_database, item_namespace = resource_ids(item)
            if (item_database, item_namespace) != (database_id, namespace_id):
                continue
            annotated = sha_from_message(message_of(item))
            if not annotated:
                continue
            candidates.append(item)
        if not candidates:
            raise Unreadable("unknown code deployment")
        chosen = max(candidates, key=version_sort_key)
        proven = sha_from_message(message_of(chosen))
        require_agreement("inconsistent revision binding", revision_binding(chosen), proven)
        if deployment_message and deployment_message != proven:
            raise Unreadable("inconsistent revision binding")
        tied = [
            item
            for item in candidates
            if version_sort_key(item) == version_sort_key(chosen)
            and sha_from_message(message_of(item)) != proven
        ]
        if tied:
            raise Unreadable("inconsistent revision binding")

    require_agreement("forged revision binding", revision_binding(active), proven)
    scheduler = data.get("schedulerRevision") if "schedulerRevision" in data else None
    if isinstance(scheduler, str) and scheduler != "":
        if not PATTERN.match(scheduler) or scheduler.lower() != proven:
            raise Unreadable("scheduler revision disagrees")
    return proven


def resolve(data):
    if isinstance(data, dict) and "versionCatalog" in data:
        return resolve_catalog(data)
    return resolve_legacy(data)


def summary_for(data, sha):
    deployment = data.get("deployment") if isinstance(data, dict) else None
    slots = active_slots(deployment or {})
    version_id = str(slots[0].get("version_id") or "") if len(slots) == 1 else ""
    catalog = data.get("versionCatalog") if isinstance(data, dict) else None
    active = {}
    if isinstance(catalog, list):
        for item in catalog:
            if isinstance(item, dict) and item.get("id") == version_id:
                active = item
                break
    database_id, namespace_id = ("", "")
    if active:
        database_id, namespace_id = resource_ids(active)
    if not sha and not version_id:
        kind = "absent"
    elif sha_from_message(message_of(active)):
        kind = "annotated"
    else:
        kind = "configuration-only"
    return {
        "sha": sha,
        "versionId": version_id,
        "kind": kind,
        "etag": script_etag(active) if active else "",
        "databaseId": database_id,
        "namespaceId": namespace_id,
    }


def write_summary(document):
    path = os.environ.get("LIVE_IDENTITY_OUT")
    if path:
        with open(path, "w", encoding="utf-8") as handle:
            json.dump(document, handle)


def load_json(path):
    try:
        with open(path, encoding="utf-8") as handle:
            return json.load(handle)
    except Exception as error:
        raise Unreadable("missing version metadata") from error


def parse_wrangler(raw):
    starts = [index for index in (raw.find("{"), raw.find("[")) if index >= 0]
    if not starts:
        raise Unreadable("missing version metadata")
    try:
        return json.loads(raw[min(starts) :])
    except Exception as error:
        raise Unreadable("missing version metadata") from error


def wrangler_json(args):
    try:
        raw = subprocess.check_output(
            ["pnpm", "exec", "wrangler", *args],
            text=True,
            stderr=subprocess.DEVNULL,
        )
    except Exception as error:
        raise Unreadable("missing version metadata") from error
    return parse_wrangler(raw)


def sanitize_version(version):
    if not isinstance(version, dict):
        raise Unreadable("missing version metadata")
    bindings = []
    for name in ("DB", "MARMOT_SENDER", "WATCHDOG_REVISION"):
        item = binding(version, name)
        if not isinstance(item, dict):
            continue
        kept = {"name": name, "type": item.get("type") or ""}
        if name == "DB":
            kept["id"] = item.get("id") or ""
            if item.get("database_id"):
                kept["database_id"] = item.get("database_id")
        elif name == "MARMOT_SENDER":
            kept["namespace_id"] = item.get("namespace_id") or item.get("namespaceId") or ""
        else:
            text = str(item.get("text") or "")
            if PATTERN.match(text):
                kept["text"] = text.lower()
            elif text:
                kept["text"] = "invalid"
        bindings.append(kept)
    metadata = version.get("metadata") if isinstance(version.get("metadata"), dict) else {}
    annotations = version.get("annotations") if isinstance(version.get("annotations"), dict) else {}
    return {
        "id": version.get("id") or "",
        "number": version.get("number") if isinstance(version.get("number"), int) else -1,
        "metadata": {"created_on": metadata.get("created_on") or version.get("created_on") or ""},
        "annotations": {
            "workers/message": annotations.get("workers/message") or "",
            "workers/triggered_by": annotations.get("workers/triggered_by") or "",
        },
        "resources": {
            "script": {"etag": script_etag(version)},
            "bindings": bindings,
        },
    }


def deployment_document(status):
    if not isinstance(status, dict):
        raise Unreadable("missing version metadata")
    annotations = status.get("annotations") if isinstance(status.get("annotations"), dict) else {}
    versions = status.get("versions") if isinstance(status.get("versions"), list) else []
    return {
        "id": status.get("id") or "",
        "created_on": status.get("created_on") or "",
        "annotations": {
            "workers/message": annotations.get("workers/message") or "",
            "workers/triggered_by": annotations.get("workers/triggered_by") or "",
        },
        "versions": versions,
    }


def scheduler_revision(config):
    try:
        payload = wrangler_json(
            [
                "d1",
                "execute",
                "DB",
                "--remote",
                "--config",
                config,
                "--json",
                "--command",
                "SELECT run_owner FROM scheduler_runs WHERE job_name = 'checks'",
            ]
        )
    except Unreadable:
        return None
    owners = []

    def walk(node):
        if isinstance(node, dict) and isinstance(node.get("results"), list):
            for row in node["results"]:
                if isinstance(row, dict) and isinstance(row.get("run_owner"), str):
                    owners.append(row["run_owner"])
        elif isinstance(node, list):
            for item in node:
                walk(item)
        elif isinstance(node, dict):
            for value in node.values():
                walk(value)

    walk(payload)
    if not owners:
        return ""
    suffix = owners[0].rsplit(":", 1)[-1]
    if PATTERN.match(suffix):
        return suffix.lower()
    return ""


def catalog_for(config, active_id):
    active = sanitize_version(
        wrangler_json(["versions", "view", active_id, "--config", config, "--json"])
    )
    catalog = [active]
    if sha_from_message(message_of(active)):
        return catalog
    if not script_etag(active):
        return catalog
    listing = wrangler_json(["versions", "list", "--config", config, "--json"])
    rows = listing if isinstance(listing, list) else []
    rows = sorted(
        [row for row in rows if isinstance(row, dict)],
        key=version_sort_key,
        reverse=True,
    )
    active_resources = resource_ids(active)
    for row in rows:
        if row.get("id") == active_id or not is_older(row, active):
            continue
        viewed = sanitize_version(
            wrangler_json(["versions", "view", row["id"], "--config", config, "--json"])
        )
        catalog.append(viewed)
        if (
            script_etag(viewed) == script_etag(active)
            and resource_ids(viewed) == active_resources
            and sha_from_message(message_of(viewed))
        ):
            break
    return catalog


def collect_document(config):
    status = wrangler_json(["deployments", "status", "--config", config, "--json"])
    deployment = deployment_document(status)
    slots = active_slots(deployment)
    if len(slots) != 1 or percentage(slots[0]) != 100:
        catalog = []
    else:
        catalog = catalog_for(config, str(slots[0].get("version_id") or ""))
    document = {
        "deployment": deployment,
        "versionCatalog": catalog,
        "expected": {
            "databaseId": EXPECTED_DATABASE_ID,
            "namespaceId": EXPECTED_NAMESPACE_ID,
        },
    }
    scheduler = scheduler_revision(config)
    if scheduler is not None:
        document["schedulerRevision"] = scheduler
    return document


def emit(data):
    sha = resolve(data)
    write_summary(summary_for(data, sha))
    if sha:
        print(sha)


def recheck(snapshot_path, config):
    previous = load_json(snapshot_path)
    if not isinstance(previous, dict) or any(key not in previous for key in SUMMARY_KEYS):
        raise Unreadable("missing version metadata")
    status = wrangler_json(["deployments", "status", "--config", config, "--json"])
    deployment = deployment_document(status)
    slots = active_slots(deployment)
    if previous.get("kind") == "absent":
        if slots or deployment.get("id"):
            raise Unreadable("configuration changed during deployment preparation")
        emit({"deployment": deployment, "versionCatalog": [], "expected": {}})
        return
    if len(slots) != 1 or percentage(slots[0]) != 100:
        raise Unreadable("configuration changed during deployment preparation")
    active_id = str(slots[0].get("version_id") or "")
    if active_id != previous.get("versionId"):
        raise Unreadable("configuration changed during deployment preparation")
    active = sanitize_version(
        wrangler_json(["versions", "view", active_id, "--config", config, "--json"])
    )
    database_id, namespace_id = resource_ids(active)
    if (
        script_etag(active) != previous.get("etag")
        or database_id != previous.get("databaseId")
        or namespace_id != previous.get("namespaceId")
    ):
        raise Unreadable("configuration changed during deployment preparation")
    message = sha_from_message(message_of(active))
    if previous.get("kind") == "annotated" and message != previous.get("sha"):
        raise Unreadable("configuration changed during deployment preparation")
    if previous.get("kind") == "configuration-only" and message:
        raise Unreadable("configuration changed during deployment preparation")
    require_agreement("forged revision binding", revision_binding(active), previous.get("sha"))
    proved = previous.get("sha") or ""
    if message and message != proved:
        raise Unreadable("configuration changed during deployment preparation")
    # The source was proved on the first read. This pass proves the active
    # version is still that one. A configuration-only version has no message,
    # so the summary keeps the proved commit instead of resolving again.
    write_summary(
        {
            "sha": previous.get("sha") or "",
            "versionId": active_id,
            "kind": previous.get("kind"),
            "etag": script_etag(active),
            "databaseId": database_id,
            "namespaceId": namespace_id,
        }
    )
    if proved:
        print(proved)


def compare(left_path, right_path):
    left = load_json(left_path)
    right = load_json(right_path)
    if not isinstance(left, dict) or not isinstance(right, dict):
        raise Unreadable("configuration changed during deployment preparation")
    for key in SUMMARY_KEYS:
        if left.get(key) != right.get(key):
            raise Unreadable("configuration changed during deployment preparation")


def main(argv):
    try:
        if len(argv) >= 3 and argv[1] == "--collect":
            emit(collect_document(argv[2]))
            return
        if len(argv) >= 4 and argv[1] == "--recheck":
            recheck(argv[2], argv[3])
            return
        if len(argv) >= 4 and argv[1] == "--compare":
            compare(argv[2], argv[3])
            return
        if len(argv) != 2:
            raise Unreadable("missing version metadata")
        emit(load_json(argv[1]))
    except Unreadable as error:
        print(error, file=sys.stderr)
        raise SystemExit(3)


if __name__ == "__main__":
    main(sys.argv)
