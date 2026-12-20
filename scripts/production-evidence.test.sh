#!/bin/sh
# The collector against canned API responses. Nothing here contacts production.
set -eu
cd "$(dirname "$0")/.."
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT

write_api() {
  dir=$1
  status=$2
  success_at=$3
  coverage=$4
  fault=$5
  mkdir -p "$dir"
  printf '%s\n' "{\"sha\":\"$6\"}" >"$dir/deployment.json"
  printf '%s\n' '{"live":true,"status":"ok"}' >"$dir/healthz.json"
  printf '%s\n' '{"database":"ok","schema":"ok","configuration":"ok"}' >"$dir/readyz.json"
  printf '%s\n' 'challenge' >"$dir/canonical.txt"
  printf '%s\n' 'ok' >"$dir/workers_dev.txt"
  printf '%s\n' '{"scripts":[{"name":"watchdog","crons":["* * * * *"]},{"name":"other","crons":["0 0 * * *"]}]}' >"$dir/schedules.json"
  printf '%s\n' '{"names":["DB","MARMOT_SENDER"]}' >"$dir/bindings.json"
  printf '%s\n' "{\"results\":[{\"job_name\":\"checks\",\"last_started_at\":$success_at,\"last_success_at\":$success_at,\"last_finished_at\":$success_at,\"last_error\":null,\"run_owner\":\"worker:$6\"}]}" >"$dir/scheduler.json"
  python3 - "$dir/authority.json" "$6" <<'PY'
import importlib.util, json, sys
spec = importlib.util.spec_from_file_location("production_evidence", "scripts/production_evidence.py")
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
json.dump(mod.healthy_authority(sys.argv[2]), open(sys.argv[1], "w"))
PY
  printf '%s\n' "{\"results\":[{\"monitor_id\":\"sfs-web\",\"status\":\"$status\",\"error_class\":\"\"}]}" >"$dir/monitors.json"
  printf '%s\n' "{\"results\":[{\"monitor_id\":\"sfs-alby-hub\",\"coverage\":\"$coverage\",\"error_code\":\"feeds_not_fresh\"}]}" >"$dir/vendor.json"
  if [ "$fault" = "yes" ]; then
    printf '%s\n' '{"results":[{"updated_at":5000,"last_error":"schema_not_ready"}]}' >"$dir/dead.json"
  else
    printf '%s\n' '{"results":[{"updated_at":1000,"last_error":"relay timeout"}]}' >"$dir/dead.json"
  fi
}

write_api "$root/before-api" healthy 1000 unavailable no abcdefabcdefabcdefabcdefabcdefabcdefabcd
write_api "$root/after-api" down 5000 unavailable no abcdefabcdefabcdefabcdefabcdefabcdefabcd
EXPECTED_SHA=abcdefabcdefabcdefabcdefabcdefabcdefabcd DEPLOY_STARTED_MS=2000 \
  python3 scripts/production_evidence.py --fixture "$root/before-api" "$root/before"
EXPECTED_SHA=abcdefabcdefabcdefabcdefabcdefabcdefabcd DEPLOY_STARTED_MS=2000 \
  python3 scripts/production_evidence.py --fixture "$root/after-api" "$root/after"
# The two observations are different, and neither collect copied itself into both roles.
before=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["monitors"][0]["status"])' "$root/before/observation.json")
after=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["monitors"][0]["status"])' "$root/after/observation.json")
test "$before" = "healthy"
test "$after" = "down"
test "$before" != "$after"
python3 -c 'import json,sys; body=json.load(open(sys.argv[1])); feed=body["vendorFeeds"][0]; assert feed["coverage"]=="unavailable" and feed["reason"]=="feeds_not_fresh"' "$root/after/after.json"
python3 -c 'import json,sys; body=json.load(open(sys.argv[1])); assert body["newDeployFaults"]==0 and body["available"] is True' "$root/after/dead_letters.json"
python3 -c 'import json,sys; body=json.load(open(sys.argv[1])); assert body["successAfterUpload"] is True and body["buildId"]=="abcdefabcdefabcdefabcdefabcdefabcdefabcd"' "$root/after/scheduler.json"
printf '%s\n' '{"results":[{"job_name":"checks","last_started_at":5000,"last_success_at":5000,"last_finished_at":5000,"last_error":null,"run_owner":"worker"}]}' >"$root/after-api/scheduler.json"
EXPECTED_SHA=abcdefabcdefabcdefabcdefabcdefabcdefabcd DEPLOY_STARTED_MS=2000 \
  python3 scripts/production_evidence.py --fixture "$root/after-api" "$root/unnamed"
python3 -c 'import json,sys; body=json.load(open(sys.argv[1])); assert body["successAfterUpload"] is False' "$root/unnamed/scheduler.json"
printf '%s\n' "{\"results\":[{\"job_name\":\"checks\",\"last_started_at\":5000,\"last_success_at\":5000,\"last_finished_at\":5000,\"last_error\":null,\"run_owner\":\"worker:abcdefabcdefabcdefabcdefabcdefabcdefabcd\"}]}" >"$root/after-api/scheduler.json"

# No checks row must not satisfy a zero threshold. A success from before the
# upload must not satisfy the post-upload fence. Repeating the same commit
# still needs a success after this verification opened.
printf '%s\n' '{"results":[{"job_name":"updates","last_success_at":5000,"last_finished_at":5000,"last_error":null}]}' >"$root/after-api/scheduler.json"
EXPECTED_SHA=abcdefabcdefabcdefabcdefabcdefabcdefabcd DEPLOY_STARTED_MS=0 NOW_MS=6000 \
  python3 scripts/production_evidence.py --fixture "$root/after-api" "$root/no-checks"
python3 -c 'import json,sys; body=json.load(open(sys.argv[1])); assert body["successAfterUpload"] is False and body["available"] is True' "$root/no-checks/scheduler.json"
printf '%s\n' '{"results":[{"job_name":"checks","last_started_at":1000,"last_success_at":1000,"last_finished_at":1000,"last_error":null,"run_owner":"worker:abcdefabcdefabcdefabcdefabcdefabcdefabcd"}]}' >"$root/after-api/scheduler.json"
EXPECTED_SHA=abcdefabcdefabcdefabcdefabcdefabcdefabcd DEPLOY_STARTED_MS=2000 \
  python3 scripts/production_evidence.py --fixture "$root/after-api" "$root/pre-upload"
python3 -c 'import json,sys; body=json.load(open(sys.argv[1])); assert body["successAfterUpload"] is False' "$root/pre-upload/scheduler.json"
EXPECTED_SHA=abcdefabcdefabcdefabcdefabcdefabcdefabcd DEPLOY_STARTED_MS=0 NOW_MS=2000 CHECKS_FRESH_MS=180000 \
  python3 scripts/production_evidence.py --fixture "$root/after-api" "$root/repeat"
python3 -c 'import json,sys; body=json.load(open(sys.argv[1])); assert body["successAfterUpload"] is False' "$root/repeat/scheduler.json"
printf '%s\n' '{"results":[{"job_name":"checks","last_started_at":1500,"last_success_at":1800,"last_finished_at":1800,"last_error":null,"run_owner":"worker:abcdefabcdefabcdefabcdefabcdefabcdefabcd"}]}' >"$root/after-api/scheduler.json"
EXPECTED_SHA=abcdefabcdefabcdefabcdefabcdefabcdefabcd DEPLOY_STARTED_MS=1500 \
  python3 scripts/production_evidence.py --fixture "$root/after-api" "$root/fresh"
python3 -c 'import json,sys; body=json.load(open(sys.argv[1])); assert body["successAfterUpload"] is True' "$root/fresh/scheduler.json"
printf '%s\n' '{"results":[{"job_name":"checks","last_started_at":1500,"last_success_at":1800,"last_finished_at":1800,"last_error":null,"run_owner":"worker:1111111111111111111111111111111111111111"}]}' >"$root/after-api/scheduler.json"
EXPECTED_SHA=abcdefabcdefabcdefabcdefabcdefabcdefabcd DEPLOY_STARTED_MS=1500 \
  python3 scripts/production_evidence.py --fixture "$root/after-api" "$root/previous-sha"
python3 -c 'import json,sys; body=json.load(open(sys.argv[1])); assert body["successAfterUpload"] is False' "$root/previous-sha/scheduler.json"
printf '%s\n' '{"results":[{"job_name":"checks","last_started_at":2000,"last_success_at":1000,"last_finished_at":null,"last_error":null,"run_owner":"worker:abcdefabcdefabcdefabcdefabcdefabcdefabcd"}]}' >"$root/after-api/scheduler.json"
EXPECTED_SHA=abcdefabcdefabcdefabcdefabcdefabcdefabcd DEPLOY_STARTED_MS=500 \
  python3 scripts/production_evidence.py --fixture "$root/after-api" "$root/started"
python3 -c 'import json,sys; body=json.load(open(sys.argv[1])); assert body["successAfterUpload"] is False' "$root/started/scheduler.json"
rm "$root/after-api/monitors.json"
EXPECTED_SHA=abcdefabcdefabcdefabcdefabcdefabcdefabcd DEPLOY_STARTED_MS=2000 \
  python3 scripts/production_evidence.py --fixture "$root/after-api" "$root/no-monitors"
python3 -c 'import json,sys; body=json.load(open(sys.argv[1])); assert body["monitorsAvailable"] is False and body["vendorFeedsAvailable"] is True' "$root/no-monitors/after.json"
printf '%s\n' '{"results":[]}' >"$root/after-api/monitors.json"
printf '%s\n' '{"results":[]}' >"$root/after-api/vendor.json"
EXPECTED_SHA=abcdefabcdefabcdefabcdefabcdefabcdefabcd DEPLOY_STARTED_MS=2000 \
  python3 scripts/production_evidence.py --fixture "$root/after-api" "$root/empty-optional"
python3 -c 'import json,sys; body=json.load(open(sys.argv[1])); assert body["monitorsAvailable"] is True and body["vendorFeedsAvailable"] is True and body["vendorFeeds"]==[]' "$root/empty-optional/after.json"

# A checks run that finished after the upload without a success does not pass.
printf '%s\n' '{"results":[{"job_name":"checks","last_started_at":4000,"last_success_at":1000,"last_finished_at":5000,"last_error":"check_cycle_failed","run_owner":"worker:abcdefabcdefabcdefabcdefabcdefabcdefabcd"}]}' >"$root/after-api/scheduler.json"
EXPECTED_SHA=abcdefabcdefabcdefabcdefabcdefabcdefabcd DEPLOY_STARTED_MS=2000 \
  python3 scripts/production_evidence.py --fixture "$root/after-api" "$root/failed"
python3 -c 'import json,sys; body=json.load(open(sys.argv[1])); assert body["successAfterUpload"] is False and body["failedAfterUpload"] is True' "$root/failed/scheduler.json"

# A schema dead letter after the upload is counted. The raw error is not copied through as success.
printf '%s\n' '{"results":[{"updated_at":5000,"last_error":"schema_not_ready panic token=secret"}]}' >"$root/after-api/dead.json"
EXPECTED_SHA=abcdefabcdefabcdefabcdefabcdefabcdefabcd DEPLOY_STARTED_MS=2000 \
  python3 scripts/production_evidence.py --fixture "$root/after-api" "$root/fault"
python3 -c 'import json,sys; text=open(sys.argv[1]).read(); assert "secret" not in text and json.loads(text)["newDeployFaults"]==1' "$root/fault/dead_letters.json"

# Missing authenticated reads stay unavailable.
rm "$root/after-api/dead.json" "$root/after-api/scheduler.json"
EXPECTED_SHA=abcdefabcdefabcdefabcdefabcdefabcdefabcd DEPLOY_STARTED_MS=2000 \
  python3 scripts/production_evidence.py --fixture "$root/after-api" "$root/missing"
python3 -c 'import json,sys; assert json.load(open(sys.argv[1]))["available"] is False' "$root/missing/dead_letters.json"
python3 -c 'import json,sys; assert json.load(open(sys.argv[1]))["available"] is False' "$root/missing/scheduler.json"

# Assemble the real before and after and confirm the verifier sees the difference
# as an external outage, not a deploy failure. Vendor coverage was already incomplete.
mkdir -p "$root/assembled"
cp "$root/after/expected_sha" "$root/after/deployment_sha" "$root/after/healthz.json" \
  "$root/after/readyz.json" "$root/after/schedules.json" "$root/after/bindings.json" \
  "$root/after/scheduler.json" "$root/after/dead_letters.json" "$root/after/canonical.txt" \
  "$root/after/workers_dev.txt" "$root/after/after.json" "$root/after/authority.json" "$root/assembled/"
# The failed scheduler overwrite above is not in after/. Use the first after collect.
# Re-collect a clean after into assembled directly.
write_api "$root/clean-api" down 5000 unavailable no abcdefabcdefabcdefabcdefabcdefabcdefabcd
printf '%s\n' '{"monitors":[{"id":"sfs-web","status":"down","failureKind":"timeout"}],"vendorFeeds":[{"id":"sfs-alby-hub","coverage":"unavailable"}]}' >"$root/assembled/after.json"
cp "$root/before/observation.json" "$root/assembled/baseline.json"
# The clean scheduler from the first after run succeeded.
cp "$root/after/scheduler.json" "$root/assembled/scheduler.json"
out=$(sh scripts/verify-production.sh --fixture "$root/assembled")
printf '%s\n' "$out" | grep -q "correctness: pass"
printf '%s\n' "$out" | grep -q "remote failure is not a rollback"
printf '%s\n' "$out" | grep -q "operational warning: other also has cron triggers"
printf '%s\n' "$out" | grep -q "coverage unavailable"

python3 - "$root/authority-cases" <<'PY'
import importlib.util, json, pathlib, sys
spec = importlib.util.spec_from_file_location("production_evidence", "scripts/production_evidence.py")
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)

assert not mod.looks_like_challenge(403, {}, b"")
assert not mod.looks_like_challenge(403, {}, b'{"error":"access_denied"}')
assert mod.classify_http(403, {}, b'{"error":"access_denied"}') == "fail"
assert mod.looks_like_challenge(503, {"cf-mitigated": "challenge"}, b"")
assert mod.looks_like_challenge(200, {}, b"<!DOCTYPE html>Just a moment")
assert not mod.looks_like_challenge(503, {}, b'{"ready":false,"database":"unavailable"}')
assert not mod.looks_like_challenge(200, {}, b'{"live":true,"status":"ok"}')
assert mod.classify_http(503, {}, b'{"ready":false}') == "fail"
assert mod.classify_http(200, {}, b'{"live":true}') == "ok"
assert mod.classify_http(200, {}, b"Just a moment") == "challenge"

live = {"live": True, "status": "ok"}
ready = {"database": "ok", "schema": "ok", "configuration": "ok"}
challenge = {"available": False, "observation": "challenge"}
failure = {"available": False, "observation": "fail"}
assert mod.document_from("ok", b'{"live":true,"status":"ok"}') == live
assert mod.document_from("challenge", b"Just a moment") == challenge
assert mod.document_from("ok", b"<html>") == failure
assert mod.document_from("fail", b'{"database":"unavailable","schema":"ok","configuration":"ok"}')["database"] == "unavailable"
denied = mod.document_from("fail", b'{"live":true,"status":"ok","database":"ok","schema":"ok","configuration":"ok"}')
assert denied["observation"] == "fail"
assert denied["available"] is False
assert not mod.document_observed(denied)
assert mod.classify_http(403, {}, b'{"live":true,"status":"ok"}') == "fail"
assert not mod.looks_like_challenge(403, {}, b'{"live":true,"status":"ok"}')
assert mod.choose_document(challenge, live) == live
assert mod.choose_document(live, challenge) == live
assert mod.choose_document(challenge, challenge) == challenge
assert mod.choose_document(challenge, failure) == failure
assert mod.choose_document(failure, challenge) == failure

healthy = mod.healthy_authority("abc")
failures, warnings, notes = mod.judge_authority(healthy, None)
assert failures == [] and warnings == [], (failures, warnings)
assert "authority smartflowsocial: healthy" in notes
assert "authority nostrmash: healthy" in notes

false_ready = mod.healthy_authority("abc")
false_ready["projects"][0]["conversationReady"] = False
false_ready["projects"][0]["canonicalMembership"] = False
failures, _, notes = mod.judge_authority(false_ready, None)
assert any("authority not ready" in item for item in failures)
assert "authority smartflowsocial: healthy" not in notes
failures, warnings, _ = mod.judge_authority(false_ready, false_ready)
assert failures == []
assert any("was already the case" in item for item in warnings)

corrupt = mod.healthy_authority("abc")
corrupt["projects"][0]["storageIntegrity"] = False
failures, _, _ = mod.judge_authority(corrupt, None)
assert any("corrupt storage" in item for item in failures)
failures, warnings, _ = mod.judge_authority(corrupt, corrupt)
assert failures == [] and any("was already the case" in item for item in warnings)

unexpected = mod.healthy_authority("abc")
unexpected["namespaceId"] = "not-the-production-namespace"
failures, _, _ = mod.judge_authority(unexpected, None)
assert "durable object namespace does not match" in failures

stale = mod.healthy_authority("abc")
stale["projects"][1]["sampleStatus"] = "stale"
failures, _, notes = mod.judge_authority(stale, None)
assert any("stale authority observation" in item for item in failures)
assert "authority nostrmash: healthy" not in notes
failures, warnings, _ = mod.judge_authority(stale, stale)
assert failures == [] and any("was already the case" in item for item in warnings)

missing = mod.healthy_authority("abc")
missing["projects"] = [item for item in missing["projects"] if item["id"] != "nostrmash"]
failures, _, notes = mod.judge_authority(missing, None)
assert "missing required project evidence: nostrmash" in failures
assert "authority nostrmash: unknown" in notes

presence = {
    "available": True,
    "databaseId": mod.EXPECTED_DATABASE_ID,
    "durableObject": "MARMOT_SENDER",
    "namespaceId": mod.EXPECTED_NAMESPACE_ID,
    "revision": "abc",
    "conversationReady": False,
    "recipientTokenReady": True,
    "storageIntegrity": "checked",
    "pendingAgeMs": 0,
}
failures, _, notes = mod.judge_authority(presence, None)
assert failures
assert "healthy" not in " ".join(notes)

degraded = mod.project_record(
    "smartflowsocial",
    {"project_id": "smartflowsocial"},
    {
        "payload_json": json.dumps(
            {
                "view": {
                    "observedAt": 9_000_000_000_000,
                    "transports": {
                        "marmot": {
                            "health": "degraded",
                            "authority": {"binding": "authenticated"},
                        }
                    },
                }
            }
        ),
        "fetched_at": 9_000_000_000_000,
    },
    {},
    9_000_000_000_100,
)
assert degraded["routeReady"] is None
assert mod.classify_project(degraded) != "external_route"

route = mod.healthy_authority("abc")
route["projects"][0]["routeReady"] = False
failures, warnings, notes = mod.judge_authority(route, None)
assert any("required route is unavailable" in item for item in failures), failures
assert warnings == []
assert "authority smartflowsocial: healthy" not in notes
existing_route = json.loads(json.dumps(route))
failures, warnings, notes = mod.judge_authority(existing_route, existing_route)
assert failures == []
assert any("was already unavailable" in item for item in warnings)
assert any("existing external degradation" in item for item in notes)
later_corrupt = mod.healthy_authority("abc")
later_corrupt["projects"][0]["storageIntegrity"] = "corrupt"
failures, warnings, _ = mod.judge_authority(later_corrupt, existing_route)
assert any("corrupt storage" in item for item in failures), failures
assert not any("follows an existing" in item for item in warnings)
later_blocked = mod.healthy_authority("abc")
later_blocked["projects"][0]["accessible"] = False
later_blocked["projects"][0]["binding"] = "unavailable"
failures, _, _ = mod.judge_authority(later_blocked, existing_route)
assert any("inaccessible" in item for item in failures), failures

old_pending = mod.healthy_authority("abc")
old_pending["projects"][0]["pendingAgeMs"] = 90_000_000
failures, warnings, _ = mod.judge_authority(old_pending, None)
assert failures == [] and any("older than a day" in item for item in warnings)

group = "ab" * 32
sender = "cd" * 32
recipient = "ef" * 32
other = "12" * 32

def authority_body(project_id, **overrides):
    body = {
        "binding": "authenticated",
        "projectId": project_id,
        "senderPubkey": sender,
        "recipientPubkey": recipient,
        "conversationId": group,
        "canonicalMembership": True,
        "conversationReady": True,
        "recipientTokenReady": True,
        "storageIntegrity": True,
    }
    body.update(overrides)
    return body

def health_row(project_id, observed_at, authority, warnings=None, health="healthy"):
    return {
        "source_key": f"transport-health/v1/{project_id}",
        "payload_json": json.dumps({
            "view": {
                "projectId": project_id,
                "observedAt": observed_at,
                "transports": {"marmot": {"health": health, "authority": authority}},
                "capacity": {"warnings": warnings or []},
            }
        }),
        "fetched_at": observed_at,
    }

def legacy_row(project_id, **overrides):
    row = {
        "project_id": project_id,
        "pubkey": "",
        "group_id_hex": "",
        "peer_pubkey": "",
        "conversation_id": "",
    }
    row.update(overrides)
    return row

def collected(marmot_rows, health_rows, pending_rows=None, now_ms=1000, namespace=mod.EXPECTED_NAMESPACE_ID):
    return mod.assemble_authority(
        mod.EXPECTED_DATABASE_ID,
        "MARMOT_SENDER",
        namespace,
        "abc",
        marmot_rows,
        health_rows,
        pending_rows or [],
        now_ms,
    )

empty_legacy = [legacy_row(project_id) for project_id in ("smartflowsocial", "nostrmash")]
healthy_rows = [
    health_row(project_id, 1000, authority_body(project_id))
    for project_id in ("smartflowsocial", "nostrmash")
]
healthy_document = collected(empty_legacy, healthy_rows)
assert healthy_document["projects"][0]["conversationId"] == group
assert healthy_document["projects"][0]["canonicalMembership"] is True
assert healthy_document["projects"][0]["senderPubkey"] == sender
failures, warnings, notes = mod.judge_authority(healthy_document, None)
assert failures == [] and warnings == [], (failures, warnings)
assert "authority smartflowsocial: healthy" in notes
assert "authority nostrmash: healthy" in notes

short_group = "ab" * 16
short_document = collected(
    empty_legacy,
    [health_row(project_id, 1000, authority_body(project_id, conversationId=short_group))
     for project_id in ("smartflowsocial", "nostrmash")],
)
failures, _, notes = mod.judge_authority(short_document, None)
assert failures == [] and "authority smartflowsocial: healthy" in notes, failures
not_hex = collected(
    empty_legacy,
    [health_row("smartflowsocial", 1000, authority_body("smartflowsocial", conversationId="conversation-1")),
     health_row("nostrmash", 1000, authority_body("nostrmash"))],
)
failures, _, notes = mod.judge_authority(not_hex, None)
assert any("smartflowsocial unknown" in item for item in failures), failures
assert "authority smartflowsocial: healthy" not in notes

missing_auth = collected(
    empty_legacy,
    [health_row("smartflowsocial", 1000, {"conversationReady": True, "recipientTokenReady": True, "storageIntegrity": True}),
     health_row("nostrmash", 1000, authority_body("nostrmash"))],
)
failures, _, notes = mod.judge_authority(missing_auth, None)
assert any("smartflowsocial unknown" in item for item in failures), failures
assert "authority smartflowsocial: healthy" not in notes

wrong_sender = collected(
    [legacy_row("smartflowsocial", pubkey=other), legacy_row("nostrmash")],
    [health_row("smartflowsocial", 1000, authority_body("smartflowsocial")),
     health_row("nostrmash", 1000, authority_body("nostrmash"))],
)
failures, _, notes = mod.judge_authority(wrong_sender, None)
assert any("smartflowsocial identity mismatch" in item for item in failures), failures
assert "authority smartflowsocial: healthy" not in notes

wrong_conversation = collected(
    [legacy_row("smartflowsocial", group_id_hex=other, conversation_id=other), legacy_row("nostrmash")],
    healthy_rows,
)
failures, _, notes = mod.judge_authority(wrong_conversation, None)
assert any("smartflowsocial identity mismatch" in item for item in failures), failures
assert "authority smartflowsocial: healthy" not in notes

wrong_roster = collected(
    empty_legacy,
    [health_row("smartflowsocial", 1000, authority_body("smartflowsocial", canonicalMembership=False)),
     health_row("nostrmash", 1000, authority_body("nostrmash"))],
)
assert wrong_roster["projects"][0]["conversationId"] == group
assert wrong_roster["projects"][0]["canonicalMembership"] is False
failures, _, notes = mod.judge_authority(wrong_roster, None)
assert any("smartflowsocial wrong roster" in item for item in failures), failures
assert "authority smartflowsocial: healthy" not in notes

false_ready_rows = collected(
    empty_legacy,
    [health_row("smartflowsocial", 1000, authority_body("smartflowsocial", conversationReady=False)),
     health_row("nostrmash", 1000, authority_body("nostrmash"))],
)
failures, _, notes = mod.judge_authority(false_ready_rows, None)
assert any("smartflowsocial authority not ready" in item for item in failures), failures
assert "authority smartflowsocial: healthy" not in notes

corrupt_rows = collected(
    empty_legacy,
    [health_row("smartflowsocial", 1000, authority_body("smartflowsocial", storageIntegrity=False)),
     health_row("nostrmash", 1000, authority_body("nostrmash"))],
)
failures, _, _ = mod.judge_authority(corrupt_rows, None)
assert any("corrupt storage" in item for item in failures), failures

stale_rows = collected(
    empty_legacy,
    [health_row("smartflowsocial", 1000, authority_body("smartflowsocial")),
     health_row("nostrmash", 1000, authority_body("nostrmash"))],
    now_ms=1000 + mod.SAMPLE_FRESH_MS + 1,
)
failures, _, notes = mod.judge_authority(stale_rows, None)
assert any("stale authority observation" in item for item in failures), failures
assert "authority smartflowsocial: healthy" not in notes

unexpected_namespace = collected(empty_legacy, healthy_rows, namespace="not-the-production-namespace")
failures, _, _ = mod.judge_authority(unexpected_namespace, None)
assert "durable object namespace does not match" in failures

payload = {
    "view": {
        "projectId": "smartflowsocial",
        "observedAt": 1_000,
        "transports": {
            "marmot": {
                "health": "healthy",
                "authority": authority_body("smartflowsocial", conversationReady=False),
            }
        },
        "capacity": {"warnings": []},
    }
}
document = mod.assemble_authority(
    mod.EXPECTED_DATABASE_ID,
    "MARMOT_SENDER",
    mod.EXPECTED_NAMESPACE_ID,
    "abc",
    empty_legacy,
    [
        {"source_key": "transport-health/v1/smartflowsocial", "payload_json": json.dumps(payload), "fetched_at": 1000},
        health_row("nostrmash", 1000, authority_body("nostrmash"), warnings=["bytes"]),
    ],
    [],
    1000,
)
failures, warnings, notes = mod.judge_authority(document, None)
assert any("smartflowsocial authority not ready" in item for item in failures), failures
assert "authority smartflowsocial: healthy" not in notes
assert any("nostrmash capacity" in item for item in warnings)

cases = pathlib.Path(sys.argv[1])
cases.mkdir(parents=True, exist_ok=True)

def write_case(name, authority, baseline=None):
    directory = cases / name
    directory.mkdir()
    (directory / "expected_sha").write_text("abc\n")
    (directory / "deployment_sha").write_text("abc\n")
    (directory / "healthz.json").write_text('{"live":true,"status":"ok"}\n')
    (directory / "readyz.json").write_text('{"database":"ok","schema":"ok","configuration":"ok"}\n')
    (directory / "schedules.json").write_text('{"scripts":[{"name":"watchdog","crons":["* * * * *"]}]}\n')
    (directory / "bindings.json").write_text('{"names":["DB","MARMOT_SENDER"]}\n')
    (directory / "scheduler.json").write_text('{"successAfterUpload":true,"checks":{"successAfterUpload":true}}\n')
    (directory / "dead_letters.json").write_text('{"available":true,"newDeployFaults":0}\n')
    (directory / "canonical.txt").write_text("ok\n")
    (directory / "workers_dev.txt").write_text("ok\n")
    (directory / "baseline.json").write_text('{"monitors":[],"monitorsAvailable":true,"vendorFeeds":[],"vendorFeedsAvailable":true}\n')
    (directory / "after.json").write_text('{"monitors":[],"monitorsAvailable":true,"vendorFeeds":[],"vendorFeedsAvailable":true}\n')
    (directory / "authority.json").write_text(json.dumps(authority))
    if baseline is not None:
        (directory / "baseline-authority.json").write_text(json.dumps(baseline))

write_case("healthy-empty-legacy", healthy_document)
write_case("missing-auth", missing_auth)
write_case("wrong-sender", wrong_sender)
write_case("wrong-conversation", wrong_conversation)
write_case("wrong-roster", wrong_roster)
write_case("false-readiness", false_ready_rows)
write_case("corrupt-storage", corrupt_rows)
write_case("stale-observation", stale_rows)
write_case("unexpected-namespace", unexpected_namespace)
write_case("new-route-regression", route)
write_case("existing-external", existing_route, existing_route)
write_case("external-then-corrupt", later_corrupt, existing_route)
PY

verify_case() {
  name=$1
  expect=$2
  needle=$3
  if [ "$expect" = pass ]; then
    out=$(sh scripts/verify-production.sh --fixture "$root/authority-cases/$name")
    printf '%s\n' "$out" | grep -q "correctness: pass"
    printf '%s\n' "$out" | grep -q "$needle"
  else
    if sh scripts/verify-production.sh --fixture "$root/authority-cases/$name" >/tmp/verify-authority-case.txt 2>&1; then
      echo "$name passed verification" >&2
      exit 1
    fi
    grep -q "correctness: fail" /tmp/verify-authority-case.txt
    grep -q "$needle" /tmp/verify-authority-case.txt
    if [ "${4:-reject}" = reject ] && grep -q "authority smartflowsocial: healthy" /tmp/verify-authority-case.txt; then
      echo "$name reported smartflowsocial healthy" >&2
      exit 1
    fi
  fi
}

verify_case healthy-empty-legacy pass "authority smartflowsocial: healthy"
verify_case healthy-empty-legacy pass "authority nostrmash: healthy"
verify_case missing-auth fail "smartflowsocial unknown"
verify_case wrong-sender fail "identity mismatch"
verify_case wrong-conversation fail "identity mismatch"
verify_case wrong-roster fail "wrong roster"
verify_case false-readiness fail "authority not ready"
verify_case corrupt-storage fail "corrupt storage"
verify_case stale-observation fail "stale authority observation"
verify_case unexpected-namespace fail "durable object namespace does not match" allow
verify_case new-route-regression fail "required route is unavailable"
verify_case existing-external pass "existing external degradation"
verify_case external-then-corrupt fail "corrupt storage"

python3 - <<'PY'
import importlib.util
spec = importlib.util.spec_from_file_location("production_evidence", "scripts/production_evidence.py")
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
warning = mod.capacity_warning({
    "warnings": [{
        "type": "sealedSnapshotBytes",
        "used": 1215563,
        "limit": 1500000,
        "percentage": 81.03753333333333,
        "level": "warning",
    }]
})
assert warning == "Marmot sealedSnapshotBytes 81.0% (1215563/1500000)", warning
assert mod.capacity_warning({"warnings": []}) is None
print("capacity warning names the Marmot reading")
PY

echo "production evidence ok"
