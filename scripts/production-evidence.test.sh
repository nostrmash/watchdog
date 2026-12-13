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

python3 - <<'PY'
import importlib.util, json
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

route = mod.healthy_authority("abc")
route["projects"][0]["routeReady"] = False
failures, warnings, notes = mod.judge_authority(route, None)
assert failures == []
assert any("required route is unavailable" in item for item in warnings)
assert "authority smartflowsocial: healthy" not in notes

old_pending = mod.healthy_authority("abc")
old_pending["projects"][0]["pendingAgeMs"] = 90_000_000
failures, warnings, _ = mod.judge_authority(old_pending, None)
assert failures == [] and any("older than a day" in item for item in warnings)

group = "ab" * 32
sender = "cd" * 32
recipient = "ef" * 32
payload = {
    "view": {
        "projectId": "smartflowsocial",
        "observedAt": 1_000,
        "transports": {
            "marmot": {
                "health": "healthy",
                "authority": {
                    "binding": "authenticated",
                    "conversationReady": False,
                    "recipientTokenReady": True,
                    "storageIntegrity": True,
                },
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
    [
        {"project_id": "smartflowsocial", "pubkey": sender, "group_id_hex": group, "peer_pubkey": recipient, "conversation_id": group},
        {"project_id": "nostrmash", "pubkey": sender, "group_id_hex": group, "peer_pubkey": recipient, "conversation_id": group},
    ],
    [
        {"source_key": "transport-health/v1/smartflowsocial", "payload_json": json.dumps(payload), "fetched_at": 1000},
        {"source_key": "transport-health/v1/nostrmash", "payload_json": json.dumps({
            "view": {
                "projectId": "nostrmash",
                "observedAt": 1000,
                "transports": {"marmot": {"health": "healthy", "authority": {
                    "binding": "authenticated",
                    "conversationReady": True,
                    "recipientTokenReady": True,
                    "storageIntegrity": True,
                }}},
                "capacity": {"warnings": ["bytes"]},
            }
        }), "fetched_at": 1000},
    ],
    [],
    1000,
)
failures, warnings, notes = mod.judge_authority(document, None)
assert any("smartflowsocial authority not ready" in item for item in failures), failures
assert "authority smartflowsocial: healthy" not in notes
assert any("nostrmash capacity" in item for item in warnings)
PY

echo "production evidence ok"
