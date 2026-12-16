#!/bin/bash
# Build the native Marmot fixture once, then run its repetitions in separate
# processes. Each process has its own ports, databases, relays, and crash
# injection environment. The in-process mutex does not isolate those.
set -euo pipefail

manifest="crates/watchdog-marmot/Cargo.toml"
log_dir="${RUNNER_TEMP:-/tmp}/native-fixtures"

fixture_executable() {
  cargo test --release --locked --manifest-path "$manifest" \
    --test fixture_exchange --no-run --message-format=json \
    | python3 -c '
import json, sys
found = ""
for line in sys.stdin:
    line = line.strip()
    if not line.startswith("{"):
        continue
    try:
        message = json.loads(line)
    except json.JSONDecodeError:
        continue
    target = message.get("target") or {}
    if (
        message.get("reason") == "compiler-artifact"
        and target.get("name") == "fixture_exchange"
        and message.get("executable")
    ):
        found = message["executable"]
if not found:
    raise SystemExit("fixture executable was not produced")
print(found)
'
}

launch() {
  local name=$1
  shift
  echo "starting ${name}"
  "$@" > "${log_dir}/${name}.log" 2>&1 &
  echo "$!" > "${log_dir}/${name}.pid"
}

stop_children() {
  local pid
  for pid_file in "${log_dir}"/*.pid; do
    [ -f "${pid_file}" ] || continue
    pid="$(cat "${pid_file}")"
    kill "${pid}" 2>/dev/null || true
  done
}

run_fixtures() {
  local executable=$1
  if [ ! -x "${executable}" ]; then
    echo "fixture executable is missing: ${executable}" >&2
    exit 1
  fi
  if [ -z "${WATCHDOG_TEST_BINARY:-}" ] || [ ! -x "${WATCHDOG_TEST_BINARY}" ]; then
    echo "WATCHDOG_TEST_BINARY must be the optimized nostr-watchdog executable" >&2
    exit 1
  fi
  if [ -z "${CHROME:-}" ] || [ ! -x "${CHROME}" ]; then
    echo "CHROME must be the browser used for onboarding qualification" >&2
    exit 1
  fi

  mkdir -p "${log_dir}"
  trap stop_children EXIT

  launch repeat-1 "${executable}" --test-threads=1
  launch repeat-2 "${executable}" --test-threads=1
  launch repeat-3 "${executable}" --test-threads=1
  launch whitenoise "${executable}" \
    whitenoise_script_onboards_and_reuses_the_conversation \
    --ignored --exact --test-threads=1
  launch browser "${executable}" \
    browser_setup_sends_one_alert_to_an_independent_recipient \
    --ignored --exact --test-threads=1

  local fail=0 name pid_file pid
  for pid_file in "${log_dir}"/*.pid; do
    name="$(basename "${pid_file}" .pid)"
    pid="$(cat "${pid_file}")"
    if wait "${pid}"; then
      echo "${name} passed"
    else
      echo "${name} failed"
      cat "${log_dir}/${name}.log" || true
      fail=1
    fi
  done
  exit "${fail}"
}

case "${1:-}" in
  build)
    executable="$(fixture_executable)"
    test -x "${executable}"
    if [ -n "${GITHUB_OUTPUT:-}" ]; then
      echo "executable=${executable}" >> "${GITHUB_OUTPUT}"
    fi
    echo "fixture executable: ${executable}"
    ;;
  run)
    run_fixtures "${FIXTURE_EXECUTABLE:?}"
    ;;
  *)
    echo "usage: ci-native-fixtures.sh build|run" >&2
    exit 1
    ;;
esac
