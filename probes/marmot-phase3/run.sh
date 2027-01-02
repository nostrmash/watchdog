#!/bin/sh
# Build and test a synthetic experiment in an archive. All endpoints are local.
set -eu
fixtures=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
repo=$(git -C "$fixtures" rev-parse --show-toplevel)
mode=${1:-workerd}
baseline=09cb6818f57367d7902c38e929687cafaeb6b5b0
if [ "$mode" = workerd-selected ]; then
  baseline=$(git -C "$repo" rev-parse HEAD)
fi
if ! git -C "$repo" cat-file -e "$baseline^{commit}" 2>/dev/null; then
  git -C "$repo" fetch --no-tags --depth=1 https://github.com/nostrmash/watchdog.git "$baseline"
fi
scratch=$(mktemp -d "${TMPDIR:-/tmp}/watchdog-records.XXXXXXXX")
trap 'rm -rf -- "$scratch"' EXIT
unset CLOUDFLARE_API_TOKEN CLOUDFLARE_ACCOUNT_ID CLOUDFLARE_API_KEY CLOUDFLARE_EMAIL CF_API_TOKEN CF_ACCOUNT_ID MARMOT_STORAGE_KEY MARMOT_OPERATOR_TOKEN OPERATOR_TOKEN
export WRANGLER_SEND_METRICS=false CARGO_INCREMENTAL=0
export NO_PROXY=127.0.0.1,localhost no_proxy=127.0.0.1,localhost
mkdir "$scratch/candidate"
git -C "$repo" archive "$baseline" | tar -xf - -C "$scratch/candidate"
cd "$scratch/candidate"
if [ "$mode" = workerd-selected ]; then fixtures="$scratch/candidate/probes/marmot-phase3"; fi
printf 'baseline=%s\n' "$baseline"
uname -s -m
node --version
python3 --version
worker-build --version
rustc -Vv
if [ "$mode" != workerd-selected ]; then python3 "$fixtures/install.py"; fi
workspace=crates/watchdog-marmot-worker
case "$mode" in
  native-query-experiment|native-upstream|native-upstream-patched|workerd-buffered|workerd-selected)
  mdk_pin=ca52a04718628f08ed76b777df9c444594074182
  mdk_source=${WATCHDOG_PHASE3_MDK_SOURCE:?Point to a local checkout of the exact pinned MDK revision}
  test "$(git -C "$mdk_source" rev-parse HEAD)" = "$mdk_pin"
  mkdir ../.phase3-mdk
  git -C "$mdk_source" archive "$mdk_pin" | tar -xf - -C ../.phase3-mdk
  if [ "$mode" = native-upstream ] || [ "$mode" = native-upstream-patched ]; then
    python3 "$fixtures/install-upstream-tests.py" "$workspace" ../.phase3-mdk
    cp "$workspace/Cargo.lock" "$workspace/Cargo.lock.release"
    cargo update --offline --manifest-path "$workspace/Cargo.toml" -p marmot-worker-interop
    python3 "$fixtures/verify-experiment-lock.py" "$workspace/Cargo.lock.release" "$workspace/Cargo.lock" --upstream-tests
  fi
  if [ "$mode" != native-upstream ]; then
    if [ "$mode" = workerd-selected ]; then
      sh scripts/apply-marmot-selected-patches.sh ../.phase3-mdk
      export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }--cfg mdk_selected_queries"
    else
      git -C ../.phase3-mdk apply "$fixtures/cold-hydration.patch" "$fixtures/semantic-queries.patch"
    fi
    if [ "${WATCHDOG_PHASE3_BUFFERED:-0}" = 1 ] || [ "$mode" = workerd-buffered ]; then
      git -C ../.phase3-mdk apply "$fixtures/buffered-replay.patch"
    fi
    cp "$workspace/Cargo.lock" "$workspace/Cargo.lock.baseline"
    cat >> "$workspace/Cargo.toml" <<'PATCH'

# This source experiment is installed only in the temporary archive.
[patch."https://github.com/marmot-protocol/mdk"]
cgka-engine = { path = "../../../.phase3-mdk/crates/cgka-engine" }
cgka-traits = { path = "../../../.phase3-mdk/crates/traits" }
fs-private = { path = "../../../.phase3-mdk/crates/fs-private" }
marmot-forensics = { path = "../../../.phase3-mdk/crates/marmot-forensics" }
media-store = { path = "../../../.phase3-mdk/crates/media-store" }
storage-sqlite = { path = "../../../.phase3-mdk/crates/storage-sqlite" }
transport-nostr-peeler = { path = "../../../.phase3-mdk/crates/transport-nostr-peeler" }
PATCH
    cargo update --offline --manifest-path "$workspace/Cargo.toml" -p cgka-engine
    python3 "$fixtures/verify-experiment-lock.py" "$workspace/Cargo.lock.baseline" "$workspace/Cargo.lock"
  fi
  if [ "$mode" = native-query-experiment ]; then mode=native; fi
  ;;
esac
if [ "$mode" = workerd-buffered ]; then
  openmls_pin=6100df3fb1d8c3eeab53e349fcbd621f98c44fe2
  openmls_source=${WATCHDOG_PHASE3_OPENMLS_SOURCE:?Point to a local checkout of the exact pinned OpenMLS revision}
  test "$(git -C "$openmls_source" rev-parse HEAD)" = "$openmls_pin"
  mkdir ../.phase3-openmls
  git -C "$openmls_source" archive "$openmls_pin" Cargo.toml memory_storage | tar -xf - -C ../.phase3-openmls
  git -C ../.phase3-openmls apply "$fixtures/openmls-epoch-tuples.patch"
  python3 "$fixtures/install-openmls-memory.py" ../.phase3-openmls/memory_storage/Cargo.toml "$openmls_pin"
  cp "$workspace/Cargo.lock" "$workspace/Cargo.lock.before-memory"
  cat >> "$workspace/Cargo.toml" <<'PATCH'

[patch."https://github.com/openmls/openmls.git"]
openmls_memory_storage = { path = "../../../.phase3-openmls/memory_storage" }
PATCH
  cargo update --offline --manifest-path "$workspace/Cargo.toml" -p openmls_memory_storage
  python3 "$fixtures/verify-experiment-lock.py" "$workspace/Cargo.lock.before-memory" "$workspace/Cargo.lock" --openmls-memory
fi
case "$mode" in
  native-upstream|native-upstream-patched)
    test_features=test-policy-overrides
    if [ "$mode" = native-upstream-patched ]; then test_features=$test_features,phase3-query-patch; fi
    selected_test=${WATCHDOG_PHASE3_UPSTREAM_TEST:-}
    selected_ran=false
    native_test() {
      if [ -n "$selected_test" ] && [ "$selected_test" != "$2" ]; then return 0; fi
      selected_ran=true
      if ! cargo test --manifest-path "$workspace/Cargo.toml" --locked --release \
        -p marmot-worker-interop --features "$test_features" --test "$1" "$2" \
        -- --exact --nocapture --test-threads=1 > "$scratch/test.log" 2>&1; then
        cat "$scratch/test.log"
        return 1
      fi
      cat "$scratch/test.log"
      grep -q '^test result: ok\. 1 passed;' "$scratch/test.log"
    }
    if [ "$mode" = native-upstream-patched ]; then
      native_test two_phase_hydration phase3_pending_output_pages_preserve_ack_and_older_eligibility
    fi
    native_test two_phase_hydration phase3_legacy_epoch_keys_survive_native_reopen_savepoint_and_images
    native_test two_phase_hydration full_hydration_records_a_missing_committed_roster_and_repairs_a_wrong_one
    native_test invite_leave selfremove_leaving_gate_survives_engine_rebuild
    native_test update_group_data rebuilt_winner_applies_own_selfremove_commit_without_replaying_consumed_proposal
    native_test publish_lifecycle invite_publish_failed_rolls_back_projected_member_set
    native_test invite_leave rejoin_reopens_refused_rows_and_catches_up_without_redelivery
    native_test invite_leave a_replacement_welcome_for_a_copy_that_was_not_removed_leaves_failed_rows_alone
    native_test invite_leave the_reopen_bound_is_not_spent_on_rows_it_cannot_reopen
    native_test invite_leave rows_beyond_the_reopen_bound_are_released_for_redelivery
    native_test deferred_peel_lifecycle terminal_group_releases_its_account_byte_budget_across_restart
    native_test deferred_peel_lifecycle removal_retires_deferred_peel_rows_without_refusal
    native_test deferred_peel_lifecycle quarantined_group_does_not_charge_the_account_byte_budget
    native_test deferred_peel_lifecycle deferred_peel_restart_resumes_first_uncompleted_row_not_numeric_offset
    native_test deferred_peel_lifecycle deferred_peel_residence_survives_restart_and_backward_clock
    case "$selected_test" in
      superseded_invite_retains_recovery_material_after_reporting|phase3_explicit_consent_supersedes_newer_copy_without_fencing_new_ingress|engine_replays_late_same_epoch_commit_from_retained_anchor|rebuilt_engine_replays_late_same_epoch_commit_from_retained_anchor|input_at_effective_cutoff_is_retained_for_the_next_generation)
        native_test distributed_convergence "$selected_test"
        ;;
      resumable_slices_kill_with_live_state_restored_and_restart_from_durable_inputs)
        test_features=$test_features,test-crash-hooks
        native_test crash_recovery_sqlite "$selected_test"
        ;;
    esac
    if [ "${WATCHDOG_PHASE3_BUFFERED:-0}" = 1 ]; then
      native_test publish_lifecycle phase3_canonical_buffered_replay_pages_resume_after_native_reopen
      native_test publish_lifecycle phase3_paged_removal_preserves_the_applied_row_and_retained_suffix
    fi
    if [ "$selected_ran" = false ]; then printf 'Unknown native test %s\n' "$selected_test" >&2; exit 2; fi
    exit
    ;;
  native)
    cargo test --manifest-path "$workspace/Cargo.toml" --locked --release \
      -p marmot-worker-interop --test workerd_conversation \
      pinned_native_history_lookups_and_chat_beyond_snapshot_limit \
      -- --exact --nocapture --test-threads=1
    exit
    ;;
  workerd-selected)
    qualified_test=scoped_retained_images_and_prepared_chat_share_authority_commit
    export MARMOT_INTEROP_SELECTED_HISTORY="${MARMOT_INTEROP_SELECTED_HISTORY:-65}"
    ;;
  workerd) qualified_test=granular_records_in_workerd_survive_restart_and_reject_corruption ;;
  workerd-buffered)
    export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }--cfg archive_ledger --check-cfg=cfg(archive_ledger) --check-cfg=cfg(mdk_selected_queries)"
    python3 "$fixtures/install-buffered.py"
    git -C ../.phase3-mdk apply "$fixtures/replacement-supersession.patch"
    python3 "$fixtures/install-ledger.py"
    qualified_test="canonical_mdk_buffered_replay_restarts_through_authenticated_pages typed_protocol_image_import_reopens_with_legacy_keys_and_native_peer replacement_welcome_commits_a_bounded_refused_repair_wake sparse_supersession_exact_epoch_completes_without_matching_rows sparse_single_state_hole_completes_exact_epoch_proof sparse_residue_collision_resumes_after_restart_and_rejects_source_changes authoritative_replay_completes_previously_admitted_large_record authoritative_two_group_replay_isolates_pending_pages authoritative_replay_leaves_native_output_in_its_own_group authoritative_consent_cutover_replaces_newer_copy_and_accepts_fresh_commit authoritative_exact_raw_recovery_transfers_to_replay_atomically authoritative_ordinary_watchdog_sync_wins_exact_recovery_race authoritative_prior_repair_progresses_after_a_second_real_removal"
    ;;

  *) printf 'usage: %s [native|native-query-experiment|native-upstream|native-upstream-patched|workerd|workerd-buffered|workerd-selected]\n' "$0" >&2; exit 2 ;;
esac
if [ -n "${WATCHDOG_PHASE3_NODE_MODULES:-}" ]; then
  ln -s "$WATCHDOG_PHASE3_NODE_MODULES" "$workspace/worker/node_modules"
else
  npm ci --no-audit --no-fund --prefix "$workspace/worker"
fi
node -e 'const p=require("./crates/watchdog-marmot-worker/worker/package-lock.json"); for (const n of ["wrangler", "workerd"]) console.log(`${n}=${p.packages[`node_modules/${n}`].version}`)'
if [ "$mode" = workerd-selected ]; then
  cargo test --manifest-path "$workspace/Cargo.toml" --locked --release \
    -p marmot-worker-runtime --lib tests::native_epoch_refusal_observes_staged_publication_without_admitting_chat \
    -- --exact --nocapture > "$scratch/epoch-refusal.log" 2>&1 || {
      cat "$scratch/epoch-refusal.log"
      exit 1
    }
  cat "$scratch/epoch-refusal.log"
  grep -q '^test result: ok\. 1 passed;' "$scratch/epoch-refusal.log"
  cargo test --manifest-path "$workspace/Cargo.toml" --locked --release \
    -p marmot-worker-runtime --lib tests::mwg5_refused_chat_commits_bounded_native_deferred_progress \
    -- --exact --nocapture > "$scratch/mwg5-deferred.log" 2>&1 || {
      cat "$scratch/mwg5-deferred.log"
      exit 1
    }
  cat "$scratch/mwg5-deferred.log"
  grep -q '^test result: ok\. 1 passed;' "$scratch/mwg5-deferred.log"
fi
sh "$workspace/worker/build-release.sh"
if [ "$mode" = workerd-selected ] && [ -n "${WATCHDOG_PHASE3_BUNDLE_OUT:-}" ]; then
  case "$WATCHDOG_PHASE3_BUNDLE_OUT" in
    /*) ;;
    *) printf 'Bundle output must be an absolute path\n' >&2; exit 2 ;;
  esac
  mkdir "$WATCHDOG_PHASE3_BUNDLE_OUT"
  cp -R "$workspace/worker/build/." "$WATCHDOG_PHASE3_BUNDLE_OUT/"
  printf '%s\n' "$baseline" > "$WATCHDOG_PHASE3_BUNDLE_OUT/source-revision"
  (cd "$WATCHDOG_PHASE3_BUNDLE_OUT" &&
    shasum -a 256 index.js index_bg.wasm worker/shim.mjs > SHA256SUMS)
fi
qualify_workerd() {
  test_name=$1
  if ! cargo test --manifest-path "$workspace/Cargo.toml" --locked --release \
    -p marmot-worker-interop --test workerd_conversation \
    "$test_name" \
    -- --ignored --exact --nocapture --test-threads=1 > "$scratch/workerd.log" 2>&1; then
    cat "$scratch/workerd.log"
    exit 1
  fi
  cat "$scratch/workerd.log"
  grep -q '^test result: ok\. 1 passed;' "$scratch/workerd.log"
}
if [ "$mode" = workerd-selected ] && { [ -n "${WATCHDOG_PHASE3_SCHEDULER_CASES:-}" ] || [ "${WATCHDOG_PHASE4_RETENTION_RUN:-0}" = 1 ]; }; then
  # The monitoring Worker uses the repository lock and its ordinary build.
  # Only the Marmot bundle applies the selected inactive MDK patches.
  if [ -n "${WATCHDOG_PHASE3_MONITOR_BUNDLE:-}" ]; then
    cp -R "$WATCHDOG_PHASE3_MONITOR_BUNDLE" crates/watchdog-worker/build
  else
    (
      unset RUSTFLAGS
      sh scripts/build-console.sh
      worker-build --release crates/watchdog-worker -- --locked
    )
  fi
  if [ -n "${WATCHDOG_PHASE3_BUNDLE_OUT:-}" ]; then
    cp -R crates/watchdog-worker/build "$WATCHDOG_PHASE3_BUNDLE_OUT/monitoring-worker"
    (cd "$WATCHDOG_PHASE3_BUNDLE_OUT/monitoring-worker" &&
      shasum -a 256 index.js index_bg.wasm worker/shim.mjs > SHA256SUMS)
  fi
fi
if [ "$mode" = workerd-selected ]; then
  qualify_workerd mwg5_delivery_recovers_from_a_pending_optional_notification_output
  qualify_workerd settled_chat_retirement_omits_only_the_redundant_preparation
  if [ "${WATCHDOG_PHASE3_ORDINARY_MWIL:-0}" = 1 ] && [ -n "${WATCHDOG_PHASE3_MIGRATION_READER:-}" ]; then
    # The ordinary compatibility reader above this suite predates the 1 GB
    # admission guard. The distinct expanded-capacity rollback is qualified
    # separately with the hosted pressure fixture.
    (
      unset WATCHDOG_PHASE3_ROLLBACK_READER
      MARMOT_INTEROP_CAPACITY_READER="$WATCHDOG_PHASE3_MIGRATION_READER" \
      MARMOT_INTEROP_CAPACITY_BYTES=1000000000 MARMOT_INTEROP_CAPACITY_PRESSURE=low \
        qualify_workerd settled_chat_retirement_omits_only_the_redundant_preparation
    )
  fi
  if [ "${WATCHDOG_PHASE4_RETENTION_RUN:-0}" = 1 ]; then
    for setting in off on; do
      MARMOT_INTEROP_RETENTION_RUN="$setting" MARMOT_INTEROP_SQLITE_PROFILE=1 \
        qualify_workerd scheduled_replay::ordinary_mwil_alert_publishes_chat_and_push_through_d1
    done
  fi
fi
if [ "$mode" = workerd-selected ] && [ -n "${WATCHDOG_PHASE3_HISTORY_CASES:-}" ]; then
  for pair in $WATCHDOG_PHASE3_HISTORY_CASES; do
    selected=${pair%:*}
    unrelated=${pair#*:}
    if [ "$unrelated" = 0 ]; then unrelated=; fi
    MARMOT_INTEROP_SELECTED_HISTORY="$selected" MARMOT_INTEROP_LIVE_HISTORY="$unrelated" \
      qualify_workerd "$qualified_test"
    unset MARMOT_INTEROP_SELECTOR_COLLISION MARMOT_INTEROP_INGRESS_FIFO
  done
else
  for test_name in ${WATCHDOG_PHASE3_WORKERD_TEST:-$qualified_test}; do
    qualify_workerd "$test_name"
  done
fi

if [ "$mode" = workerd-selected ]; then
  for pair in ${WATCHDOG_PHASE3_REPLAY_CASES:-}; do
    MARMOT_INTEROP_REPLAY_ROWS="${pair%:*}" MARMOT_INTEROP_REPLAY_CONTENT_BYTES="${pair#*:}" \
      qualify_workerd canonical_receipt_drains_large_buffered_backlog
  done
fi

if [ "$mode" = workerd-selected ]; then
  if [ -n "${WATCHDOG_PHASE3_MIGRATION_READER:-}" ]; then
    # Keep the ordinary selected-history fixture above and qualify the exact
    # compatible release reader against its own separate migration fixture.
    (
      if [ -n "${WATCHDOG_PHASE3_ROLLBACK_READER:-}" ]; then
        export MARMOT_PHASE3_ROLLBACK_READER="$WATCHDOG_PHASE3_ROLLBACK_READER"
        export MARMOT_PHASE3_MWG5_READER="${WATCHDOG_PHASE3_MWG5_READER:?An incompatible reader is required for the rollback fixture}"
      fi
      MARMOT_PHASE3_MIGRATION_READER="$WATCHDOG_PHASE3_MIGRATION_READER" qualify_workerd "$qualified_test"
    )
  fi
  for pair in ${WATCHDOG_PHASE3_SCHEDULER_CASES:-}; do
    MARMOT_INTEROP_REPLAY_ROWS="${pair%:*}" MARMOT_INTEROP_REPLAY_CONTENT_BYTES="${pair#*:}" \
      qualify_workerd scheduled_replay::scheduled_replay_resumes_and_settles_without_page_commands
  done
  if [ "${WATCHDOG_PHASE3_ORDINARY_MWIL:-0}" = 1 ]; then
    qualify_workerd scheduled_replay::ordinary_mwil_alert_publishes_chat_and_push_through_d1
    MARMOT_INTEROP_RETAINED_MIGRATION=1 \
      qualify_workerd scheduled_incident_reaches_official_recipient_via_combined_worker
    qualify_workerd scheduled_replay::account_inbox_welcome_survives_relay_loss_and_restart
    MARMOT_INTEROP_REPLACEMENT_IMAGE_FENCE=1 qualify_workerd scheduled_replay::replacement_consent_reopens_the_installed_epoch_on_the_scheduler_route
    qualify_workerd scheduled_replay::replacement_refuses_a_group_with_an_unsettled_publication
    qualify_workerd scheduled_replay::ordinary_mwil_establishment_reuses_the_committed_welcome_after_restart
    MARMOT_INTEROP_FOUNDING_PARTIAL=1 qualify_workerd scoped_founding_preserves_the_full_admitted_welcome_fanout
    qualify_workerd sync_cursor_ignores_invalid_relay_timestamp_after_restart
    qualify_workerd scheduled_replay::removed_copy_releases_previously_accepted_inputs_to_autonomous_custody
    MARMOT_INTEROP_RING_REPEAT_REMOVAL=1 qualify_workerd scheduled_replay::native_removed_ring_evicts_oldest_and_resumes_released_inputs_after_rejoin
    qualify_workerd scheduled_replay::confirmation_skips_sent_chats_when_selecting_staged_welcomes
    qualify_workerd scheduled_replay::stock_leaf_capabilities_preserve_an_inbound_self_remove_without_authoring
    (MARMOT_INTEROP_MIXED_SELF_REMOVE=0 MARMOT_INTEROP_REFERENCE_REMOVALS=1 \
      qualify_workerd scheduled_replay::peer_admin_commit_consumes_authenticated_remove_proposals_by_reference)
    (MARMOT_INTEROP_MIXED_SELF_REMOVE=1 \
      qualify_workerd scheduled_replay::peer_admin_commit_consumes_authenticated_remove_proposals_by_reference)
    # POSIX shells can retain assignments made before calling a function.
    # Keep the mixed-removal flag and each selected count local to its case.
    for proposals in 65 129; do
      (MARMOT_INTEROP_MIXED_SELF_REMOVE=0 MARMOT_INTEROP_REFERENCE_REMOVALS="$proposals" \
        qualify_workerd scheduled_replay::peer_admin_commit_consumes_authenticated_remove_proposals_by_reference)
    done
    (MARMOT_INTEROP_MIXED_SELF_REMOVE=0 MARMOT_INTEROP_REFERENCE_REMOVALS=129 MARMOT_INTEROP_COMPOUND_REMOVAL=1 \
      qualify_workerd scheduled_replay::peer_admin_commit_consumes_authenticated_remove_proposals_by_reference)
    qualify_workerd scheduled_replay::cold_application_ingress_with_65_admitted_native_proposals
    qualify_workerd scheduled_replay::confirmation_retires_more_than_128_native_staged_welcomes
    MARMOT_INTEROP_MATCHING_WELCOMES=65 qualify_workerd scheduled_replay::confirmation_promotes_matching_origin_native_welcomes_over_byte_limit
    MARMOT_INTEROP_MATCHING_WELCOMES=65 qualify_workerd scheduled_replay::scheduler_recovers_matching_origin_welcomes_after_lost_receipt
    qualify_workerd scheduled_replay::scheduler_recovers_large_staged_welcome_receipt_after_lost_reply
    MARMOT_INTEROP_DEFERRED_ROWS=65 qualify_workerd scheduled_replay::active_deferred_quota_tracks_signed_input_across_rollback_and_restart
    qualify_workerd scheduled_replay::full_images_capture_and_restore_distinct_large_histories
    MARMOT_INTEROP_DEFERRED_ROWS=129 qualify_workerd scheduled_replay::full_image_preserves_owned_deferred_inputs_until_protocol_progress
    MARMOT_INTEROP_IMAGE_CAPACITY_COMPARISON=1 MARMOT_INTEROP_MATCHING_WELCOMES=65 \
      qualify_workerd scheduled_replay::full_image_preserves_the_typed_state_of_a_large_native_invite
    MARMOT_INTEROP_DEFERRED_ROWS=65 qualify_workerd scheduled_replay::incoming_native_removal_retires_deferred_rows_atomically
    MARMOT_INTEROP_DEFERRED_ROWS=129 MARMOT_INTEROP_REJOIN_DURING_RETIREMENT=1 \
      qualify_workerd scheduled_replay::incoming_native_removal_retires_deferred_rows_atomically
    qualify_workerd scheduled_replay::second_native_removal_remains_owned_during_incomplete_refused_repair
    MARMOT_INTEROP_REJOIN_AFTER_FORGET=1 MARMOT_INTEROP_TERMINAL_ROWS=256 \
      qualify_workerd scheduled_replay::terminal_forget_commits_without_history_and_recovers_cleanup_after_restart
    qualify_workerd scheduled_replay::recovery_proof_survives_lost_response_and_unrelated_commit
    MARMOT_INTEROP_REWIND_DEFERRED=1 \
      qualify_workerd scheduled_replay::contested_native_fork_after_65_processed_application_witnesses
    MARMOT_INTEROP_DENSE_COMMITS=65 qualify_workerd scheduled_replay::dense_competing_commit_graph_reaches_a_canonical_disposition
    qualify_workerd scheduled_replay::native_execution_yield_recovers_frozen_pass_after_cold_reopen
    qualify_workerd scheduled_replay::late_commit_buffered_in_custody_stays_runnable_after_reopen
    MARMOT_INTEROP_REPLAY_ROWS=65 qualify_workerd scheduled_replay::repeated_output_commit_failures_preserve_order_and_independent_progress
  fi
fi
