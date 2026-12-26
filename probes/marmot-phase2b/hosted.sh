#!/bin/sh
# Disposable qualification. The config has a random script name, an isolated
# SQLite class, independently generated secrets and zero production bindings.
set -eu
probe=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
repo=$(git -C "$probe" rev-parse --show-toplevel)
worker="$repo/crates/watchdog-marmot-worker/worker"
wrangler="$worker/node_modules/.bin/wrangler"
out=${1:?Provide a directory for sanitized qualification measurements}
mkdir -p "$out"
out=$(CDPATH= cd -- "$out" && pwd)
candidate=$(git -C "$repo" rev-parse HEAD)
scratch=$(mktemp -d "${TMPDIR:-/tmp}/marmot-hosted.XXXXXXXX")
name=marmot-qualification-$(openssl rand -hex 5)
created=0
cleanup() {
  if [ "$created" = 1 ]; then
    "$wrangler" delete --config "$scratch/wrangler.toml" --name "$name" --force >> "$out/cleanup.log" 2>&1 ||
      printf 'Verify deletion of disposable Worker %s\n' "$name" >&2
  fi
  rm -rf "$scratch"
}
trap cleanup EXIT
trap 'exit 1' INT TERM
export WRANGLER_SEND_METRICS=false
umask 077
cp "$probe/hosted-fixture.mjs" "$scratch/index.mjs"
mkdir "$scratch/worker"
cp "$worker/build/index.js" "$worker/build/index_bg.wasm" "$scratch/worker/"
cat > "$scratch/wrangler.toml" <<CONFIG
name = "$name"
main = "index.mjs"
compatibility_date = "2026-11-26"
workers_dev = true
preview_urls = false

[limits]
cpu_ms = 1500

[vars]
MARMOT_ALLOW_LOOPBACK = "1"

[observability]
enabled = true
head_sampling_rate = 1

[[durable_objects.bindings]]
name = "QUALIFICATION"
class_name = "MarmotSender"

[[migrations]]
tag = "isolated"
new_sqlite_classes = ["MarmotSender"]
CONFIG
export MARMOT_ISOLATED_QUALIFICATION_TOKEN=$(openssl rand -hex 32)
storage_key=$(openssl rand -hex 32)
printf '{"MARMOT_STORAGE_KEY":"%s","MARMOT_OPERATOR_TOKEN":"%s"}\n' \
  "$storage_key" "$MARMOT_ISOLATED_QUALIFICATION_TOKEN" > "$scratch/secrets.json"
unset storage_key
printf 'candidate=%s disposable_worker=%s\n' "$candidate" "$name" | tee "$out/revision.log"
"$wrangler" deploy --dry-run --config "$scratch/wrangler.toml" > "$out/dry-run.log" 2>&1
created=1
"$wrangler" deploy --config "$scratch/wrangler.toml" --secrets-file "$scratch/secrets.json" \
  > "$out/deploy.log" 2>&1
rm -f "$scratch/secrets.json"
MARMOT_ISOLATED_QUALIFICATION_URL=$(sed -n "s|.*\(https://$name\.[a-zA-Z0-9.-]*\.workers.dev\).*|\1|p" "$out/deploy.log" | head -1)
test -n "$MARMOT_ISOLATED_QUALIFICATION_URL"
export MARMOT_ISOLATED_QUALIFICATION_URL
case ${MARMOT_ISOLATED_WARMUP_SECONDS:-0} in
  0) ;;
  30|60) sleep "$MARMOT_ISOLATED_WARMUP_SECONDS" ;;
  *) echo 'Qualification warmup must be 0, 30 or 60 seconds' >&2; exit 2 ;;
esac
# A cold route can resolve before its Durable Object responds consistently.
# Require consecutive authenticated read-only outcomes before testing writes.
attempt=0
ready=0
while :; do
  result=$(printf 'header = "Authorization: Bearer %s"\n' "$MARMOT_ISOLATED_QUALIFICATION_TOKEN" |
    curl -sS --max-time 10 --config - -H 'content-type: application/json' \
      --data-binary '{"op":"readiness"}' "$MARMOT_ISOLATED_QUALIFICATION_URL" || true)
  case "$result" in
    *'account is not initialized'*) ready=$((ready + 1)) ;;
    *) ready=0 ;;
  esac
  [ "$ready" -ge 3 ] && break
  attempt=$((attempt + 1))
  [ "$attempt" -lt 24 ] || { echo 'Disposable route did not confirm an empty synthetic Durable Object' >&2; exit 1; }
  sleep 5
done
test_name=long_lived_attempts_settle_without_a_single_receipt_blob
if [ "${MARMOT_HOSTED_COMBINED_PRESSURE:-0}" = 1 ]; then
  export MARMOT_INTEROP_COMBINED_PRESSURE=1
  test_name=outcome_format_preserves_multiple_settlements_under_admission_pressure
elif [ "${MARMOT_HOSTED_PRESSURE:-0}" = 1 ]; then
  test_name=outcome_format_preserves_multiple_settlements_under_admission_pressure
elif [ "${MARMOT_HOSTED_INDEXED:-0}" = 1 ]; then
  test_name=indexed_chat_attempts_append_and_settle_without_a_history_scan
fi
cargo test --manifest-path "$repo/crates/watchdog-marmot-worker/Cargo.toml" --locked --release \
  -p marmot-worker-interop --test workerd_conversation "$test_name" \
  -- --ignored --exact --nocapture --test-threads=1 > "$out/workload.log" 2>&1 || { cat "$out/workload.log"; exit 1; }
cat "$out/workload.log"
grep -Fx "running 1 test" "$out/workload.log" > /dev/null
grep -E "^test result: ok\. 1 passed; 0 failed;" "$out/workload.log" > /dev/null
